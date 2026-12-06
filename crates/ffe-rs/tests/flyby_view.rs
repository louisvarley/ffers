//! The built-in intro, which needs no Elite II files.
//!
//! Local only: `FFE_WORLD_CACHE=<data.bin> FFE_SHOT_DIR=<dir> cargo test -p ffe-rs
//! --test flyby_view -- --ignored --nocapture`. `FFE_MODERN=1` draws it with the
//! Modern engine (and `FFED3D_DIR` its art); `FFE_ACCURATE_EARTH=1` stands it on
//! the real Earth.

use ffe_content::fe2_intro::UNITS_PER_SECOND;
use ffe_rs::display::Rect;
use ffe_rs::indexed::{LOGICAL_HEIGHT, LOGICAL_WIDTH};
use ffe_rs::model_viewer::ModelViewer;
use ffe_rs::modern3d::Gpu3d;
use ffe_rs::screen::{Flyby, Screen};

#[test]
#[ignore = "Local-only: needs the content cache (FFE_WORLD_CACHE)"]
fn the_built_in_intro_draws_from_space_to_the_port() {
    ffe_core::earth::set_enabled(std::env::var_os("FFE_ACCURATE_EARTH").is_some());
    let cache = std::sync::Arc::new(
        ffe_content::read(&std::fs::read(std::env::var_os("FFE_WORLD_CACHE").unwrap()).unwrap())
            .unwrap(),
    );
    let viewer = ModelViewer::new(&cache).unwrap();
    let mut screen = Screen::new(&cache).unwrap();
    let mut player = Flyby::new(cache.clone()).unwrap();
    let mut gpu = std::env::var_os("FFE_MODERN").map(|_| Gpu3d::new());
    if let (Some(gpu), Some(art)) = (gpu.as_mut(), std::env::var_os("FFED3D_DIR")) {
        assert!(gpu.set_ffed3d_dir(art.as_ref()), "FFED3D_DIR has no art");
    }
    if gpu.is_some() {
        screen.enable_streamed_terrain(cache.clone());
    }
    screen.capture = gpu.is_some();
    let shots = std::env::var_os("FFE_SHOT_DIR").map(std::path::PathBuf::from);
    // FFE_FINE_AT=<seconds> draws FFE_FINE_COUNT (40) frames FFE_FINE_STEP (1/30) seconds apart from there.
    let times: Vec<f64> = match std::env::var("FFE_FINE_AT")
        .ok()
        .and_then(|v| v.parse::<f64>().ok())
    {
        Some(from) => {
            let step = std::env::var("FFE_FINE_STEP")
                .ok()
                .and_then(|v| v.parse::<f64>().ok())
                .unwrap_or(1.0 / 30.0);
            let count = std::env::var("FFE_FINE_COUNT")
                .ok()
                .and_then(|v| v.parse::<u32>().ok())
                .unwrap_or(40);
            (0..count).map(|k| from + f64::from(k) * step).collect()
        }
        None => (0..72).step_by(6).map(f64::from).collect(),
    };
    for (index, second) in times.into_iter().enumerate() {
        let time = (second * UNITS_PER_SECOND) as u32;
        screen.draw_flyby(&mut player, Some(&viewer), time).unwrap();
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
        std::fs::write(dir.join(format!("fb-{index:03}.ppm")), out).unwrap();
    }
}
