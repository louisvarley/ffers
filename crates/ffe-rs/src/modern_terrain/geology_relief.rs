//! Bounded, body-fixed displacement for the visible terrain mesh.

use super::{difference, length, Point};
use crate::modern_flora::{rockiness, terrain_noise};
use crate::modern_weather::smooth;
use ffe_render::GeologyKind;

pub(super) const MAX_OFFSET: f32 = 16.0;

pub(super) fn enabled(model: u32, system_type: u16) -> bool {
    matches!(model, 118..=122 | 130 | 132 | 133) && !matches!(system_type, 9..=11)
}

pub(super) fn weight(clearance: f64, error: f64, airless: bool) -> f32 {
    // Use the conservative clearance so imperfect tile coverage cannot
    // introduce a raised surface at takeoff, landing, or during a cold view.
    let (near, far) = if airless {
        (900.0, 6000.0)
    } else {
        (280.0, 1600.0)
    };
    smooth(12.0, 36.0, (clearance - error) as f32) * (1.0 - smooth(near, far, clearance as f32))
}

pub(super) fn offset(
    point: Point,
    wrapped: [f32; 3],
    slope: f32,
    kind: GeologyKind,
    seed: u16,
    exposure: f32,
) -> f32 {
    if exposure == 0.0 {
        return 0.0;
    }
    let dusty = kind == GeologyKind::Dust;
    let mut impact = crater(
        point.map(|v| v as f32 / 85.0),
        u32::from(seed) ^ 0x510e527f,
        if dusty { 0.07 } else { 0.30 },
    );
    if kind == GeologyKind::Airless {
        // Small pits and medium bowls pock the ground over the larger basins,
        // so it reads as a moon's from close up and from orbit alike. The
        // fine lattice shared with the material is deepened too.
        impact *= 1.8;
        for (spacing, depth, salt, density) in [
            (26.0, 1.0, 0x1319_8a2e, 0.34),
            (64.0, 2.4, 0x0370_7344, 0.27),
            (260.0, 5.0, 0x9b05_688c, 0.30),
            (740.0, 11.0, 0x1f83_d9ab, 0.21),
        ] {
            impact += depth
                * crater(
                    point.map(|v| (v / spacing) as f32),
                    u32::from(seed) ^ salt,
                    density,
                );
        }
    }
    let stone = rockiness(wrapped);
    let outcrop = smooth(0.08, 0.36, terrain_noise(wrapped, 32)) * stone * 0.80;
    let dune = if dusty {
        let bank = terrain_noise(wrapped, 1024);
        let sand = (1.0 - smooth(0.03, 0.19, slope)) * smooth(-0.14, 0.14, bank);
        let z = if seed & 1 == 0 {
            -wrapped[2]
        } else {
            wrapped[2]
        };
        let phase = (2.0 * wrapped[0] + z) * (std::f32::consts::TAU / 256.0)
            + 3.0 * bank
            + f32::from(seed & 31);
        (phase + 0.38 * phase.sin()).sin() * sand * 1.02
    } else {
        0.0
    };
    (impact + dune + outcrop).clamp(-MAX_OFFSET, MAX_OFFSET) * exposure
}

pub(super) fn exposed(point: Point, sites: &[Point], kind: GeologyKind) -> f32 {
    let (near, far) = if kind == GeologyKind::Airless {
        (470.0, 820.0)
    } else {
        (2500.0, 3200.0)
    };
    sites.iter().fold(1.0_f32, |open, &site| {
        open.min(smooth(near, far, length(difference(point, site)) as f32))
    })
}

