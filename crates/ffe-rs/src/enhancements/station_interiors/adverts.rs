//! The station screens' adverts and news: a ship turning in the showroom, a cheap
//! commodity beside its container, the hydrogen price board beside its tank, and a
//! story from one of the journals beside a turning globe.
//!
//! Each is a small 3-D scene with lettering over it, from a [`Channel`] read off the
//! station's own stock and market. Presentation only.

use super::cargo::{Cargo, Model};
use super::channel::{choice, Channel, Spot};
use super::welcome::{
    cloudy, dot, fitted, hash, mix, picture, pitched, posed, quad, shade, smooth, unit, width,
    yawed, Backdrop, Canvas, Craft, SUN, WIDTH, X_SCALE, Y_SCALE,
};
use ffe_render::{FaceTexture, Scene, Triangle};

/// What a ship advert says before and after the ship's name.
const SHIP_LINES: [[&str; 2]; 12] = [
    ["BUY YOUR", "TODAY!"],
    ["", "IN STOCK TODAY"],
    ["DRIVE AWAY IN THE", "TODAY"],
    ["UPGRADE TO THE", ""],
    ["TREAT YOURSELF TO THE", ""],
    ["NEW IN OUR SHOWROOM", ""],
    ["YOUR NEXT SHIP:", "THE ONE YOU'VE EARNED"],
    ["", "YOU'VE EARNED IT"],
    ["WHY WAIT? OWN THE", ""],
    ["TURN HEADS IN THE", ""],
    ["", "READY TO FLY AWAY"],
    ["ONE LOOK AND YOU'LL WANT THE", ""],
];
const PRICE_LINES: [&str; 5] = ["ONLY", "JUST", "YOURS FOR", "SHOWROOM PRICE", "A SNIP AT"];
const DEAL_LINES: [&str; 10] = [
    "SPECIAL DEAL",
    "TODAY ONLY",
    "STOCK UP NOW",
    "BARGAIN OF THE DAY",
    "PRICES SLASHED!",
    "WHILE STOCKS LAST",
    "TRADERS' CHOICE",
    "FILL YOUR HOLD",
    "HOT OFFER",
    "DON'T MISS OUT",
];

const WHITE: [f32; 3] = [244.0, 248.0, 255.0];
const SOFT: [f32; 3] = [196.0, 208.0, 228.0];
/// Where the thing advertised stands, and its floor.
const STAND: [f32; 3] = [345.0, -178.0, 1_150.0];

/// The finish of a ship shown from its own shape: body and trim.
pub(super) fn paint(model: u32) -> [[f32; 3]; 2] {
    [
        [[0.27, 0.29, 0.33], [0.36, 0.05, 0.04]],
        [[0.12, 0.15, 0.19], [0.48, 0.23, 0.03]],
        [[0.28, 0.23, 0.14], [0.03, 0.19, 0.21]],
        [[0.20, 0.25, 0.34], [0.04, 0.08, 0.32]],
    ][model as usize % 4]
}

