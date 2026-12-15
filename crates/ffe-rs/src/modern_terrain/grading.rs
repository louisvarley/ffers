//! Modern only: a spaceport is one flat deck on ground that slopes, so the drawn
//! ground under it is levelled to the deck and blends back into the planet's own
//! ground. The ground the game flies and collides with is unchanged.

use super::{difference, Point};

/// How far beyond a port's footprint the drawn ground returns to its own height, metres.
const MARGIN: f64 = 900.0;
/// Added round the spread of a port's parts: just over half a ground tile.
const PADDING: f64 = 420.0;
/// A part farther from the port's origin than this does not widen the footprint.
const WIDEST: f64 = 6_000.0;
/// The levelled ground against the port's origin: just under the deck.
const LEVEL: f64 = crate::modern_station::PORT_GROUND_LEVEL_MM as f64 / 1000.0;
/// Ground farther than this above or below the deck is not the port's.
const REACH: f64 = 2_000.0;
/// A footprint is only taken again when it grows by more than this.
const GROWTH: f64 = 25.0;
/// Spacing and reach of the vegetation clearings laid over a footprint.
const CLEARING: f64 = 700.0;

fn dot(a: Point, b: Point) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| a * b).sum()
}

/// One port's footprint, in the body's rotating frame (metres).
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Grade {
    pub origin: Point,
    /// The port's right, up and forward axes.
    pub axes: [Point; 3],
    /// The footprint's corners along its right and forward axes.
    pub low: [f64; 2],
    pub high: [f64; 2],
    /// Where the port's parts stand along those axes: its own ground.
    stands: Vec<[f64; 2]>,
    pads: Vec<[f64; 2]>,
}

impl Grade {
    /// The footprint round a port's parts, given where each stands against the origin.
    pub fn around(origin: Point, axes: [Point; 3], parts: impl Iterator<Item = Point>) -> Self {
        let mut low = [0.0_f64; 2];
        let mut high = [0.0_f64; 2];
        let mut stands = Vec::new();
        for offset in parts {
            let at = [dot(axes[0], offset), dot(axes[2], offset)];
            if at.iter().any(|v| v.abs() > WIDEST) {
                continue;
            }
            for k in 0..2 {
                low[k] = low[k].min(at[k]);
                high[k] = high[k].max(at[k]);
            }
            add_stand(&mut stands, at);
        }
        Self {
            origin,
            axes,
            low: low.map(|v| v - PADDING),
            high: high.map(|v| v + PADDING),
            stands,
            pads: Vec::new(),
        }
    }

    pub fn with_pads(mut self, offsets: impl Iterator<Item = Point>) -> Self {
        self.pads = offsets
            .map(|off| [dot(self.axes[0], off), dot(self.axes[2], off)])
            .collect();
        self
    }

    /// Whether `point` is on the port's own ground, where nothing else is built.
    pub fn covers(&self, point: Point) -> bool {
        let relative = difference(point, self.origin);
        let [x, height, z] = self.axes.map(|axis| dot(axis, relative));
        height.abs() <= REACH
            && self
                .stands
                .iter()
                .any(|at| (x - at[0]).abs() < PADDING && (z - at[1]).abs() < PADDING)
    }

    /// Room for impacts between the parts of an airless port, clear of its pads and foundations.
    pub fn impact_exposure(&self, point: Point) -> f32 {
        let relative = difference(point, self.origin);
        let [x, height, z] = self.axes.map(|axis| dot(axis, relative));
        if height.abs() > REACH {
            return 1.0;
        }
        let away = |at: &[f64; 2]| (x - at[0]).hypot(z - at[1]) as f32;
        let around_pads = self
            .pads
            .iter()
            .map(|at| crate::modern_weather::smooth(105.0, 165.0, away(at)));
        let around_parts = self
            .stands
            .iter()
            .map(|at| crate::modern_weather::smooth(45.0, 120.0, away(at)));
        around_pads.chain(around_parts).fold(1.0, f32::min)
    }

    /// How the ground at `point` moves to meet the deck, and how fully (1 under
    /// the port, falling to 0 at the margin). None where the port has no say.
    pub fn lift(&self, point: Point) -> Option<(Point, f64)> {
        let relative = difference(point, self.origin);
        let [x, height, z] = self.axes.map(|axis| dot(axis, relative));
        if height.abs() > REACH {
            return None;
        }
        let outside = |v: f64, k: usize| (self.low[k] - v).max(v - self.high[k]).max(0.0);
        let away = outside(x, 0).hypot(outside(z, 1));
        if away >= MARGIN {
            return None;
        }
        let t = away / MARGIN;
        let weight = 1.0 - t * t * (3.0 - 2.0 * t);
        let cut = self
            .pads
            .iter()
            .map(|at| crate::modern_station::pad_cut((x - at[0]).hypot(z - at[1])))
            .fold(0., f64::max);
        Some((
            self.axes[1].map(|v| v * (LEVEL - cut - height) * weight),
            weight,
        ))
    }

    /// Upper bound on the lift of a vertex in a tile's original bounding sphere.
    pub fn displacement_bound(&self, centre: Point, radius: f64) -> f64 {
        let relative = difference(centre, self.origin);
        let [x, height, z] = self.axes.map(|axis| dot(axis, relative));
        let outside = |v: f64, k: usize| (self.low[k] - v).max(v - self.high[k]).max(0.0);
        if height.abs() > REACH + radius || outside(x, 0).hypot(outside(z, 1)) > MARGIN + radius {
            return 0.0;
        }
        let cut = if self.pads.is_empty() {
            0.
        } else {
            crate::modern_station::pad_cut(0.)
        };
        ((height - LEVEL).abs() + radius).min(REACH + LEVEL.abs()) + cut
    }

