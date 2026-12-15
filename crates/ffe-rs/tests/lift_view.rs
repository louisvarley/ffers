use ffe_rs::camera::ViewState;
use ffe_rs::flight::{Flight, Mode};
use ffe_rs::model_viewer::ModelViewer;
use ffe_rs::navigation::{Kind, Navigator};
use ffe_rs::original_flight::UNITS_PER_FLIGHT_UNIT as UNIT;
use ffe_rs::screen::{LiftView, Screen, SystemStation};

fn cache() -> ffe_content::VerifiedCache {
    ffe_content::read(&std::fs::read(std::env::var_os("FFE_WORLD_CACHE").unwrap()).unwrap())
        .unwrap()
}

/// Warmed, headless station rendering at 1080p, including the live adverts.
/// FFE_WORLD_CACHE supplies the original content and FFE_SHOT_DIR keeps the stills.
#[test]
#[ignore = "Local-only: needs original content and a GPU"]
fn modern_orbital_interior() {
    use ffe_rs::enhancements::station_interiors::Channel;
    use std::time::Instant;

    let cache = cache();
    let viewer = ModelViewer::new(&cache).unwrap();
    let nav = Navigator::new(&cache).unwrap();
    let mut screen = Screen::new(&cache).unwrap();
    screen.capture = true;
    screen.station_interiors = true;
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut gpu = ffe_rs::modern3d::Gpu3d::new();
    gpu.set_art_source(ffe_rs::art_source::ArtSource::Folder(root.join("assets")));
    assert!(gpu.set_ffed3d_dir(&root.join("ffed3d")));
    assert!(gpu.available());
    println!("{}", gpu.describe());

    let width = 1920;
    let height = 1080;
    // The docked cockpit view uses the flight draw path; Docked draws the service pages.
    let state = Flight {
        mode: Mode::Flight,
        ..Flight::default()
    };
    let ports: Vec<_> = nav
        .bodies
        .iter()
        .enumerate()
        .filter(|(_, body)| body.kind == Kind::Station && !matches!(body.model, 0x45 | 0x4f))
        .take(2)
        .collect();
    assert!(
        !ports.is_empty(),
        "starting system has no human orbital station"
    );
    for (index, port) in ports {
        let channel = Channel::tune(&nav, &cache, index, [0, 0], None, Vec::new()).unwrap();
        let style = channel.style();
        screen.station_channel = Some(channel);
        screen.lift = Some(LiftView {
            objects: ffe_core::lift::objects(ffe_core::traffic::state::DOCKED, 0).unwrap(),
            seed: port.seed,
            starport: false,
            world: false,
            tics: ffe_core::model_animation::START_TICS,
        });
        let mut times = Vec::new();
        for frame in 0..150 {
            screen.lift.as_mut().unwrap().tics += 1657;
            let start = Instant::now();
            screen.draw(&state, ViewState::default(), Some(&viewer), false, "");
            let world = screen.world().unwrap();
            if frame == 0 {
                assert!(world.facility_parts.values().any(|parts| matches!(
                    parts.geometry,
                    Some(ffe_rs::modern_station::Geometry::Interior { .. })
                )));
            }
            gpu.draw_unread(world, width, height).unwrap();
            if frame >= 30 {
                times.push(start.elapsed().as_secs_f64() * 1000.0);
            }
        }
        times.sort_by(f64::total_cmp);
        let within_budget = times.partition_point(|ms| *ms <= 1000.0 / 30.0);
        println!(
            "{} ({:?}, wear {}): median {:.1} ms, p95 {:.1} ms, worst {:.1} ms, {within_budget}/{} frames <= 33.3 ms",
            port.name,
            style.shape,
            style.wear,
            times[60],
            times[113],
            times[119],
            times.len(),
        );
        if let Some(dir) = std::env::var_os("FFE_SHOT_DIR") {
            let mut pixels = vec![0; width * height];
            gpu.render(
                &screen.logical_pixels()[..320 * 200],
                screen.world().unwrap(),
                &mut pixels,
                width,
                ffe_rs::display::Rect {
                    x: 0,
                    y: 0,
                    width,
                    height,
                },
            )
            .unwrap();
            let mut ppm = format!("P6\n{width} {height}\n255\n").into_bytes();
            for pixel in pixels {
                ppm.extend([(pixel >> 16) as u8, (pixel >> 8) as u8, pixel as u8]);
            }
            std::fs::write(
                std::path::Path::new(&dir).join(format!("station-{index}.ppm")),
                ppm,
            )
            .unwrap();
        }
    }
}