/// Digits with a comma every three.
pub(super) fn thousands(value: u32) -> String {
    let digits = value.to_string();
    let mut out = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index != 0 && (digits.len() - index) % 3 == 0 {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

// The 3-D scenes -------------------------------------------------------------------------------

/// A flat face shaded from the sun, its corners in order round it.
fn lit(faces: &mut Vec<Triangle>, corners: [[f32; 3]; 4], colour: [f32; 3]) {
    let edge = |k: usize| -> [f32; 3] { std::array::from_fn(|i| corners[k][i] - corners[0][i]) };
    let (a, b) = (edge(1), edge(3));
    let normal = unit(std::array::from_fn(|i| {
        a[(i + 1) % 3] * b[(i + 2) % 3] - a[(i + 2) % 3] * b[(i + 1) % 3]
    }));
    // Whichever side the eye sees.
    let facing = if dot(normal, corners[0]) > 0.0 {
        -1.0
    } else {
        1.0
    };
    let level = 0.34 + 0.66 * (facing * dot(normal, unit(SUN))).max(0.0);
    let c = [colour[0] * level, colour[1] * level, colour[2] * level, 1.0];
    quad(faces, corners, [c; 4]);
}

/// A box from `low` to `high`, its points passed through `place`.
fn block(
    faces: &mut Vec<Triangle>,
    low: [f32; 3],
    high: [f32; 3],
    place: &dyn Fn([f32; 3]) -> [f32; 3],
    colour: [f32; 3],
) {
    for axis in 0..3 {
        for side in [low[axis], high[axis]] {
            let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
            let corner = |a: f32, b: f32| {
                let mut p = [0.0; 3];
                p[axis] = side;
                p[u] = a;
                p[v] = b;
                place(p)
            };
            lit(
                faces,
                [
                    corner(low[u], low[v]),
                    corner(high[u], low[v]),
                    corner(high[u], high[v]),
                    corner(low[u], high[v]),
                ],
                colour,
            );
        }
    }
}

/// A coloured cloud across the whole back, with stars.
fn nebula(seed: u32, [deep, glow]: [[f32; 3]; 2], faces: &mut Vec<Triangle>) {
    let z = 5_800.0;
    let (across, down) = (64_usize, 32_usize);
    let offset = (seed % 613) as f32 * 0.29;
    let vertex = |i: usize, j: usize| {
        let (s, t) = (i as f32 / across as f32, j as f32 / down as f32);
        let p = [
            (s * 2.0 - 1.0) * z / X_SCALE * 1.02,
            (t * 2.0 - 1.0) * z / Y_SCALE * 1.02,
            z,
        ];
        let cloud = smooth((cloudy([s * 5.0 + offset, t * 3.0, offset]) - 0.36) * 2.6);
        // Brightest behind the thing advertised.
        let near = (1.0 - ((s - 0.73) * 2.0).hypot((t - 0.55) * 1.4)).max(0.0);
        let c = mix(deep, glow, (cloud * 0.55 + near * near * 0.65).min(1.0));
        (p, [c[0], c[1], c[2], 1.0])
    };
    for j in 0..down {
        for i in 0..across {
            let corners = [
                vertex(i, j),
                vertex(i + 1, j),
                vertex(i + 1, j + 1),
                vertex(i, j + 1),
            ];
            quad(faces, corners.map(|c| c.0), corners.map(|c| c.1));
        }
    }
    for star in 0..170 {
        let r = |k| hash(star, k, seed as i32);
        let z = 5_700.0;
        let x = (r(0) * 2.0 - 1.0) * z / X_SCALE;
        let y = (r(1) * 2.0 - 1.0) * z / Y_SCALE;
        let size = 3.0 + 10.0 * r(2).powi(3);
        let level = 0.25 + 0.75 * r(3).powi(2);
        quad(
            faces,
            [
                [x - size, y, z],
                [x, y - size, z],
                [x + size, y, z],
                [x, y + size, z],
            ],
            [[level, level, level, 1.0]; 4],
        );
    }
}

/// A round lit stand under the thing advertised.
fn stand(accent: [f32; 3], radius: f32, faces: &mut Vec<Triangle>) {
    let at = |turn: f32, out: f32, drop: f32| {
        [
            STAND[0] + turn.cos() * out,
            STAND[1] - drop,
            STAND[2] + turn.sin() * out,
        ]
    };
    let steps = 72;
    for step in 0..steps {
        let [a, b] = [step, step + 1].map(|k| k as f32 / steps as f32 * std::f32::consts::TAU);
        let mut ring = |from: f32, to: f32, colour: [f32; 3], drop: f32| {
            let c = [colour[0], colour[1], colour[2], 1.0];
            quad(
                faces,
                [
                    at(a, from, drop),
                    at(b, from, drop),
                    at(b, to, drop),
                    at(a, to, drop),
                ],
                [c; 4],
            );
        };
        ring(0.0, radius * 0.62, [0.07, 0.08, 0.11], 0.0);
        ring(radius * 0.62, radius * 0.68, accent.map(|v| v * 0.9), 0.0);
        ring(radius * 0.68, radius * 0.94, [0.12, 0.13, 0.17], 0.0);
        ring(radius * 0.94, radius, accent, 0.0);
        // The edge of the drum.
        let side = if step % 6 < 3 { 0.20 } else { 0.14 };
        quad(
            faces,
            [
                at(a, radius, 0.0),
                at(b, radius, 0.0),
                at(b, radius, 28.0),
                at(a, radius, 28.0),
            ],
            [[side, side * 1.05, side * 1.2, 1.0]; 4],
        );
    }
}

/// The colours behind one spot, chosen afresh each time round.
fn colours(channel: &Channel, spot: Spot, round: u32) -> [[f32; 3]; 2] {
    const SHOWROOM: [[[f32; 3]; 2]; 4] = [
        [[0.015, 0.02, 0.07], [0.18, 0.30, 0.72]],
        [[0.05, 0.012, 0.06], [0.55, 0.16, 0.52]],
        [[0.01, 0.05, 0.06], [0.10, 0.46, 0.48]],
        [[0.07, 0.02, 0.01], [0.66, 0.30, 0.08]],
    ];
    const MARKET: [[[f32; 3]; 2]; 4] = [
        [[0.09, 0.015, 0.01], [0.66, 0.14, 0.06]],
        [[0.02, 0.06, 0.02], [0.14, 0.46, 0.16]],
        [[0.07, 0.04, 0.0], [0.70, 0.46, 0.04]],
        [[0.04, 0.01, 0.08], [0.38, 0.14, 0.62]],
    ];
    match spot {
        Spot::Deal(_) => MARKET[choice(channel, spot, round, MARKET.len())],
        Spot::Fuel => [[0.015, 0.02, 0.06], [0.34, 0.18, 0.28]],
        Spot::News(_) => [[0.008, 0.016, 0.05], [0.08, 0.18, 0.44]],
        _ => SHOWROOM[choice(channel, spot, round, SHOWROOM.len())],
    }
}

/// The unmoving part of a spot's scene.
pub(super) fn backdrop(channel: &Channel, spot: Spot, round: u32) -> Backdrop {
    let mut faces = Vec::new();
    let tones = colours(channel, spot, round);
    nebula(channel.seed ^ round.wrapping_mul(131), tones, &mut faces);
    let accent = channel.faction.colour().map(|c| c / 255.0);
    match spot {
        Spot::Ship(_) => stand(accent, 270.0, &mut faces),
        Spot::Deal(_) => stand(tones[1].map(|c| (c * 1.5).min(1.0)), 285.0, &mut faces),
        Spot::Fuel => stand(FUEL_GREEN, 240.0, &mut faces),
        Spot::Welcome | Spot::News(_) => {}
    }
    Backdrop {
        faces,
        halo: Vec::new(),
    }
}

/// Freight containers stacked three, two and one, turning on the stand.
fn freight(name: &str, seconds: f32, faces: &mut Vec<Triangle>) {
    const PAINT: [[f32; 3]; 6] = [
        [0.78, 0.30, 0.16],
        [0.20, 0.50, 0.74],
        [0.78, 0.62, 0.14],
        [0.26, 0.60, 0.32],
        [0.60, 0.62, 0.66],
        [0.52, 0.28, 0.62],
    ];
    let own = name.bytes().fold(7_usize, |h, b| h * 31 + usize::from(b));
    // Swinging, never so far that the row is seen end-on.
    let spin = 0.34 + (seconds * 0.8).sin() * 0.36;
    let side = 112.0;
    let stack: [[f32; 2]; 6] = [
        [-1.04, 0.0],
        [0.0, 0.0],
        [1.04, 0.0],
        [-0.52, 1.0],
        [0.52, 1.0],
        [0.0, 2.0],
    ];
    for (index, [along, level]) in stack.into_iter().enumerate() {
        let colour = PAINT[(own + [0, 0, 0, 1, 0, 0][index]) % PAINT.len()];
        let centre = [along * side, (level + 0.5) * side, 0.0];
        let place = move |p: [f32; 3]| {
            let p = yawed(std::array::from_fn(|k| centre[k] + p[k]), spin);
            // Tipped a little towards the eye.
            std::array::from_fn(|k| pitched(p, -0.06)[k] + STAND[k])
        };
        let half = side * 0.46;
        block(faces, [-half; 3], [half; 3], &place, colour);
        // Corner posts and rails stand proud of the panels.
        let rail = half * 0.14;
        let frame = colour.map(|c| c * 0.5);
        for [a, b] in [[-1.0, -1.0], [-1.0, 1.0], [1.0, -1.0], [1.0, 1.0]] {
            for axis in 0..3 {
                let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
                let (mut low, mut high) = ([0.0; 3], [0.0; 3]);
                low[axis] = -half - rail * 0.5;
                high[axis] = half + rail * 0.5;
                for (k, sign) in [(u, a), (v, b)] {
                    low[k] = sign * half - rail * 0.5;
                    high[k] = sign * half + rail * 0.5;
                }
                block(faces, low, high, &place, frame);
            }
        }
        for rib in [-0.45, 0.0, 0.45] {
            let x = rib * half;
            block(
                faces,
                [x - rail * 0.4, -half * 0.8, -half - rail * 0.35],
                [x + rail * 0.4, half * 0.8, half + rail * 0.35],
                &place,
                colour.map(|c| c * 0.8),
            );
        }
    }
}

/// The bought container that goes with a commodity: one style for each kind of goods.
fn suited(name: &str) -> &'static str {
    const KINDS: [(&[&str], &str); 4] = [
        (&["weapon"], "crate-bronze"),
        (
            &[
                "liquor", "wine", "water", "oxygen", "fuel", "gas", "radio", "liquid",
            ],
            "drum",
        ),
        (
            &[
                "computer",
                "robot",
                "luxur",
                "narcotic",
                "processor",
                "gem",
                "precious",
            ],
            "crate-blue",
        ),
        (
            &[
                "metal", "mineral", "alloy", "plastic", "part", "machin", "rubbish",
            ],
            "crate-steel",
        ),
    ];
    let name = name.to_ascii_lowercase();
    KINDS
        .iter()
        .find(|(words, _)| words.iter().any(|word| name.contains(word)))
        .map_or("container-white", |(_, model)| *model)
}

/// One of the bought models into `faces`: `place` takes its points, scaled by `scale`
/// with z turned away from the eye, to the screen's scene, and `turn` its normals.
fn stow(
    faces: &mut Vec<Triangle>,
    model: &Model,
    scale: f32,
    place: &dyn Fn([f32; 3]) -> [f32; 3],
    turn: &dyn Fn([f32; 3]) -> [f32; 3],
) {
    let away = |[x, y, z]: [f32; 3]| [x, y, -z];
    for face in &model.faces {
        let positions = face.map(|c| place(away(c.at.map(|v| v * scale))));
        let normals = face.map(|c| turn(away(c.normal)));
        let texture = FaceTexture {
            map: model.material_map(face[0]) as u32,
            palette: 0,
            uvs: face.map(|c| c.uv),
            colour: true,
            field: [0.0; 3],
            terrain_z: [0.0; 3],
        };
        let (colours, normals) = ([[1.0; 4]; 3], Some(normals));
        faces.push(Triangle {
            positions,
            colours,
            texture: Some(texture),
            fire: None,
            normals,
        });
    }
}

/// The most a container fills of the screen, across and up.
const SHOWN: [f32; 2] = [450.0, 305.0];

/// How a container of `size` is shown: its scale, and whether it is tipped up with the
/// lid towards the eye, as a very flat one is so that it can be seen.
fn sized([wide, high, deep]: [f32; 3]) -> (f32, bool) {
    let upended = high < 0.2 * wide;
    let (up, back) = if upended { (deep, high) } else { (high, deep) };
    // As wide as it looks at the far end of its swing.
    let across = (0.765 * wide + 0.644 * back).max(wide);
    let scale = (SHOWN[0] / across.max(1.0e-6)).min(SHOWN[1] / up.max(1.0e-6));
    (scale, upended)
}

/// The container that goes with `name` on the stand, swinging gently. `false` without
/// the model.
fn container(cargo: &Cargo, name: &str, seconds: f32, faces: &mut Vec<Triangle>) -> bool {
    let Some(model) = cargo.get(suited(name)) else {
        return false;
    };
    let size = model.size();
    let (scale, upended) = sized(size);
    // A very flat case is tipped up, to show its lid and still some of its front.
    let tip: f32 = if upended { -0.9 } else { 0.0 };
    let lift = size[2] * scale * 0.5 * (-tip).sin();
    let spin = 0.34 + (seconds * 0.8).sin() * 0.36;
    let turn = move |p: [f32; 3]| pitched(yawed(p, spin), -0.14);
    let place = move |p: [f32; 3]| {
        let p = pitched(p, tip);
        let p = turn([p[0], p[1] + lift, p[2]]);
        std::array::from_fn(|k| p[k] + STAND[k])
    };
    let normal = move |n: [f32; 3]| turn(pitched(n, tip));
    stow(faces, model, scale, &place, &normal);
    true
}

/// The hydrogen container on the stand, a corner to the eye, swinging gently. `false`
/// without the model.
fn fuel_cell(cargo: &Cargo, seconds: f32, faces: &mut Vec<Triangle>) -> bool {
    let Some(model) = cargo.get("drum") else {
        return false;
    };
    let scale = 430.0 / model.size()[1].max(1.0e-6);
    // The eye is a little to the left of straight ahead.
    let front = (STAND[0] / STAND[2]).atan() + std::f32::consts::FRAC_PI_4;
    let spin = front + (seconds * 0.7).sin() * 0.34;
    let turn = move |p: [f32; 3]| pitched(yawed(p, spin), -0.10);
    let place = move |p: [f32; 3]| {
        let p = turn(p);
        std::array::from_fn(|k| p[k] + STAND[k])
    };
    stow(faces, model, scale, &place, &turn);
    true
}

/// The hydrogen tank's radius.
const TANK: f32 = 140.0;
/// Its green, also round its stand.
const FUEL_GREEN: [f32; 3] = [0.12, 0.62, 0.34];

/// How a rounded, glossy surface of `colour` looks at `point`, facing `normal`.
fn gloss(point: [f32; 3], normal: [f32; 3], colour: [f32; 3]) -> [f32; 4] {
    let (sun, eye) = (unit(SUN), unit(point.map(|c| -c)));
    let half = unit(std::array::from_fn(|k| sun[k] + eye[k]));
    let level = 0.28 + 0.68 * dot(normal, sun).max(0.0);
    let shine = 0.30 * dot(normal, half).max(0.0).powi(28);
    let [r, g, b] = colour.map(|c| (c * level + shine).min(1.0));
    [r, g, b, 1.0]
}

/// A surface round the upright through the stand. `profile` runs up it, each point its
/// height above the stand, radius, and normal (outwards, upwards). It covers `turns`
/// radians, nought facing back along the view.
fn shell(
    faces: &mut Vec<Triangle>,
    profile: &[[f32; 4]],
    turns: [f32; 2],
    steps: usize,
    colour: [f32; 3],
) {
    let vertex = |[height, radius, out, up]: [f32; 4], turn: f32| {
        let (s, c) = turn.sin_cos();
        let point = [
            STAND[0] + s * radius,
            STAND[1] + height,
            STAND[2] - c * radius,
        ];
        (point, gloss(point, unit([s * out, up, -c * out]), colour))
    };
    for pair in profile.windows(2) {
        for step in 0..steps {
            let [a, b] = [step, step + 1]
                .map(|k| turns[0] + (turns[1] - turns[0]) * k as f32 / steps as f32);
            let corners = [
                vertex(pair[0], a),
                vertex(pair[0], b),
                vertex(pair[1], b),
                vertex(pair[1], a),
            ];
            quad(faces, corners.map(|c| c.0), corners.map(|c| c.1));
        }
    }
}

/// A hydrogen storage tank on the stand, swinging gently.
fn tank(seconds: f32, faces: &mut Vec<Triangle>) {
    const WHITE_PAINT: [f32; 3] = [0.80, 0.83, 0.88];
    const STEEL: [f32; 3] = [0.36, 0.38, 0.44];
    const RED: [f32; 3] = [0.84, 0.10, 0.07];
    // The tank stands to the right of the eye, so its front is a little way round.
    let front = -(STAND[0] / STAND[2]).atan();
    let spin = front + (seconds * 0.7).sin() * 0.34;
    let all = [0.0, std::f32::consts::TAU];
    let upright =
        |from: f32, to: f32, radius: f32| [[from, radius, 1.0, 0.0], [to, radius, 1.0, 0.0]];
    // The two domed ends and the wall between.
    let dome = |middle: f32, deep: f32, from: f32| -> Vec<[f32; 4]> {
        (0..=8)
            .map(|k| {
                let (s, c) = (from + k as f32 / 8.0 * std::f32::consts::FRAC_PI_2).sin_cos();
                [middle + s * deep, c * TANK, c / TANK, s / deep]
            })
            .map(|[height, radius, out, up]| {
                let [out, up, _] = unit([out, up, 0.0]);
                [height, radius, out, up]
            })
            .collect()
    };
    shell(
        faces,
        &dome(62.0, 38.0, -std::f32::consts::FRAC_PI_2),
        all,
        48,
        WHITE_PAINT,
    );
    shell(faces, &upright(62.0, 360.0, TANK), all, 48, WHITE_PAINT);
    shell(faces, &dome(360.0, 62.0, 0.0), all, 48, WHITE_PAINT);
    for (from, radius, thick, colour) in [
        (58.0, 5.0, 9.0, STEEL),
        (355.0, 5.0, 9.0, STEEL),
        (80.0, 2.0, 22.0, FUEL_GREEN),
        (322.0, 2.0, 22.0, FUEL_GREEN),
    ] {
        shell(
            faces,
            &upright(from, from + thick, TANK + radius),
            all,
            48,
            colour,
        );
    }
    // Legs, the filler pipe up one side, and the valve with its wheel.
    let place = move |p: [f32; 3]| -> [f32; 3] {
        let turned = yawed(p, -spin);
        std::array::from_fn(|k| turned[k] + STAND[k])
    };
    for turn in [-0.75_f32, 0.75, 2.4, -2.4] {
        let (x, z) = (turn.sin() * 108.0, -turn.cos() * 108.0);
        block(
            faces,
            [x - 14.0, 0.0, z - 14.0],
            [x + 14.0, 54.0, z + 14.0],
            &place,
            STEEL,
        );
    }
    for (low, high) in [
        ([TANK + 10.0, 14.0, -9.0], [TANK + 28.0, 408.0, 9.0]),
        ([18.0, 408.0, -9.0], [TANK + 28.0, 426.0, 9.0]),
        ([TANK - 4.0, 88.0, -7.0], [TANK + 12.0, 104.0, 7.0]),
        ([TANK - 4.0, 326.0, -7.0], [TANK + 12.0, 342.0, 7.0]),
    ] {
        block(faces, low, high, &place, STEEL);
    }
    shell(faces, &upright(416.0, 444.0, 22.0), all, 20, STEEL);
    block(faces, [-36.0, 444.0, -6.0], [36.0, 454.0, 6.0], &place, RED);
    block(faces, [-6.0, 444.0, -36.0], [6.0, 454.0, 36.0], &place, RED);
}

/// A turning globe with its grid, and a satellite going round it.
fn globe(seconds: f32, faces: &mut Vec<Triangle>) {
    const CENTRE: [f32; 3] = [432.0, 8.0, 1_150.0];
    const RADIUS: f32 = 150.0;
    use std::f32::consts::{FRAC_PI_2, PI, TAU};
    let spin = seconds * 0.35;
    // The point at `latitude` and `longitude`, `out` from the centre, and its direction.
    let at = |latitude: f32, longitude: f32, out: f32| {
        let (ls, lc) = latitude.sin_cos();
        let (s, c) = (longitude + spin).sin_cos();
        let way = pitched([lc * s, ls, -lc * c], -0.30);
        (std::array::from_fn(|k| CENTRE[k] + way[k] * out), way)
    };
    let (across, down) = (72_usize, 36_usize);
    let vertex = |i: usize, j: usize| {
        let latitude = j as f32 / down as f32 * PI - FRAC_PI_2;
        let longitude = i as f32 / across as f32 * TAU;
        let (point, way) = at(latitude, longitude, RADIUS);
        // The land is fixed to the globe, so it turns with it.
        let (ls, lc) = latitude.sin_cos();
        let (s, c) = longitude.sin_cos();
        let land = smooth((cloudy([lc * s * 2.2 + 5.0, ls * 2.2, lc * c * 2.2]) - 0.5) * 9.0);
        let colour = mix([0.04, 0.12, 0.36], [0.16, 0.52, 0.46], land);
        (point, gloss(point, way, colour))
    };
    for j in 0..down {
        for i in 0..across {
            let corners = [
                vertex(i, j),
                vertex(i + 1, j),
                vertex(i + 1, j + 1),
                vertex(i, j + 1),
            ];
            quad(faces, corners.map(|c| c.0), corners.map(|c| c.1));
        }
    }
    let line = [0.34, 0.66, 0.92, 1.0];
    let (thin, out) = (0.007, RADIUS + 2.0);
    // The parallels, then the meridians.
    for ring in -2..=2 {
        let latitude = ring as f32 * PI / 6.0;
        for step in 0..72 {
            let [a, b] = [step, step + 1].map(|k| k as f32 / 72.0 * TAU);
            let corners = [
                at(latitude - thin, a, out).0,
                at(latitude - thin, b, out).0,
                at(latitude + thin, b, out).0,
                at(latitude + thin, a, out).0,
            ];
            quad(faces, corners, [line; 4]);
        }
    }
    for meridian in 0..12 {
        let longitude = meridian as f32 / 12.0 * TAU;
        for step in 0..36 {
            let [a, b] = [step, step + 1].map(|k| k as f32 / 36.0 * PI - FRAC_PI_2);
            let corners = [
                at(a, longitude - thin, out).0,
                at(b, longitude - thin, out).0,
                at(b, longitude + thin, out).0,
                at(a, longitude + thin, out).0,
            ];
            quad(faces, corners, [line; 4]);
        }
    }
    // The satellite and its track, leaning across the globe.
    let orbit = |turn: f32, wide: f32| -> [f32; 3] {
        let (s, c) = turn.sin_cos();
        let p = pitched([c * wide, 0.0, s * wide], -0.42);
        let (ls, lc) = 0.22_f32.sin_cos();
        let leaning = [p[0] * lc - p[1] * ls, p[0] * ls + p[1] * lc, p[2]];
        std::array::from_fn(|k| CENTRE[k] + leaning[k])
    };
    for step in 0..96 {
        let [a, b] = [step, step + 1].map(|k| k as f32 / 96.0 * TAU);
        let corners = [
            orbit(a, RADIUS * 1.36),
            orbit(b, RADIUS * 1.36),
            orbit(b, RADIUS * 1.39),
            orbit(a, RADIUS * 1.39),
        ];
        quad(faces, corners, [[0.80, 0.56, 0.16, 1.0]; 4]);
    }
    let middle = orbit(seconds * 0.9 - 1.9, RADIUS * 1.375);
    let place = move |p: [f32; 3]| -> [f32; 3] {
        let turned = yawed(p, seconds * 1.4);
        std::array::from_fn(|k| turned[k] + middle[k])
    };
    block(faces, [-9.0; 3], [9.0; 3], &place, [0.84, 0.86, 0.90]);
    for side in [-1.0, 1.0] {
        block(
            faces,
            [side * 12.0 - 2.0, -6.0, -1.5],
            [side * 34.0 + 2.0, 6.0, 1.5],
            &place,
            [0.16, 0.34, 0.80],
        );
    }
}

/// A spot's picture `seconds` into it.
pub(super) fn scene(
    channel: &Channel,
    spot: Spot,
    seconds: f32,
    backdrop: &Backdrop,
    craft: Option<&Craft>,
    cargo: Option<&Cargo>,
) -> Scene {
    // The bought models are lit as a subject of their own, over the backdrop.
    let mut goods = Vec::new();
    let mut moving = Backdrop {
        faces: backdrop.faces.clone(),
        halo: backdrop.halo.clone(),
    };
    match spot {
        Spot::Deal(item) => {
            let name = channel.deals.get(item).map_or("", |deal| &deal.name);
            if !cargo.is_some_and(|cargo| container(cargo, name, seconds, &mut goods)) {
                freight(name, seconds, &mut moving.faces);
            }
        }
        Spot::Fuel => {
            if !cargo.is_some_and(|cargo| fuel_cell(cargo, seconds, &mut goods)) {
                tank(seconds, &mut moving.faces);
            }
        }
        Spot::News(_) => globe(seconds, &mut moving.faces),
        _ => {}
    }
    let craft = craft.filter(|_| matches!(spot, Spot::Ship(_)));
    let ship = craft.map(|craft| {
        let turn = |p: [f32; 3]| pitched(yawed(p, seconds * 0.85 + 0.7), -0.36);
        let bob = (seconds * 1.3).sin() * 6.0;
        posed(craft, turn, 292.0, [STAND[0], 22.0 + bob, STAND[2]])
    });
    let mut maps = craft.map_or_else(Vec::new, |craft| craft.colour_maps.clone());
    let subject = ship.or_else(|| {
        (!goods.is_empty()).then(|| {
            maps = cargo.map_or_else(Vec::new, |cargo| cargo.maps.clone());
            (goods, Vec::new())
        })
    });
    picture(seconds, &moving, subject, maps)
}

// Lettering ------------------------------------------------------------------------------------

/// Which of the seven bars a digit lights: top, the two upper sides, middle, the two
/// lower sides, bottom.
fn bars(digit: u32) -> [bool; 7] {
    let mask: u8 = [
        0b111_0111, 0b010_0100, 0b101_1101, 0b110_1101, 0b010_1110, 0b110_1011, 0b111_1011,
        0b010_0101, 0b111_1111, 0b110_1111,
    ][digit as usize % 10];
    std::array::from_fn(|bit| mask & (1 << bit) != 0)
}

/// The price board's lit digits, from `x` with their tops at `y`.
fn segments(canvas: &mut Canvas, [x, y]: [i32; 2], text: &str, height: i32, alpha: f32) {
    let amber = [255.0, 176.0, 36.0];
    let (w, t) = (height * 11 / 20, height / 8);
    let mut pen = x;
    for ch in text.chars() {
        if let Some(digit) = ch.to_digit(10) {
            let half = height / 2;
            let places = [
                [t, 0, w - t, t],
                [0, t / 2 + 1, t, half - 2],
                [w - t, t / 2 + 1, w, half - 2],
                [t, half - t / 2, w - t, half + t / 2],
                [0, half + 2, t, height - t / 2 - 1],
                [w - t, half + 2, w, height - t / 2 - 1],
                [t, height - t, w - t, height],
            ];
            for ([x0, y0, x1, y1], on) in places.into_iter().zip(bars(digit)) {
                let strength = if on { alpha } else { 0.07 };
                canvas.fill([pen + x0, y + y0, pen + x1, y + y1], amber, strength);
            }
            pen += w + t * 2;
        } else {
            canvas.fill([pen, y + height - t, pen + t, y + height], amber, alpha);
            pen += t * 3;
        }
    }
}

/// The words running along the foot.
fn ticker(canvas: &mut Canvas, notice: &str, seconds: f32) {
    let span = width(notice, 30.0, 1.0).max(1.0);
    let mut x = -(seconds.rem_euclid(span / 110.0) * 110.0);
    while x < WIDTH as f32 {
        canvas.text([x, 489.0], notice, 30.0, 1.0, SOFT, 1.0);
        x += span;
    }
}

/// A line no wider than `room`, at most `size` high.
fn line(
    canvas: &mut Canvas,
    [x, y]: [f32; 2],
    text: &str,
    size: f32,
    room: f32,
    colour: [f32; 3],
    alpha: f32,
) {
    let size = fitted(text, size, 18.0, room);
    canvas.text([x, y], text, size, 0.0, colour, alpha);
}

fn ship_art(canvas: &mut Canvas, channel: &Channel, item: usize, seconds: f32, round: u32) {
    let Some(ship) = channel.ships.get(item) else {
        return;
    };
    let spot = Spot::Ship(item);
    let accent = channel.faction.colour();
    let [before, after] = SHIP_LINES[choice(channel, spot, round, SHIP_LINES.len())];
    let lead = PRICE_LINES[choice(channel, spot, round + 1, PRICE_LINES.len())];
    let arrive = |start: f32| {
        let t = smooth((seconds - start) / 0.45);
        (t, (t - 1.0) * 90.0)
    };
    let name = ship.name.to_uppercase();
    // With nothing before it, the name takes the top line.
    let name_at = if before.is_empty() { 130.0 } else { 168.0 };
    let (alpha, slide) = arrive(0.15);
    line(
        canvas,
        [52.0 + slide, 78.0],
        before,
        44.0,
        540.0,
        accent,
        alpha,
    );
    let (alpha, slide) = arrive(0.4);
    line(
        canvas,
        [48.0 + slide, name_at],
        &name,
        100.0,
        560.0,
        WHITE,
        alpha,
    );
    let (alpha, slide) = arrive(0.7);
    line(
        canvas,
        [52.0 + slide, name_at + 56.0],
        after,
        44.0,
        540.0,
        accent,
        alpha,
    );

    // The price on its plate, which swells as it lands.
    let (alpha, _) = arrive(1.2);
    let price = format!("${}", thousands(ship.price));
    let size = fitted(&price, 64.0 + 10.0 * (1.0 - alpha), 36.0, 440.0);
    let plate = width(&price, size, 0.0).max(width(lead, 28.0, 2.0)) as i32 + 56;
    canvas.fill([48, 252, 48 + plate, 374], accent, 0.92 * alpha);
    canvas.fill([48, 374, 48 + plate, 382], [6.0, 10.0, 22.0], 0.7 * alpha);
    let ink = [8.0, 14.0, 30.0];
    canvas.fill([58, 260, 48 + plate - 10, 366], ink, 0.9 * alpha);
    canvas.text([76.0, 292.0], lead, 28.0, 2.0, SOFT, alpha);
    canvas.text([75.0, 351.0], &price, size, 0.0, WHITE, alpha);

    let (alpha, slide) = arrive(1.7);
    let mut facts = format!("{}t HOLD", thousands(u32::from(ship.cargo)));
    if ship.guns > 0 {
        let guns = if ship.guns == 1 { "GUN" } else { "GUNS" };
        facts.push_str(&format!("  \u{2022}  {} {guns}", ship.guns));
    }
    if ship.missiles > 0 {
        let missiles = if ship.missiles == 1 {
            "MISSILE"
        } else {
            "MISSILES"
        };
        facts.push_str(&format!("  \u{2022}  {} {missiles}", ship.missiles));
    }
    line(
        canvas,
        [52.0 + slide, 426.0],
        &facts,
        34.0,
        540.0,
        SOFT,
        alpha,
    );
    ticker(
        canvas,
        "PART EXCHANGE WELCOME   \u{2022}   ASK AT THE SHIPYARD   \u{2022}   VIEW BEFORE YOU BUY   \u{2022}   ",
        seconds,
    );
}

fn deal_art(canvas: &mut Canvas, channel: &Channel, item: usize, seconds: f32, round: u32) {
    let Some(deal) = channel.deals.get(item) else {
        return;
    };
    let headline = DEAL_LINES[choice(channel, Spot::Deal(item), round, DEAL_LINES.len())];
    let yellow = [255.0, 214.0, 58.0];
    let arrive = |start: f32| smooth((seconds - start) / 0.35);

    // The headline on a banner that unrolls.
    let size = fitted(headline, 54.0, 30.0, 500.0);
    let long = (width(headline, size, 2.0) + 56.0) * arrive(0.0);
    canvas.fill([40, 38, 40 + long as i32, 112], yellow, 0.95);
    canvas.fill([40, 112, 40 + long as i32, 120], [150.0, 40.0, 16.0], 0.9);
    canvas.text(
        [66.0, 94.0],
        headline,
        size,
        2.0,
        [255.0, 250.0, 238.0],
        arrive(0.2),
    );

    let alpha = arrive(0.35);
    let name = deal.name.to_uppercase();
    line(
        canvas,
        [48.0 - 80.0 * (1.0 - alpha), 205.0],
        &name,
        88.0,
        560.0,
        WHITE,
        alpha,
    );
    let alpha = arrive(0.75);
    let price = format!("${}", crate::trade::credits(deal.price));
    let size = fitted(&price, 150.0 + 40.0 * (1.0 - alpha), 70.0, 540.0);
    canvas.text([46.0, 345.0], &price, size, 0.0, yellow, alpha);
    canvas.text([52.0, 392.0], "PER TONNE", 40.0, 5.0, WHITE, arrive(1.0));
    let stock = format!("{}t IN STOCK NOW", thousands(deal.stock.max(0) as u32));
    canvas.text([52.0, 430.0], &stock, 28.0, 1.0, SOFT, arrive(1.3));
    ticker(
        canvas,
        "BUY AT THE STOCKMARKET   \u{2022}   WHILE STOCKS LAST   \u{2022}   FILL THAT HOLD   \u{2022}   ",
        seconds,
    );
}

fn fuel_art(canvas: &mut Canvas, channel: &Channel, seconds: f32) {
    let Some(fuel) = &channel.fuel else {
        return;
    };
    let arrive = |start: f32| smooth((seconds - start) / 0.4);
    // The price pole's board.
    let [x0, y0, x1, y1] = [44, 28, 524, 432];
    canvas.fill([x0 - 6, y0 - 6, x1 + 6, y1 + 6], [168.0, 178.0, 196.0], 1.0);
    canvas.fill([x0, y0, x1, y1], [10.0, 13.0, 18.0], 1.0);
    canvas.fill([x0, y0, x1, y0 + 94], [24.0, 140.0, 76.0], 1.0);
    canvas.fill([x0, y0 + 94, x1, y0 + 102], [226.0, 40.0, 32.0], 1.0);
    let centred = |canvas: &mut Canvas, y: f32, text: &str, size: f32, spacing: f32, c, a| {
        let x = (x0 + x1) as f32 / 2.0 - width(text, size, spacing) / 2.0;
        canvas.text([x, y], text, size, spacing, c, a);
    };
    let name = "HYDROGEN FUEL";
    let size = fitted(name, 56.0, 30.0, 440.0);
    centred(canvas, 94.0, name, size, 0.0, WHITE, 1.0);
    centred(canvas, 174.0, "TODAY'S PRICE", 34.0, 5.0, SOFT, arrive(0.2));
    let price = crate::trade::credits(fuel.price);
    let digits = price.chars().filter(char::is_ascii_digit).count() as i32;
    // As large as the board holds.
    let height = (400 * 40 / (digits.max(2) * 32 + 30)).min(136);
    let wide = digits * (height * 11 / 20 + height / 4) + height * 3 / 8;
    let left = (x0 + x1) / 2 - (wide + 40) / 2 + 40;
    canvas.text(
        [(left - 46) as f32, (200 + height) as f32],
        "$",
        height as f32 * 0.6,
        0.0,
        [255.0, 176.0, 36.0],
        arrive(0.5),
    );
    segments(canvas, [left, 200], &price, height, arrive(0.5));
    centred(canvas, 376.0, "/T", 40.0, 2.0, SOFT, arrive(0.5));
    let (state, colour) = if fuel.stock > 0 {
        ("OPEN \u{2022} IN STOCK NOW", [90.0, 230.0, 130.0])
    } else {
        ("SORRY, SOLD OUT", [255.0, 96.0, 80.0])
    };
    centred(canvas, 412.0, state, 34.0, 2.0, colour, arrive(0.9));
    ticker(
        canvas,
        "REFUEL BEFORE YOU JUMP   \u{2022}   CHECK YOUR TANKS   \u{2022}   NO NAKED FLAMES   \u{2022}   ",
        seconds,
    );
}

/// `text` broken between words into lines no wider than `room`: at most `most` of them,
/// the last ending in an ellipsis where words are left over.
fn wrap(text: &str, size: f32, room: f32, most: usize) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        if let Some(line) = lines.last_mut() {
            let longer = format!("{line} {word}");
            if width(&longer, size, 0.0) <= room {
                *line = longer;
                continue;
            }
        }
        if lines.len() == most {
            if let Some(last) = lines.last_mut() {
                while width(&format!("{last}\u{2026}"), size, 0.0) > room {
                    let Some(at) = last.rfind(' ') else { break };
                    last.truncate(at);
                }
                last.push('\u{2026}');
            }
            break;
        }
        lines.push(word.to_owned());
    }
    lines
}

