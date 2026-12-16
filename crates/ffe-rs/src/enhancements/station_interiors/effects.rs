//! Wear and tear: in a worn station, stains on the deck, loose cable, lamps that stutter,
//! steam from the pipes and sparks where something is shorting. Display only: the moving
//! parts follow the view's clock and choose from the station's seed.

use super::bay::{self, Hull, NEAR};
use super::kit::{scaled, Kit};
use super::lift::FLOOR;
use super::style::{drawn, Style};

/// The wear at which things start to show.
const WORN: u8 = 3;

/// Which of the roof's lamps stutter.
pub(super) fn flickering(style: &Style) -> Vec<usize> {
    if style.wear < WORN {
        return Vec::new();
    }
    let lamps = bay::lamps(style.shape).len();
    // Past the first two bays, which are mostly out of sight.
    let first = lamps / 4;
    (0..u32::from(style.wear - 1) / 2)
        .map(|k| first + drawn(style.seed, 700 + k) as usize % (lamps - first))
        .collect()
}

fn leaks(style: &Style) -> bool {
    style.wear >= 6 || (style.wear >= WORN && drawn(style.seed, 710) % 2 == 0)
}

fn sparks(style: &Style) -> bool {
    style.wear >= 5 && drawn(style.seed, 711) % 3 != 0
}

/// A soft-edged patch: `centre` and `edge` give the point `k` of its rim, and the two
/// alphas how solid it is at the middle and the rim.
fn patch(
    kit: &mut Kit<'_>,
    centre: [f32; 3],
    colour: [f32; 3],
    solid: f32,
    edge: impl Fn(usize) -> [f32; 3],
) {
    const SIDES: usize = 10;
    for k in 0..SIDES {
        kit.veil(
            [centre, edge(k), edge((k + 1) % SIDES)],
            colour,
            [solid, 0.0, 0.0],
        );
    }
}

/// What stays still: stains and loose cable. Drawn with the rest of the bay.
pub(super) fn marks(kit: &mut Kit<'_>) {
    let style = kit.style;
    if style.wear < WORN {
        return;
    }
    let hull = Hull::of(style.shape);
    if sparks(&style) {
        // The broken box on its arm that the sparks come from.
        let from = spark_source(hull, style.seed);
        let theme = kit.theme;
        kit.tube(
            [hull.wall, from[1], from[2] + 600.0],
            [from[0] + 900.0, from[1], from[2] + 600.0],
            450.0,
            6,
            theme.frame,
        );
        kit.block(
            [from[0] - 300.0, from[1] - 1_500.0, from[2] + 100.0],
            [from[0] + 1_900.0, from[1] + 1_500.0, from[2] + 1_700.0],
            theme.metal,
            super::kit::STEEL,
        );
    }
    for k in 0..u32::from(style.wear) * 3 {
        let roll = drawn(style.seed, 720 + k);
        let x = (roll % 800) as f32 * 100.0 - 40_000.0;
        let z = NEAR + (roll >> 10) as f32 % 1_800.0 * 100.0;
        let size = 1_800.0 + (roll >> 4) as f32 % 40.0 * 100.0;
        let y = FLOOR + 120.0;
        patch(kit, [x, y, z], [0.012, 0.010, 0.008], 0.72, |i| {
            let ragged = 0.55 + (drawn(roll, i as u32) % 60) as f32 * 0.01;
            let (sin, cos) = (i as f32 * std::f32::consts::TAU / 10.0).sin_cos();
            [x + cos * size * ragged, y, z + sin * size * ragged * 1.6]
        });
    }
    // Cable come adrift from the roof, ending in bare copper.
    for k in 0..u32::from(style.wear.saturating_sub(3)) {
        let roll = drawn(style.seed, 760 + k);
        let side = if k % 2 == 0 { -1.0 } else { 1.0 };
        let x = side * (hull.roof.max(28_000.0) - 7_000.0);
        let z = NEAR + 40_000.0 + (roll % 130) as f32 * 1_000.0;
        let high = hull.height_at(x) - 800.0;
        let fall = 9_000.0 + (roll >> 8) as f32 % 70.0 * 100.0;
        let at = |t: f32| {
            [
                x - side * 5_000.0 * (t * 2.4).sin() * t,
                high - fall * t,
                z + 2_600.0 * (t * 3.1).sin(),
            ]
        };
        for step in 0..7 {
            kit.tube(
                at(step as f32 / 7.0),
                at((step + 1) as f32 / 7.0),
                330.0,
                5,
                [0.05, 0.05, 0.06],
            );
        }
        kit.tube(at(1.0), at(1.08), 160.0, 4, [0.75, 0.36, 0.14]);
    }
}

/// A repeatable value from 0 to 1.
fn chance(seed: u32, which: u32) -> f32 {
    (drawn(seed, which) % 10_000) as f32 / 10_000.0
}

