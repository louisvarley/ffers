//! CPU-side streaming for one procedural body and terrain detail setting.

use super::{difference, length, Face, Point, RadialSurface, TileId, TileMesh};
use crate::navigation::{Body, Library};
use ffe_content::VerifiedCache;
use ffe_core::surface::SurfaceTools;
use std::collections::{HashMap, HashSet};
use std::sync::{mpsc, Arc};

const MAX_IN_FLIGHT: usize = 8;
const MAX_RESIDENT: usize = 640;
const MAX_VISIBLE: usize = 144;
// The extra cover is reserved for the focus tile and the neighbours needed
// to stitch it during the last metres of an approach.
const SURFACE_COVER: usize = 384;
const MAX_LEVEL: u8 = 18;

/// A planet-local eye and the projection's vertical focal length in pixels.
/// Heading has no influence on tile selection.
#[derive(Clone, Copy, Debug)]
pub struct TileView {
    pub eye: Point,
    pub focal_pixels: f64,
    pub error_pixels: f64,
}

pub struct SelectedTile {
    pub id: TileId,
    pub mesh: Arc<TileMesh>,
    /// Pass to `TileMesh::indices_for_edges` when drawing this tile.
    pub stitch_edges: u8,
}

type Completed = (TileId, Option<TileMesh>);

struct Resident {
    mesh: Option<Arc<TileMesh>>,
    last_used: u64,
}

/// A bounded, nonblocking tile cache. Keep one stream while viewing a body;
/// replacing the stream also invalidates all tiles when the detail changes.
pub struct TileStream {
    requests: mpsc::SyncSender<TileId>,
    completed: mpsc::Receiver<Completed>,
    pending: HashSet<TileId>,
    resident: HashMap<TileId, Resident>,
    split_last_frame: HashSet<TileId>,
    frame: u64,
    view_pending: bool,
    worker_closed: bool,
    /// The body's ground carries impact craters, which need fine cells to
    /// show as holes rather than as a painted texture.
    relief: bool,
}

impl TileStream {
    pub fn new(cache: Arc<VerifiedCache>, body: Body, detail: i32) -> std::io::Result<Self> {
        // Only airless ground is forced fine: its craters are the shape of
        // the surface, while dust worlds' wide dunes read at a coarse level.
        let relief = matches!(body.model, 118..=122) && !matches!(body.system_type, 9..=11);
        let mut stream = Self::start(move |requests, completed| {
            let library = Library(&cache);
            let surface = cache
                .asset("base:terrain/tables")
                .zip(cache.asset("base:terrain/maps"))
                .map(|(terrain_table, terrain_maps)| SurfaceTools {
                    shapes: &library,
                    terrain_table,
                    terrain_maps,
                    detail,
                });
            let mut sampler = surface
                .as_ref()
                .and_then(|tools| RadialSurface::new(&body, tools));
            Self::work(requests, completed, |id| {
                let sampler = sampler.as_mut()?;
                TileMesh::sample_surface(id, |ray| sampler.sample(ray))
            });
        })?;
        stream.relief = relief;
        Ok(stream)
    }

    fn start(
        worker: impl FnOnce(mpsc::Receiver<TileId>, mpsc::Sender<Completed>) + Send + 'static,
    ) -> std::io::Result<Self> {
        let (requests, jobs) = mpsc::sync_channel(MAX_IN_FLIGHT);
        let (results, completed) = mpsc::channel();
        std::thread::Builder::new()
            .name("modern-terrain".into())
            .spawn(move || worker(jobs, results))?;
        Ok(Self {
            requests,
            completed,
            pending: HashSet::new(),
            resident: HashMap::new(),
            split_last_frame: HashSet::new(),
            frame: 0,
            view_pending: false,
            worker_closed: false,
            relief: false,
        })
    }

    fn work(
        requests: mpsc::Receiver<TileId>,
        completed: mpsc::Sender<Completed>,
        mut build: impl FnMut(TileId) -> Option<TileMesh>,
    ) {
        for id in requests {
            if completed.send((id, build(id))).is_err() {
                break;
            }
        }
    }