fn news_art(canvas: &mut Canvas, channel: &Channel, item: usize, seconds: f32) {
    let Some(story) = channel.news.get(item) else {
        return;
    };
    let arrive = |start: f32| {
        let t = smooth((seconds - start) / 0.45);
        (t, (t - 1.0) * 90.0)
    };
    // The banner, then the journal's name.
    let banner = "GALACTIC NEWS";
    let (alpha, slide) = arrive(0.1);
    let x = 48 + slide as i32;
    let wide = width(banner, 40.0, 3.0) as i32 + 44;
    canvas.fill([x, 28, x + wide, 88], [196.0, 30.0, 34.0], 0.95 * alpha);
    canvas.fill([x, 88, x + wide, 94], WHITE, 0.9 * alpha);
    canvas.text([(x + 22) as f32, 72.0], banner, 40.0, 3.0, WHITE, alpha);
    let (alpha, slide) = arrive(0.35);
    let journal = story.journal.to_uppercase();
    line(
        canvas,
        [52.0 + slide, 138.0],
        &journal,
        34.0,
        600.0,
        channel.faction.colour(),
        alpha,
    );
    // The headline on two lines, or smaller on three.
    let mut size = 56.0;
    let mut heading = wrap(&story.headline, size, 620.0, 3);
    if heading.len() > 2 {
        size = 44.0;
        heading = wrap(&story.headline, size, 620.0, 3);
    }
    let (alpha, slide) = arrive(0.6);
    let mut y = 146.0;
    for words in &heading {
        y += size + 4.0;
        canvas.text([48.0 + slide, y], words, size, 0.0, WHITE, alpha);
    }
    // As much of the story as there is room for above the foot.
    let (alpha, _) = arrive(1.2);
    y += 20.0;
    let room = ((434.0 - y) / 38.0).max(0.0) as usize;
    for words in wrap(&story.text, 31.0, 600.0, room) {
        y += 38.0;
        canvas.text([52.0, y], &words, 31.0, 0.0, SOFT, alpha);
    }
    ticker(
        canvas,
        "GALACTIC NEWS   \u{2022}   FROM THE JOURNALS OF HUMAN SPACE   \u{2022}   ",
        seconds,
    );
}

