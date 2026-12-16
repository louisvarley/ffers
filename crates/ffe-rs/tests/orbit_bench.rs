//! Local-only: what an orbital station costs in Modern, over a fixed approach to the nearest
//! orbiting station of the starting system, drawn as the window draws it (no readback).
//!
//! `cargo test --release -p ffe-rs --test orbit_bench -- --ignored --nocapture`
//!
//! Needs `.cache/ui11/data.bin`, `assets` and `ffed3d` in the repository folder. Takes
//! `FFE_BENCH_SIZE` and `FFE_BENCH_FRAMES` like `city_bench`.

use ffe_rs::camera::ViewState;
use ffe_rs::display::Rect;
use ffe_rs::flight::{Flight, Mode};
use ffe_rs::model_viewer::ModelViewer;
use ffe_rs::modern3d::Gpu3d;
use ffe_rs::navigation::{Kind, Navigator};
use ffe_rs::original_flight::UNITS_PER_FLIGHT_UNIT as UNIT;
use ffe_rs::screen::{Disc, Screen, SystemStation};
use std::time::{Duration, Instant};

fn size() -> [usize; 2] {
    std::env::var("FFE_BENCH_SIZE")
        .ok()
        .and_then(|text| {
            let (width, height) = text.split_once('x')?;
            Some([width.parse().ok()?, height.parse().ok()?])
        })
        .unwrap_or([1920, 1080])
}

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

/// Metres from the station at `share` of the path: in from 20 km to 400 m, then a slow turn.
fn distance(share: f64) -> (f64, f64) {
    if share < 0.6 {
        (20_000.0 - 19_600.0 * share / 0.6, 0.5)
    } else {
        (400.0, 0.5 + 3.0 * (share - 0.6) / 0.4)
    }
}