    /// Returns a complete planet cover, or None while its coarse roots load.
    /// A parent remains in the cover until all four children are resident.
    pub fn select(&mut self, view: TileView) -> Option<Vec<SelectedTile>> {
        self.view_pending = false;
        if !view.eye.iter().all(|v| v.is_finite())
            || !view.focal_pixels.is_finite()
            || view.focal_pixels <= 0.0
            || !view.error_pixels.is_finite()
            || view.error_pixels <= 0.0
        {
            return None;
        }
        self.frame += 1;
        loop {
            match self.completed.try_recv() {
                Ok((id, mesh)) => {
                    self.pending.remove(&id);
                    self.resident.insert(
                        id,
                        Resident {
                            mesh: mesh.map(Arc::new),
                            last_used: self.frame,
                        },
                    );
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.worker_closed = true;
                    self.pending.clear();
                    break;
                }
                Err(mpsc::TryRecvError::Empty) => break,
            }
        }
        // Visit all siblings even if one is missing. Each missing tile can
        // enter the bounded queue on this frame.
        let roots = TileId::roots().map(|id| self.view_tile(id));
        let mut cover = roots
            .into_iter()
            .collect::<Option<Vec<_>>>()?
            .into_iter()
            .map(|tile| (projected_error(&tile, view), tile))
            .collect::<Vec<_>>();
        // The craters only need fine cover while the eye is low over them: a
        // root's anchor is a surface point, so it gives the ground's radius.
        let ground_radius = cover
            .iter()
            .map(|(_, tile)| length(tile.mesh.anchor))
            .fold(f64::INFINITY, f64::min);
        let relief_near = self.relief && length(view.eye) - ground_radius < relief_reach();
        if relief_near {
            for (error, tile) in &mut cover {
                *error = error.max(relief_error(&tile, view));
            }
        }
        let mut unavailable = HashSet::new();
        let mut splits = HashSet::new();
        let focus = Face::project(view.eye);
        let mut focus_budget = MAX_VISIBLE;
        while cover.len() + 3 <= focus_budget {
            let Some(mut index) = cover
                .iter()
                .enumerate()
                .filter(|(_, (error, tile))| {
                    let threshold = if self.split_last_frame.contains(&tile.id) {
                        view.error_pixels * 0.8
                    } else {
                        view.error_pixels
                    };
                    *error > threshold && tile.id.level < MAX_LEVEL
                })
                .max_by(|(_, a), (_, b)| {
                    // Resolve the ground under the eye before spending the
                    // remaining budget on distant relief.
                    a.1.id
                        .covers(focus)
                        .cmp(&b.1.id.covers(focus))
                        .then_with(|| a.0.total_cmp(&b.0))
                })
                .map(|(index, _)| index)
            else {
                break;
            };
            let mut dependents = Vec::new();
            let near_focus = cover[index].1.id.covers(focus)
                && length(difference(cover[index].1.mesh.anchor, view.eye))
                    < cover[index].1.mesh.bound * 2.0;
            if near_focus {
                focus_budget = SURFACE_COVER;
            } else if cover.len() + 3 > MAX_VISIBLE {
                break;
            }
            // Split the coarser edge neighbour first. Each step in this
            // dependency chain goes to a lower level, including at cube seams.
            loop {
                let id = cover[index].1.id;
                let blocker = id.coarser_neighbour(cover.iter().map(|(_, tile)| tile.id));
                let Some(blocker) = blocker else { break };
                dependents.push(index);
                index = blocker;
            }
            let id = cover[index].1.id;
            let children = if unavailable.contains(&id) {
                None
            } else {
                id.children()
                    .map(|id| self.tile(id))
                    .into_iter()
                    .collect::<Option<Vec<_>>>()
            };
            if let Some(children) = children {
                splits.insert(id);
                cover.swap_remove(index);
                cover.extend(children.into_iter().map(|tile| {
                    let mut error = projected_error(&tile, view);
                    if relief_near {
                        error = error.max(relief_error(&tile, view));
                    }
                    (error, tile)
                }));
            } else {
                unavailable.insert(id);
                cover[index].0 = 0.0;
                for dependent in dependents {
                    cover[dependent].0 = 0.0;
                }
            }
        }
        if self.resident.len() > MAX_RESIDENT {
            let mut cold: Vec<_> = self
                .resident
                .iter()
                .filter(|(id, tile)| id.level != 0 && tile.last_used != self.frame)
                .map(|(&id, tile)| (tile.last_used, id))
                .collect();
            cold.sort_unstable_by_key(|(used, _)| *used);
            for (_, id) in cold.into_iter().take(self.resident.len() - MAX_RESIDENT) {
                self.resident.remove(&id);
            }
        }
        let mut cover: Vec<_> = cover.into_iter().map(|(_, tile)| tile).collect();
        super::bootstrap::stitch(&mut cover);
        self.split_last_frame = splits;
        Some(cover)
    }