// The 85 m lattice uses the same centres, seed, and rim distortion as
// impact_layer in the GPU material. Larger impacts use independent seeds.
fn crater(p: [f32; 3], seed: u32, density: f32) -> f32 {
    let cell = p.map(|v| v.floor() as i32);
    let mut height = 0.0;
    for k in 0..8 {
        let node = [
            cell[0] + (k & 1),
            cell[1] + ((k >> 1) & 1),
            cell[2] + (k >> 2),
        ];
        if hash(node, seed) >= density {
            continue;
        }
        let jitter = [0x78dde6e5, 0x36ef3720, 0xdaa66d2b].map(|salt| hash(node, seed ^ salt) - 0.5);
        let delta: [f32; 3] =
            std::array::from_fn(|axis| p[axis] - (node[axis] as f32 + jitter[axis] * 0.36));
        let size = 0.20 + 0.20 * hash(node, seed ^ 0x1715609d);
        let distance = dot(delta, delta).sqrt();
        if distance >= size * 1.34 {
            continue;
        }
        let direction = delta.map(|v| v / distance.max(0.01));
        let wear = hash(node, seed ^ 0x243f6a88);
        let wave = (dot(direction, [7.8, -4.9, 5.6]) + wear * 19.0).sin();
        let stretch = dot(direction, jitter) * 0.12 + wave * (0.03 + 0.07 * wear);
        let radius = distance / size * (1.0 + stretch);
        let bowl = 1.0 - smooth(0.36 + 0.21 * wear, 0.92, radius);
        let rim = smooth(0.71, 0.93, radius) * (1.0 - smooth(0.96, 1.16, radius));
        height += rim * (1.05 - 0.68 * wear) - bowl * (0.85 - 0.35 * wear);
    }
    height
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a.into_iter().zip(b).map(|(a, b)| a * b).sum()
}

fn hash(cell: [i32; 3], seed: u32) -> f32 {
    let [x, y, z] = cell.map(|v| v as u32);
    let h =
        seed ^ x.wrapping_mul(0x9e3779b9) ^ y.wrapping_mul(0x85ebca6b) ^ z.wrapping_mul(0xc2b2ae35);
    let h = (h ^ (h >> 16)).wrapping_mul(0x7feb352d);
    let h = (h ^ (h >> 15)).wrapping_mul(0x846ca68b);
    ((h ^ (h >> 16)) >> 8) as f32 / 16_777_216.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relief_is_bounded_and_fades_at_contacts_and_ports() {
        assert_eq!(weight(15.0, 4.0, true), 0.0);
        assert_eq!(weight(70.0, 1.0, true), 1.0);
        assert!(weight(1600.0, 1.0, true) > 0.9);
        assert_eq!(weight(6000.0, 1.0, true), 0.0);
        assert_eq!(weight(1600.0, 1.0, false), 0.0);
        let mut range = [0.0_f32; 2];
        for (x, z) in (0..1000)
            .step_by(8)
            .flat_map(|x| (0..320).step_by(7).map(move |z| (x, z)))
        {
            let point = [f64::from(x), 1_740_000.0, f64::from(z)];
            let phase = point.map(|v| v.rem_euclid(32768.0) as f32);
            let sample = offset(point, phase, 0.0, GeologyKind::Airless, 230, 1.0);
            assert!(sample.abs() <= MAX_OFFSET);
            let exposure = exposed(point, &[point], GeologyKind::Airless);
            assert_eq!(
                offset(point, phase, 0.0, GeologyKind::Airless, 230, exposure),
                0.0
            );
            range = [range[0].min(sample), range[1].max(sample)];
        }
        assert!(range[0] < -0.2 && range[1] > 0.2, "{range:?}");
    }

    #[test]
    fn airless_ground_is_pocked_with_small_craters() {
        let sample = |x: f32, z: f32| {
            let point = [f64::from(x), 1_740_000.0, f64::from(z)];
            let phase = point.map(|v| v.rem_euclid(32768.0) as f32);
            offset(point, phase, 0.0, GeologyKind::Airless, 230, 1.0)
        };
        // Half a metre apart: the wide layers are nearly flat at this scale,
        // so each short dip between higher samples is a small impact's bowl.
        let dips = (0..300)
            .map(|row| {
                let z = row as f32 * 2.0;
                let line: Vec<f32> = (0..400).map(|k| sample(k as f32 * 0.5, z)).collect();
                line.windows(9)
                    .filter(|w| w[4] < w[0] && w[4] < w[8] && w[4] < -0.25)
                    .count()
            })
            .sum::<usize>();
        assert!(dips >= 20, "{dips} small dips");
    }
}