    /// Points over the footprint to keep vegetation clear of the deck.
    pub fn clearings(&self) -> impl Iterator<Item = Point> + '_ {
        let along = |k: usize| {
            let inset = (CLEARING * 0.7).min((self.high[k] - self.low[k]) * 0.5);
            let (low, high) = (self.low[k] + inset, self.high[k] - inset);
            let steps = ((high - low) / CLEARING).ceil().max(0.0) as usize;
            (0..=steps).map(move |i| low + (high - low) * i as f64 / steps.max(1) as f64)
        };
        along(0).flat_map(move |x| {
            along(1).map(move |z| {
                std::array::from_fn(|k| self.origin[k] + self.axes[0][k] * x + self.axes[2][k] * z)
            })
        })
    }
}

/// Parts within this of each other hold the same ground.
const SAME_STAND: f64 = 100.0;

fn add_stand(stands: &mut Vec<[f64; 2]>, at: [f64; 2]) {
    if !stands
        .iter()
        .any(|held| (held[0] - at[0]).abs() < SAME_STAND && (held[1] - at[1]).abs() < SAME_STAND)
    {
        stands.push(at);
    }
}

/// Add a footprint, or widen the one already held for the same port. True when
/// the ground must be levelled again.
pub(super) fn merge(grades: &mut Vec<Grade>, found: Grade) -> bool {
    let Some(held) = grades.iter_mut().find(|held| {
        let apart = difference(held.origin, found.origin);
        dot(apart, apart) < 1.0
    }) else {
        grades.push(found);
        return true;
    };
    for at in found.stands {
        add_stand(&mut held.stands, at);
    }
    let low: [f64; 2] = std::array::from_fn(|k| held.low[k].min(found.low[k]));
    let high: [f64; 2] = std::array::from_fn(|k| held.high[k].max(found.high[k]));
    let grown = (0..2).any(|k| held.low[k] - low[k] > GROWTH || high[k] - held.high[k] > GROWTH);
    if grown {
        held.low = low;
        held.high = high;
    }
    // Camera-space conversion varies slightly between frames. Keep the first
    // complete set so camera motion does not rebuild indexed ground tiles.
    let new_pads = held.pads.is_empty() && !found.pads.is_empty();
    if new_pads {
        held.pads = found.pads;
    }
    grown || new_pads
}

#[cfg(test)]
mod tests {
    use super::*;

    const AXES: [Point; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

    #[test]
    fn pad_grading_lowers_only_the_visible_ground_around_the_deck() {
        let grade = port().with_pads([[440., 0., 0.]].into_iter());
        let (at_pad, _) = grade.lift([440., 0., 0.]).unwrap();
        let (outside, _) = grade.lift([660., 0., 0.]).unwrap();
        assert!((at_pad[1] - (LEVEL - 3.4)).abs() < 1.0e-9);
        assert_eq!(outside[1], LEVEL);
    }

    fn port() -> Grade {
        let parts = [[1_000.0, 0.0, 0.0], [-500.0, 0.0, -2_000.0]];
        Grade::around([0.0; 3], AXES, parts.into_iter())
    }

    #[test]
    fn ground_under_the_port_meets_the_deck_and_blends_out() {
        let port = port();
        // Under the deck, ground below and above both come to just under it.
        for height in [-60.0, 40.0] {
            let (lift, weight) = port.lift([800.0, height, -1_500.0]).unwrap();
            assert_eq!(weight, 1.0);
            assert_eq!(height + lift[1], LEVEL);
        }
        // Half way across the margin it moves half way.
        let edge = port.high[0];
        let (_, weight) = port.lift([edge + MARGIN * 0.5, -60.0, 0.0]).unwrap();
        assert!((weight - 0.5).abs() < 1.0e-9);
        assert!(port.lift([edge + MARGIN, -60.0, 0.0]).is_none());
        // The port's own ground is round its parts, not its whole footprint.
        assert!(port.covers([1_200.0, 0.0, 100.0]));
        assert!(!port.covers([1_200.0, 0.0, -1_600.0]));
        // The far side of the planet is not touched.
        assert!(port.lift([0.0, -2.0 * REACH, 0.0]).is_none());
    }

    #[test]
    fn a_footprint_only_grows_and_ignores_stray_parts() {
        let mut grades = Vec::new();
        assert!(merge(&mut grades, port()));
        assert!(!merge(&mut grades, port()));
        let wider = Grade::around(
            [0.0; 3],
            AXES,
            [[2_000.0, 0.0, 0.0], [90_000.0, 0.0, 0.0]].into_iter(),
        );
        assert!(merge(&mut grades, wider));
        assert_eq!(grades.len(), 1);
        assert_eq!(grades[0].high[0], 2_000.0 + PADDING);
        assert_eq!(grades[0].low[1], -2_000.0 - PADDING);
    }

    #[test]
    fn clearings_cover_the_footprint() {
        let port = port();
        let points: Vec<_> = port.clearings().collect();
        for x in [port.low[0] + 200.0, 0.0, port.high[0] - 200.0] {
            for z in [port.low[1] + 200.0, -1_000.0, port.high[1] - 200.0] {
                assert!(points.iter().any(|p| (p[0] - x).hypot(p[2] - z) < 650.0));
            }
        }
    }
}
