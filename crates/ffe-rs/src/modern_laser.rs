//! Modern's laser fire.
//!
//! The original draws a shot as a model: a ray of flat polygons and a flash. Modern keeps the
//! game's own shot (who fired, along what, how far it reached, in what colour) and lights it
//! the way a laser is lit:
//!
//! * a bright core that is almost white, in a soft halo of the laser's colour, that thins away
//!   with distance as a real stroke does;
//! * a flash at the gun;
//! * where it struck, a burst of light and a few sparks, which crackle from frame to frame.
//!
//! Everything is placed in view space. Presentation only: nothing in the simulation reads it.

use crate::modern_blast::{direction, mix, rand, Pieces};
use ffe_render::{Volume, VolumeKind};

type Vec3 = [f32; 3];

/// The nearest depth a stroke is drawn from, in view units: the original's own (F1479 rejects
/// `z < 64`).
const NEAR: f32 = 64.0;

/// How wide a pulse is across, in metres, and a beam.
const PULSE_WIDTH: f32 = 0.22;
const BEAM_WIDTH: f32 = 0.34;
/// How far ahead of the eye the foot of the cockpit views' sight stroke starts, in metres.
pub const SIGHT_FOOT: f32 = 20.0;
/// How many sparks leap from where a shot struck.
const SPARKS: u32 = 7;

/// One shot.
#[derive(Clone, Copy, Debug)]
pub struct Shot {
    /// The gun and the far end of the ray (view space, view units).
    pub from: Vec3,
    pub to: Vec3,
    /// The ray's own colour, as the beam model draws it.
    pub colour: [u8; 3],
    /// The ray struck something at `to`; else it flew on.
    pub hit: bool,
    /// A continuous beam laser, rather than a pulse.
    pub beam: bool,
    /// The gun is in sight, so it flashes.
    pub muzzle: bool,
    /// Changes with each frame of the game's clock, so that the light flickers and the sparks
    /// crackle.
    pub seed: u32,
    /// View units in a metre.
    pub metre: f32,
}

/// The ray's colour for a light: brightest channel at full, so a dark red is still a red light.
fn tint(rgb: [u8; 3]) -> Vec3 {
    let c = rgb.map(|v| f32::from(v) / 255.0);
    let top = c[0].max(c[1]).max(c[2]);
    if top < 0.05 {
        return [1.0, 0.25, 0.2];
    }
    c.map(|v| (v / top).clamp(0.0, 1.0))
}

/// The part of the stroke from `a` to `b` in front of the eye, if any.
fn clip(a: Vec3, b: Vec3) -> Option<(Vec3, Vec3)> {
    if a[2] < NEAR && b[2] < NEAR {
        return None;
    }
    let cut = |inside: Vec3, outside: Vec3| {
        let t = (NEAR - outside[2]) / (inside[2] - outside[2]);
        mix(outside, inside, t)
    };
    Some(match (a[2] < NEAR, b[2] < NEAR) {
        (true, _) => (cut(b, a), b),
        (_, true) => (a, cut(a, b)),
        _ => (a, b),
    })
}

fn stroke(out: &mut Pieces, from: Vec3, to: Vec3, width: f32, colour: Vec3, strength: f32) {
    if strength <= 0.02 || width <= 0.0 {
        return;
    }
    if let Some((from, to)) = clip(from, to) {
        out.volumes.push(Volume {
            kind: VolumeKind::Bolt,
            centre: from,
            radius: width,
            axis: to,
            up: [0.0, 1.0, 0.0],
            colour,
            params: [0.0, 0.0, strength, 0.0],
            ..Default::default()
        });
    }
}

fn light(out: &mut Pieces, at: Vec3, radius: f32, colour: Vec3, strength: f32) {
    if at[2] > NEAR && radius > 0.0 && strength > 0.02 {
        out.volumes.push(Volume {
            kind: VolumeKind::Glow,
            centre: at,
            radius,
            axis: [0.0; 3],
            up: [0.0, 1.0, 0.0],
            colour,
            params: [0.0, 0.0, strength, 0.0],
            ..Default::default()
        });
    }
}