    /// Whether the initial planet cover is still loading. Refinements and
    /// approach prefetch can continue once a complete cover is available.
    pub(super) fn view_pending(&self) -> bool {
        self.view_pending
    }

    fn view_tile(&mut self, id: TileId) -> Option<SelectedTile> {
        let tile = self.tile(id);
        self.view_pending |=
            !self.worker_closed && tile.is_none() && !self.resident.contains_key(&id);
        tile
    }

    /// Spend any request slots left by the visible cover on the landing site.
    /// Queue complete sibling groups so the normal selector can use them.
    pub(super) fn prefetch(&mut self, eye: Point) {
        let focus = Face::project(eye);
        let Some(mut id) = TileId::roots().into_iter().find(|id| id.covers(focus)) else {
            return;
        };
        while id.level < MAX_LEVEL && self.pending.len() < MAX_IN_FLIGHT {
            let children = id.children().map(|child| self.tile(child));
            if children.iter().any(Option::is_none) {
                break;
            }
            let Some(child) = id.children().into_iter().find(|child| child.covers(focus)) else {
                break;
            };
            id = child;
        }
    }

    fn tile(&mut self, id: TileId) -> Option<SelectedTile> {
        if let Some(resident) = self.resident.get_mut(&id) {
            resident.last_used = self.frame;
            return Some(SelectedTile {
                id,
                mesh: resident.mesh.as_ref()?.clone(),
                stitch_edges: 0,
            });
        }
        if !self.worker_closed
            && self.pending.len() < MAX_IN_FLIGHT
            && !self.pending.contains(&id)
            && self.requests.try_send(id).is_ok()
        {
            self.pending.insert(id);
        }
        None
    }
}

fn projected_error(tile: &SelectedTile, view: TileView) -> f64 {
    let mesh = &tile.mesh;
    let distance = (length(difference(mesh.anchor, view.eye)) - mesh.bound).max(1.0);
    mesh.error * view.focal_pixels / distance
}

/// Extra projected error from the impacts a coarse tile cannot show. Near the
/// eye the ground keeps splitting until its cells are a few metres across, so
/// the craters are holes in the surface rather than a texture over it.
fn relief_error(tile: &SelectedTile, view: TileView) -> f64 {
    /// The widest cell that still shows a crater's bowl as a shape, metres.
    const CELL: f64 = 11.0;
    let distance = (length(difference(tile.mesh.anchor, view.eye)) - tile.mesh.bound).max(1.0);
    (tile.mesh.cell() - CELL).max(0.0) * view.focal_pixels / distance
}

