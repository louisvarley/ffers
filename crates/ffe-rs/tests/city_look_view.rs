//! Local-only: fixed Modern views of a starport's city, for comparing the look
//! and cost of a change before and after it. The camera, sun, animation time
//! and quality are all fixed.
//!
//! `cargo test --release -p ffe-rs --test city_look_view -- --ignored --nocapture`
//!
//! Needs `.cache/ui11/data.bin`, `assets` and `ffed3d` in the
//! repository folder. `FFE_SHOT_DIR=<dir>` receives the pictures (PPM).
//! `FFE_START=<n>` picks the new game (0 is Hope), `FFE_BODY=<name>` the
//! planet whose starport is viewed (default: the one the start docks at),
//! `FFE_PORT=<n>` which of that planet's open starports, and
//! `FFE_VIEWS="name:back,high,bearing,sun[,east,north];..."` the viewpoints
//! (metres, metres, radians, sun elevation in radians where below zero is
//! night, and the place looked at in metres from the port; a seventh number
//! lifts that place above the ground to look at the sky).
//! `FFE_PAD=1` aims the camera at original landing pad 1.
//! `FFE_PORT_TIER=frontier` previews a frontier port at the selected site.
//! `FFE_QUICK=1` uses fewer frames for screenshots.
//! `FFE_MOON="name:bearing,elevation"` hangs that body in the sky there.
//! `FFE_WEATHER=snow` (or any value) keeps weather; `snow` forces a fall.
//! `FFE_LIFT=1` holds the pad's lift view with the world shut out (no sky), as a docking sequence does.
//! `FFE_TIME` sets the fixed animation time in seconds for light and weather comparisons.

use ffe_rs::camera::{ViewMode, ViewState};
use ffe_rs::display::Rect;
use ffe_rs::flight::{Flight, Mode};
use ffe_rs::model_viewer::ModelViewer;
use ffe_rs::modern3d::Gpu3d;
use ffe_rs::navigation::{Kind, Navigator};
use ffe_rs::original_flight::UNITS_PER_FLIGHT_UNIT as UNIT;
use ffe_rs::screen::{Disc, Screen, SurfacePort, SystemStation};
use std::time::{Duration, Instant};

const SIZE: [usize; 2] = [1920, 800];

/// FFE_VIEW=external or rear shows the player's ship (the front view hides it).
fn view_state() -> ViewState {
    match std::env::var("FFE_VIEW").as_deref() {
        Ok("external") => ViewState {
            mode: ViewMode::External,
            ..ViewState::default()
        },
        Ok("rear") => ViewState {
            mode: ViewMode::Rear,
            ..ViewState::default()
        },
        _ => ViewState::default(),
    }
}

fn unit(v: [f64; 3]) -> [f64; 3] {
    let length = v.iter().map(|x| x * x).sum::<f64>().sqrt().max(1e-12);
    v.map(|x| x / length)
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|k| a[(k + 1) % 3] * b[(k + 2) % 3] - a[(k + 2) % 3] * b[(k + 1) % 3])
}

struct View {
    name: String,
    back: f64,
    high: f64,
    bearing: f64,
    sun: f64,
    aim: [f64; 2],
    lift: f64,
}

fn views() -> Vec<View> {
    let text = std::env::var("FFE_VIEWS").unwrap_or_else(|_| {
        "day:500,292,3.4,0.38,-350,-720;night:500,292,3.4,-0.4,-350,-720;         street:110,45,3.4,0.38,-250,-650;streetnight:110,45,3.4,-0.4,-250,-650;         far:4200,900,0.6,0.38,0,-700;farnight:4200,900,0.6,-0.4,0,-700"
            .into()
    });
    text.split(';')
        .filter_map(|entry| {
            let (name, numbers) = entry.trim().split_once(':')?;
            let mut numbers = numbers.split(',').filter_map(|n| n.trim().parse().ok());
            Some(View {
                name: name.into(),
                back: numbers.next()?,
                high: numbers.next()?,
                bearing: numbers.next()?,
                sun: numbers.next()?,
                aim: [numbers.next().unwrap_or(0.0), numbers.next().unwrap_or(0.0)],
                lift: numbers.next().unwrap_or(0.0),
            })
        })
        .collect()
}

