//! Local-only: what a Modern city costs, over a fixed approach to Hope's
//! starport, drawn as the window draws it (no readback).
//!
//! `cargo test --release -p ffe-rs --test city_bench -- --ignored --nocapture`
//!
//! Needs `.cache/ui11/data.bin`, `assets` and `ffed3d` in the repository folder.
//! `FFE_SHOT_DIR=<dir>` also writes pictures from points on the path, and
//! `FFE_NIGHT=1` flies it after dark.

use ffe_rs::camera::ViewState;
use ffe_rs::display::Rect;
use ffe_rs::flight::{Flight, Mode};
use ffe_rs::model_viewer::ModelViewer;
use ffe_rs::modern3d::Gpu3d;
use ffe_rs::navigation::{Kind, Navigator};
use ffe_rs::original_flight::UNITS_PER_FLIGHT_UNIT as UNIT;
use ffe_rs::screen::{Disc, Screen, SurfacePort, SystemStation};
use std::time::{Duration, Instant};

/// The picture's size: 1920x1080, or `FFE_BENCH_SIZE=3840x2160` and so on.
fn size() -> [usize; 2] {
    std::env::var("FFE_BENCH_SIZE")
        .ok()
        .and_then(|text| {
            let (width, height) = text.split_once('x')?;
            Some([width.parse().ok()?, height.parse().ok()?])
        })
        .unwrap_or([1920, 1080])
}
/// How many frames the approach takes: 360, or `FFE_BENCH_FRAMES` (more frames fly the same path
/// slower, which gives the town's background work time to finish).
fn frames() -> usize {
    std::env::var("FFE_BENCH_FRAMES")
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or(360)
}

fn unit(v: [f64; 3]) -> [f64; 3] {
    let length = v.iter().map(|x| x * x).sum::<f64>().sqrt().max(1e-12);
    v.map(|x| x / length)
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|k| a[(k + 1) % 3] * b[(k + 2) % 3] - a[(k + 2) % 3] * b[(k + 1) % 3])
}

/// Metres back from the port, metres up and bearing at `share` of the path: an
/// approach from 6 km, then a low turn round the town.
fn path(share: f64) -> (f64, f64, f64) {
    if share < 0.55 {
        let in_ = share / 0.55;
        (6_000.0 - 5_100.0 * in_, 1_400.0 - 1_230.0 * in_, 0.6)
    } else {
        let round = (share - 0.55) / 0.45;
        (
            900.0 + 300.0 * round,
            170.0 - 60.0 * round,
            0.6 + 4.0 * round,
        )
    }
}

fn milliseconds(mut times: Vec<Duration>) -> String {
    times.sort();
    let at = |share: f64| times[((times.len() - 1) as f64 * share) as usize].as_secs_f64() * 1e3;
    format!(
        "median {:6.1}  99th {:6.1}  worst {:6.1}",
        at(0.5),
        at(0.99),
        at(1.0)
    )
}