/// How high over the ground the eye still sees the impacts as shapes, metres.
fn relief_reach() -> f64 {
    700.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn a_closed_worker_does_not_keep_the_view_pending() {
        let (stopped, wait) = mpsc::channel();
        let mut stream = TileStream::start(move |requests, results| {
            drop(requests);
            drop(results);
            stopped.send(()).unwrap();
        })
        .unwrap();
        wait.recv_timeout(Duration::from_secs(3)).unwrap();
        assert!(stream
            .select(TileView {
                eye: [0.0, 0.0, 1001.0],
                focal_pixels: 1000.0,
                error_pixels: 2.0,
            })
            .is_none());
        assert!(!stream.view_pending());
    }

    #[test]
    fn a_parent_stays_visible_until_the_last_child_arrives() {
        let (waiting, blocked) = mpsc::channel();
        let (release, wait) = mpsc::channel();
        let mut stream = TileStream::start(move |jobs, results| {
            let mut children = 0;
            TileStream::work(jobs, results, |id| {
                if id.level == 1 {
                    children += 1;
                    if children == 4 {
                        waiting.send(()).ok()?;
                        wait.recv_timeout(Duration::from_secs(3)).ok()?;
                    }
                }
                TileMesh::sample(id, |_| Some(1000.0))
            });
        })
        .unwrap();
        let near = TileView {
            eye: [0.0, 0.0, 1001.0],
            focal_pixels: 1000.0,
            error_pixels: 2.0,
        };
        assert!(stream.select(near).is_none());
        assert!(stream.view_pending());
        let coarse = ready(&mut stream, near, 6);
        assert_eq!(coarse.len(), 6);
        blocked.recv_timeout(Duration::from_secs(3)).unwrap();
        let partial = stream.select(near).unwrap();
        assert_eq!(partial.len(), 6);
        assert!(!stream.view_pending());
        assert_eq!(
            stream
                .resident
                .keys()
                .filter(|tile| tile.level == 1)
                .count(),
            3
        );
        assert!(stream.pending.len() <= MAX_IN_FLIGHT);
        release.send(()).unwrap();
        let fine = ready(&mut stream, near, 30);
        assert!(fine.iter().any(|tile| tile.id.level > 0));
        assert!(fine.iter().any(|tile| tile.stitch_edges != 0));
        assert!(fine.len() <= MAX_VISIBLE);
        for face in super::super::Face::ALL {
            let coverage: f64 = fine
                .iter()
                .filter(|tile| tile.id.face == face)
                .map(|tile| 0.25_f64.powi(i32::from(tile.id.level)))
                .sum();
            assert_eq!(coverage, 1.0, "{face:?} must remain covered");
        }
        for tile in &fine {
            for edge in tile.id.edge_neighbours() {
                if let Some(neighbour) = fine.iter().find(|neighbour| neighbour.id.contains(edge)) {
                    assert!(tile.id.level - neighbour.id.level <= 1);
                }
            }
        }
        let far = TileView {
            eye: [0.0, 0.0, 1_000_000.0],
            ..near
        };
        let distant = stream.select(far).unwrap();
        assert_eq!(distant.len(), 6);
        assert!(!stream.view_pending());
        assert!(coarse
            .iter()
            .zip(distant)
            .all(|(a, b)| a.id == b.id && Arc::ptr_eq(&a.mesh, &b.mesh)));
    }

    #[test]
    fn impacts_keep_the_ground_under_the_eye_fine() {
        let id = TileId {
            face: Face::PositiveZ,
            level: 0,
            x: 0,
            y: 0,
        };
        let tile = SelectedTile {
            id,
            mesh: Arc::new(TileMesh::sample(id, |_| Some(1000.0)).unwrap()),
            stitch_edges: 0,
        };
        let view = |eye| TileView {
            eye,
            focal_pixels: 500.0,
            error_pixels: 3.5,
        };
        let near = view([0.0, 0.0, 1001.0]);
        let far = view([0.0, 0.0, 10_000.0]);
        assert!(tile.mesh.cell() > 0.0);
        assert!(relief_error(&tile, near) > 0.0);
        assert!(relief_error(&tile, far) < relief_error(&tile, near));
        assert!(length(near.eye) - length(tile.mesh.anchor) < relief_reach());
        assert!(length(far.eye) - length(tile.mesh.anchor) > relief_reach());
    }

    fn ready(stream: &mut TileStream, view: TileView, minimum: usize) -> Vec<SelectedTile> {
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            if let Some(cover) = stream.select(view) {
                if cover.len() >= minimum {
                    return cover;
                }
            }
            assert!(
                Instant::now() < deadline,
                "terrain worker did not publish coverage"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}
