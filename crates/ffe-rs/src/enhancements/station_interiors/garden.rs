//! Planted pots along the hall's walls, where the station grows things.

use super::bay::Hull;
use super::cargo::PLANTS;
use super::kit::Kit;
use super::lift::FLOOR;
use super::style::{drawn, Shape};

const LEFT: [f32; 4] = [-75_000.0, 6_000.0, 24_000.0, 42_000.0];
const RIGHT: [f32; 5] = [-75_000.0, -13_000.0, 7_000.0, 27_000.0, 45_000.0];

pub(super) fn draw(kit: &mut Kit<'_>) {
    let Some((cargo, first)) = kit.cargo.filter(|_| kit.style.garden) else {
        return;
    };
    let seed = kit.style.seed;
    let x = Hull::of(kit.style.shape).wall.min(65_000.0) - 22_000.0;
    let low = matches!(kit.style.shape, Shape::Compact | Shape::Hangar);
    let tallest = if low { 11_000.0 } else { 14_000.0 };
    let places = LEFT
        .iter()
        .map(|&z| (-x, z))
        .chain(RIGHT.iter().map(|&z| (x, z)));
    for (index, (x, z)) in places.enumerate() {
        let index = index as u32;
        let roll = drawn(seed, 500 + index) as usize;
        // Some places hold a pair of pots, a few hold nothing.
        let count = [1, 2, 1, 2, 0, 1][roll % 6];
        for pot in 0..count {
            let Some(model) = cargo.get(PLANTS[(roll / 7 + pot) % PLANTS.len()]) else {
                continue;
            };
            let height = tallest * (0.78 + (roll / 11 + pot * 5) as f32 % 23.0 * 0.01);
            let scale = height / model.size()[1].max(1.0e-6);
            let yaw = ((roll / 13 + pot * 97) % 360) as f32;
            let (sin, cos) = yaw.to_radians().sin_cos();
            let at = [x, FLOOR, z + pot as f32 * 4_800.0];
            kit.modelled(model, first, 0.78, 5, |p| {
                let [px, py, pz] = p.map(|v| v * scale);
                [
                    at[0] + px * cos - pz * sin,
                    at[1] + py,
                    at[2] + pz * cos + px * sin,
                ]
            });
        }
    }
    for side in [-1.0_f32, 1.0] {
        kit.glow(
            [side * (x - 9_000.0), 6_000.0, 12_000.0],
            38_000.0,
            [0.55, 0.62, 0.45],
        );
    }
}