#[test]
#[ignore = "Local-only: needs the content cache, assets and ffed3d"]
fn a_flight_into_hopes_city() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let shots = std::env::var_os("FFE_SHOT_DIR").map(std::path::PathBuf::from);
    let content = std::sync::Arc::new(
        ffe_content::read(&std::fs::read(root.join(".cache/ui11/data.bin")).unwrap()).unwrap(),
    );
    let viewer = ModelViewer::new(&content).unwrap();
    let mut nav = Navigator::new_game(&content, 0).unwrap();
    let docked = nav.docked.unwrap();
    let port = nav.bodies[docked].clone();
    let planet = nav.bodies[port.parent.unwrap()].clone();
    let star = nav
        .bodies
        .iter()
        .find(|b| b.kind == Kind::Star)
        .unwrap()
        .clone();
    let art = ffe_rs::art_source::ArtSource::Folder(root.join("assets"));
    let _ = ffe_rs::modern_props::install(&art);
    let mut screen = Screen::new(&content).unwrap();
    screen.capture = true;
    screen.city_models = ffe_rs::modern_city::CityModels::load(&art).map(std::sync::Arc::new);
    screen.enable_streamed_terrain(content.clone());
    screen.set_terrain_bodies(
        nav.current_system_code(),
        &nav.bodies,
        ffe_core::surface::DEFAULT_DETAIL,
    );
    screen.set_terrain_approach(Some(&nav));
    let station = SystemStation {
        surface: Some(SurfacePort {
            pads: std::array::from_fn(|bay| {
                (bay as u16 <= port.bays)
                    .then(|| nav.precise_pad_point(docked, bay as u16))
                    .flatten()
            }),
        }),
        model: port.model,
        centre: port.position.map(|v| v as f64 / UNIT),
        orientation: port.orientation,
        speed: port.spin,
        door: nav.door(docked),
        tics: ffe_core::model_animation::START_TICS,
        seed: port.seed,
    };
    screen.stations = vec![station];
    let mut gpu = Gpu3d::new();
    // A fixed animation time, so two runs of the same path can be compared byte for byte.
    gpu.set_time(Some(0.0));
    gpu.set_art_source(art);
    assert!(gpu.set_ffed3d_dir(&root.join("ffed3d")), "ffed3d art");
    assert!(gpu.available());
    println!("{} at {}x{}", gpu.describe(), size()[0], size()[1]);

    let up = unit(std::array::from_fn(|k| {
        (port.position[k] - planet.position[k]) as f64
    }));
    let east = unit(cross(up, unit(port.orientation[2])));
    let north = cross(east, up);
    let metres = |v: f64| v * 1000.0 / UNIT;
    let port_at: [f64; 3] = port.position.map(|v| v as f64 / UNIT);
    let elevation: f64 = if std::env::var_os("FFE_NIGHT").is_some() {
        -0.4
    } else {
        0.6
    };
    let sun: [f64; 3] = unit(std::array::from_fn(|k| {
        let level = unit(std::array::from_fn(|i| east[i] + north[i]));
        up[k] * elevation.sin() + level[k] * elevation.cos()
    }));
    screen.sun = Some(sun);
    screen.discs = [&planet, &star]
        .map(|body| Disc {
            system_type: Some(body.system_type),
            polluted: body.polluted,
            centre: if body.kind == Kind::Star {
                std::array::from_fn(|k| port_at[k] + sun[k] * 1.0e10)
            } else {
                body.position.map(|v| v as f64 / UNIT)
            },
            radius: body.inner_radius as f64 / UNIT,
            light: if body.kind == Kind::Star {
                [0.0; 3]
            } else {
                sun.map(|v| -v)
            },
            colours: if body.kind == Kind::Star {
                (17, 17)
            } else {
                (12, 4)
            },
            star: body.kind == Kind::Star,
            temperature: u16::try_from(body.temperature).ok(),
            model: Some((body.model, body.seed)),
            orientation: body.orientation,
        })
        .to_vec();

    let ship = nav.new_game.unwrap().ship;
    let view = move |share: f64| {
        let (back, high, bearing) = path(share);
        let (s, c) = bearing.sin_cos();
        let side: [f64; 3] = std::array::from_fn(|k| east[k] * s + north[k] * c);
        let position: [f64; 3] =
            std::array::from_fn(|k| port_at[k] - side[k] * metres(back) + up[k] * metres(high));
        let forward = unit(std::array::from_fn(|k| port_at[k] - position[k]));
        let right = unit(cross(up, forward));
        Flight {
            mode: Mode::Flight,
            system_flight: true,
            ship,
            position,
            axes: Some([right, cross(forward, right), forward]),
            ..Flight::default()
        }
    };
    let start = view(0.0);
    screen.port_site = nav.ground_climate(start.position).map(|climate| {
        let character = nav.character();
        ffe_rs::screen::PortSite {
            allegiance: 0,
            band: nav.population_band(),
            character,
            tier: character.tier(),
            climate,
        }
    });
    let frame = |screen: &mut Screen, gpu: &mut Gpu3d, state: &Flight| -> [Duration; 4] {
        let started = Instant::now();
        screen.draw(state, ViewState::default(), Some(&viewer), false, "");
        let draw = started.elapsed();
        let [build, encode, wait] = gpu
            .draw_unread(screen.world().unwrap(), size()[0], size()[1])
            .unwrap();
        [draw, build, encode, wait]
    };

    // The ground and the port, without the settlements, so that what follows is
    // the city's own first appearance.
    for _ in 0..90 {
        frame(&mut screen, &mut gpu, &start);
        std::thread::sleep(Duration::from_millis(15));
    }
    let planned = Instant::now();
    loop {
        screen.scenery = nav.scenery(
            &content,
            Some(&viewer),
            start.position,
            screen.surface_detail,
        );
        if !nav.scenery_pending() {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    println!("settlements planned in {:?}", planned.elapsed());
    // The game's own frames go on while art is fetched; show what each costs.
    let mut arriving = Vec::new();
    for _ in 0..30 {
        let times = frame(&mut screen, &mut gpu, &start);
        if times.iter().sum::<Duration>() > Duration::from_millis(60) {
            println!(
                "  slow: arriving {} draw, build, encode, wait {times:.1?}",
                arriving.len()
            );
        }
        arriving.push(times.iter().sum::<Duration>());
        std::thread::sleep(Duration::from_millis(15));
    }
    println!(
        "city appears: first frame {:.1} ms, worst of 30 {:.1} ms",
        arriving[0].as_secs_f64() * 1e3,
        arriving.iter().max().unwrap().as_secs_f64() * 1e3
    );

    let mut times: [Vec<Duration>; 5] = Default::default();
    for step in 0..frames() {
        let state = view(step as f64 / (frames() - 1) as f64);
        screen.scenery = nav.scenery(
            &content,
            Some(&viewer),
            state.position,
            screen.surface_detail,
        );
        // FFE_NO_CITY=1 flies the same path without the settlements, to tell
        // the city's cost from the rest of the frame's.
        if std::env::var_os("FFE_NO_CITY").is_some() {
            screen.scenery.clear();
        }
        let parts = frame(&mut screen, &mut gpu, &state);
        for (list, part) in times.iter_mut().zip(parts) {
            list.push(part);
        }
        times[4].push(parts.iter().sum());
        if parts.iter().sum::<Duration>() > Duration::from_millis(60) {
            println!("  slow: step {step} draw, build, encode, wait {parts:.1?}");
        }
    }
    for (name, list) in [
        "game draw",
        "scene build",
        "encode",
        "GPU wait",
        "whole frame",
    ]
    .iter()
    .zip(times)
    {
        println!("{name:>12}: {}", milliseconds(list.clone()));
        // The settled city: the last 120 frames, after the arrival's one-off work.
        let tail = list[list.len().saturating_sub(120)..].to_vec();
        println!("{:>12}  last 120: {}", "", milliseconds(tail));
    }

    let world = screen.world().unwrap();
    let meshes: Vec<_> = world
        .city_geometry
        .iter()
        .flat_map(|(_, meshes)| meshes)
        .collect();
    let mut shared = std::collections::HashMap::new();
    for mesh in &meshes {
        shared.insert(
            std::sync::Arc::as_ptr(&mesh.mesh) as usize,
            mesh.mesh.vertices.len(),
        );
    }
    println!(
        "last frame: {} city instances, {} triangles drawn, {} distinct meshes holding {} vertices",
        meshes.len(),
        meshes
            .iter()
            .map(|m| m.mesh.vertices.len() / 3)
            .sum::<usize>(),
        shared.len(),
        shared.values().sum::<usize>()
    );

    // The heaviest meshes: vertices, how many instances use each, whether indexed.
    let mut heavy: std::collections::HashMap<usize, (usize, usize, bool, u32)> =
        std::collections::HashMap::new();
    for mesh in &meshes {
        let entry = heavy
            .entry(std::sync::Arc::as_ptr(&mesh.mesh) as usize)
            .or_insert((
                mesh.mesh.vertices.len(),
                0,
                mesh.indices.is_some(),
                mesh.map,
            ));
        entry.1 += 1;
    }
    let mut heavy: Vec<_> = heavy.into_values().collect();
    heavy.sort_by_key(|(vertices, uses, ..)| std::cmp::Reverse(vertices * uses));
    for (vertices, uses, indexed, map) in heavy.iter().take(12) {
        println!(
            "  heavy mesh: {vertices} vertices x {uses} instances, indexed {indexed}, map {map}"
        );
    }

    if let Some(dir) = shots {
        let mut pixels = vec![0u32; size()[0] * size()[1]];
        let rect = Rect {
            x: 0,
            y: 0,
            width: size()[0],
            height: size()[1],
        };
        // The first pad seen from a low standing point beside it (`pad.ppm`).
        let pad_point: [f64; 3] = nav
            .precise_pad_point(docked, 1)
            .map(|p| p.map(|v| v as f64 / UNIT))
            .unwrap_or(port_at);
        let pad_view = {
            let position: [f64; 3] = std::array::from_fn(|k| {
                pad_point[k] + east[k] * metres(30.0) + up[k] * metres(4.0)
            });
            let forward = unit(std::array::from_fn(|k| pad_point[k] - position[k]));
            let right = unit(cross(up, forward));
            Flight {
                mode: Mode::Flight,
                system_flight: true,
                ship,
                position,
                axes: Some([right, cross(forward, right), forward]),
                ..Flight::default()
            }
        };
        for (name, state) in [
            ("far", view(0.1)),
            ("near", view(0.5)),
            ("low", view(0.8)),
            ("pad", pad_view),
        ] {
            screen.scenery = nav.scenery(
                &content,
                Some(&viewer),
                state.position,
                screen.surface_detail,
            );
            for _ in 0..40 {
                frame(&mut screen, &mut gpu, &state);
                std::thread::sleep(Duration::from_millis(15));
            }
            let logical = screen.logical_pixels()[..320 * 200].to_vec();
            gpu.render(
                &logical,
                screen.world().unwrap(),
                &mut pixels,
                size()[0],
                rect,
            )
            .unwrap();
            let mut ppm = format!("P6\n{} {}\n255\n", size()[0], size()[1]).into_bytes();
            for p in &pixels {
                ppm.extend([(p >> 16) as u8, (p >> 8) as u8, *p as u8]);
            }
            std::fs::write(dir.join(format!("{name}.ppm")), ppm).unwrap();
        }
    }
}
