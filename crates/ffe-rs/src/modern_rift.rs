//! Modern's hyperspace clouds: a tunnel punched into space, torn at the mouth and struck
//! through with lightning.
//!
//! The colours are the original model's, which follow the cloud's size word: a departure cloud
//! tears open orange and settles blue; an arrival (exit) cloud tears open blue and settles
//! orange. Matter runs into a departure tunnel and out of an arrival one. Presentation only.

use crate::modern_blast::{add, direction, mix, rand, scaled, smooth};
use ffe_render::{Volume, VolumeKind};

/// The tunnel mouth's radius in flight units: the original cloud's disc, about 2 km.
pub const RADIUS: f64 = 210.0;

type Vec3 = [f32; 3];

const BLUE: Vec3 = [0.16, 0.42, 1.0];
const ORANGE: Vec3 = [1.0, 0.36, 0.055];

/// One cloud as the view sees it.
#[derive(Clone, Copy, Debug)]
pub struct Rift {
    /// Where it is (view space).
    pub centre: Vec3,
    /// The mouth's radius, view units.
    pub radius: f32,
    /// The camera's right, up and forward in world space.
    pub axes: [Vec3; 3],
    /// The cloud's size word (F735's ramp).
    pub size: u16,
    /// An arrival cloud rather than a departure one.
    pub exit: bool,
    /// A running clock, seconds.
    pub seconds: f64,
}

fn dot(a: Vec3, b: Vec3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn unit(a: Vec3) -> Vec3 {
    scaled(a, 1.0 / dot(a, a).sqrt().max(1.0e-6))
}

/// The cloud's colour for its size word.
pub fn tint(size: u16) -> Vec3 {
    let warm = smooth((f32::from(size) / 65_535.0 - 0.3) / 0.4);
    mix(BLUE, ORANGE, warm)
}

/// A jagged path from `a` to `b` by halving it again and again, each middle thrown aside.
fn jagged(a: Vec3, b: Vec3, levels: u32, seed: u32) -> Vec<Vec3> {
    let mut points = vec![a, b];
    let mut draw = 0;
    for _ in 0..levels {
        let mut finer = Vec::with_capacity(points.len() * 2);
        for pair in points.windows(2) {
            let span = [0, 1, 2].map(|k| pair[1][k] - pair[0][k]);
            let length = dot(span, span).sqrt();
            let aside = direction(seed, draw);
            draw += 1;
            let middle = add(mix(pair[0], pair[1], 0.5), scaled(aside, length * 0.2));
            finer.push(pair[0]);
            finer.push(middle);
        }
        finer.push(*points.last().expect("two ends"));
        points = finer;
    }
    points
}

#[allow(clippy::too_many_arguments)]
fn stroke(
    out: &mut Vec<Volume>,
    path: &[Vec3],
    width: f32,
    colour: Vec3,
    strength: f32,
    taper: bool,
) {
    let count = (path.len() - 1).max(1) as f32;
    for (i, pair) in path.windows(2).enumerate() {
        let thin = if taper {
            1.0 - 0.75 * i as f32 / count
        } else {
            1.0
        };
        out.push(Volume {
            kind: VolumeKind::Bolt,
            centre: pair[0],
            radius: width * thin,
            axis: pair[1],
            up: [0.0, 1.0, 0.0],
            colour,
            params: [0.0, 0.0, strength * (0.4 + 0.6 * thin), 0.0],
            ..Default::default()
        });
    }
}

/// The tunnels among `volumes` as lenses on the stars behind them, the largest four.
pub fn lenses<'a>(volumes: impl Iterator<Item = &'a Volume>) -> [[f32; 4]; 4] {
    let mut found: Vec<[f32; 4]> = volumes
        .filter(|volume| volume.kind == VolumeKind::Rift && volume.centre[2] > 0.0)
        .map(|volume| {
            let Volume { centre, radius, .. } = *volume;
            let distance = dot(centre, centre).sqrt().max(1.0);
            let [x, y, z] = unit(centre);
            // The ring stands just outside the torn mouth, and fades with the tunnel.
            let fade = volume.params[2].clamp(0.0, 1.0);
            [x, y, z, (radius / distance).min(0.6).atan() * 1.3 * fade]
        })
        .collect();
    found.sort_by(|a, b| b[3].total_cmp(&a[3]));
    std::array::from_fn(|k| found.get(k).copied().unwrap_or([0.0; 4]))
}

