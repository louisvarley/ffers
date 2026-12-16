//! Local-only: the player's shots drawn by the Modern engine, from the front view and the
//! external one, hitting a pirate and missing.
//!
//! `FFE_WORLD_CACHE=<data.bin> FFE_SHOT_DIR=<dir> cargo test -p ffe-rs --test
//! laser_modern_view -- --ignored --nocapture`; `FFED3D_DIR` gives it the art.

use ffe_core::npc::Role;
use ffe_rs::camera::{ViewMode, ViewState};
use ffe_rs::combat;
use ffe_rs::display::Rect;
use ffe_rs::flight::{Flight, Mode};
use ffe_rs::indexed::{LOGICAL_HEIGHT, LOGICAL_WIDTH};
use ffe_rs::model_viewer::ModelViewer;
use ffe_rs::modern3d::Gpu3d;
use ffe_rs::navigation::{Navigator, NEW_GAME_SHIP};
use ffe_rs::screen::{Screen, SystemShip};

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn normalise(v: [f64; 3]) -> [f64; 3] {
    let length = v.iter().map(|x| x * x).sum::<f64>().sqrt();
    v.map(|x| x / length)
}

fn look_at(from: [f64; 3], to: [f64; 3]) -> [[f64; 3]; 3] {
    let forward = normalise(std::array::from_fn(|i| to[i] - from[i]));
    let right = normalise(cross([0.0, 1.0, 0.0], forward));
    [right, cross(forward, right), forward]
}

#[test]
#[ignore = "Local-only: needs the content cache (FFE_WORLD_CACHE)"]
fn the_players_shots_in_modern() {
    let cache =
        ffe_content::read(&std::fs::read(std::env::var_os("FFE_WORLD_CACHE").unwrap()).unwrap())
            .unwrap();
    let mut nav = Navigator::new_game(&cache, 1).unwrap();
    let launch = nav.station().map_or([0; 3], |(_, at)| at);
    assert!(nav.respawn_traffic(&cache, launch, [0.0, 0.0, 1.0]));
    let viewer = ModelViewer::new(&cache).unwrap();
    let mut screen = Screen::new(&cache).unwrap();
    let mut gpu = Gpu3d::new();
    if let Some(art) = std::env::var_os("FFED3D_DIR") {
        assert!(gpu.set_ffed3d_dir(art.as_ref()), "FFED3D_DIR has no art");
    }
    screen.capture = true;
    let unit = ffe_rs::original_flight::UNITS_PER_FLIGHT_UNIT;
    let index = nav
        .ships
        .iter()
        .position(|ship| ship.role == Role::Pirate)
        .expect("the new game spawned no pirate");
    let target = nav.ships[index].position;
    let distance = 200_000_i64;
    let from = [target[0], target[1], target[2] - distance].map(|v| v as f64 / unit);
    let mut state = Flight {
        mode: Mode::Flight,
        position: from,
        velocity: [0.0; 3],
        system_flight: true,
        ship: NEW_GAME_SHIP,
        ..Flight::default()
    };
    state.axes = Some(look_at(from, target.map(|v| v as f64 / unit)));
    screen.lasers = combat::Combat::new_game().lasers;
    screen.ships = nav
        .ships
        .iter()
        .map(|ship| SystemShip {
            model: ship.model,
            centre: ship.position.map(|v| v as f64 / unit),
            axes: ship.axes(),
            flash: false,
            dead: !ship.alive(),
        })
        .collect();
    let stats = viewer.ship_stats(state.ship);
    let dir = std::env::var_os("FFE_SHOT_DIR").map(std::path::PathBuf::from);
    for ((name, mode, hit), sight) in [
        ("front-hit", ViewMode::Front, true),
        ("rear-miss", ViewMode::Rear, false),
        ("top-miss", ViewMode::TopTurret, false),
        ("front-miss", ViewMode::Front, false),
        ("external-hit", ViewMode::External, true),
    ]
    .into_iter()
    .flat_map(|view| [(view, true), (view, false)])
    {
        screen.fixed_laser = sight;
        let name = format!("{name}-{}", if sight { "sight" } else { "gun" });
        let views = ViewState {
            mode,
            ..ViewState::default()
        };
        let mut beam = combat::beam(&state, stats.as_ref(), views.mode, [0, 0]);
        beam.length = if hit {
            combat::hit_length(distance as f64)
        } else {
            combat::MISS_LENGTH
        };
        screen.beam = Some(beam);
        screen.draw(&state, views, Some(&viewer), true, "");
        let logical = &screen.logical_pixels()[..LOGICAL_WIDTH * LOGICAL_HEIGHT];
        let (width, height) = (LOGICAL_WIDTH * 2, LOGICAL_HEIGHT * 2);
        let mut pixels: Vec<u32> = (0..width * height)
            .map(|at| logical[(at / width / 2) * LOGICAL_WIDTH + (at % width) / 2])
            .collect();
        let all = Rect {
            x: 0,
            y: 0,
            width,
            height,
        };
        gpu.render(logical, screen.world().unwrap(), &mut pixels, width, all)
            .unwrap();
        if let Some(dir) = &dir {
            let mut out = format!("P6\n{width} {height}\n255\n").into_bytes();
            for pixel in &pixels {
                out.extend([(pixel >> 16) as u8, (pixel >> 8) as u8, *pixel as u8]);
            }
            std::fs::write(dir.join(format!("laser-{name}.ppm")), out).unwrap();
        }
    }
}
