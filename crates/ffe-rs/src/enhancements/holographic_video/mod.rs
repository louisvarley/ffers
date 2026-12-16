//! `enhancement-28`: the CD videos as holograms (Modern only, display only).
//!
//! Instead of being stamped into the 320 x 200 page, the clip is handed to the
//! window compositor, which projects it over the finished Modern frame at the
//! same place ([`crate::fmv::ORIGIN`]): [`Hologram`] is one cleaned-up frame
//! and [`render::HologramPass`] (with `hologram.wgsl`) draws it. The clip's
//! timing, sound and early end are the original's and are not touched.

pub mod render;

/// How far apart two colours may be and still be smoothed into each other.
const SMOOTH_REACH: f32 = 40.0;

/// One frame of a clip, ready to project.
#[derive(Clone, Debug, PartialEq)]
pub struct Hologram {
    pub width: u32,
    pub height: u32,
    /// Premultiplied RGBA, top row first; the clip's transparent colours are
    /// all zeros.
    pub pixels: Vec<u8>,
    /// Seconds since the clip started, which runs the projection's movement.
    pub seconds: f32,
    /// Seconds until it ends, for switching off.
    pub remaining: f32,
}

impl Hologram {
    /// Clean up one frame of colour indices. `colours` is the clip's palette as
    /// `0x00RRGGBB`, `None` for a transparent colour. Each opaque pixel is
    /// averaged with the neighbours close to it in colour, so grain and banding
    /// soften while edges stay.
    pub fn new(
        frame: &[u8],
        colours: &[Option<u32>],
        (width, height): (u32, u32),
        seconds: f64,
        remaining: f64,
    ) -> Self {
        let (w, h) = (width as usize, height as usize);
        let colour = |x: usize, y: usize| -> Option<[f32; 3]> {
            let index = *frame.get(y * w + x)?;
            let rgb = (*colours.get(usize::from(index))?)?;
            Some([16, 8, 0].map(|shift| ((rgb >> shift) & 0xff) as f32))
        };
        let mut pixels = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let Some(centre) = colour(x, y) else {
                    continue;
                };
                let mut total = centre;
                let mut weight = 1.0f32;
                for ny in y.saturating_sub(1)..=(y + 1).min(h - 1) {
                    for nx in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                        if (nx, ny) == (x, y) {
                            continue;
                        }
                        let Some(near) = colour(nx, ny) else {
                            continue;
                        };
                        let apart: f32 = (0..3).map(|i| (near[i] - centre[i]).powi(2)).sum();
                        let diagonal = if nx != x && ny != y { 0.7 } else { 1.0 };
                        let w = (-apart / (SMOOTH_REACH * SMOOTH_REACH)).exp() * diagonal;
                        for i in 0..3 {
                            total[i] += near[i] * w;
                        }
                        weight += w;
                    }
                }
                let out = &mut pixels[(y * w + x) * 4..][..4];
                for i in 0..3 {
                    out[i] = (total[i] / weight).round().clamp(0.0, 255.0) as u8;
                }
                out[3] = 255;
            }
        }
        Hologram {
            width,
            height,
            pixels,
            seconds: seconds as f32,
            remaining: remaining.max(0.0) as f32,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grain_is_softened_edges_stay_and_transparent_pixels_are_empty() {
        let colours = [
            None,
            Some(0x0064_6464),
            Some(0x006e_6e6e),
            Some(0x00ff_0000),
        ];
        // A speckled grey patch beside a red column and a transparent one.
        let frame = [
            1, 1, 3, 0, //
            1, 2, 3, 0, //
            1, 1, 3, 0,
        ];
        let hologram = Hologram::new(&frame, &colours, (4, 3), 0.5, 2.0);
        let at = |x: usize, y: usize| &hologram.pixels[(y * 4 + x) * 4..][..4];
        let speck = at(1, 1);
        assert!(speck[0] > 100 && speck[0] < 106, "softened: {speck:?}");
        assert_eq!(at(2, 1), [255, 0, 0, 255], "the edge stays red");
        assert_eq!(at(3, 1), [0, 0, 0, 0], "transparent is empty");
        assert_eq!((hologram.seconds, hologram.remaining), (0.5, 2.0));
    }
}
