//! The light and ray-march quality a ship explosion's fire and soot carry.

use ffe_render::VolumeKind;
use ffe_rs::modern_blast::{pieces, Blast, Surroundings};

fn blast(age: f64) -> Blast {
    Blast {
        centre: [0.0, 0.0, 100_000.0],
        radius: 9_000.0,
        age,
        seed: 7,
        axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        sun: [0.0, 1.0, 0.0],
        surroundings: Surroundings::Air {
            up: [0.0, 1.0, 0.0],
            height: 5_000.0,
        },
        metre: 100.0,
    }
}

#[test]
fn fire_and_soot_carry_six_way_light_and_a_ray_march_quality() {
    let air = pieces(&blast(0.6));
    let fire: Vec<_> = air
        .volumes
        .iter()
        .filter(|v| v.kind == VolumeKind::Fire)
        .collect();
    assert!(!fire.is_empty());
    assert!(fire.iter().all(|v| v.quality > 0.0));
    assert!(fire.iter().any(|v| v.lights2[2] > 0.0), "ambient light");
    assert!(
        fire.iter().any(|v| v.lights[2] > v.lights[3]),
        "sky over ground"
    );
    let soot: Vec<_> = air
        .volumes
        .iter()
        .filter(|v| v.kind == VolumeKind::Puff)
        .collect();
    assert!(!soot.is_empty());
    assert!(soot.iter().all(|v| v.quality > 0.0));
}
