//! The Frontier: Elite II intro through the model engine.
//!
//! Local only, with the player's own copies:
//! `FFE_WORLD_CACHE=<data.bin> FFE_ELITE_II=<folder> FFE_SHOT_DIR=<dir>
//! cargo test --release -p ffe-rs --test elite_ii_view -- --ignored --nocapture`
//!
//! `FFE_MODERN=1` draws the frames with the Modern engine instead, with the
//! FFED3D art in `FFED3D_DIR` when that is set.

use ffe_content::fe2_intro;
use ffe_rs::display::Rect;
use ffe_rs::indexed::{LOGICAL_HEIGHT, LOGICAL_WIDTH};
use ffe_rs::model_viewer::ModelViewer;
use ffe_rs::modern3d::Gpu3d;
use ffe_rs::screen::{EliteIi, Screen};

#[test]
#[ignore = "Local-only: needs FFE_WORLD_CACHE and FFE_ELITE_II"]
fn every_moment_of_the_intro_runs() {
    // FFE_ACCURATE_EARTH=1 stands the intro on the real Earth.
    ffe_core::earth::set_enabled(std::env::var_os("FFE_ACCURATE_EARTH").is_some());
    let cache = std::sync::Arc::new(
        ffe_content::read(&std::fs::read(std::env::var_os("FFE_WORLD_CACHE").unwrap()).unwrap())
            .unwrap(),
    );
    let intro = fe2_intro::load(std::env::var_os("FFE_ELITE_II").unwrap().as_ref()).unwrap();
    let viewer = ModelViewer::elite_ii(&cache, &intro).unwrap();
    let mut screen = Screen::new(&cache).unwrap();
    screen.enable_streamed_terrain(cache.clone());
    let mut player = EliteIi::new(&cache, intro.clone()).unwrap();
    let mut gpu = std::env::var_os("FFE_MODERN").map(|_| Gpu3d::new());
    if let (Some(gpu), Some(art)) = (gpu.as_mut(), std::env::var_os("FFED3D_DIR")) {
        assert!(gpu.set_ffed3d_dir(art.as_ref()), "FFED3D_DIR has no art");
    }
    screen.capture = gpu.is_some();
    let shots = std::env::var_os("FFE_SHOT_DIR").map(std::path::PathBuf::from);
    let step = (fe2_intro::UNITS_PER_SECOND * 2.0) as u32;
    let mut errors = std::collections::BTreeMap::new();
    for (index, time) in (0..fe2_intro::length()).step_by(step as usize).enumerate() {
        let moment = intro.at(time);
        match viewer.render_elite_ii(&moment, moment.light.map(f64::from), [0, 0]) {
            Ok((frame, ..)) => {
                if let Some(error) = frame.children_error {
                    errors.entry(error).or_insert(index);
                }
            }
            Err(error) => {
                errors.entry(error).or_insert(index);
                continue;
            }
        }
        screen.draw_elite_ii(&mut player, time).unwrap();
        let Some(dir) = &shots else {
            continue;
        };
        let logical = &screen.logical_pixels()[..LOGICAL_WIDTH * LOGICAL_HEIGHT];
        let (mut width, mut height) = (LOGICAL_WIDTH, LOGICAL_HEIGHT);
        let mut pixels = logical.to_vec();
        if let (Some(gpu), Some(world)) = (gpu.as_mut(), screen.world()) {
            (width, height) = (LOGICAL_WIDTH * 2, LOGICAL_HEIGHT * 2);
            pixels = vec![0; width * height];
            let all = Rect {
                x: 0,
                y: 0,
                width,
                height,
            };
            gpu.render(logical, world, &mut pixels, width, all).unwrap();
        }
        let mut out = format!("P6\n{width} {height}\n255\n").into_bytes();
        for pixel in &pixels {
            out.extend([(pixel >> 16) as u8, (pixel >> 8) as u8, *pixel as u8]);
        }
        std::fs::write(dir.join(format!("fe2-{index:03}.ppm")), out).unwrap();
    }
    for (error, at) in &errors {
        println!("first at sample {at}: {error}");
    }
    assert!(errors.is_empty(), "{} kinds of error", errors.len());
}