/// A spot's lettering `seconds` into it: straight-alpha RGBA of the screen's size.
pub(super) fn art(channel: &Channel, spot: Spot, seconds: f32, round: u32) -> Vec<u8> {
    let mut canvas = Canvas(shade(channel.faction).to_vec());
    match spot {
        Spot::Ship(item) => ship_art(&mut canvas, channel, item, seconds, round),
        Spot::Deal(item) => deal_art(&mut canvas, channel, item, seconds, round),
        Spot::Fuel => fuel_art(&mut canvas, channel, seconds),
        Spot::News(item) => news_art(&mut canvas, channel, item, seconds),
        Spot::Welcome => {}
    }
    canvas.fade(seconds, spot.seconds());
    canvas.0
}

#[cfg(test)]
mod tests {
    use super::super::channel::{Deal, News, ShipSale};
    use super::super::welcome::{hulled, Faction, Globe};
    use super::*;

    fn channel() -> Channel {
        let mut channel = Channel::sample("Dock", "Sol", Faction::Empire, Globe::Rock);
        channel.ships = vec![ShipSale {
            model: 60,
            name: "Imperial Courier".into(),
            price: 2_474_000,
            cargo: 90,
            guns: 2,
            missiles: 4,
            hull: vec![[
                [-1.0, 0.0, -1.0],
                [1.0, 0.0, -1.0],
                [1.0, 0.0, 1.0],
                [-1.0, 0.0, 1.0],
            ]],
        }];
        channel.deals = vec![Deal {
            name: "Water".into(),
            price: 3,
            stock: 1_200,
        }];
        channel.fuel = Some(Deal {
            name: "Hydrogen Fuel".into(),
            price: 12_345,
            stock: 0,
        });
        channel.news = vec![News::new(
            "Federal Times",
            "A very long headline about something that happened a long way from here",
            "One sentence of the story. Another sentence which carries on for long enough \
             that the whole of it could never be set out on one screen, nor on two, and so \
             has to be cut short somewhere along the way with an ellipsis to say so.",
        )];
        channel
    }

