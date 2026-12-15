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
fn the_built_in_intro_draws_every_shot() {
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
        None => (1..214).step_by(2).map(f64::from).collect(),
    };
    // FFE_SETTLE=<ms> waits between frames, as the game's pace gives the terrain time to load.
    let settle = std::env::var("FFE_SETTLE")
        .ok()
        .and_then(|v| v.parse::<u64>().ok());
    // FFE_TIMES=1 prints what each frame took to build and, in Modern, to draw.
    let timed = std::env::var_os("FFE_TIMES").is_some();
    for (index, second) in times.into_iter().enumerate() {
        let time = (second * UNITS_PER_SECOND) as u32;
        if let Some(ms) = settle {
            std::thread::sleep(std::time::Duration::from_millis(ms));
        }
        let start = std::time::Instant::now();
        screen.draw_flyby(&mut player, Some(&viewer), time).unwrap();
        let built = start.elapsed();
        if shots.is_none() && !timed {
            continue;
        }
        let logical = &screen.logical_pixels()[..LOGICAL_WIDTH * LOGICAL_HEIGHT];
        let (mut width, mut height) = (LOGICAL_WIDTH, LOGICAL_HEIGHT);
        let mut pixels = logical.to_vec();
        if let (Some(gpu), Some(world)) = (gpu.as_mut(), screen.world()) {
            (width, height) = (LOGICAL_WIDTH * 2, LOGICAL_HEIGHT * 2);
            // As the window does: the logical picture first, the 3-D view over it.
            pixels = (0..width * height)
                .map(|at| logical[(at / width / 2) * LOGICAL_WIDTH + (at % width) / 2])
                .collect();
            let all = Rect {
                x: 0,
                y: 0,
                width,
                height,
            };
            gpu.render(logical, world, &mut pixels, width, all).unwrap();
        }
        if timed {
            println!(
                "{second:7.2} s: build {:6.1} ms, all {:6.1} ms",
                built.as_secs_f64() * 1000.0,
                start.elapsed().as_secs_f64() * 1000.0
            );
        }
        let Some(dir) = &shots else {
            continue;
        };
        let mut out = format!("P6\n{width} {height}\n255\n").into_bytes();
        for pixel in &pixels {
            out.extend([(pixel >> 16) as u8, (pixel >> 8) as u8, *pixel as u8]);
        }
        std::fs::write(dir.join(format!("fb-{index:03}.ppm")), out).unwrap();
    }
}