#[test]
#[ignore = "Local-only: needs the content cache, assets and ffed3d"]
fn city_look() {
    let root = std::env::var_os("FFE_ROOT").map_or_else(
        || std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."),
        std::path::PathBuf::from,
    );
    let shots = std::env::var_os("FFE_SHOT_DIR").map(std::path::PathBuf::from);
    let quick = std::env::var_os("FFE_QUICK").is_some();
    let content = std::sync::Arc::new(
        ffe_content::read(&std::fs::read(root.join(".cache/ui11/data.bin")).unwrap()).unwrap(),
    );
    let viewer = ModelViewer::new(&content).unwrap();
    let start = std::env::var("FFE_START")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let mut nav = Navigator::new_game(&content, start).unwrap();
    // FFE_SCAN=<reach> lists the starports of every system that near.
    if let Ok(reach) = std::env::var("FFE_SCAN") {
        let home = nav.current_system_code();
        let entries = ffe_rs::navigation::galaxy_around(&content, home, reach.parse().unwrap());
        for entry in entries.unwrap() {
            let moved = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let _ = nav.relocate_docked(&content, entry.params.code);
            }));
            if moved.is_err() {
                eprintln!("CRASH {} {}", entry.params.code, entry.name);
                continue;
            }
            if nav.current_system_code() != entry.params.code {
                continue;
            }
            for port in nav.bodies.iter().filter(|b| b.kind == Kind::Starport) {
                let planet = &nav.bodies[port.parent.unwrap()];
                eprintln!(
                    "SCAN {} {} / {} / {} model {} temperature {} open {}",
                    entry.params.code,
                    entry.name,
                    planet.name,
                    port.name,
                    planet.model,
                    planet.temperature,
                    port.open_air,
                );
            }
        }
        return;
    }
    // FFE_SYSTEM=<code> moves the game to that system first.
    if let Ok(code) = std::env::var("FFE_SYSTEM") {
        let _ = nav.relocate_docked(&content, code.parse().unwrap());
    }
    // FFE_LIST=1 names the system's worlds and their starports.
    if std::env::var_os("FFE_LIST").is_some() {
        for (index, body) in nav.bodies.iter().enumerate() {
            let ports = nav
                .bodies
                .iter()
                .filter(|b| b.kind == Kind::Starport && b.parent == Some(index))
                .map(|b| format!("{}{}", b.name, if b.open_air { "" } else { " (closed)" }))
                .collect::<Vec<_>>();
            if body.kind != Kind::Starport {
                eprintln!(
                    "LIST {} model {} seed {} {ports:?}",
                    body.name, body.model, body.seed
                );
            }
        }
    }
    let docked = match std::env::var("FFE_BODY") {
        Ok(name) => {
            let planet = nav
                .bodies
                .iter()
                .position(|b| b.name.eq_ignore_ascii_case(&name))
                .expect("the named body");
            let ports: Vec<usize> = (0..nav.bodies.len())
                .filter(|&i| {
                    let b = &nav.bodies[i];
                    b.kind == Kind::Starport
                        && b.parent == Some(planet)
                        && (b.open_air || std::env::var_os("FFE_CLOSED").is_some())
                })
                .collect();
            // FFE_PORT=<n> picks among them.
            let pick = std::env::var("FFE_PORT")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
            println!(
                "open ports: {:?}",
                ports
                    .iter()
                    .map(|&i| (&nav.bodies[i].name, nav.bodies[i].bays))
                    .collect::<Vec<_>>()
            );
            ports[pick]
        }
        Err(_) => nav.docked.unwrap(),
    };
    let port = nav.bodies[docked].clone();
    let planet = nav.bodies[port.parent.unwrap()].clone();
    println!(
        "{} on {} (start {start}): model {} type {} temperature {}",
        port.name, planet.name, planet.model, planet.system_type, planet.temperature
    );
    println!(
        "Native port tier {:?}, population band {}",
        nav.character().tier(),
        nav.population_band()
    );
    let art = ffe_rs::art_source::ArtSource::Folder(root.join("assets"));
    let _ = ffe_rs::modern_props::install(&art);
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

    let up = unit(std::array::from_fn(|k| {
        (port.position[k] - planet.position[k]) as f64
    }));
    let east = unit(cross(up, unit(port.orientation[2])));
    let north = cross(east, up);
    let metres = |v: f64| v * 1000.0 / UNIT;
    let port_at: [f64; 3] = port.position.map(|v| v as f64 / UNIT);
    let target = std::env::var("FFE_PAD").ok().map_or(port_at, |bay| {
        let bay = bay.parse::<u16>().expect("pad number");
        nav.precise_pad_point(docked, bay.checked_sub(1).expect("pads start at 1"))
            .expect("the selected port has this pad")
            .map(|v| v as f64 / UNIT)
    });
    let ship = nav.new_game.unwrap().ship;

    let mut gpu = Gpu3d::new();
    // A fixed animation time, so two runs can be compared.
    let time = std::env::var("FFE_TIME")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(0.0);
    gpu.set_time(Some(time));
    gpu.set_art_source(art.clone());
    assert!(gpu.set_ffed3d_dir(&root.join("ffed3d")), "ffed3d art");
    assert!(gpu.available());
    println!("{} at {}x{}", gpu.describe(), SIZE[0], SIZE[1]);

    for look in views() {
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
        screen.stations = vec![station];
        // FFE_LIFT=1 holds the pad's lift view with the world shut out, as a docking
        // sequence does (the view that hides the sky in the game).
        if std::env::var_os("FFE_LIFT").is_some() {
            screen.lift =
                ffe_core::lift::objects(ffe_core::traffic::state::DOCKED, 0).map(|objects| {
                    ffe_rs::screen::LiftView {
                        objects,
                        world: false,
                        tics: ffe_core::model_animation::START_TICS,
                        seed: port.seed,
                        starport: true,
                    }
                });
        }
        if std::env::var("FFE_WEATHER").is_ok_and(|v| v == "snow") {
            screen.weather_override = ffe_rs::modern3d::WeatherOverride::Snow;
        }
        // A body to hang in the sky, and where.
        let hung = std::env::var("FFE_MOON").ok().map(|text| {
            let (name, numbers) = text.split_once(':').expect("name:bearing,elevation");
            let mut numbers = numbers.split(',').map(|n| n.trim().parse::<f64>().unwrap());
            let (bearing, high) = (numbers.next().unwrap(), numbers.next().unwrap());
            let body = nav
                .bodies
                .iter()
                .find(|b| b.name.eq_ignore_ascii_case(name))
                .expect("the hung body");
            let towards: [f64; 3] = std::array::from_fn(|k| {
                up[k] * high.sin()
                    + (east[k] * bearing.sin() + north[k] * bearing.cos()) * high.cos()
            });
            (body.position.map(|v| v as f64 / UNIT), towards)
        });
        let sun: [f64; 3] = unit(std::array::from_fn(|k| {
            let level = unit(std::array::from_fn(|i| east[i] - north[i] * 0.3));
            up[k] * look.sun.sin() + level[k] * look.sun.cos()
        }));
        screen.sun = Some(sun);
        // The game's own discs, with the sun moved to where the view wants it.
        screen.discs = Disc::all(&nav.bodies, false);
        let planet_at = planet.position.map(|v| v as f64 / UNIT);
        for disc in &mut screen.discs {
            if let Some((_, towards)) = hung.filter(|(centre, _)| disc.centre == *centre) {
                let away: f64 = (0..3)
                    .map(|k| (disc.centre[k] - port_at[k]).powi(2))
                    .sum::<f64>()
                    .sqrt();
                disc.centre = std::array::from_fn(|k| port_at[k] + towards[k] * away);
                disc.light = unit([
                    east[0] * 0.8 + up[0] * 0.2,
                    east[1] * 0.8 + up[1] * 0.2,
                    east[2] * 0.8 + up[2] * 0.2,
                ])
                .map(|v| -v);
            }
            if disc.star {
                // Where the view wants it, at its own distance so it keeps its size.
                let away: f64 = (0..3)
                    .map(|k| (disc.centre[k] - port_at[k]).powi(2))
                    .sum::<f64>()
                    .sqrt();
                disc.centre = std::array::from_fn(|k| port_at[k] + sun[k] * away);
            } else if disc.centre == planet_at {
                disc.light = sun.map(|v| -v);
            }
        }
        let (s, c) = look.bearing.sin_cos();
        let side: [f64; 3] = std::array::from_fn(|k| east[k] * s + north[k] * c);
        let ground: [f64; 3] = std::array::from_fn(|k| {
            target[k] + metres(look.aim[0] * east[k] + look.aim[1] * north[k])
        });
        let position: [f64; 3] = std::array::from_fn(|k| {
            ground[k] - side[k] * metres(look.back) + up[k] * metres(look.high)
        });
        let aim: [f64; 3] = std::array::from_fn(|k| ground[k] + up[k] * metres(look.lift));
        let forward = unit(std::array::from_fn(|k| aim[k] - position[k]));
        let right = unit(cross(up, forward));
        let state = Flight {
            mode: Mode::Flight,
            system_flight: true,
            ship,
            position,
            axes: Some([right, cross(forward, right), forward]),
            ..Flight::default()
        };
        screen.port_site = nav.ground_climate(state.position).map(|climate| {
            let character = nav.character();
            ffe_rs::screen::PortSite {
                allegiance: 0,
                band: nav.population_band(),
                character,
                tier: if std::env::var("FFE_PORT_TIER").as_deref() == Ok("frontier") {
                    ffe_core::planet::Tier::Frontier
                } else {
                    character.tier()
                },
                climate,
            }
        });
        // As the Modern game does.
        nav.set_raised_decks(true);
        loop {
            screen.scenery = nav.scenery(
                &content,
                Some(&viewer),
                state.position,
                screen.surface_detail,
            );
            if !nav.scenery_pending() {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        let clear = std::env::var_os("FFE_WEATHER").is_none();
        let world = |screen: &Screen| {
            let mut world = screen.world().unwrap().clone();
            if clear {
                for (_, weather) in &mut world.clouds {
                    weather.coverage = weather.coverage.min(0.12);
                    weather.mist = 0.0;
                    weather.rain = 0.0;
                    weather.storm = 0.0;
                    weather.snow = 0.0;
                }
            }
            world
        };
        // Let terrain tiles and art arrive.
        for _ in 0..if quick { 36 } else { 120 } {
            screen.draw(&state, view_state(), Some(&viewer), false, "");
            gpu.draw_unread(&world(&screen), SIZE[0], SIZE[1]).unwrap();
            std::thread::sleep(Duration::from_millis(15));
        }
        if !port.open_air {
            for part in world(&screen).facility_parts.values() {
                if let Some(ffe_rs::modern_station::Geometry::Surface {
                    seed,
                    pavement: Some(pavement),
                    ..
                }) = &part.geometry
                {
                    if *seed == port.seed {
                        assert!(pavement.crater.is_some());
                        println!("Crater floor radius {:.0} m", pavement.crater.unwrap());
                    }
                }
            }
        }
        if port.open_air && std::env::var_os("FFE_LIFT").is_none() {
            let drawn = world(&screen);
            let pavement =
                drawn
                    .facility_parts
                    .values()
                    .find_map(|part| match &part.geometry {
                        Some(ffe_rs::modern_station::Geometry::Surface {
                            seed, pavement, ..
                        }) if *seed == port.seed => pavement.as_ref(),
                        _ => None,
                    })
                    .expect("the selected starport has generated pavement");
            assert_eq!(
                pavement.bays,
                (1..=usize::from(port.bays) + 1).collect::<Vec<_>>()
            );
        }
        // FFE_PARTS=<model> says where those port parts stand, east and north.
        if let Ok(Ok(model)) = std::env::var("FFE_PARTS").map(|v| v.parse::<u32>()) {
            let drawn = world(&screen);
            let axes = [right, cross(forward, right), forward];
            for child in drawn.facility_parts.values().flat_map(|p| &p.children) {
                if child.model == model {
                    let away: [f64; 3] = std::array::from_fn(|k| {
                        let v: f64 = (0..3)
                            .map(|i| f64::from(child.origin[i]) * axes[i][k])
                            .sum();
                        position[k] + v / UNIT - port_at[k]
                    });
                    let along = |axis: [f64; 3]| {
                        (0..3).map(|k| away[k] * axis[k]).sum::<f64>() * UNIT / 1000.0
                    };
                    println!(
                        "part {model} east {:.0} north {:.0}",
                        along(east),
                        along(north)
                    );
                }
            }
        }
        let mut times: Vec<Duration> = (0..if quick { 5 } else { 90 })
            .map(|_| {
                screen.draw(&state, view_state(), Some(&viewer), false, "");
                let started = Instant::now();
                gpu.draw_unread(&world(&screen), SIZE[0], SIZE[1]).unwrap();
                started.elapsed()
            })
            .collect();
        times.sort();
        println!(
            "{}: median {:.1} ms, 90th {:.1} ms",
            look.name,
            times[times.len() / 2].as_secs_f64() * 1000.0,
            times[times.len() * 9 / 10].as_secs_f64() * 1000.0
        );
        if let Some(dir) = &shots {
            let mut pixels = vec![0u32; SIZE[0] * SIZE[1]];
            let rect = Rect {
                x: 0,
                y: 0,
                width: SIZE[0],
                height: SIZE[1],
            };
            let logical = screen.logical_pixels()[..320 * 200].to_vec();
            gpu.render(&logical, &world(&screen), &mut pixels, SIZE[0], rect)
                .unwrap();
            let mut ppm = format!("P6\n{} {}\n255\n", SIZE[0], SIZE[1]).into_bytes();
            for p in &pixels {
                ppm.extend([(p >> 16) as u8, (p >> 8) as u8, *p as u8]);
            }
            std::fs::write(dir.join(format!("{}.ppm", look.name)), ppm).unwrap();
            // FFE_SHIMMER: two more frames, each 5 cm to the side, so aliasing
            // shows as change that a steady slide does not explain.
            if std::env::var_os("FFE_SHIMMER").is_some() {
                for step in 1..=2 {
                    let mut moved = state.clone();
                    moved.position = std::array::from_fn(|k| {
                        state.position[k] + right[k] * metres(0.05 * f64::from(step))
                    });
                    screen.draw(&moved, view_state(), Some(&viewer), false, "");
                    gpu.render(
                        &logical,
                        &world(&screen),
                        &mut pixels,
                        SIZE[0],
                        Rect {
                            x: 0,
                            y: 0,
                            width: SIZE[0],
                            height: SIZE[1],
                        },
                    )
                    .unwrap();
                    let mut ppm = format!(
                        "P6
{} {}
255
",
                        SIZE[0], SIZE[1]
                    )
                    .into_bytes();
                    for p in &pixels {
                        ppm.extend([(p >> 16) as u8, (p >> 8) as u8, *p as u8]);
                    }
                    let name = format!("{}_s{step}.ppm", look.name);
                    std::fs::write(dir.join(name), ppm).unwrap();
                }
            }
        }
    }
}
