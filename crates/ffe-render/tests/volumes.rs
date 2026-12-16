//! The six-way light a smoke volume carries.

use ffe_render::Volume;

#[test]
fn a_volume_takes_the_sky_above_the_ground_below_and_the_sun_between() {
    let mut volume = Volume {
        axis: [0.0, 1.0, 0.0],
        ..Volume::default()
    };
    volume.lit_by([1.0, 0.9, 0.8], [0.4, 0.45, 0.5], [0.1, 0.08, 0.06]);
    // The sky above the ground below, and the sun's way brighter than away from it.
    assert!(volume.lights[2] > volume.lights[3]);
    assert!(volume.lights[2] > volume.lights[0]);
    assert!(volume.lights2[2] > 0.0, "an ambient level");
    // A volume with no light keeps the shader's sun-only fallback.
    assert_eq!(Volume::default().lights, [0.0; 4]);
}