fn save(screen: &Screen, name: &str) {
    if let Some(dir) = std::env::var_os("FFE_SHOT_DIR") {
        let mut ppm = b"P6\n320 200\n255\n".to_vec();
        for p in screen.logical_pixels() {
            ppm.extend([(p >> 16) as u8, (p >> 8) as u8, *p as u8]);
        }
        std::fs::write(std::path::Path::new(&dir).join(name), ppm).unwrap();
    }
}

/// The launch stages draw a lift scene every frame, the docking stages draw one after the
/// touch; frames are kept when `FFE_SHOT_DIR` is set.
#[test]
#[ignore = "Local-only: needs the content cache (FFE_WORLD_CACHE)"]
fn the_lift_scenes_draw() {
    let cache = cache();
    let viewer = ModelViewer::new(&cache).unwrap();
    let mut nav = Navigator::new(&cache).unwrap();
    for model in [69, 72, 73, 74, 75, 76, 77, 78, 79, 80] {
        let found = viewer.find(model);
        nav.set_port_geometry(
            model,
            found.and_then(|m| m.front()),
            found.and_then(|m| m.radius()),
        );
    }
    let station = nav.docked.unwrap();
    let mut screen = Screen::new(&cache).unwrap();
    screen.system = nav.system_name().to_owned();
    let state = Flight {
        ship: 20,
        ..Flight::default()
    };
    // Launching: the lift over the world seen from the slot, facing out.
    let slot = nav.port(station).unwrap();
    nav.begin_launch().unwrap();
    let mut last = 0;
    let mut frames = 0;
    let mut drawn_stages = std::collections::BTreeSet::new();
    while nav.sequence.is_some() && frames < 3000 {
        let events = nav.tick_traffic(994, 0.02);
        frames += 1;
        let Some((objects, launching)) = nav.lift_scene() else {
            continue;
        };
        assert!(launching);
        let stage = nav.sequence.unwrap().stages.state;
        drawn_stages.insert(stage);
        if stage != last || frames % 120 == 0 {
            last = stage;
            let mut inside = state.clone();
            inside.mode = Mode::Flight;
            inside.system_flight = true;
            inside.position = nav
                .launch_seat(station)
                .map(|v| v.map(|v| v as f64 / UNIT))
                .unwrap_or_else(|| slot.point(slot.front * 0.9).map(|v| v as f64 / UNIT));
            let forward = slot.axis;
            let up = [0.0, 1.0, 0.0];
            let right = [
                up[1] * forward[2] - up[2] * forward[1],
                up[2] * forward[0] - up[0] * forward[2],
                up[0] * forward[1] - up[1] * forward[0],
            ];
            inside.axes = Some([right, up, forward]);
            screen.stations = nav
                .bodies
                .iter()
                .filter(|b| b.kind == Kind::Station)
                .map(|b| SystemStation {
                    surface: None,
                    model: b.model,
                    centre: b.position.map(|v| v as f64 / UNIT),
                    orientation: b.orientation,
                    speed: b.spin,
                    door: 0xffff,
                    tics: 0x8000_0000,
                    seed: 0,
                })
                .collect();
            screen.lift = Some(LiftView {
                objects,
                seed: 0x2468_ace0,
                starport: false,
                world: true,
                tics: 0x8000_0000 + frames * 994,
            });
            screen.draw(&inside, ViewState::default(), Some(&viewer), true, "");
            // The lift fills the 320x158 view: the port's status block must not
            // clear its bottom rows while a lift scene is drawn.
            // Only the closed/opening door stages fill the bottom rows; others
            // legitimately show dark geometry there.
            if stage == 0x1c {
                let pixels = screen.logical_pixels();
                assert!(
                    (0..320).any(|x| pixels[119 * 320 + x] != 0),
                    "lift row 119 was cleared to black at stage {stage:#04x}"
                );
            }
            save(&screen, &format!("lift-launch-{frames:04}-{stage:02x}.ppm"));
        }
        if events
            .iter()
            .any(|e| matches!(e, ffe_rs::navigation::Traffic::LaunchOut(_)))
        {
            break;
        }
    }
    assert!(drawn_stages.len() >= 4, "{drawn_stages:?}");
    // Docking: the lift over the outside view, ship in the slot.
    let port = nav.port(station).unwrap();
    let mut nav = Navigator::new(&cache).unwrap();
    for model in [69, 72, 73, 74, 75, 76, 77, 78, 79, 80] {
        let found = viewer.find(model);
        nav.set_port_geometry(
            model,
            found.and_then(|m| m.front()),
            found.and_then(|m| m.radius()),
        );
    }
    let at = port.point(port.front * 0.9);
    let forward = port.axis.map(|v| -v);
    let up = [0.0, 1.0, 0.0];
    let right = [
        up[1] * forward[2] - up[2] * forward[1],
        up[2] * forward[0] - up[0] * forward[2],
        up[0] * forward[1] - up[1] * forward[0],
    ];
    let mut docking = Flight {
        mode: Mode::Flight,
        ship: 20,
        system_flight: true,
        ..Flight::default()
    };
    docking.position = at.map(|v| v as f64 / UNIT);
    docking.axes = Some([right, up, forward]);
    assert!(nav.request_clearance(at).is_some());
    assert!(nav.begin_docking(station));
    screen.stations = nav
        .bodies
        .iter()
        .filter(|b| b.kind == Kind::Station)
        .map(|b| SystemStation {
            surface: None,
            model: b.model,
            centre: b.position.map(|v| v as f64 / UNIT),
            orientation: b.orientation,
            speed: b.spin,
            door: 0xffff,
            tics: 0x8000_0000,
            seed: 0,
        })
        .collect();
    let (mut last, mut frames, mut stages) = (0, 0u32, std::collections::BTreeSet::new());
    while nav.sequence.is_some() && frames < 3000 {
        nav.tick_traffic(994, 0.02);
        frames += 1;
        let Some((objects, launching)) = nav.lift_scene() else {
            continue;
        };
        assert!(!launching);
        let stage = nav.sequence.unwrap().stages.state;
        stages.insert(stage);
        if stage != last || frames % 120 == 0 {
            last = stage;
            screen.lift = Some(LiftView {
                objects,
                seed: 0x2468_ace0,
                starport: false,
                world: true,
                tics: 0x8000_0000 + frames * 994,
            });
            screen.draw(&docking, ViewState::default(), Some(&viewer), true, "");
            save(&screen, &format!("lift-dock-{frames:04}-{stage:02x}.ppm"));
        }
    }
    assert!(stages.len() >= 6, "{stages:?}");
}

