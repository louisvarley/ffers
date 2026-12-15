//! Modern only: the ground a settlement stands on. Its heights come from the
//! same query the drawn tiles sample, smoothed, and the drawn ground is levelled
//! to them, so paving and buildings meet it and nothing grows through them.
//! The ground the game flies and collides with is unchanged.

use super::{Point, RadialSurface};
use ffe_core::settlement::Part;
use std::collections::HashSet;

/// How far under the paving and the walls the drawn ground lies, metres.
pub const SINK: f64 = 0.4;
/// The closest and widest spacing of the height samples, metres.
const STEPS: (f64, f64) = (30.0, 90.0);
/// A settlement's ground reaches this far past its radius.
const SPREAD: f64 = 1.1;
/// The nearest and farthest its edge blends back into the planet's ground.
const MARGINS: (f64, f64) = (80.0, 300.0);
/// Cell size of the record of what is built on, and the room left round it.
const CELL: f64 = 8.0;
const ROOM: f64 = 9.0;

fn dot(a: Point, b: Point) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| a * b).sum()
}

fn smooth(low: f64, high: f64, value: f64) -> f64 {
    let t = ((value - low) / (high - low)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Where a settlement lies on its body, in the body's rotating frame.
#[derive(Clone, Copy, Debug)]
pub struct Anchor {
    pub model: u32,
    pub seed: u32,
    /// Unit axes.
    pub up: Point,
    pub east: Point,
    pub north: Point,
}

/// A settlement's ground being measured, a few points at a time.
#[derive(Debug)]
pub struct Survey {
    anchor: Anchor,
    reach: f64,
    margin: f64,
    step: f64,
    side: usize,
    /// The ground's distance from the centre at the anchor, metres.
    radius: Option<f64>,
    /// The ground's distance from the centre and whether it is land.
    samples: Vec<Option<(f64, bool)>>,
}

impl Survey {
    /// A survey of a settlement `size` metres in radius.
    pub fn new(anchor: Anchor, size: f64) -> Self {
        let reach = size * SPREAD;
        let margin = (size * 0.15).clamp(MARGINS.0, MARGINS.1);
        let extent = reach + margin;
        let step = (extent / 60.0).clamp(STEPS.0, STEPS.1);
        let side = 2 * (extent / step).ceil() as usize + 1;
        Self {
            anchor,
            reach,
            margin,
            step,
            side,
            radius: None,
            samples: Vec::with_capacity(side * side),
        }
    }

    fn place(&self, index: usize) -> [f64; 2] {
        let half = (self.side / 2) as f64;
        [index / self.side, index % self.side].map(|v| (v as f64 - half) * self.step)
    }

    /// Measure up to `budget` more points with `ground`, which gives the
    /// distance from the centre and whether it is land along a direction. The
    /// budget is spent; true when the survey is complete.
    pub fn measure(
        &mut self,
        budget: &mut usize,
        mut ground: impl FnMut(Point) -> Option<(f64, bool)>,
    ) -> bool {
        let Anchor {
            up, east, north, ..
        } = self.anchor;
        while *budget > 0 && self.samples.len() < self.side * self.side {
            *budget -= 1;
            let Some(radius) = self.radius else {
                match ground(up) {
                    Some((radius, _)) => self.radius = Some(radius),
                    None => return true,
                }
                continue;
            };
            let [x, z] = self.place(self.samples.len());
            let toward: Point =
                std::array::from_fn(|k| up[k] * radius + east[k] * x + north[k] * z);
            let length = dot(toward, toward).sqrt();
            self.samples.push(ground(toward.map(|v| v / length)));
        }
        self.samples.len() == self.side * self.side
    }

    /// The finished ground, or `None` where nothing could be measured.
    pub fn finish(self) -> Option<Field> {
        let radius = self.radius?;
        if self.samples.len() != self.side * self.side {
            return None;
        }
        let side = self.side;
        let land: Vec<bool> = self
            .samples
            .iter()
            .map(|sample| sample.is_some_and(|(_, land)| land))
            .collect();
        let raw: Vec<f64> = self
            .samples
            .iter()
            .map(|sample| sample.map_or(0.0, |(at, _)| at - radius))
            .collect();
        let mut deviation = 0.0_f64;
        let heights = (0..side * side)
            .map(|index| {
                let (i, j) = (index / side, index % side);
                let (mut sum, mut weight) = (0.0, 0.0);
                for di in 0..3 {
                    for dj in 0..3 {
                        let (Some(a), Some(b)) = ((i + di).checked_sub(1), (j + dj).checked_sub(1))
                        else {
                            continue;
                        };
                        if a >= side || b >= side || land[a * side + b] != land[index] {
                            continue;
                        }
                        let share = f64::from([1, 2, 1][di] * [1, 2, 1][dj]);
                        sum += raw[a * side + b] * share;
                        weight += share;
                    }
                }
                let height = sum / weight;
                if land[index] {
                    deviation = deviation.max((height - raw[index]).abs());
                }
                height as f32
            })
            .collect();
        Some(Field {
            anchor: self.anchor,
            radius,
            reach: self.reach,
            margin: self.margin,
            step: self.step,
            side,
            heights,
            land,
            deviation: deviation + SINK + 1.0,
        })
    }
}

/// A settlement's measured ground.
#[derive(Debug)]
pub struct Field {
    anchor: Anchor,
    /// The ground's distance from the centre at the anchor, metres.
    radius: f64,
    reach: f64,
    margin: f64,
    step: f64,
    side: usize,
    /// Heights against `radius`, east the outer index and north the inner.
    heights: Vec<f32>,
    land: Vec<bool>,
    deviation: f64,
}

impl Field {
    pub fn anchor(&self) -> Anchor {
        self.anchor
    }

    /// The anchor's place in the body's frame, metres.
    pub fn centre(&self) -> Point {
        self.anchor.up.map(|v| v * self.radius)
    }

    /// How far from the anchor the drawn ground is changed, metres.
    pub fn extent(&self) -> f64 {
        self.reach + self.margin
    }

    /// The most the levelled ground is likely to differ from the planet's own.
    pub fn deviation(&self) -> f64 {
        self.deviation
    }

    /// The point `y` metres above the anchor's level plane, `x` east and `z`
    /// north of the anchor, in the body's frame.
    pub fn point(&self, x: f64, y: f64, z: f64) -> Point {
        let Anchor {
            up, east, north, ..
        } = self.anchor;
        std::array::from_fn(|k| up[k] * (self.radius + y) + east[k] * x + north[k] * z)
    }

    fn corners(&self, [x, z]: [f64; 2]) -> [(usize, f64); 4] {
        let half = (self.side / 2) as f64;
        let place = [x, z].map(|v| (v / self.step + half).clamp(0.0, (self.side - 1) as f64));
        let low = place.map(|v| (v as usize).min(self.side - 2));
        let part: [f64; 2] = std::array::from_fn(|k| place[k] - low[k] as f64);
        std::array::from_fn(|corner| {
            let (i, j) = (corner >> 1, corner & 1);
            let weight = (if i == 0 { 1.0 - part[0] } else { part[0] })
                * (if j == 0 { 1.0 - part[1] } else { part[1] });
            ((low[0] + i) * self.side + low[1] + j, weight)
        })
    }

    fn height(&self, at: [f64; 2]) -> f64 {
        self.corners(at)
            .iter()
            .map(|&(k, weight)| f64::from(self.heights[k]) * weight)
            .sum()
    }

    /// The ground's height above the anchor's level plane at `at` (east, north
    /// metres), or `None` where it is water.
    pub fn ground(&self, at: [f64; 2]) -> Option<f64> {
        let nearest = self
            .corners(at)
            .into_iter()
            .max_by(|a, b| a.1.total_cmp(&b.1))?;
        if !self.land[nearest.0] {
            return None;
        }
        let [x, z] = at;
        let radius = self.radius;
        let along = radius / (radius * radius + x * x + z * z).sqrt();
        Some((radius + self.height(at)) * along - radius)
    }

    /// How the drawn ground at `point` (body frame, metres) moves to meet the
    /// settlement's, and how fully. `None` where the settlement has no say.
    pub fn lift(&self, point: Point) -> Option<(Point, f64)> {
        let length = dot(point, point).sqrt();
        let along = dot(point, self.anchor.up) / length;
        if along < 0.9 {
            return None;
        }
        let at = [self.anchor.east, self.anchor.north]
            .map(|axis| dot(point, axis) / length / along * self.radius);
        let away = at[0].hypot(at[1]);
        if away >= self.reach + self.margin {
            return None;
        }
        let land: f64 = self
            .corners(at)
            .iter()
            .filter(|(k, _)| self.land[*k])
            .map(|(_, weight)| weight)
            .sum();
        let weight =
            (1.0 - smooth(self.reach, self.reach + self.margin, away)) * smooth(0.25, 0.75, land);
        if weight <= 0.0 {
            return None;
        }
        let rise = (self.radius + self.height(at) - SINK - length) * weight;
        Some((point.map(|v| v / length * rise), weight))
    }
}

/// The ground a settlement has built on, so that nothing grows through it.
#[derive(Debug, Default, PartialEq)]
pub struct Taken {
    cells: HashSet<(i32, i32)>,
}

impl Taken {
    /// Mark the ground under a part, with some room round it.
    pub fn mark(&mut self, part: &Part) {
        let [width, _, depth] = part.size;
        let half = [width * 0.5 + ROOM, depth * 0.5 + ROOM];
        let (sin, cos) = part.yaw.sin_cos();
        let reach = [
            half[0] * cos.abs() + half[1] * sin.abs(),
            half[0] * sin.abs() + half[1] * cos.abs(),
        ];
        let cell = |v: f64| (v / CELL).floor() as i32;
        for i in cell(part.at[0] - reach[0])..=cell(part.at[0] + reach[0]) {
            for j in cell(part.at[1] - reach[1])..=cell(part.at[1] + reach[1]) {
                let x = (f64::from(i) + 0.5) * CELL - part.at[0];
                let z = (f64::from(j) + 0.5) * CELL - part.at[1];
                if (x * cos + z * sin).abs() <= half[0] && (z * cos - x * sin).abs() <= half[1] {
                    self.cells.insert((i, j));
                }
            }
        }
    }

    /// Mark all the ground within `reach` of the anchor that `built` says is
    /// built on already, such as a spaceport's deck.
    pub fn mark_where(&mut self, reach: f64, built: impl Fn([f64; 2]) -> bool) {
        let last = (reach / CELL).ceil() as i32;
        for i in -last..=last {
            for j in -last..=last {
                if built([i, j].map(|v| (f64::from(v) + 0.5) * CELL)) {
                    self.cells.insert((i, j));
                }
            }
        }
    }

    /// Whether the ground `x` east and `z` north of the anchor is built on.
    pub fn holds(&self, x: f64, z: f64) -> bool {
        self.cells
            .contains(&((x / CELL).floor() as i32, (z / CELL).floor() as i32))
    }
}

impl RadialSurface<'_> {
    /// The ground's distance from the centre along `direction`, metres, and
    /// whether it is land (always, on a world without a `sea`).
    pub fn settled(&mut self, direction: Point, sea: bool) -> Option<(f64, bool)> {
        self.sample(direction)
            .map(|(radius, shore)| (radius, !sea || shore.is_none_or(|height| height > 0.0)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ffe_core::settlement::{Material, Shape};

    const R: f64 = 1_000_000.0;

    fn anchor() -> Anchor {
        Anchor {
            model: 1,
            seed: 2,
            up: [0.0, 0.0, 1.0],
            east: [1.0, 0.0, 0.0],
            north: [0.0, 1.0, 0.0],
        }
    }

    /// Ground rising one metre in ten eastwards, under water past 200 m west.
    fn slope(direction: Point) -> Option<(f64, bool)> {
        let x = direction[0] / direction[2] * R;
        Some((R + x * 0.1, x > -200.0))
    }

    fn field() -> Field {
        let mut survey = Survey::new(anchor(), 300.0);
        let mut budget = 7;
        assert!(!survey.measure(&mut budget, slope));
        assert_eq!(budget, 0);
        while !survey.measure(&mut { 50 }, slope) {}
        survey.finish().unwrap()
    }

    #[test]
    fn the_ground_follows_the_land_and_leaves_water_alone() {
        let field = field();
        assert!((field.ground([100.0, 0.0]).unwrap() - 10.0).abs() < 0.2);
        assert!((field.ground([0.0, 150.0]).unwrap()).abs() < 0.2);
        assert_eq!(field.ground([-300.0, 0.0]), None);
        assert!(field.lift([-300.0, 0.0, R]).is_none());
    }

    #[test]
    fn the_drawn_ground_meets_the_settlements_and_blends_out() {
        let field = field();
        // Whatever height the tile had there, it comes to just under the paving.
        for height in [-30.0, 25.0] {
            let at = [100.0, 0.0, R + height];
            let (lift, weight) = field.lift(at).unwrap();
            assert_eq!(weight, 1.0);
            let moved: Point = std::array::from_fn(|k| at[k] + lift[k]);
            let wanted = field.ground([100.0, 0.0]).unwrap() - SINK;
            assert!((moved[2] - R - wanted).abs() < 0.05, "{moved:?} {wanted}");
        }
        let edge = field.extent();
        assert!(field.lift([0.0, edge + 1.0, R]).is_none());
        assert!(field.lift([0.0, edge - 40.0, R]).unwrap().1 < 1.0);
        // The far side of the planet is not touched.
        assert!(field.lift([0.0, 0.0, -R]).is_none());
    }

    #[test]
    fn built_ground_is_remembered_with_room_round_it() {
        let mut taken = Taken::default();
        taken.mark(&Part {
            shape: Shape::Flat,
            at: [100.0, 40.0],
            size: [200.0, 0.0, 10.0],
            yaw: std::f64::consts::FRAC_PI_2,
            material: Material::Asphalt,
        });
        // A quarter turn: the road runs north and south.
        assert!(taken.holds(100.0, 130.0));
        assert!(taken.holds(110.0, 40.0));
        assert!(!taken.holds(140.0, 40.0));
    }
}