#[test]
#[ignore = "Local-only: needs the content cache, assets and ffed3d"]
fn a_flight_into_an_orbital_station() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let content = std::sync::Arc::new(
        ffe_content::read(&std::fs::read(root.join(".cache/ui11/data.bin")).unwrap()).unwrap(),
    );
    let viewer = ModelViewer::new(&content).unwrap();
    let nav = Navigator::new_game(&content, 0).unwrap();
    for (index, body) in nav.bodies.iter().enumerate() {
        println!(
            "body {index}: {:?} model {} surface {} parent {:?}",
            body.kind,
            body.model,
            body.parent_frame.is_some(),
            body.parent
        );
    }
    // `FFE_BENCH_STATION=1` (or 2) takes the second (third) orbital station of the system.
    let skip = std::env::var("FFE_BENCH_STATION")
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or(0);
    let index = nav
        .bodies
        .iter()
        .enumerate()
        .filter(|(_, b)| b.kind == Kind::Station && b.parent_frame.is_none())
        .nth(skip)
        .expect("an orbital station in the starting system")
        .0;
    let port = nav.bodies[index].clone();
    let planet = nav.bodies[port.parent.expect("a parent")].clone();
    let star = nav
        .bodies
        .iter()
        .find(|b| b.kind == Kind::Star)
        .unwrap()
        .clone();
    println!(
        "station model {} seed {:x} bays {}",
        port.model, port.seed, port.bays
    );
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
    screen.stations = vec![SystemStation {
        surface: None,
        model: port.model,
        centre: port.position.map(|v| v as f64 / UNIT),
        orientation: port.orientation,
        speed: port.spin,
        door: nav.door(index),
        tics: ffe_core::model_animation::START_TICS,
        seed: port.seed,
    }];
    let mut gpu = Gpu3d::new();
    gpu.set_time(Some(0.0));
    gpu.set_art_source(art);
    assert!(gpu.set_ffed3d_dir(&root.join("ffed3d")), "ffed3d art");
    assert!(gpu.available());
    println!("{} at {}x{}", gpu.describe(), size()[0], size()[1]);

    let port_at: [f64; 3] = port.position.map(|v| v as f64 / UNIT);
    let planet_at: [f64; 3] = planet.position.map(|v| v as f64 / UNIT);
    let up = unit(std::array::from_fn(|k| port_at[k] - planet_at[k]));
    let east = unit(cross(up, [0.0, 0.0, 1.0]));
    let north = cross(east, up);
    // The sun a little off the line from the planet, so the station is half lit.
    let sun: [f64; 3] = unit(std::array::from_fn(|k| {
        east[k] * 0.8 + up[k] * 0.4 - north[k] * 0.2
    }));
    screen.sun = Some(sun);
    screen.discs = [&planet, &star]
        .map(|body| Disc {
            system_type: Some(body.system_type),
            polluted: body.polluted,
            centre: if body.kind == Kind::Star {
                std::array::from_fn(|k| port_at[k] + sun[k] * 1.0e10)
            } else {
                planet_at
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
    let metres = |v: f64| v * 1000.0 / UNIT;
    // `FFE_BENCH_DOCK=1`: along the docking slot's axis from 3 km out, in through the door.
    let dock = std::env::var_os("FFE_BENCH_DOCK").is_some();
    let slot = nav.port(index).expect("the station's port");
    let slot_up = port.orientation[1];
    let view = move |share: f64| {
        if dock {
            let along =
                slot.front + 3_000_000.0 - (slot.front + 3_000_000.0 - 0.1 * slot.front) * share;
            let position = slot.point(along).map(|v| v as f64 / UNIT);
            let forward = slot.axis.map(|v| -v);
            let right = unit(cross(slot_up, forward));
            return Flight {
                mode: Mode::Flight,
                system_flight: true,
                ship,
                position,
                axes: Some([right, cross(forward, right), forward]),
                ..Flight::default()
            };
        }
        let (range, bearing) = distance(share);
        let (s, c) = bearing.sin_cos();
        let side: [f64; 3] = std::array::from_fn(|k| east[k] * s + north[k] * c);
        let position: [f64; 3] = std::array::from_fn(|k| {
            port_at[k] + side[k] * metres(range) + up[k] * metres(range * 0.15)
        });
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
    let frame = |screen: &mut Screen, gpu: &mut Gpu3d, state: &Flight| -> [Duration; 4] {
        let started = Instant::now();
        screen.draw(state, ViewState::default(), Some(&viewer), false, "");
        let draw = started.elapsed();
        let [build, encode, wait] = gpu
            .draw_unread(screen.world().unwrap(), size()[0], size()[1])
            .unwrap();
        [draw, build, encode, wait]
    };
    // `FFE_BENCH_LIFT=1`: the docking cage as the game draws it, the station and its world
    // behind it, with the station's live screens.
    let lift = std::env::var_os("FFE_BENCH_LIFT").is_some();
    if lift {
        use ffe_rs::enhancements::station_interiors::Channel;
        screen.station_interiors = true;
        let channel = Channel::tune(&nav, &content, index, [0, 0], None, Vec::new()).unwrap();
        screen.station_channel = Some(channel);
        screen.station_tunnel = Some(ffe_rs::screen::StationTunnel {
            centre: port.position.map(|v| v as f64 / UNIT),
            shut: 0.0,
            arriving: std::env::var_os("FFE_BENCH_LEAVING").is_none(),
        });
        screen.lift = Some(ffe_rs::screen::LiftView {
            objects: ffe_core::lift::objects(
                std::env::var("FFE_BENCH_STATE")
                    .ok()
                    .and_then(|v| u8::from_str_radix(&v, 16).ok())
                    .unwrap_or(ffe_core::traffic::state::DOCKED),
                0,
            )
            .unwrap(),
            seed: port.seed,
            starport: false,
            world: true,
            tics: ffe_core::model_animation::START_TICS,
        });
    }
    let start = view(0.0);
    for _ in 0..60 {
        frame(&mut screen, &mut gpu, &start);
        std::thread::sleep(Duration::from_millis(15));
    }
    let mut times: [Vec<Duration>; 5] = Default::default();
    for step in 0..frames() {
        let state = view(step as f64 / (frames() - 1) as f64);
        if let Some(lift) = screen.lift.as_mut() {
            lift.tics += 1657;
        }
        let parts = frame(&mut screen, &mut gpu, &state);
        for (list, part) in times.iter_mut().zip(parts) {
            list.push(part);
        }
        times[4].push(parts.iter().sum());
        if parts.iter().sum::<Duration>() > Duration::from_millis(40) {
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
        let third = list.len() / 3;
        println!(
            "{:>12}  first third (far): {}",
            "",
            milliseconds(list[..third].to_vec())
        );
        println!(
            "{:>12}  last third (near): {}",
            "",
            milliseconds(list[list.len() - third..].to_vec())
        );
    }
    if let Some(dir) = std::env::var_os("FFE_SHOT_DIR").map(std::path::PathBuf::from) {
        let mut pixels = vec![0u32; size()[0] * size()[1]];
        let rect = Rect {
            x: 0,
            y: 0,
            width: size()[0],
            height: size()[1],
        };
        for (name, share) in [("far", 0.05), ("mid", 0.8), ("near", 0.97)] {
            let state = view(share);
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
            std::fs::write(dir.join(format!("orbit_{name}.ppm")), ppm).unwrap();
        }
    }
}