/// The tunnel, its lightning and, while it is opening, the flash of the breach.
pub fn volumes(rift: &Rift) -> Vec<Volume> {
    let Rift {
        centre,
        axes,
        size,
        exit,
        seconds,
        ..
    } = *rift;
    let distance = dot(centre, centre).sqrt();
    // Never less than a few of the original's pixels, so a far one still shows.
    let radius = rift.radius.max(distance * 3.0 / 256.0);
    // Inside it there is no mouth to see.
    let outside = smooth((distance / radius - 0.5) / 0.9);
    if outside <= 0.01 || radius < 1.0 {
        return Vec::new();
    }
    let word = f32::from(size) / 65_535.0;
    let opened = if exit { word } else { 1.0 - word };
    let breach = (1.0 - opened) * (1.0 - opened);
    let mouth = radius * (0.25 + 0.75 * smooth(opened * 2.6));
    let colour = tint(size);
    let time = (seconds % 997.0) as f32;
    let seed = if exit { 11 } else { 5 };

    // The world's up and the tunnel's axis (the cloud's matrix is the identity).
    let up = axes.map(|axis| axis[1]);
    let along = axes.map(|axis| axis[2]);
    // The shader's own basis, so the lightning sits on the mouth it draws.
    let forward = unit(centre);
    let side = unit(cross(up, forward));
    let rise = cross(forward, side);
    let at = |r: f32, angle: f32, deep: f32| -> Vec3 {
        add(
            centre,
            add(
                scaled(
                    add(scaled(side, angle.cos()), scaled(rise, angle.sin())),
                    r * mouth,
                ),
                scaled(forward, deep * mouth),
            ),
        )
    };

    let mut bolts = Vec::new();
    let mut brightest = 0.0f32;
    // Too small on the screen for strokes to be more than noise.
    if mouth / distance > 4.0 / 256.0 {
        let slots = 7 + (9.0 * breach) as u32;
        let tinted = mix(colour, [0.75, 0.85, 1.0], 0.4);
        for slot in 0..slots {
            let period = 0.24 + 0.6 * rand(seed, slot);
            let clock = f64::from(time) / f64::from(period) + f64::from(rand(seed, 40 + slot));
            let strike = clock.floor() as u32;
            let phase = clock.fract() as f32;
            let draw = seed ^ strike.wrapping_mul(2_654_435_761).wrapping_add(slot * 7919);
            if rand(draw, 0) > 0.7 + 0.3 * breach || phase > 0.5 {
                continue;
            }
            // The leader, a dark gap, then a weaker return stroke that dies away.
            let flicker = if phase < 0.09 {
                1.0
            } else if phase < 0.14 {
                0.15
            } else {
                0.8 * (1.0 - (phase - 0.14) / 0.36).max(0.0).powi(2)
                    * (0.7 + 0.3 * (phase * 190.0).sin())
            };
            if flicker < 0.04 {
                continue;
            }
            brightest = brightest.max(flicker);
            let angle = rand(draw, 1) * std::f32::consts::TAU;
            let turn = (rand(draw, 2) - 0.5) * 2.0;
            let kind = rand(draw, 3);
            let (from, to) = if kind < 0.45 {
                // Down the throat.
                (
                    at(1.0, angle, 0.0),
                    at(0.06 + 0.3 * rand(draw, 4), angle + turn * 1.3, 0.55),
                )
            } else if kind < 0.65 {
                // Across the lip.
                (
                    at(1.02, angle, 0.0),
                    at(1.0, angle + 0.5 + rand(draw, 4), -0.12),
                )
            } else {
                // Out into space.
                (
                    at(1.0, angle, 0.0),
                    at(
                        1.45 + 0.65 * rand(draw, 4),
                        angle + turn * 0.5,
                        (rand(draw, 5) - 0.7) * 0.6,
                    ),
                )
            };
            let path = jagged(from, to, 5, draw);
            let width = mouth * (0.011 + 0.01 * rand(draw, 6));
            let strength = 4.6 * flicker * outside;
            stroke(&mut bolts, &path, width, tinted, strength, true);
            // Forks.
            for fork in 0..4 {
                if rand(draw, 20 + fork) < 0.35 {
                    continue;
                }
                let root = 3 + (rand(draw, 30 + fork) * (path.len() - 8) as f32) as usize;
                let ahead = [0, 1, 2].map(|k| path[root + 4][k] - path[root][k]);
                let reach = dot(ahead, ahead).sqrt() * (1.6 + 2.0 * rand(draw, 50 + fork));
                let heading = unit(add(unit(ahead), scaled(direction(draw, 60 + fork), 0.9)));
                let tip = add(path[root], scaled(heading, reach));
                let branch = jagged(path[root], tip, 3, draw ^ ((fork + 1) * 131));
                stroke(
                    &mut bolts,
                    &branch,
                    width * 0.55,
                    tinted,
                    strength * 0.5,
                    true,
                );
            }
        }
    }

    let mut out = Vec::with_capacity(bolts.len() + 4);
    let power = outside * (1.0 + 1.1 * breach + 0.22 * brightest);
    out.push(Volume {
        kind: VolumeKind::Rift,
        centre,
        radius: mouth,
        axis: along,
        up,
        colour,
        params: [time, seed as f32, power, if exit { -1.0 } else { 1.0 }],
        ..Default::default()
    });
    // The mouth's light on the space round it.
    let light = |radius: f32, strength: f32, shell: f32| Volume {
        kind: VolumeKind::RiftGlow,
        centre,
        radius,
        axis: [0.0; 3],
        up,
        colour,
        params: [0.0, 0.0, strength * outside, shell],
        ..Default::default()
    };
    out.push(light(mouth * 3.0, 0.1 + 0.12 * brightest, 0.0));
    if breach > 0.002 {
        out.push(light(mouth * 3.4, 3.2 * breach, 0.0));
        let wave = smooth(opened * 1.8);
        if wave < 1.0 {
            out.push(light(
                mouth * (1.3 + 3.6 * wave) / 0.85,
                1.4 * (1.0 - wave) * (1.0 - wave),
                0.85,
            ));
        }
    }
    out.extend(bolts);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rift(size: u16, exit: bool, seconds: f64) -> Rift {
        Rift {
            centre: [0.0, 0.0, 10_000.0],
            radius: 1_000.0,
            axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            size,
            exit,
            seconds,
        }
    }

    #[test]
    fn the_colours_are_the_originals_for_the_size_word() {
        let near = |a: Vec3, b: Vec3| (0..3).all(|k| (a[k] - b[k]).abs() < 1.0e-5);
        assert!(near(tint(0), BLUE));
        assert!(near(tint(u16::MAX), ORANGE));
    }

    #[test]
    fn a_cloud_is_a_tunnel_with_lightning_that_changes_with_time() {
        let mut strokes = Vec::new();
        for i in 0..20 {
            let volumes = volumes(&rift(0, false, i as f64 * 0.1));
            assert_eq!(volumes[0].kind, VolumeKind::Rift);
            strokes.push(
                volumes
                    .iter()
                    .filter(|v| v.kind == VolumeKind::Bolt)
                    .count(),
            );
        }
        assert!(strokes.iter().any(|&n| n > 30));
        assert!(strokes.windows(2).any(|pair| pair[0] != pair[1]));
        let one = rift(0, false, 3.0);
        assert_eq!(volumes(&one), volumes(&one), "paused, it holds still");
    }

    #[test]
    fn it_flashes_while_it_opens_and_matter_runs_the_other_way_on_arrival() {
        let opening = volumes(&rift(1, true, 1.0));
        let settled = volumes(&rift(u16::MAX, true, 1.0));
        assert!(opening[0].params[2] > settled[0].params[2] + 0.5);
        assert!(opening[0].radius < settled[0].radius);
        assert_eq!(settled[0].params[3], -1.0);
        assert_eq!(volumes(&rift(0, false, 1.0))[0].params[3], 1.0);
    }

    #[test]
    fn each_tunnel_ahead_is_a_lens_just_outside_its_mouth() {
        let cloud = volumes(&rift(0, false, 1.0));
        let found = lenses(cloud.iter());
        assert_eq!(found[0][..3], [0.0, 0.0, 1.0]);
        let mouth = (cloud[0].radius / 10_000.0).atan();
        assert!(found[0][3] > mouth && found[0][3] < mouth * 1.5);
        assert_eq!(found[1], [0.0; 4]);
    }

    #[test]
    fn it_is_not_drawn_from_inside_and_still_shows_from_far_away() {
        let mut inside = rift(0, false, 1.0);
        inside.centre = [0.0, 0.0, 200.0];
        assert!(volumes(&inside).is_empty());
        let mut far = rift(0, false, 1.0);
        far.centre = [0.0, 0.0, 1.0e8];
        let far = volumes(&far);
        assert!(far[0].radius > 1.0e6);
        assert!(far.iter().all(|v| v.kind != VolumeKind::Bolt));
    }
}
