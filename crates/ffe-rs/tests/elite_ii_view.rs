//! The Frontier: Elite II intro through the model engine.
//!
//! Local only, with the player's own copies:
//! `FFE_WORLD_CACHE=<data.bin> FFE_ELITE_II=<folder or frontier-intro.bin> FFE_SHOT_DIR=<dir>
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
    // The folder, or the `frontier-intro.bin` made from it.
    let source = std::path::PathBuf::from(std::env::var_os("FFE_ELITE_II").unwrap());
    let intro = if source.is_file() {
        fe2_intro::unpack(&std::fs::read(&source).unwrap()).unwrap()
    } else {
        fe2_intro::load(&source).unwrap()
    };
    let viewer =
        ModelViewer::elite_ii(&cache, &intro, std::env::var_os("FFE_MODERN").is_some()).unwrap();
    let mut screen = Screen::new(&cache).unwrap();
    screen.enable_streamed_terrain(cache.clone());
    let mut player = EliteIi::new(
        &cache,
        intro.clone(),
        std::env::var_os("FFE_MODERN").is_some(),
    )
    .unwrap();
    let mut gpu = std::env::var_os("FFE_MODERN").map(|_| Gpu3d::new());
    if let (Some(gpu), Some(art)) = (gpu.as_mut(), std::env::var_os("FFED3D_DIR")) {
        assert!(gpu.set_ffed3d_dir(art.as_ref()), "FFED3D_DIR has no art");
    }
    screen.capture = gpu.is_some();
    let shots = std::env::var_os("FFE_SHOT_DIR").map(std::path::PathBuf::from);
    let seconds_of = |name: &str, default: f64| -> f64 {
        std::env::var(name)
            .ok()
            .and_then(|text| text.parse().ok())
            .unwrap_or(default)
    };
    // `FFE_INTRO_STEP`, `FFE_INTRO_FROM` and `FFE_INTRO_TO` pick the sample times (seconds).
    let step = (fe2_intro::UNITS_PER_SECOND * seconds_of("FFE_INTRO_STEP", 2.0)) as u32;
    let first = (fe2_intro::UNITS_PER_SECOND * seconds_of("FFE_INTRO_FROM", 0.0)) as u32;
    let last = (fe2_intro::UNITS_PER_SECOND * seconds_of("FFE_INTRO_TO", 1.0e6)) as u32;
    let scale = seconds_of("FFE_SCALE", 2.0) as usize;
    // The game cuts the streamed ground to the width of its window.
    screen.terrain_view_width = LOGICAL_WIDTH * scale;
    let mut errors = std::collections::BTreeMap::new();
    for (index, time) in (first..fe2_intro::length().min(last))
        .step_by(step as usize)
        .enumerate()
    {
        let moment = intro.at(time);
        match viewer.render_elite_ii(&moment, moment.light.map(f64::from), [0, 0]) {
            Ok((frame, ..)) => {
                if std::env::var_os("FFE_DUMP").is_some() {
                    use std::collections::BTreeMap;
                    let mut kinds: BTreeMap<(i64, &str), usize> = BTreeMap::new();
                    for (at, shape) in frame.shapes.iter().enumerate() {
                        let owner = frame.shape_owners.get(at).copied().unwrap_or(0);
                        let model = owner
                            .checked_sub(1)
                            .and_then(|child| frame.render_children.get(child))
                            .map_or(-1, |child| i64::from(child.model));
                        let name = match shape {
                            ffe_rs::model_viewer::Shape::Line(..) => "line",
                            ffe_rs::model_viewer::Shape::Point(..) => "point",
                            ffe_rs::model_viewer::Shape::Spans(..) => "spans",
                            ffe_rs::model_viewer::Shape::Glow(..) => "glow",
                            ffe_rs::model_viewer::Shape::Label(..) => "label",
                            ffe_rs::model_viewer::Shape::Fill(..) => "fill",
                            ffe_rs::model_viewer::Shape::Flat(..) => "flat",
                            ffe_rs::model_viewer::Shape::Polygon(..) => "poly",
                            _ => "other",
                        };
                        *kinds.entry((model, name)).or_default() += 1;
                    }
                    if std::env::var_os("FFE_DUMP_SOLIDS").is_some() {
                        type Extent = ([i32; 3], [i32; 3], [u64; 4]);
                        let mut boxes: BTreeMap<i64, Extent> = BTreeMap::new();
                        for (at, solid) in frame.solids.iter().enumerate() {
                            let Some(solid) = solid else { continue };
                            let owner = frame.shape_owners.get(at).copied().unwrap_or(0);
                            let model = owner
                                .checked_sub(1)
                                .and_then(|child| frame.render_children.get(child))
                                .map_or(-1, |child| i64::from(child.model));
                            let entry = boxes.entry(model).or_insert((
                                [i32::MAX; 3],
                                [i32::MIN; 3],
                                [0; 4],
                            ));
                            for v in &solid.views {
                                for k in 0..3 {
                                    entry.0[k] = entry.0[k].min(v[k]);
                                    entry.1[k] = entry.1[k].max(v[k]);
                                }
                            }
                            for k in 0..3 {
                                entry.2[k] += u64::from(solid.rgb[k]);
                            }
                            entry.2[3] += 1;
                        }
                        if let Some(ground) = frame
                            .render_children
                            .iter()
                            .find(|c| c.model == ffe_rs::model_viewer::ELITE_II_GROUND)
                        {
                            let rows: Vec<[f64; 3]> = (0..3)
                                .map(|r| {
                                    let row: [f64; 3] = std::array::from_fn(|k| {
                                        f64::from(ground.matrix[3 * r + k])
                                    });
                                    let len = row.iter().map(|v| v * v).sum::<f64>().sqrt();
                                    row.map(|v| v / len)
                                })
                                .collect();
                            let origin = ground.position.map(f64::from);
                            for (at, solid) in frame.solids.iter().enumerate() {
                                let Some(solid) = solid else { continue };
                                let owner = frame.shape_owners.get(at).copied().unwrap_or(0);
                                let model = owner
                                    .checked_sub(1)
                                    .and_then(|child| frame.render_children.get(child))
                                    .map_or(-1, |child| i64::from(child.model));
                                if matches!(model, 1092 | 1098 | 1099 | 367 | 312) {
                                    let local: Vec<[i64; 3]> = solid
                                        .views
                                        .iter()
                                        .map(|v| {
                                            std::array::from_fn(|r| {
                                                (0..3)
                                                    .map(|k| {
                                                        rows[r][k] * (f64::from(v[k]) - origin[k])
                                                    })
                                                    .sum::<f64>()
                                                    as i64
                                            })
                                        })
                                        .collect();
                                    println!(
                                        "FACE {index} m={model} rgb={:?} {local:?}",
                                        solid.rgb
                                    );
                                }
                            }
                        }
                        for (model, (low, high, sum)) in boxes {
                            println!(
                                "SOLIDS {index} model={model} n={} rgb=[{},{},{}] min={low:?} max={high:?}",
                                sum[3], sum[0] / sum[3], sum[1] / sum[3], sum[2] / sum[3]
                            );
                        }
                    }
                    if let Some(want) = std::env::var("FFE_DUMP_MODEL")
                        .ok()
                        .and_then(|v| v.parse::<i64>().ok())
                    {
                        for (at, shape) in frame.shapes.iter().enumerate() {
                            let owner = frame.shape_owners.get(at).copied().unwrap_or(0);
                            let model = owner
                                .checked_sub(1)
                                .and_then(|child| frame.render_children.get(child))
                                .map_or(-1, |child| i64::from(child.model));
                            if model == want {
                                let solid = frame.solids.get(at).and_then(Option::as_ref);
                                println!(
                                    "SHAPE {index} {model} {shape:?} solid={:?}",
                                    solid.map(|s| (&s.views, s.rgb, s.path, s.flame.is_some()))
                                );
                            }
                        }
                    }
                    println!(
                        "DUMP {index} t={:.1}s scene={} phase={} m={:?} {:?}",
                        f64::from(time) / fe2_intro::UNITS_PER_SECOND,
                        moment.scene.model,
                        moment.phase,
                        moment.scene.matrix,
                        kinds
                    );
                }
                if let Some(error) = frame.children_error {
                    errors.entry(error).or_insert(index);
                }
            }
            Err(error) => {
                errors.entry(error).or_insert(index);
                continue;
            }
        }
        let started = std::time::Instant::now();
        screen.draw_elite_ii(&mut player, time).unwrap();
        let drawn = started.elapsed();
        let Some(dir) = &shots else {
            continue;
        };
        let logical = &screen.logical_pixels()[..LOGICAL_WIDTH * LOGICAL_HEIGHT];
        let (mut width, mut height) = (LOGICAL_WIDTH, LOGICAL_HEIGHT);
        let mut pixels = logical.to_vec();
        if let (Some(gpu), Some(world)) = (gpu.as_mut(), screen.world()) {
            (width, height) = (LOGICAL_WIDTH * scale, LOGICAL_HEIGHT * scale);
            pixels = vec![0; width * height];
            let started = std::time::Instant::now();
            let all = Rect {
                x: 0,
                y: 0,
                width,
                height,
            };
            gpu.render(logical, world, &mut pixels, width, all).unwrap();
            println!(
                "sample {index} t={time} draw={drawn:?} gpu={:?}",
                started.elapsed()
            );
        }
        if index % seconds_of("FFE_SHOT_EVERY", 1.0) as usize != 0 {
            continue;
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
