//! Many autopilot dockings and starport landings, counting every hit and every ship lost. Local only:
//! `FFE_SOAK=1 FFE_WORLD_CACHE=<data.bin> cargo test --release -p ffe-rs --test docking_soak --
//! --ignored --nocapture`
//!
//! It flies thousands of approaches and takes a long while, so without `FFE_SOAK` it does nothing,
//! even in a run of every ignored test.
//!
//! The flight is stepped as the game loop steps it (`main.rs`): the clock and the bodies, the
//! autopilot, the frame following, F569's collision scan in the station's or the port's frame,
//! and the docking or landing the contact starts. Classic and Modern share this simulation; what
//! differs in play is the frame rate (Modern frames take longer) and which enhancements are on,
//! so both are varied.
//!
//! `FFE_SOAK_STARTS` (default `0,1,2,3`) picks the new-game systems, `FFE_SOAK_ONLY` keeps the
//! runs whose label contains it, `FFE_SOAK_TRACE=1` prints the last frames of a crash and
//! `FFE_SAVE=<save.json>` adds that commander's system.

use ffe_core::collision::Contact;
use ffe_core::objects::ModelInfo;
use ffe_rs::console::TIME_ACCELERATION;
use ffe_rs::flight::{Flight, Mode};
use ffe_rs::navigation::{distance, landing_body, Kind, Library, Navigator, RegionTouch, Traffic};
use ffe_rs::original_flight::{Keys, OriginalFlight, UNITS_PER_FLIGHT_UNIT};
use ffe_rs::settings::Enhancements;
use std::collections::VecDeque;

type Cache = ffe_content::VerifiedCache;
/// A model with its docking face and radius, where it has them.
type Port = (u32, Option<f64>, Option<f64>);

/// The orbital station models whose docking faces the game measures (`main.rs`).
const STATION_MODELS: [u32; 10] = [69, 72, 73, 74, 75, 76, 77, 78, 79, 80];

#[derive(Clone, Copy, PartialEq, Debug)]
enum Frames {
    /// A steady frame time, seconds.
    Steady(f64),
    /// Mostly 60 a second with a long frame (0.1 s, the model's limit) now and then.
    Hitching,
}

#[derive(Clone, Copy)]
struct Case {
    port: usize,
    /// Where the approach starts: a direction in the target's axes and a range in km.
    from: [f64; 3],
    km: f64,
    frames: Frames,
    acceleration: usize,
    enhanced: bool,
}

#[derive(Debug, PartialEq)]
enum End {
    Docked,
    Refused,
    /// The hull was used up. `hits` counts the contacts that did it.
    Destroyed {
        hits: u32,
        damage: i64,
        in_lift: bool,
    },
    /// Arrived, or still flying, but hit something on the way.
    Bumped {
        hits: u32,
        damage: i64,
        docked: bool,
    },
    Rough,
    /// F1014: the atmosphere heated the hull past its limit.
    BurntUp,
    TimedOut {
        range_km: f64,
        final_leg: bool,
    },
    Error(String),
}

fn fresh(cache: &Cache, start: &Start) -> Navigator {
    let mut nav = match start {
        Start::New(kind) => Navigator::new_game(cache, *kind).unwrap(),
        Start::Save(save) => {
            Navigator::from_save(cache, save.navigation.as_ref().unwrap()).unwrap()
        }
    };
    // The station models' docking faces and sizes, measured once.
    static PORTS: std::sync::OnceLock<Vec<Port>> = std::sync::OnceLock::new();
    let ports = PORTS.get_or_init(|| {
        let scene = ffe_rs::model_viewer::ModelViewer::new(cache).unwrap();
        STATION_MODELS
            .iter()
            .map(|&model| {
                let found = scene.find(model);
                (
                    model,
                    found.and_then(|m| m.front()),
                    found.and_then(|m| m.radius()),
                )
            })
            .collect()
    });
    for &(model, front, radius) in ports {
        nav.set_port_geometry(model, front, radius);
    }
    nav
}

enum Start {
    New(u8),
    Save(Box<ffe_rs::saves::SaveGame>),
}

fn unit(v: [f64; 3]) -> [f64; 3] {
    let length = v.iter().map(|x| x * x).sum::<f64>().sqrt().max(1e-12);
    v.map(|x| x / length)
}

