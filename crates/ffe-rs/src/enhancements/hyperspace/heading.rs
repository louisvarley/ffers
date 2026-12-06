//! `enhancement-15`: the heading the drive lines the ship up on before a jump.
//!
//! The original leaves the ship pointing wherever it was when the jump starts. With the
//! streaking hyperspace the ship first turns toward the star it is going to, the way a
//! frame-shift drive wants its nose on the destination, and the turn is flown for the
//! player (the controls are ignored until it is done).
//!
//! The system frame has no fixed relation to the galaxy's axes, so the heading is simply
//! the galaxy's own direction from the departure star to the destination, read in the
//! system frame: stable (the same pair always gives the same heading, and the way back is
//! the opposite one) and independent of anything the player did. A pair of stars at the
//! same point has no direction, so the two system codes pick one instead.
//!
//! A heading that would put the nose straight onto a planet, a station or the star is
//! turned away from it ([`clear_of`]), by a tilt picked from the same two codes, so the
//! view of the jump never looks like an approach to something in the system.
//!
//! Everything here is a pure function of its arguments: it reads no clock and draws no
//! random numbers from the game, so it never touches the simulation's streams.

/// How far, beyond a body's own angular size, the heading keeps from it.
pub const CLEARANCE_DEGREES: f64 = 12.0;
/// How close to the heading the nose must be for the ship to count as lined up.
pub const ALIGNED_DEGREES: f64 = 1.5;
/// The fastest the ship turns while it lines up, radians a second (about 29 degrees), and
/// the slowest it creeps in the last degrees.
pub const TURN_RATE: f64 = 0.5;
pub const MIN_TURN_RATE: f64 = 0.12;

/// The turn rate, radians a second, for a nose `angle` radians off the heading: it eases off
/// as the nose closes in, so a long turn is a visible swing and a short one a gentle settle
/// (a 20 degree correction takes about two seconds, a half turn about seven).
pub fn turn_rate(angle: f64) -> f64 {
    (1.2 * angle).clamp(MIN_TURN_RATE, TURN_RATE)
}
/// How far ahead, in millimetres, the point the ship turns toward is put: far enough that
/// the point's own parallax is nothing.
pub const AIM_DISTANCE_MM: f64 = 1.0e12;

/// A body to keep the heading off: the unit direction from the ship to it and the angle
/// it covers on either side of that direction, in radians.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Obstacle {
    pub direction: [f64; 3],
    pub radius: f64,
}

impl Obstacle {
    /// The obstacle a body of `radius` millimetres at `position` is to a ship at `ship`
    /// (both in the system frame, millimetres); `None` when the ship is at its centre.
    pub fn of(ship: [i64; 3], position: [i64; 3], radius: i64) -> Option<Self> {
        let to: [f64; 3] = std::array::from_fn(|k| (position[k] - ship[k]) as f64);
        let distance = length(to);
        if distance < 1.0 {
            return None;
        }
        Some(Self {
            direction: to.map(|v| v / distance),
            radius: (radius.max(0) as f64 / distance).min(1.0).asin(),
        })
    }
}