/// What the shot is made of.
pub fn pieces(shot: &Shot) -> Pieces {
    let mut out = Pieces::default();
    let colour = tint(shot.colour);
    let flicker = 0.86 + 0.28 * rand(shot.seed, 1);
    let width = shot.metre * if shot.beam { BEAM_WIDTH } else { PULSE_WIDTH };
    let white = mix(colour, [1.0; 3], 0.75);

    // The halo, then the hot core in it.
    stroke(
        &mut out,
        shot.from,
        shot.to,
        width * 4.0,
        colour,
        0.75 * flicker,
    );
    stroke(&mut out, shot.from, shot.to, width, colour, 2.5 * flicker);

    // The flash at the gun.
    if shot.muzzle {
        light(&mut out, shot.from, width * 7.0, colour, 1.6 * flicker);
        light(&mut out, shot.from, width * 2.4, white, 2.2 * flicker);
    }

    if shot.hit {
        light(&mut out, shot.to, width * 16.0, colour, 1.9 * flicker);
        light(&mut out, shot.to, width * 5.0, white, 3.2 * flicker);
        for i in 0..SPARKS {
            let way = direction(shot.seed, 10 + i);
            let reach = width * (9.0 + 16.0 * rand(shot.seed, 40 + i));
            let end = std::array::from_fn(|k| shot.to[k] + way[k] * reach);
            let fade = 0.55 + 0.45 * rand(shot.seed, 70 + i);
            stroke(&mut out, shot.to, end, width * 0.45, white, 1.5 * fade);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shot() -> Shot {
        Shot {
            from: [0.0, -2_000.0, 1_000.0],
            to: [0.0, 0.0, 400_000.0],
            colour: [200, 40, 30],
            hit: true,
            beam: false,
            muzzle: true,
            seed: 7,
            metre: 1_000.0,
        }
    }

    fn count(pieces: &Pieces, kind: VolumeKind) -> usize {
        pieces.volumes.iter().filter(|v| v.kind == kind).count()
    }

    #[test]
    fn a_hit_has_a_core_a_halo_a_flash_a_burst_and_sparks() {
        let made = pieces(&shot());
        assert_eq!(count(&made, VolumeKind::Bolt), 2 + SPARKS as usize);
        assert_eq!(count(&made, VolumeKind::Glow), 4);
        assert!(made.solids.is_empty());
    }

    #[test]
    fn a_shot_that_flew_on_leaves_no_burst() {
        let made = pieces(&Shot {
            hit: false,
            ..shot()
        });
        assert_eq!(count(&made, VolumeKind::Bolt), 2);
        assert_eq!(count(&made, VolumeKind::Glow), 2);
    }

    #[test]
    fn a_gun_behind_the_eye_starts_the_stroke_at_the_near_plane() {
        let made = pieces(&Shot {
            from: [0.0, -2_000.0, -500.0],
            hit: false,
            ..shot()
        });
        let core = made.volumes.iter().find(|v| v.radius > 0.0).unwrap();
        assert!((core.centre[2] - NEAR).abs() < 1.0e-3);
        // No flash at a gun that cannot be seen.
        assert_eq!(count(&made, VolumeKind::Glow), 0);
    }

    #[test]
    fn a_gun_out_of_sight_does_not_flash() {
        let made = pieces(&Shot {
            muzzle: false,
            ..shot()
        });
        // The burst where it struck is all the light there is.
        assert_eq!(count(&made, VolumeKind::Glow), 2);
    }

    #[test]
    fn a_shot_wholly_behind_the_eye_draws_nothing() {
        let made = pieces(&Shot {
            from: [0.0, 0.0, -9_000.0],
            to: [0.0, 0.0, -1.0],
            hit: false,
            ..shot()
        });
        assert!(made.volumes.is_empty());
    }

    #[test]
    fn the_sparks_crackle_from_frame_to_frame_but_a_frame_repeats() {
        let at = |seed| {
            let made = pieces(&Shot { seed, ..shot() });
            made.volumes.last().unwrap().axis
        };
        assert_eq!(at(3), at(3));
        assert_ne!(at(3), at(4));
    }

    #[test]
    fn the_light_takes_the_rays_colour_at_full_strength() {
        assert_eq!(tint([100, 50, 0]), [1.0, 0.5, 0.0]);
        // A ray too dark to tell is still a laser.
        assert_eq!(tint([0, 0, 0]), [1.0, 0.25, 0.2]);
    }
}
