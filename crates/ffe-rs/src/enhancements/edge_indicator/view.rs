//! `enhancement-11`: drawing the off-view target arrow.

use super::*;

/// The arrow's triangle with the tests its rasteriser needs.
struct Arrow<'a> {
    points: &'a [(f64, f64); 3],
}

impl Arrow<'_> {
    /// Each edge, the last one closing the triangle.
    fn edges(&self) -> impl Iterator<Item = ((f64, f64), (f64, f64))> + '_ {
        let count = self.points.len();
        (0..count).map(move |index| (self.points[index], self.points[(index + 1) % count]))
    }

    /// Whether (x, y) is inside the triangle (even-odd).
    fn inside(&self, x: f64, y: f64) -> bool {
        let mut crossings = false;
        for (a, b) in self.edges() {
            if (a.1 > y) != (b.1 > y) && x < (b.0 - a.0) * (y - a.1) / (b.1 - a.1) + a.0 {
                crossings = !crossings;
            }
        }
        crossings
    }

    /// The distance from (x, y) to the triangle's outline.
    fn distance(&self, x: f64, y: f64) -> f64 {
        self.edges()
            .map(|(a, b)| {
                let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                let along =
                    (((x - a.0) * dx + (y - a.1) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
                ((x - a.0 - dx * along).powi(2) + (y - a.1 - dy * along).powi(2)).sqrt()
            })
            .fold(f64::MAX, f64::min)
    }

    /// The triangle's bounding box.
    fn bounds(&self) -> (f64, f64, f64, f64) {
        self.points.iter().fold(
            (f64::MAX, f64::MIN, f64::MAX, f64::MIN),
            |(a, b, c, d), (x, y)| (a.min(*x), b.max(*x), c.min(*y), d.max(*y)),
        )
    }

    /// The solid and outline coverage of pixel (x, y), each sampled 4x4 times.
    fn coverage(&self, x: i32, y: i32) -> (f64, f64) {
        const SAMPLES: i32 = 4;
        let (mut solid, mut edge) = (0.0_f64, 0.0_f64);
        for sy in 0..SAMPLES {
            for sx in 0..SAMPLES {
                let px = f64::from(x) + (f64::from(sx) + 0.5) / f64::from(SAMPLES);
                let py = f64::from(y) + (f64::from(sy) + 0.5) / f64::from(SAMPLES);
                let near = self.distance(px, py);
                // The outline is a ring about a pixel wide round the arrow's edge.
                if near < 0.9 {
                    edge += 1.0;
                } else if self.inside(px, py) {
                    solid += 1.0;
                }
            }
        }
        let total = f64::from(SAMPLES * SAMPLES);
        (solid / total, edge / total)
    }
}

/// One pixel of the arrow: the outline ring over the background, then the fill.
fn blend(under: u32, fill: u32, outline: u32, solid: f64, edge: f64) -> u32 {
    let mix = |channel: u32| {
        let base = f64::from((under >> channel) & 0xff);
        let ink = f64::from((fill >> channel) & 0xff);
        let dark = f64::from((outline >> channel) & 0xff);
        // The ring is 80% opaque so it reads on any background; the inside half
        // of it is the arrow's own colour over dark.
        let ring = edge * 0.8;
        let after_ring = base * (1.0 - ring) + dark * ring;
        (after_ring * (1.0 - solid) + ink * solid).round() as u32
    };
    mix(16) << 16 | mix(8) << 8 | mix(0)
}

impl Screen {
    /// `enhancement-11`: the off-view target arrow, a solid arrow with a dark
    /// outline, smoothed by sampling each pixel 4x4 times so its slanted edges
    /// do not stair-step.
    pub(super) fn draw_edge_indicator(&mut self) {
        let Some(indicator) = self.edge_indicator else {
            return;
        };
        let fill = self.palette[usize::from(indicator.colour)];
        let outline = self.palette[0];
        let arrow = Arrow {
            points: &indicator.points,
        };
        let (min_x, max_x, min_y, max_y) = arrow.bounds();
        let (x0, x1) = (
            (min_x.floor() as i32 - 2).max(0),
            (max_x.ceil() as i32 + 2).min(319),
        );
        let (y0, y1) = (
            (min_y.floor() as i32 - 2).max(0),
            (max_y.ceil() as i32 + 2).min(VIEW_HEIGHT as i32 - 1),
        );
        let before = self.crisp_start();
        for y in y0..=y1 {
            for x in x0..=x1 {
                let (solid, edge) = arrow.coverage(x, y);
                if solid + edge <= 0.0 {
                    continue;
                }
                let at = y as usize * 320 + x as usize;
                self.frame[at] = blend(self.frame[at], fill, outline, solid, edge);
            }
        }
        // Modern draws it at the output's resolution instead of enlarging these pixels.
        let rgb = |value: u32| [(value >> 16) as u8, (value >> 8) as u8, value as u8];
        let corners: Vec<[f32; 2]> = indicator
            .points
            .iter()
            .map(|p| [p.0 as f32, p.1 as f32])
            .collect();
        self.crisp_end(before, || {
            let mut ring = corners.clone();
            ring.push(corners[0]);
            let mut outline = HudShape::lines(rgb(outline), vec![ring]);
            (outline.width, outline.alpha) = (1.8, 0.8);
            vec![outline, HudShape::filled(rgb(fill), 1.0, corners)]
        });
    }
}