fn length(v: [f64; 3]) -> f64 {
    v.iter().map(|c| c * c).sum::<f64>().sqrt()
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn unit(v: [f64; 3]) -> [f64; 3] {
    let l = length(v).max(1e-12);
    v.map(|c| c / l)
}

/// The angle between two unit vectors, in radians.
pub fn angle_between(a: [f64; 3], b: [f64; 3]) -> f64 {
    dot(a, b).clamp(-1.0, 1.0).acos()
}

/// A well-mixed 64-bit value from the two system codes (splitmix64).
fn mix(from_code: u32, to_code: u32, salt: u64) -> u64 {
    let mut z = (u64::from(from_code) << 32 | u64::from(to_code))
        .wrapping_add(salt.wrapping_mul(0x9e37_79b9_7f4a_7c15))
        .wrapping_add(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// A value in `0..1` from `mix`.
fn fraction(from_code: u32, to_code: u32, salt: u64) -> f64 {
    (mix(from_code, to_code, salt) >> 11) as f64 / (1u64 << 53) as f64
}

/// The unit heading from the star `from` (16.16 galaxy position, system code
/// `from_code`) toward the star `to`. Stars at one point get a direction picked from the
/// two codes.
pub fn heading(from_code: u32, from: [i32; 3], to_code: u32, to: [i32; 3]) -> [f64; 3] {
    let delta: [f64; 3] = std::array::from_fn(|k| f64::from(to[k]) - f64::from(from[k]));
    if length(delta) > 0.0 {
        return unit(delta);
    }
    // Uniform on the sphere: z uniform in -1..1, the angle round it uniform.
    let z = 2.0 * fraction(from_code, to_code, 1) - 1.0;
    let phi = std::f64::consts::TAU * fraction(from_code, to_code, 2);
    let r = (1.0 - z * z).sqrt();
    [r * phi.cos(), z, r * phi.sin()]
}

/// How far `direction` is from the nearest obstacle's edge, in radians (negative inside one).
fn margin(direction: [f64; 3], obstacles: &[Obstacle]) -> f64 {
    obstacles
        .iter()
        .map(|o| angle_between(direction, o.direction) - o.radius)
        .fold(f64::INFINITY, f64::min)
}

/// `direction`, turned off any body it points at. A heading already `CLEARANCE_DEGREES`
/// from every body's edge is returned as it is; otherwise it is tilted the smallest amount
/// that clears them all, about an axis the two codes pick. If no tilt clears them (a crowded
/// sky), the one that comes closest is used.
pub fn clear_of(
    direction: [f64; 3],
    obstacles: &[Obstacle],
    from_code: u32,
    to_code: u32,
) -> [f64; 3] {
    let wanted = CLEARANCE_DEGREES.to_radians();
    if margin(direction, obstacles) >= wanted {
        return direction;
    }
    // Two axes perpendicular to the direction; the tilt turns about one between them.
    let helper = if direction[1].abs() < 0.9 {
        [0.0, 1.0, 0.0]
    } else {
        [1.0, 0.0, 0.0]
    };
    let u = unit(cross(direction, helper));
    let v = cross(direction, u);
    let start = std::f64::consts::TAU * fraction(from_code, to_code, 3);
    let mut best = (margin(direction, obstacles), direction);
    // Tilts in growing steps; at each size, eight axes round the direction from the first.
    for step in 1..=15 {
        let tilt = f64::from(step) * 6.0_f64.to_radians();
        for turn in 0..8 {
            let phi = start + f64::from(turn) * std::f64::consts::FRAC_PI_4;
            let axis = [
                u[0] * phi.cos() + v[0] * phi.sin(),
                u[1] * phi.cos() + v[1] * phi.sin(),
                u[2] * phi.cos() + v[2] * phi.sin(),
            ];
            let about = cross(axis, direction);
            let turned = unit(std::array::from_fn(|k| {
                direction[k] * tilt.cos() + about[k] * tilt.sin()
            }));
            let room = margin(turned, obstacles);
            if room >= wanted {
                return turned;
            }
            if room > best.0 {
                best = (room, turned);
            }
        }
    }
    best.1
}

/// Whether a nose pointing along `forward` is on `heading`.
pub fn aligned(forward: [f64; 3], heading: [f64; 3]) -> bool {
    angle_between(unit(forward), heading) <= ALIGNED_DEGREES.to_radians()
}

/// The point, in the system frame's millimetres, that the ship at `ship` turns toward to
/// face `heading`.
pub fn aim_point(ship: [i64; 3], heading: [f64; 3]) -> [i64; 3] {
    std::array::from_fn(|k| ship[k] + (heading[k] * AIM_DISTANCE_MM) as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: [i32; 3] = [0x1_0000, 0x2_0000, -0x3_0000];
    const B: [i32; 3] = [0x4_0000, 0x2_0000, 0x1_0000];

    #[test]
    fn the_heading_is_the_galaxys_direction_to_the_star() {
        let h = heading(1, A, 2, B);
        assert!((length(h) - 1.0).abs() < 1e-12);
        // B - A = (3, 0, 4) sectors: a 3-4-5 triangle.
        assert!((h[0] - 0.6).abs() < 1e-9 && h[1].abs() < 1e-9 && (h[2] - 0.8).abs() < 1e-9);
        // The way back is the opposite heading.
        let back = heading(2, B, 1, A);
        assert!(angle_between(h, back) > std::f64::consts::PI - 1e-9);
    }

    #[test]
    fn stars_at_one_point_get_a_unit_heading_from_their_codes() {
        let one = heading(7, A, 9, A);
        assert!((length(one) - 1.0).abs() < 1e-12);
        assert_eq!(one, heading(7, A, 9, A), "always the same");
        assert_ne!(one, heading(7, A, 10, A));
        assert_ne!(one, heading(9, A, 7, A), "and not symmetric");
    }

    #[test]
    fn a_heading_at_a_body_is_turned_clear_of_it_and_a_clear_one_is_left_alone() {
        let h = heading(1, A, 2, B);
        // A planet right on the heading, covering 5 degrees either side.
        let planet = Obstacle {
            direction: h,
            radius: 5.0_f64.to_radians(),
        };
        let clear = clear_of(h, &[planet], 1, 2);
        let off = angle_between(clear, h);
        assert!(off > 0.0);
        assert!(
            angle_between(clear, planet.direction) - planet.radius
                >= CLEARANCE_DEGREES.to_radians() - 1e-9
        );
        assert!((length(clear) - 1.0).abs() < 1e-9);
        assert_eq!(clear, clear_of(h, &[planet], 1, 2), "deterministic");
        // A body well away from the heading changes nothing.
        let far = Obstacle {
            direction: [-h[0], -h[1], -h[2]],
            radius: 0.1,
        };
        assert_eq!(clear_of(h, &[far], 1, 2), h);
        assert_eq!(clear_of(h, &[], 1, 2), h);
    }

    #[test]
    fn several_bodies_are_all_cleared_when_there_is_room() {
        let h = heading(3, A, 4, B);
        let bodies: Vec<Obstacle> = (0..4)
            .map(|i| {
                let tilt = f64::from(i) * 0.05;
                Obstacle {
                    direction: unit([h[0] + tilt, h[1] - tilt, h[2]]),
                    radius: 0.05,
                }
            })
            .collect();
        let clear = clear_of(h, &bodies, 3, 4);
        assert!(margin(clear, &bodies) >= CLEARANCE_DEGREES.to_radians() - 1e-9);
    }

    #[test]
    fn an_obstacle_is_the_body_seen_from_the_ship() {
        let o = Obstacle::of([0; 3], [0, 0, 1_000_000], 100_000).unwrap();
        assert_eq!(o.direction, [0.0, 0.0, 1.0]);
        assert!((o.radius - 0.1_f64.asin()).abs() < 1e-12);
        assert!(Obstacle::of([5; 3], [5; 3], 10).is_none());
    }

    #[test]
    fn lined_up_means_within_a_degree_and_a_half() {
        let h = [0.0, 0.0, 1.0];
        assert!(aligned([0.0, 0.0, 2.0], h));
        let off = 2.0_f64.to_radians();
        assert!(!aligned([off.sin(), 0.0, off.cos()], h));
        let near = 1.0_f64.to_radians();
        assert!(aligned([near.sin(), 0.0, near.cos()], h));
    }

    #[test]
    fn the_turn_eases_off_toward_the_heading() {
        assert_eq!(turn_rate(std::f64::consts::PI), TURN_RATE);
        assert_eq!(turn_rate(0.0), MIN_TURN_RATE);
        assert!(turn_rate(0.2) < turn_rate(0.4));
        // Time to swing a whole angle, stepping at 60 frames a second.
        let seconds = |degrees: f64| {
            let (mut left, mut t) = (degrees.to_radians(), 0.0);
            while left > ALIGNED_DEGREES.to_radians() {
                left -= turn_rate(left) / 60.0;
                t += 1.0 / 60.0;
            }
            t
        };
        assert!((1.2..3.5).contains(&seconds(20.0)), "{}", seconds(20.0));
        assert!(seconds(180.0) < 10.0, "{}", seconds(180.0));
        assert!(seconds(180.0) > seconds(20.0));
    }

    #[test]
    fn the_aim_point_lies_along_the_heading_from_the_ship() {
        let p = aim_point([10, 20, 30], [0.0, 1.0, 0.0]);
        assert_eq!(p, [10, 20 + AIM_DISTANCE_MM as i64, 30]);
    }
}