/// Whether stuttering lamp `k` is lit at `time`: steady, then a fit of blinking.
fn lit(seed: u32, k: u32, time: f32) -> bool {
    let period = 3.4 + chance(seed, 800 + k) * 3.0;
    let into = (time + chance(seed, 810 + k) * period) % period;
    into > 1.1 || drawn(seed ^ k, (time * 16.0) as u32) % 5 < 2
}

/// What moves: built afresh each frame at `time` seconds.
pub(super) fn moving(kit: &mut Kit<'_>, time: f32) {
    let style = kit.style;
    if style.wear < WORN {
        return;
    }
    let hull = Hull::of(style.shape);
    let seed = style.seed;
    let lamps = bay::lamps(style.shape);
    for (k, index) in flickering(&style).into_iter().enumerate() {
        let ([x, y, z], [wide, long]) = lamps[index];
        if !lit(seed, k as u32, time) {
            continue;
        }
        let y = y - 40.0;
        kit.quad(
            [
                [x - wide, y, z - long],
                [x + wide, y, z - long],
                [x + wide, y, z + long],
                [x - wide, y, z + long],
            ],
            [1.30, 1.36, 1.50],
            super::kit::Finish::Glow,
        );
    }
    if leaks(&style) {
        let pipe = -(hull.wall - 9_000.0).max(53_000.0);
        let z = NEAR + 45_000.0 + chance(seed, 820) * 60_000.0;
        let from = [pipe + 3_000.0, 600.0, z];
        for k in 0..12 {
            let age = (time * 0.55 + k as f32 / 12.0) % 1.0;
            let drift = chance(seed, 830 + k) - 0.5;
            let centre = [
                from[0] + age * (12_000.0 + drift * 5_000.0),
                from[1] + age * (13_000.0 + age * 12_000.0),
                from[2] + drift * 2_600.0,
            ];
            let size = 1_800.0 + age * 7_500.0;
            let solid = 0.66 * (1.0 - age) * (age * 8.0).min(1.0);
            patch(kit, centre, [0.52, 0.56, 0.60], solid, |i| {
                let (sin, cos) = (i as f32 * std::f32::consts::TAU / 10.0).sin_cos();
                [centre[0] + cos * size, centre[1] + sin * size, centre[2]]
            });
        }
    }
    if sparks(&style) {
        shower(kit, hull, seed, time);
    }
}

/// Where the shorting box hangs, off the right wall.
fn spark_source(hull: &Hull, seed: u32) -> [f32; 3] {
    [
        (hull.wall - 10_000.0).min(52_000.0),
        15_000.0,
        NEAR + 90_000.0 + chance(seed, 841) * 60_000.0,
    ]
}

/// A shower of sparks from the right wall, in bursts.
fn shower(kit: &mut Kit<'_>, hull: &Hull, seed: u32, time: f32) {
    let period = 2.6 + chance(seed, 840) * 2.0;
    let burst = (time / period) as u32;
    let since = time - burst as f32 * period;
    if since > 1.3 {
        return;
    }
    let from = spark_source(hull, seed);
    for k in 0..70 {
        let which = burst.wrapping_mul(61).wrapping_add(k);
        let born = chance(seed, which ^ 0x1111) * 0.55;
        let age = since - born;
        let life = 0.35 + chance(seed, which ^ 0x2222) * 0.4;
        if !(0.0..life).contains(&age) {
            continue;
        }
        let out = 4_000.0 + chance(seed, which ^ 0x3333) * 17_000.0;
        let up = (chance(seed, which ^ 0x4444) - 0.35) * 18_000.0;
        let along = (chance(seed, which ^ 0x5555) - 0.5) * 16_000.0;
        let place = |t: f32| {
            [
                from[0] - out * t,
                (from[1] + up * t - 26_000.0 * t * t).max(FLOOR),
                from[2] + along * t,
            ]
        };
        let (head, tail) = (place(age), place((age - 0.09).max(0.0)));
        let fade = 1.0 - age / life;
        let colour = [3.4, 1.1 + 1.4 * fade, 0.2 + 1.1 * fade * fade];
        let wide = [0.0, 520.0, 0.0];
        let add = |p: [f32; 3]| std::array::from_fn(|i| p[i] + wide[i]);
        kit.quad(
            [tail, head, add(head), add(tail)],
            scaled(colour, 0.35 + 0.65 * fade),
            super::kit::Finish::Glow,
        );
    }
    let strike = if drawn(seed, (time * 22.0) as u32) % 3 == 0 {
        0.35
    } else {
        1.0
    };
    let glare = strike * (1.0 - since / 1.3);
    patch(kit, from, [1.9, 2.2, 3.0], glare.min(0.9), |i| {
        let (sin, cos) = (i as f32 * std::f32::consts::TAU / 10.0).sin_cos();
        [from[0] + cos * 2_600.0, from[1] + sin * 2_600.0, from[2]]
    });
    kit.glow(
        [from[0] - 4_000.0, from[1], from[2]],
        45_000.0,
        scaled([0.9, 1.1, 1.6], glare),
    );
}