fn fly(cache: &Cache, start: &Start, case: Case) -> End {
    let mut bumps = (0u32, 0i64);
    let end = approach(cache, start, case, &mut bumps);
    match end {
        End::Destroyed { .. } => end,
        _ if bumps.0 > 0 => End::Bumped {
            hits: bumps.0,
            damage: bumps.1,
            docked: end == End::Docked,
        },
        _ => end,
    }
}

fn approach(cache: &Cache, start: &Start, case: Case, bumps: &mut (u32, i64)) -> End {
    let mut nav = fresh(cache, start);
    let records = cache.asset("base:model/records").unwrap();
    let stats = cache.asset("base:ship/stats").unwrap();
    let info = |model| ModelInfo::read(records, stats, model).unwrap();
    let ship = nav.new_game.map_or(20, |game| game.ship);
    let ship_info = info(ship);
    let ship_stats = ffe_rs::ships::ShipStats::from_block(&ship_info.stats.unwrap()).unwrap();
    let library = Library(cache);
    let tools = ffe_core::surface::SurfaceTools {
        shapes: &library,
        terrain_table: cache.asset("base:terrain/tables").unwrap(),
        terrain_maps: cache.asset("base:terrain/maps").unwrap(),
        detail: ffe_core::surface::DEFAULT_DETAIL,
    };
    let index = case.port;
    if let Some(docked) = nav.docked {
        if nav.bodies[docked].kind == Kind::Starport {
            nav.starport(docked).release(ffe_rs::navigation::PLAYER);
        }
    }
    nav.docked = None;
    let target = nav.bodies[index].clone();
    let axes = target.orientation;
    let offset = unit(std::array::from_fn(|k| {
        (0..3).map(|a| case.from[a] * axes[a][k]).sum()
    }));
    let at: [i64; 3] =
        std::array::from_fn(|k| target.position[k] + (offset[k] * case.km * 1.0e6) as i64);
    let mut state = Flight {
        mode: Mode::Flight,
        system_flight: true,
        ship,
        axes: Some(target.orientation),
        position: at.map(|v| v as f64 / UNITS_PER_FLIGHT_UNIT),
        ..Flight::default()
    };
    let mut combat = state.combat;
    let mut model = OriginalFlight::from_flight(&state, Some(&ship_stats));
    model.set_collision_radius(ship_info.radii().1);
    nav.lock(index);
    nav.engage_locked();
    let enhancements = Enhancements {
        autopilot_waypoint: case.enhanced,
        autopilot_braking: case.enhanced,
        autopilot_collisions: case.enhanced,
        ..Enhancements::default()
    };
    // Engaged at 1x, then sped up, as a player does it: a ship that has had no autopilot
    // event yet has no thrust, and one accelerated frame of that is minutes of falling.
    let mut acceleration = 0;
    let mut sped_up = false;
    let mut timer = ffe_core::FrameTimer::default();
    let mut events = 0u32;
    let mut heat = 0u32;
    let mut station_turn: Option<(usize, [[f64; 3]; 3])> = None;
    let mut history = VecDeque::new();
    let trace = std::env::var_os("FFE_SOAK_TRACE").is_some();
    let mut real = 0.0;
    let mut frame_count = 0u64;
    // The ship is already travelling with its surroundings, as it is in play.
    nav.follow(model.absolute_position());
    // Twenty minutes of play.
    while real < 1200.0 {
        let elapsed = match case.frames {
            Frames::Steady(seconds) => seconds,
            Frames::Hitching if frame_count % 97 == 96 => 0.1,
            Frames::Hitching => 1.0 / 60.0,
        };
        real += elapsed;
        frame_count += 1;
        if !sped_up && real > 3.0 && !nav.final_leg {
            sped_up = true;
            acceleration = case.acceleration;
            model.set_time_acceleration(acceleration);
        }
        let frame = timer.advance(elapsed, TIME_ACCELERATION[acceleration]);
        let due = combat.second_events(frame.tics);
        // F1007 cools the hull each second (no Atmospheric Shielding: the worst case).
        heat = ffe_rs::damage::cool(heat, due, false);
        nav.advance(cache, frame.seconds());
        let moved = nav.follow(model.absolute_position());
        if let (false, Some(moved)) = (model.on_pad(), moved) {
            model.shift(moved);
        }
        let mut keys = Keys::default();
        if nav.holding() {
            model.teleport(model.absolute_position());
            if let Some(moved) = nav.follow(model.absolute_position()) {
                model.shift(moved);
            }
        }
        let holding = nav.holding();
        let flying = !holding
            && nav.autopilot_engaged()
            && nav.sequence.is_none()
            && !nav.landed_view()
            && model.player().mode != 0x2e;
        if holding {
        } else if !nav.command_due(flying, events, model.acceleration_step()) {
            model.apply_guidance(model.held_guidance());
        } else if let Some((guidance, _)) = nav.source_command_with(cache, &mut model, enhancements)
        {
            model.apply_guidance(guidance);
        } else {
            model.clear_guidance();
            keys = Keys::default();
        }
        events = due;
        if std::mem::take(&mut nav.clearance_granted) && acceleration != 0 {
            acceleration = 0;
            model.set_time_acceleration(0);
        }
        if let Some(notice) = nav.notice.take() {
            if trace {
                println!(
                    "    t={real:.1} {notice} local_km={:.3?}",
                    local(&nav, index, model.absolute_position())
                );
            }
            // Traffic control may simply not want the ship: the autopilot then holds outside.
            if notice.contains("DENIED") {
                return End::Refused;
            }
        }
        if let (false, false, Some(moved)) = (
            holding,
            model.on_pad(),
            if holding {
                None
            } else {
                nav.follow(model.absolute_position())
            },
        ) {
            model.shift(moved);
        }
        // The accelerated arrival settles on a port without a contact.
        if nav.sequence.is_none() && (nav.docked == Some(index) || nav.landed_body() == Some(index))
        {
            return End::Docked;
        }
        let here = model.absolute_position();
        let radius = ship_info.radii().0;
        let parent = if case.enhanced {
            nav.every_body_parent(here, radius)
        } else {
            nav.landing_parent(here, radius)
        };
        let mut region = None;
        let mut station = false;
        let result: Result<Option<Contact>, String> = if let Some(near) = parent {
            let body = nav.bodies[near].clone();
            station = body.kind == Kind::Station;
            if station {
                let rows = nav.spun_rows(cache, near).unwrap_or(body.orientation);
                if let Some((previous_index, previous)) = station_turn {
                    if previous_index == near {
                        let turn: [[f64; 3]; 3] = std::array::from_fn(|i| {
                            std::array::from_fn(|j| {
                                (0..3).map(|k| rows[k][i] * previous[k][j]).sum()
                            })
                        });
                        model.co_rotate(body.position, turn);
                    }
                }
                station_turn = Some((near, rows));
                let mut object = landing_body(&body, &info(body.model));
                object.orientation =
                    std::array::from_fn(|k| (rows[k / 3][k % 3] * 2_147_483_647.0) as i32);
                model
                    .step_station(
                        elapsed,
                        &keys,
                        &object,
                        body.position,
                        &ship_info,
                        Some(&tools),
                    )
                    .map(Some)
            } else if body.kind == Kind::Starport {
                let planet = &nav.bodies[body.parent.unwrap()];
                model
                    .step_starport_landing(
                        elapsed,
                        &keys,
                        &landing_body(planet, &info(planet.model)),
                        planet.position,
                        &landing_body(&body, &info(body.model)),
                        body.position,
                        &ship_info,
                        Some(&tools),
                    )
                    .map(Some)
            } else {
                model
                    .step_landing(
                        elapsed,
                        &keys,
                        &landing_body(&body, &info(body.model)),
                        body.position,
                        &ship_info,
                        Some(&tools),
                    )
                    .map(Some)
            }
        } else {
            model.step(elapsed, &keys).map(|()| None)
        };
        if !station {
            station_turn = None;
        }
        let contact = match result {
            Ok(contact) => contact,
            Err(error) => return End::Error(error),
        };
        if let Some(speed) = model.take_atmosphere() {
            match ffe_rs::damage::atmosphere_heat(heat, speed, frame.tics, false) {
                ffe_rs::damage::Heat::Rose { heat: now, .. } => heat = now,
                ffe_rs::damage::Heat::Burnt => return End::BurntUp,
            }
        }
        if nav.target.is_some() {
            model.set_gear(nav.final_leg);
        }
        model.animate_gear();
        if trace && (frame_count % 1800 == 0) {
            println!(
                "    sample t={real:.0} local_km={:.3?} thrust={:?} mode={:#x}",
                local(&nav, index, model.absolute_position()),
                model.player().motion.thrust,
                model.player().mode
            );
        }
        if trace {
            history.push_back(format!(
                "t={real:.2} mode={:#x} final={} parent={:?} range={:.3}km local_km={:.3?} vel={:?} contact={:?}",
                model.player().mode,
                nav.final_leg,
                parent.map(|p| nav.bodies[p].name.clone()),
                distance(model.absolute_position(), nav.bodies[index].position) / 1.0e6,
                local(&nav, index, model.absolute_position()),
                model.player().motion.velocity,
                contact.map(|c| (c.flags, c.pad, c.damage, c.altitude())),
            ));
            if history.len() > 40 {
                history.pop_front();
            }
        }
        let Some(contact) = contact else {
            if traffic(&mut nav, &frame) {
                return End::Docked;
            }
            continue;
        };
        // The game applies each crash contact to the hull and flies on. No shields: the
        // worst case.
        if contact.flags & 0x80 != 0 {
            if trace && bumps.0 == 0 {
                for line in &history {
                    println!("    {line}");
                }
            }
            bumps.0 += 1;
            bumps.1 += contact.damage.max(0);
            if state.take_contact_damage(&contact, ship_stats.mass)
                == Some(ffe_core::laser::Damage::Destroyed)
            {
                return End::Destroyed {
                    hits: bumps.0,
                    damage: bumps.1,
                    in_lift: holding,
                };
            }
        }
        let near = parent.unwrap();
        let kind = nav.bodies[near].kind;
        if matches!(kind, Kind::Station | Kind::Starport) {
            if contact.flags & 0x60 == 0x60 {
                region = Some(contact.pad);
            }
        } else if contact.flags & 0x40 != 0 {
            return End::Rough;
        }
        if let Some(pad) = region.filter(|_| nav.sequence.is_none()) {
            match nav.region_touch(near, pad) {
                RegionTouch::Land if kind == Kind::Station => {
                    if nav.begin_docking(near) {
                        acceleration = 0;
                        model.set_time_acceleration(0);
                    }
                }
                RegionTouch::Land => return End::Docked,
                RegionTouch::Climb(_) => model.set_mode(ffe_core::traffic::state::TAKEOFF),
                _ => {}
            }
        }
        // Doors, clearance time-outs and the docking stages run every frame.
        if traffic(&mut nav, &frame) {
            return End::Docked;
        }
    }
    for line in &history {
        println!("    {line}");
    }
    End::TimedOut {
        range_km: distance(model.absolute_position(), nav.bodies[index].position) / 1.0e6,
        final_leg: nav.final_leg,
    }
}

