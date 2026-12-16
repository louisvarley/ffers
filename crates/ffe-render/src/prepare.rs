//! Maps made ready for the GPU on worker threads.
//!
//! Sending a big map to a layer means resampling it to the layer's size and building its mip
//! levels, which takes tens of milliseconds for a 2048 or 4096 source. While art is streaming
//! that work runs here instead of in the frame: the first request starts it, the map is
//! drawn once it is ready, and until then the caller leaves it out for a few frames.

use crate::ColourMap;
use std::collections::HashMap;
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::{atomic::AtomicUsize, atomic::Ordering, Arc};

/// Most maps prepared at once, so the workers leave the render thread a core.
const WORKERS: usize = 3;
/// A map unasked for this many frames is forgotten.
const KEEP_FRAMES: u64 = 240;
/// Maps with at least this many source texels are prepared on a worker. Even a tiny map costs
/// about 5 ms to upsample to a layer and build its mips, so all are.
pub(crate) const BIG_TEXELS: u64 = 1;

enum State {
    Running(Receiver<Vec<Vec<u8>>>),
    Ready(Vec<Vec<u8>>),
}

#[derive(Default)]
pub(crate) struct Preparer {
    maps: HashMap<(u64, u32), (State, u64)>,
    running: Arc<AtomicUsize>,
}

/// The map resampled to `side` and every mip level below it, level 0 first.
pub(crate) fn levels(source: &ColourMap, side: u32) -> Vec<Vec<u8>> {
    let count = side.ilog2() + 1;
    let mut out = Vec::with_capacity(count as usize);
    let mut level = crate::resample_rgba(source, side);
    for mip in 0..count {
        let size = side >> mip;
        let next = (size > 1).then(|| crate::halve_rgba(&level, size));
        out.push(std::mem::replace(&mut level, next.unwrap_or_default()));
    }
    out
}

impl Preparer {
    /// The map's mip levels at `side` if they are ready (taking them), else start preparing it
    /// and return `None`; ask again next frame. `frame` stamps the request.
    pub(crate) fn take(
        &mut self,
        source: &ColourMap,
        side: u32,
        frame: u64,
    ) -> Option<Vec<Vec<u8>>> {
        let key = (source.id, side);
        // `Some(true)`: ready; `Some(false)`: its worker died.
        let mut status = None;
        if let Some((state, seen)) = self.maps.get_mut(&key) {
            *seen = frame;
            status = Some(match state {
                State::Ready(_) => true,
                State::Running(receive) => match receive.try_recv() {
                    Ok(done) => {
                        *state = State::Ready(done);
                        true
                    }
                    Err(TryRecvError::Empty) => return None,
                    Err(TryRecvError::Disconnected) => false,
                },
            });
        }
        match status {
            Some(true) => {
                if let Some((State::Ready(done), _)) = self.maps.remove(&key) {
                    return Some(done);
                }
            }
            Some(false) => {
                self.maps.remove(&key);
            }
            None => {}
        }
        if self.running.load(Ordering::SeqCst) < WORKERS {
            let (send, receive) = channel();
            let (map, running) = (source.clone(), self.running.clone());
            running.fetch_add(1, Ordering::SeqCst);
            let spawned = std::thread::Builder::new()
                .name("map-prepare".into())
                .spawn(move || {
                    crate::lower_thread_priority();
                    let _ = send.send(levels(&map, side));
                    running.fetch_sub(1, Ordering::SeqCst);
                });
            if spawned.is_ok() {
                self.maps.insert(key, (State::Running(receive), frame));
            } else {
                self.running.fetch_sub(1, Ordering::SeqCst);
            }
        }
        None
    }

    /// Forget what has not been asked for lately.
    pub(crate) fn prune(&mut self, frame: u64) {
        self.maps
            .retain(|_, (_, seen)| frame.saturating_sub(*seen) <= KEEP_FRAMES);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(id: u64, side: u32) -> ColourMap {
        ColourMap {
            id,
            width: side,
            height: side,
            rgba: vec![200; (side * side * 4) as usize].into(),
        }
    }

    #[test]
    fn levels_run_from_the_side_down_to_one_texel() {
        let out = levels(&map(1, 64), 16);
        assert_eq!(out.len(), 5);
        assert_eq!(out[0].len(), 16 * 16 * 4);
        assert_eq!(out[4].len(), 4);
    }

    #[test]
    fn a_map_is_handed_over_once_a_worker_has_finished_it() {
        let mut preparer = Preparer::default();
        let source = map(7, 64);
        let mut frame = 0;
        let done = loop {
            frame += 1;
            if let Some(done) = preparer.take(&source, 16, frame) {
                break done;
            }
            assert!(frame < 5_000, "never became ready");
            std::thread::sleep(std::time::Duration::from_millis(1));
        };
        assert_eq!(done.len(), 5);
        // Handed over: asking again starts afresh rather than returning it twice.
        assert!(preparer.take(&source, 16, frame + 1).is_none());
    }

    #[test]
    fn an_unrequested_map_is_forgotten() {
        let mut preparer = Preparer::default();
        let _ = preparer.take(&map(9, 64), 16, 1);
        preparer.prune(1 + KEEP_FRAMES + 1);
        assert!(preparer.maps.is_empty());
    }
}
