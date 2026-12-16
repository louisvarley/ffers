//! A generated ground for a staged scene.
//!
//! The Elite II intro stands its surface scenes on Earth at a starport, but flies its camera
//! over the ground in a way no flight does: fast and low, from one place to the next. The real
//! relief is measured by the original's collision search, which takes a millisecond and a half a
//! point, and a camera that keeps leaving the ground it has measured spends seconds a frame on
//! it. A staged ground is the same sphere, level with the port, with gentle rolling land far
//! from it that costs nothing to look up, and the hills a scene asks for. Only the heights are
//! its own: the game's terrain renderer draws it, as it draws any ground.

use super::{length, Point};

/// The most hills one scene's ground can carry.
pub const HILLS: usize = 24;

/// A hill of a staged scene: its middle in the body's rotating frame, its height over the ground
/// and the radius of its foot, all in metres. One of no radius is no hill.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Hill {
    pub centre: Point,
    pub height: f64,
    pub radius: f64,
}

/// Where the port stands, and so how high the ground is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StagedGround {
    pub model: u32,
    pub seed: u32,
    /// The port in the body's rotating frame, in metres.
    pub centre: Point,
    hills: [Hill; HILLS],
}

/// The ground is level to this far from the port, then rolls.
const LEVEL_TO: f64 = 2_000.0;
const ROLLING_FROM: f64 = 6_000.0;
/// The tallest of the rolling land, in metres.
const ROLL: f64 = 22.0;

fn hash(x: i64, y: i64, z: i64) -> f64 {
    let mut h = (x as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15)
        ^ (y as u64).wrapping_mul(0xc2b2_ae3d_27d4_eb4f)
        ^ (z as u64).wrapping_mul(0x1656_67b1_9e37_79f9);
    h ^= h >> 29;
    h = h.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    h ^= h >> 32;
    (h & 0xff_ffff) as f64 / 16_777_216.0
}

/// Smooth value noise in 0..1.
fn noise(p: Point) -> f64 {
    let cell = p.map(f64::floor);
    let at = [cell[0] as i64, cell[1] as i64, cell[2] as i64];
    let local = std::array::from_fn::<f64, 3, _>(|k| {
        let t = p[k] - cell[k];
        t * t * (3.0 - 2.0 * t)
    });
    let mix = |a: f64, b: f64, t: f64| a + (b - a) * t;
    let corner = |dx: i64, dy: i64, dz: i64| hash(at[0] + dx, at[1] + dy, at[2] + dz);
    let edge = |dy: i64, dz: i64| mix(corner(0, dy, dz), corner(1, dy, dz), local[0]);
    let face = |dz: i64| mix(edge(0, dz), edge(1, dz), local[1]);
    mix(face(0), face(1), local[2])
}

impl StagedGround {
    pub fn new(model: u32, seed: u32, centre: Point) -> Self {
        Self {
            model,
            seed,
            centre,
            hills: [Hill::default(); HILLS],
        }
    }

    /// The same ground with these hills on it (the first [`HILLS`] of them).
    pub fn with_hills(mut self, hills: impl IntoIterator<Item = Hill>) -> Self {
        for (slot, hill) in self.hills.iter_mut().zip(hills) {
            *slot = hill;
        }
        self
    }

    /// How far the tallest hill over `ray` raises the ground, in metres: a peak with ridges
    /// running down it.
    fn hill(&self, ray: Point, ground: Point) -> f64 {
        self.hills
            .iter()
            .filter(|hill| hill.radius > 0.0)
            .map(|hill| {
                let base = length(hill.centre);
                // The chord between the two directions: exact enough over a hill's width.
                let across: Point = std::array::from_fn(|k| ray[k] - hill.centre[k] / base);
                let out = length(across) * base / hill.radius;
                if out >= 1.0 {
                    return 0.0;
                }
                // Crests and gullies: folded noise, a broad set and a finer one.
                let fold = |size: f64, shift: f64| {
                    1.0 - (2.0 * noise(ground.map(|v| v / size + shift)) - 1.0).abs()
                };
                let ridge = 0.7 * fold(380.0, 7.0) + 0.3 * fold(130.0, 29.0);
                // They die away at the foot and leave the summit its height.
                let rough = 1.0 + 0.9 * (ridge - 0.6) * (4.0 * out * (1.0 - out)).sqrt();
                hill.height * (1.0 - out).powf(1.4) * rough
            })
            .fold(0.0, f64::max)
    }

    /// The radius of the ground along a unit direction in the body's frame, in metres. The same
    /// shape as the measured surface's answer, which also names the shore (here, none).
    pub fn sample(&self, ray: Point) -> Option<(f64, Option<f32>)> {
        let base = length(self.centre);
        if !(base.is_finite() && base > 0.0) {
            return None;
        }
        let along = (0..3).map(|k| ray[k] * self.centre[k] / base).sum::<f64>();
        let away = along.clamp(-1.0, 1.0).acos() * base;
        let weight = ((away - LEVEL_TO) / (ROLLING_FROM - LEVEL_TO)).clamp(0.0, 1.0);
        let weight = weight * weight * (3.0 - 2.0 * weight);
        let ground = ray.map(|v| v * base);
        let land = 0.62 * noise(ground.map(|v| v / 1_800.0))
            + 0.28 * noise(ground.map(|v| v / 520.0 + 17.0))
            + 0.10 * noise(ground.map(|v| v / 140.0 + 41.0));
        // A hair under the deck, so the camera is always above it.
        let rolling = weight * (land - 0.3) * ROLL;
        Some((base - 0.4 + rolling + self.hill(ray, ground), None))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(ground: &StagedGround, metres: f64, bearing: f64) -> f64 {
        let base = length(ground.centre);
        let up = ground.centre.map(|v| v / base);
        let east = [up[2], 0.0, -up[0]].map(|v| v / (up[0] * up[0] + up[2] * up[2]).sqrt());
        let angle = metres / base;
        let ray: Point = std::array::from_fn(|k| up[k] * angle.cos() + east[k] * angle.sin());
        let _ = bearing;
        ground.sample(ray).unwrap().0 - base
    }

    #[test]
    fn the_ground_is_level_at_the_port_and_rolls_far_from_it() {
        let ground = StagedGround::new(128, 1, [3_000_000.0, 4_200_000.0, 3_500_000.0]);
        for metres in [0.0, 400.0, 1_800.0] {
            let height = at(&ground, metres, 0.0);
            assert!((height + 0.4).abs() < 1e-6, "{metres}: {height}");
        }
        let far: Vec<f64> = (0..40)
            .map(|k| at(&ground, 8_000.0 + 700.0 * f64::from(k), 0.0))
            .collect();
        let (low, high) = far
            .iter()
            .fold((f64::MAX, f64::MIN), |(l, h), v| (l.min(*v), h.max(*v)));
        assert!(high - low > 3.0 && high - low < 2.0 * ROLL, "{low} {high}");
    }

    #[test]
    fn a_hill_stands_where_it_is_asked_for_and_nowhere_else() {
        let port = [3_000_000.0, 4_200_000.0, 3_500_000.0];
        let flat = StagedGround::new(128, 1, port);
        let hilly = flat.with_hills([Hill {
            centre: port,
            height: 500.0,
            radius: 1_000.0,
        }]);
        assert!((at(&hilly, 0.0, 0.0) - 499.6).abs() < 1.0);
        assert!(at(&hilly, 500.0, 0.0) > 80.0 && at(&hilly, 500.0, 0.0) < 320.0);
        assert!((at(&hilly, 1_200.0, 0.0) - at(&flat, 1_200.0, 0.0)).abs() < 1e-6);
    }
}