/// A point in the target's own axes, km.
fn local(nav: &Navigator, index: usize, at: [i64; 3]) -> [f64; 3] {
    let body = &nav.bodies[index];
    std::array::from_fn(|a| {
        (0..3)
            .map(|k| (at[k] - body.position[k]) as f64 * body.orientation[a][k])
            .sum::<f64>()
            / 1.0e6
    })
}

/// One frame of traffic control; true once the docking stages have finished.
fn traffic(nav: &mut Navigator, frame: &ffe_core::Frame) -> bool {
    nav.tick_traffic(frame.tics, frame.seconds())
        .into_iter()
        .any(|event| matches!(event, Traffic::Docked(_)))
}

#[test]
#[ignore = "Local-only: needs the content cache (FFE_WORLD_CACHE)"]
fn every_port_can_be_reached_without_a_crash() {
    if std::env::var_os("FFE_SOAK").is_none() {
        println!("set FFE_SOAK=1 to run the docking soak");
        return;
    }
    let cache =
        ffe_content::read(&std::fs::read(std::env::var_os("FFE_WORLD_CACHE").unwrap()).unwrap())
            .unwrap();
    let mut starts: Vec<(String, Start)> = std::env::var("FFE_SOAK_STARTS")
        .unwrap_or_else(|_| "0,1,2,3".to_owned())
        .split(',')
        .filter_map(|kind| kind.trim().parse::<u8>().ok())
        .map(|kind| (format!("start{kind}"), Start::New(kind)))
        .collect();
    if let Some(path) = std::env::var_os("FFE_SAVE") {
        let bytes = std::fs::read(path).unwrap();
        let save = ffe_rs::saves::decode_game(&bytes).unwrap();
        starts.push(("save".to_owned(), Start::Save(Box::new(save))));
    }
    // From out along the docking axis, from the side, obliquely and from behind.
    let directions = [
        [0.05, 0.1, 1.0],
        [1.0, 0.25, 0.1],
        [-0.6, 0.7, 0.4],
        [0.2, 0.9, -0.5],
    ];
    let only = std::env::var("FFE_SOAK_ONLY").unwrap_or_default();
    // `FFE_SOAK_FULL` flies every combination; without it, the 30 km approaches at the frame
    // rates and accelerations furthest apart.
    let full = std::env::var_os("FFE_SOAK_FULL").is_some();
    let mut runs = Vec::new();
    for (at, (name, start)) in starts.iter().enumerate() {
        let nav = fresh(&cache, start);
        for (port, body) in nav.bodies.iter().enumerate() {
            if !matches!(body.kind, Kind::Station | Kind::Starport) {
                continue;
            }
            for (d, from) in directions.iter().enumerate() {
                // A surface port is approached from above its own ground only.
                let from = if body.kind == Kind::Starport {
                    [from[0], f64::abs(from[1]) + 1.0, from[2]]
                } else {
                    *from
                };
                let ranges: &[f64] = if full { &[30.0, 600.0] } else { &[30.0] };
                for &km in ranges {
                    for (frames, acceleration) in [
                        (Frames::Steady(1.0 / 60.0), 0),
                        (Frames::Steady(1.0 / 30.0), 0),
                        (Frames::Steady(0.1), 0),
                        (Frames::Hitching, 0),
                        (Frames::Steady(1.0 / 60.0), 2),
                        (Frames::Steady(1.0 / 60.0), 4),
                        (Frames::Steady(1.0 / 20.0), 4),
                    ] {
                        if !full
                            && !matches!(
                                (frames, acceleration),
                                (Frames::Hitching, 0)
                                    | (Frames::Steady(0.1), 0)
                                    | (Frames::Steady(0.05), 4)
                            )
                        {
                            continue;
                        }
                        for enhanced in [false, true] {
                            let label = format!(
                                "{name} {:?} '{}' #{port} model {} dir{d} {km}km {frames:?} accel{acceleration} {}",
                                body.kind,
                                body.name,
                                body.model,
                                if enhanced { "enhanced" } else { "original" },
                            );
                            if label.contains(&only) {
                                runs.push((
                                    at,
                                    label,
                                    Case {
                                        port,
                                        from,
                                        km,
                                        frames,
                                        acceleration,
                                        enhanced,
                                    },
                                ));
                            }
                        }
                    }
                }
            }
        }
    }
    println!("{} approaches", runs.len());
    let next = std::sync::atomic::AtomicUsize::new(0);
    let results = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..std::thread::available_parallelism().map_or(4, |n| n.get()) {
            scope.spawn(|| loop {
                let run = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some((at, label, case)) = runs.get(run) else {
                    break;
                };
                let end = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    fly(&cache, &starts[*at].1, *case)
                }))
                .unwrap_or_else(|_| End::Error("panic".to_owned()));
                if matches!(
                    end,
                    End::Destroyed { .. } | End::Bumped { .. } | End::BurntUp | End::Error(_)
                ) {
                    println!("{label}: {end:?}");
                }
                let mut results = results.lock().unwrap();
                results.push((label.clone(), end));
                if results.len() % 100 == 0 {
                    println!("  {} of {} done", results.len(), runs.len());
                }
            });
        }
    });
    let mut results = results.into_inner().unwrap();
    results.sort_by(|a, b| a.0.cmp(&b.0));
    let count = |test: fn(&End) -> bool| results.iter().filter(|(_, e)| test(e)).count();
    println!(
        "docked {} refused {} destroyed {} bumped {} burnt up {} rough {} timed out {} error {}",
        count(|e| *e == End::Docked),
        count(|e| *e == End::Refused),
        count(|e| matches!(e, End::Destroyed { .. })),
        count(|e| matches!(e, End::Bumped { .. })),
        count(|e| *e == End::BurntUp),
        count(|e| *e == End::Rough),
        count(|e| matches!(e, End::TimedOut { .. })),
        count(|e| matches!(e, End::Error(_))),
    );
    for (label, end) in &results {
        if !matches!(end, End::Docked | End::Refused) {
            println!("{label}: {end:?}");
        }
    }
    assert_eq!(
        count(|e| matches!(e, End::Destroyed { .. } | End::Bumped { .. } | End::BurntUp)),
        0,
        "ships destroyed or damaged"
    );
}