    #[test]
    fn every_advert_draws_a_whole_picture() {
        let channel = channel();
        let size = ffe_render::SCREEN_SIZE;
        for spot in [Spot::Ship(0), Spot::Deal(0), Spot::Fuel, Spot::News(0)] {
            let backdrop = backdrop(&channel, spot, 0);
            let craft = hulled(&channel.ships[0].hull, 60, paint(60));
            let scene = scene(&channel, spot, 2.0, &backdrop, Some(&craft), None);
            // Only the showroom has a model of its own over the backdrop.
            assert_eq!(
                scene.batches.len(),
                if spot == Spot::Ship(0) { 2 } else { 1 }
            );
            assert!(scene
                .batches
                .iter()
                .flat_map(|b| &b.triangles)
                .all(|face| face.positions.iter().flatten().all(|v| v.is_finite())));
            let picture = art(&channel, spot, 2.0, 0);
            assert_eq!(picture.len(), (size[0] * size[1] * 4) as usize);
            assert_ne!(picture, art(&channel, spot, 3.0, 0));
            // Each fades from and to black.
            for edge in [0.0, spot.seconds()] {
                let faded = art(&channel, spot, edge, 0);
                assert!(faded.chunks_exact(4).all(|p| p == [0, 0, 0, 255]));
            }
        }
    }