fn stations(nav: &Navigator, tics: u32) -> Vec<SystemStation> {
    nav.bodies
        .iter()
        .enumerate()
        .filter(|(_, b)| b.kind == Kind::Station)
        .map(|(index, b)| SystemStation {
            surface: None,
            model: b.model,
            centre: b.position.map(|v| v as f64 / UNIT),
            orientation: b.orientation,
            speed: b.spin,
            door: nav.door(index),
            tics,
            seed: 0,
        })
        .collect()
}

fn lit_view_pixels(screen: &Screen) -> usize {
    // The 3D view only (rows 20..118), clear of the top bar, the message line
    // and the port status block (rows 119..157), which is not the original's.
    screen.logical_pixels()[20 * 320..118 * 320]
        .iter()
        .filter(|pixel| **pixel != 0)
        .count()
}

/// The launch stays in the station until the outer door is open (LaunchDone):
/// the waiting lift and the door-opening stage see the station's bay, and the
/// flight view left at the station's position still has the station around it,
/// rather than the empty starfield of a ship already put outside the hull.
#[test]
#[ignore = "Local-only: needs the content cache (FFE_WORLD_CACHE)"]
fn the_launch_ends_in_the_station() {
    let cache = cache();
    let viewer = ModelViewer::new(&cache).unwrap();
    let mut nav = Navigator::new(&cache).unwrap();
    for model in [69, 72, 73, 74, 75, 76, 77, 78, 79, 80] {
        let found = viewer.find(model);
        nav.set_port_geometry(
            model,
            found.and_then(|m| m.front()),
            found.and_then(|m| m.radius()),
        );
    }
    let station = nav.docked.unwrap();
    let port = nav.port(station).unwrap();
    let seat = nav
        .launch_seat(station)
        .expect("a docked station has a seat");
    // F1088: (0, 0, 0x10000) in the station's rotating frame, 65.5 m from its
    // centre along its forward row.
    let centre = nav.bodies[station].position;
    let offset: f64 = (0..3)
        .map(|k| ((seat[k] - centre[k]) as f64).powi(2))
        .sum::<f64>()
        .sqrt();
    assert!(
        (offset - f64::from(ffe_rs::navigation::LAUNCH_SEAT)).abs() < 2.0,
        "{offset}"
    );
    assert_ne!(
        seat,
        port.launch_point(),
        "the launch starts at the station, not outside its hull"
    );

    let forward = port.axis;
    let up = [0.0, 1.0, 0.0];
    let right = [
        up[1] * forward[2] - up[2] * forward[1],
        up[2] * forward[0] - up[0] * forward[2],
        up[0] * forward[1] - up[1] * forward[0],
    ];
    let mut inside = Flight {
        mode: Mode::Flight,
        ship: 20,
        system_flight: true,
        position: seat.map(|v| v as f64 / UNIT),
        axes: Some([right, up, forward]),
        ..Flight::default()
    };
    let mut screen = Screen::new(&cache).unwrap();
    nav.begin_launch().unwrap();
    let mut frames = 0;
    let (mut waited, mut leaving, mut launch_out, mut launch_done) = (false, false, false, false);
    while frames < 3000 && nav.sequence.is_some() {
        let events = nav.tick_traffic(830, 830.0 / 49_700.0);
        frames += 1;
        if let Some(sequence) = nav.sequence {
            let stage = sequence.stages.state;
            screen.stations = stations(&nav, 0x8000_0000 + frames * 830);
            screen.lift = nav.lift_scene().map(|(objects, _)| LiftView {
                objects,
                seed: 0x2468_ace0,
                starport: false,
                world: true,
                tics: 0x8000_0000 + frames * 830,
            });
            // The inside view: the player's docked seat, facing out.
            inside.position = seat.map(|v| v as f64 / UNIT);
            inside.axes = Some([right, up, forward]);
            screen.station_view = true;
            screen.draw(&inside, ViewState::default(), Some(&viewer), true, "");
            let lit = lit_view_pixels(&screen);
            if stage == 0x1e {
                waited = true;
                assert!(
                    lit > 4000,
                    "the waiting lift left the view empty ({lit} lit pixels)"
                );
            }
            if stage == 0x36 || stage == 0x38 {
                leaving = true;
                assert!(
                    lit > 4000,
                    "the door-opening stage left the view empty ({lit} lit pixels)"
                );
            }
            if matches!(stage, 0x1c | 0x1e | 0x20 | 0x36 | 0x38) {
                let pixels = screen.logical_pixels();
                for row in [119, 157] {
                    assert!(
                        (0..320).any(|x| pixels[row * 320 + x] != 0),
                        "the bottom of the view was cleared to black at row {row}, stage {stage:#04x}"
                    );
                }
            }
            save(&screen, &format!("lift-end-{frames:04}-{stage:02x}.ppm"));
        }
        for event in &events {
            match event {
                ffe_rs::navigation::Traffic::LaunchOut(_) => launch_out = true,
                ffe_rs::navigation::Traffic::LaunchDone(_) => launch_done = true,
                _ => {}
            }
        }
        // F1088 keeps the ship in the lift until the door is open: nothing sets
        // the flight mode on LaunchOut here or in main.
        if launch_out {
            if let Some(sequence) = nav.sequence {
                assert!(sequence.launching);
            }
        }
    }
    assert!(waited, "the launch never reached the waiting stage");
    assert!(launch_out, "the launch never left the lift");
    assert!(launch_done, "the launch never cleared the station");

    // The view the flight starts from: the station's seat, facing out, with the
    // station still drawn around the ship (not an empty starfield).
    screen.lift = None;
    screen.station_view = false;
    screen.stations = stations(&nav, 0x8000_0000 + frames * 830);
    screen.draw(&inside, ViewState::default(), Some(&viewer), true, "");
    let lit = lit_view_pixels(&screen);
    assert!(
        lit > 4000,
        "after the launch the station/world is missing ({lit} lit pixels)"
    );
    assert!(leaving);
    save(&screen, "lift-end-flight.ppm");
}
