//! Local-only: launch from Hope's open-air pad, let F1013's climb run, hold
//! thrust, and assert the hand-over to free flight takes no hull strike, at two
//! clock offsets (the terrain met depends on the clock).
//!
//! Run with
//! `FFE_WORLD_CACHE=<data.bin> cargo test -p ffe-rs --test pad_handover -- --ignored --nocapture`.
use ffe_core::traffic::TakeoffStep;
use ffe_rs::navigation::{landing_body, Body, Kind, Library, Navigator};
use ffe_rs::original_flight::{Keys, OriginalFlight};

/// One frame, as the game steps it at 1x.
const FRAME: f64 = 0.02;
/// Frames after the launch action before thrust is held (the replay's 500).
const THRUST_FROM: u64 = 500;
/// Clock offsets at the launch action: the new game's 12:00 pad and the t40
/// replay's clock, which met the raw terrain (the bug depends on the time).
const OFFSETS: [f64; 2] = [5.0, 6_676.0];

fn q31(body: &Body) -> [i32; 9] {
    std::array::from_fn(|k| (body.orientation[k / 3][k % 3] * 2_147_483_647.0) as i32)
}

/// One scripted launch at a clock offset. Returns the first free-flight
/// contact's `(frame, flags, altitude)`.
fn launch_and_thrust(offset: f64) -> (u64, u8, i32) {
    let cache = ffe_content::read(
        &std::fs::read(std::env::var_os("FFE_WORLD_CACHE").expect("FFE_WORLD_CACHE")).unwrap(),
    )
    .unwrap();
    let records = cache.asset("base:model/records").unwrap();
    let stats = cache.asset("base:ship/stats").unwrap();
    let library = Library(&cache);
    let tools = cache
        .asset("base:terrain/tables")
        .zip(cache.asset("base:terrain/maps"))
        .map(
            |(terrain_table, terrain_maps)| ffe_core::surface::SurfaceTools {
                shapes: &library,
                terrain_table,
                terrain_maps,
                detail: 0,
            },
        );
    let read = |model: u32| ffe_core::objects::ModelInfo::read(records, stats, model).unwrap();

    let mut nav = Navigator::new_game(&cache, 0).unwrap();
    nav.advance(&cache, offset);
    let index = nav.docked.expect("the new game is on Hope's pad");
    let port = nav.bodies[index].clone();
    let planet = nav.bodies[port.parent.unwrap()].clone();
    assert_eq!(port.kind, Kind::Starport);
    let start = nav.new_game.unwrap();
    let info = read(start.ship);
    let ship_stats = stats
        .chunks_exact(48)
        .nth(start.ship as usize)
        .and_then(ffe_rs::ships::ShipStats::from_block);
    let (state, _) = ffe_rs::boot::new_commander(&cache, &nav).unwrap();
    let mut model = OriginalFlight::from_flight(&state, ship_stats.as_ref());
    model.set_collision_radius(info.radii().1);
    model.set_mode(start.player_state);
    let seat = {
        nav.starport(index);
        nav.parked_pad_seat(index, info.radii().1)
            .expect("Hope's pad seat")
    };
    model.teleport(seat);
    model.begin_pad_takeoff(
        &landing_body(&planet, &read(planet.model)),
        planet.position,
        &landing_body(&port, &read(port.model)),
        port.position,
        &info,
    );
    nav.begin_launch().unwrap();
    model.begin_takeoff();

    let mut cleared = None;
    for frame in 0..2_000 {
        nav.advance(&cache, FRAME);
        let planet = nav.bodies[port.parent.unwrap()].clone();
        let port = nav.bodies[index].clone();
        model.move_pad_bodies(planet.position, q31(&planet), port.position, q31(&port));
        let moved = nav.follow(model.absolute_position());
        if !model.on_pad() {
            if let Some(moved) = moved {
                model.shift(moved);
            }
        }
        let keys = if frame >= THRUST_FROM {
            Keys {
                faster: true,
                ..Keys::default()
            }
        } else {
            Keys::default()
        };
        let contact = if model.on_pad() {
            model.step_pad(FRAME, &keys, tools.as_ref()).unwrap()
        } else {
            // As the game loop chooses: the body under the ship, and for a
            // starport its planet with the port as F994's sibling.
            let at = model.absolute_position();
            let parent_index = nav.landing_parent(at, info.radii().0).unwrap_or(index);
            let parent = nav.bodies[parent_index].clone();
            if parent.kind == Kind::Starport {
                let ground = nav.bodies[parent.parent.unwrap()].clone();
                model
                    .step_starport_landing(
                        FRAME,
                        &keys,
                        &landing_body(&ground, &read(ground.model)),
                        ground.position,
                        &landing_body(&parent, &read(parent.model)),
                        parent.position,
                        &info,
                        tools.as_ref(),
                    )
                    .unwrap()
            } else {
                model
                    .step_landing(
                        FRAME,
                        &keys,
                        &landing_body(&parent, &read(parent.model)),
                        parent.position,
                        &info,
                        tools.as_ref(),
                    )
                    .unwrap()
            }
        };
        if nav.takeoff.is_some() {
            let step = if nav.taking_off() {
                if model.mode() == ffe_core::traffic::state::AFTER_TAKEOFF {
                    nav.takeoff_step(i32::MAX, model.set_speed_units(), contact.flags)
                } else {
                    None
                }
            } else {
                nav.takeoff_step(contact.altitude(), model.set_speed_units(), contact.flags)
            };
            match step {
                Some(TakeoffStep::HandOff) => model.set_mode(nav.takeoff_state().unwrap()),
                Some(TakeoffStep::Cleared) => {
                    model.set_mode(0);
                    if model.on_pad() {
                        model.end_pad_takeoff();
                    }
                }
                Some(TakeoffStep::Retakeoff) => model.begin_takeoff(),
                _ => {}
            }
        }
        if cleared.is_none() && !model.on_pad() {
            cleared = Some(frame);
        } else if let Some(done) = cleared {
            // The first frame whose scan runs in free flight.
            return (done + 1, contact.flags, contact.altitude());
        }
    }
    panic!("offset {offset}: the take-off never cleared");
}

#[test]
#[ignore = "Local-only: needs FFE_WORLD_CACHE"]
fn thrusting_off_the_pad_takes_no_hull_strike_at_the_handover() {
    for offset in OFFSETS {
        let (frame, flags, altitude) = launch_and_thrust(offset);
        eprintln!("offset {offset}: frame {frame}, flags {flags:#x}, altitude {altitude} mm");
        assert_eq!(
            flags & 0x80,
            0,
            "offset {offset}: hull strike at the hand-over, frame {frame}, altitude {altitude} mm"
        );
    }
}