    #[test]
    fn goods_and_fuel_show_the_bought_containers_where_there_are_any() {
        assert_eq!(suited("Hand weapons"), "crate-bronze");
        assert_eq!(suited("Liquor"), "drum");
        assert_eq!(suited("Fruit and veg"), "container-white");
        assert_eq!(suited("Something else"), "container-white");
        let every = [
            "crate-steel",
            "crate-bronze",
            "crate-blue",
            "container-white",
            "drum",
        ];
        let cargo = crate::enhancements::station_interiors::cargo::stand_in(&every);
        for name in [
            "Hand weapons",
            "Liquor",
            "Grain",
            "Computers",
            "Metal alloys",
            "Slaves",
        ] {
            let mut faces = Vec::new();
            assert!(container(&cargo, name, 1.0, &mut faces));
            assert_eq!(faces.len(), 1, "{name}");
        }
        // Whatever its shape a container stays within the room, and fills it one way.
        for shape in [
            [1.0, 0.14, 0.42],
            [1.0, 0.33, 0.66],
            [1.0, 0.69, 0.84],
            [1.0; 3],
        ] {
            let (scale, upended) = sized(shape);
            assert_eq!(upended, shape[1] < 0.2);
            let up = if upended { shape[2] } else { shape[1] };
            let used = [shape[0] * scale / SHOWN[0], up * scale / SHOWN[1]];
            assert!(used.iter().all(|u| *u <= 1.001), "{shape:?}: {used:?}");
            assert!(used.iter().any(|u| *u > 0.6), "{shape:?}: {used:?}");
        }
        // The container alone, with nothing lettered on it.
        let mut faces = Vec::new();
        assert!(fuel_cell(&cargo, 1.0, &mut faces));
        assert_eq!(faces.len(), 1);
    }

    #[test]
    fn a_long_story_is_cut_to_the_lines_there_are() {
        let words = "alpha beta gamma delta epsilon ".repeat(20);
        let lines = wrap(&words, 31.0, 300.0, 3);
        assert_eq!(lines.len(), 3);
        assert!(lines[2].ends_with('\u{2026}'));
        assert!(lines.iter().all(|line| width(line, 31.0, 0.0) <= 300.0));
        assert_eq!(wrap("short", 31.0, 300.0, 3), ["short"]);
        assert!(wrap("none", 31.0, 300.0, 0).is_empty());
    }

    #[test]
    fn prices_read_as_the_station_screens_have_them() {
        assert_eq!(thousands(0), "0");
        assert_eq!(thousands(950), "950");
        assert_eq!(thousands(16_110_000), "16,110,000");
        // Every digit lights its own set of bars.
        let sets: std::collections::BTreeSet<_> = (0..10).map(bars).collect();
        assert_eq!(sets.len(), 10);
        assert_eq!(bars(8), [true; 7]);
    }
}
