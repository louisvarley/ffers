//! A ship in Modern's flight view: FFED3D's mesh replaces the ship's art, so no piece
//! of the classic drawing may be painted into the frame under it.
//!
//! Local-only: `FFE_WORLD_CACHE=<data.bin> cargo test -p ffe-rs --test ship_modern_view
//! -- --ignored`.
use ffe_rs::camera::{ViewMode, ViewState};
use ffe_rs::flight::{Flight, Mode};
use ffe_rs::model_viewer::ModelViewer;
use ffe_rs::screen::Screen;

fn cache() -> ffe_content::VerifiedCache {
    ffe_content::read(&std::fs::read(std::env::var_os("FFE_WORLD_CACHE").unwrap()).unwrap())
        .unwrap()
}

/// The Modern world frame of `ship` in the external view. The external camera does not
/// depend on the ship's statistics, so two ships differ only in their own drawing.
fn external_world(ship: u32) -> ffe_rs::modern3d::World {
    let cache = cache();
    let viewer = ModelViewer::new(&cache).unwrap();
    let mut screen = Screen::new(&cache).unwrap();
    screen.capture = true;
    let state = Flight {
        mode: Mode::Flight,
        system_flight: true,
        ship,
        position: [0.0; 3],
        axes: Some([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]),
        ..Flight::default()
    };
    let views = ViewState {
        mode: ViewMode::External,
        ..ViewState::default()
    };
    screen.draw(&state, views, Some(&viewer), true, "");
    screen.world().cloned().expect("Modern flight scene")
}

#[test]
#[ignore = "Local-only: needs the content cache (FFE_WORLD_CACHE)"]
fn a_ship_is_not_painted_classic_under_its_modern_art() {
    // The Imperial Courier and the Eagle: both replaced wholly by their FFED3D meshes.
    let courier = external_world(56);
    let eagle = external_world(20);
    let differing: Vec<usize> = courier
        .snapshot
        .iter()
        .zip(&eagle.snapshot)
        .enumerate()
        .filter(|(_, (a, b))| a != b)
        .map(|(at, _)| at)
        .take(8)
        .collect();
    assert!(
        differing.is_empty(),
        "classic ship drawing left in the frame at {differing:?}"
    );
    // Both hulls are set aside for their FFED3D replacement.
    for (name, world, ship) in [("courier", &courier, 56), ("eagle", &eagle, 20)] {
        assert!(
            world
                .batch_models
                .iter()
                .flatten()
                .any(|root| root.model == ship),
            "{name}: no batch for the hull"
        );
    }
}

/// The Saker at the new game's Hope pad: its FFED3D art's lowest point must rest on
/// the pad, not float above it, and never below it.
#[test]
#[ignore = "Local-only: needs the content cache (FFE_WORLD_CACHE) and FFED3D_DIR"]
fn the_starting_saker_sits_on_hope_pad() {
    let cache = cache();
    let viewer = ModelViewer::new(&cache).unwrap();
    let nav = ffe_rs::navigation::Navigator::new_game(&cache, 0).unwrap();
    let start = nav.new_game.unwrap();
    let index = nav.docked.unwrap();
    let port = &nav.bodies[index];
    let pad = nav.precise_pad_point(index, start.bay).unwrap();
    let unit = ffe_rs::original_flight::UNITS_PER_FLIGHT_UNIT;
    let mut screen = Screen::new(&cache).unwrap();
    screen.capture = true;
    let dir: std::path::PathBuf = std::env::var_os("FFED3D_DIR").unwrap().into();
    screen.set_ship_art(Some(ffe_rs::art_source::ArtSource::Folder(dir.clone())));
    let state = Flight {
        mode: Mode::Flight,
        system_flight: true,
        ship: start.ship,
        position: start.seat.map(|v| v as f64 / unit),
        axes: Some(port.orientation),
        gear: 0xffff,
        ..Flight::default()
    };
    let views = ViewState {
        mode: ViewMode::External,
        ..ViewState::default()
    };
    screen.draw(&state, views, Some(&viewer), true, "");
    let world = screen.world().cloned().expect("Modern flight scene");
    let root = world
        .batch_models
        .iter()
        .flatten()
        .find(|root| root.model == start.ship)
        .expect("the Saker's placement");
    let mut art = ffe_rs::ffed3d::Models::new(&dir);
    let [low, high] = art.bounds(start.ship).expect("the Saker's FFED3D art");
    let tris = art.tris(start.ship);
    let bottom = f64::from(
        (if tris.scale[1] < 0.0 { high[1] } else { low[1] }) * tris.scale[1] + tris.offset[1],
    ) * 10_000.0;
    let up: [f64; 3] = root.rows[1].map(f64::from);
    let up2: f64 = up.iter().map(|v| v * v).sum();
    let along = |p: [f64; 3]| (0..3).map(|k| p[k] * up[k]).sum::<f64>();
    // The drawn origin is the pad seat plus the art's lift onto the collision sphere.
    let scale = ffe_rs::screen::model_scale(&viewer).unwrap();
    let stats = viewer.ship_stats(start.ship);
    let camera = ffe_rs::camera::Camera::new(&state, &views, stats.as_ref(), scale);
    let seat = camera.point(state.position).map(|v| v * scale);
    let sphere = viewer.sphere_bottom(start.ship).unwrap();
    let expected: [f64; 3] = std::array::from_fn(|k| seat[k] + up[k] * (sphere - bottom) / up2);
    let origin: [f64; 3] = root.origin.map(f64::from);
    for k in 0..3 {
        assert!(
            (origin[k] - expected[k]).abs() < 1.0,
            "axis {k}: origin {:?} is not the anchored seat {:?}",
            origin,
            expected
        );
    }
    // And the art's lowest point is on the pad's plane.
    let pad = camera
        .point(pad.map(|v| v as f64 / unit))
        .map(|v| v * scale);
    let gap = along(origin) + bottom * up2 - along(pad);
    assert!(
        gap.abs() < 5.0,
        "the Saker's art is {gap} mm off Hope's pad"
    );
}
