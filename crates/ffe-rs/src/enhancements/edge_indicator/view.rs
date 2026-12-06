//! `enhancement-11`: drawing the off-view target arrow.

use super::*;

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
        let points = indicator.points;
        // Whether (x, y) is inside the arrow (even-odd).
        let inside = |x: f64, y: f64| {
            let mut crossings = false;
            for index in 0..points.len() {
                let (a, b) = (points[index], points[(index + 1) % points.len()]);
                if (a.1 > y) != (b.1 > y) && x < (b.0 - a.0) * (y - a.1) / (b.1 - a.1) + a.0 {
                    crossings = !crossings;
                }
            }
            crossings
        };
        // The distance from (x, y) to the arrow's outline.
        let distance = |x: f64, y: f64| {
            (0..points.len())
                .map(|index| {
                    let (a, b) = (points[index], points[(index + 1) % points.len()]);
                    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                    let along =
                        (((x - a.0) * dx + (y - a.1) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
                    ((x - a.0 - dx * along).powi(2) + (y - a.1 - dy * along).powi(2)).sqrt()
                })
                .fold(f64::MAX, f64::min)
        };
        let (min_x, max_x, min_y, max_y) = points.iter().fold(
            (f64::MAX, f64::MIN, f64::MAX, f64::MIN),
            |(a, b, c, d), (x, y)| (a.min(*x), b.max(*x), c.min(*y), d.max(*y)),
        );
        let (x0, x1) = (
            (min_x.floor() as i32 - 2).max(0),
            (max_x.ceil() as i32 + 2).min(319),
        );
        let (y0, y1) = (
            (min_y.floor() as i32 - 2).max(0),
            (max_y.ceil() as i32 + 2).min(VIEW_HEIGHT as i32 - 1),
        );
        const SAMPLES: i32 = 4;
        for y in y0..=y1 {
            for x in x0..=x1 {
                let (mut solid, mut edge) = (0.0_f64, 0.0_f64);
                for sy in 0..SAMPLES {
                    for sx in 0..SAMPLES {
                        let px = f64::from(x) + (f64::from(sx) + 0.5) / f64::from(SAMPLES);
                        let py = f64::from(y) + (f64::from(sy) + 0.5) / f64::from(SAMPLES);
                        let near = distance(px, py);
                        // The outline is a ring about a pixel wide round the arrow's edge.
                        if near < 0.9 {
                            edge += 1.0;
                        } else if inside(px, py) {
                            solid += 1.0;
                        }
                    }
                }
                let total = f64::from(SAMPLES * SAMPLES);
                let (solid, edge) = (solid / total, edge / total);
                if solid + edge <= 0.0 {
                    continue;
                }
                let at = y as usize * 320 + x as usize;
                let under = self.frame[at];
                let mix = |channel: u32| {
                    let base = f64::from((under >> channel) & 0xff);
                    let ink = f64::from((fill >> channel) & 0xff);
                    let dark = f64::from((outline >> channel) & 0xff);
                    // The ring is 80% opaque so it reads on any background; the
                    // inside half of it is the arrow's own colour over dark.
                    let ring = edge * 0.8;
                    let after_ring = base * (1.0 - ring) + dark * ring;
                    (after_ring * (1.0 - solid) + ink * solid).round() as u32
                };
                self.frame[at] = mix(16) << 16 | mix(8) << 8 | mix(0);
            }
        }
    }
}
