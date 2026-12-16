//! Local-only frame checks for the flight markers the other view tests do not
//! pin: `enhancement-13`'s fixed laser sight line and `enhancement-16`'s
//! retrograde marker.
//!
//! `FFE_WORLD_CACHE=<data.bin> FFE_SHOT_DIR=<dir> cargo test -p ffe-rs --test
//! reticle_view -- --ignored --nocapture`

use ffe_rs::camera::{ViewMode, ViewState};
use ffe_rs::flight::{Flight, Mode};
use ffe_rs::screen::Screen;

fn cache() -> ffe_content::VerifiedCache {
    ffe_content::read(&std::fs::read(std::env::var_os("FFE_WORLD_CACHE").unwrap()).unwrap())
        .unwrap()
}

fn flight() -> Flight {
    let mut state = Flight {
        mode: Mode::Flight,
        position: [0.0; 3],
        velocity: [0.0, 0.0, 100.0],
        system_flight: true,
        ship: ffe_rs::navigation::NEW_GAME_SHIP,
        ..Flight::default()
    };
    state.axes = Some([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]);
    state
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

fn changed(before: &[u32], after: &[u32], x0: i32, x1: i32, y0: i32, y1: i32) -> usize {
    (y0.max(0)..y1.min(200))
        .flat_map(|y| (x0.max(0)..x1.min(320)).map(move |x| (x, y)))
        .filter(|(x, y)| {
            let at = *y as usize * 320 + *x as usize;
            before[at] != after[at]
        })
        .count()
}

#[test]
#[ignore = "Local-only: needs the content cache (FFE_WORLD_CACHE)"]
fn the_fixed_laser_sight_line_draws_from_the_view_foot_to_the_reticle() {
    let cache = cache();
    let mut screen = Screen::new(&cache).unwrap();
    let state = flight();
    let views = ViewState {
        mode: ViewMode::Front,
        ..ViewState::default()
    };
    screen.lasers = [ffe_core::laser::PULSE_1MW, 0, 0, 0];
    screen.fixed_laser = true;
    screen.beam = Some(ffe_rs::combat::beam(&state, None, ViewMode::Front, [0, 0]));

    screen.draw(&state, views, None, true, "");
    let with_sight = screen.logical_pixels().to_vec();
    save(&screen, "reticle-fixed-sight.ppm");
    screen.beam = None;
    screen.draw(&state, views, None, true, "");
    let none = screen.logical_pixels().to_vec();
    // The line runs from (160,156) up to the reticle at (160,79).
    assert!(
        changed(&none, &with_sight, 160, 161, 79, 157) > 60,
        "the fixed sight line did not draw"
    );
}

#[test]
#[ignore = "Local-only: needs the content cache (FFE_WORLD_CACHE)"]
fn the_velocity_and_retrograde_markers_draw_opposite_each_other() {
    let cache = cache();
    let mut screen = Screen::new(&cache).unwrap();
    let mut state = flight();
    let views = ViewState::default();

    state.velocity = [0.0, 0.0, 100.0];
    screen.draw(&state, views, None, true, "");
    let centre = screen.logical_pixels().to_vec();
    state.velocity = [20.0, 10.0, 100.0];
    screen.draw(&state, views, None, true, "");
    let prograde = screen.logical_pixels().to_vec();
    save(&screen, "reticle-velocity.ppm");
    assert!(
        changed(&centre, &prograde, 0, 320, 0, 158) > 10,
        "the velocity marker did not follow the velocity"
    );

    // Point the ship backwards: the retrograde marker is the one in view.
    state.velocity = [20.0, 10.0, -100.0];
    screen.velocity_markers = true;
    screen.draw(&state, views, None, true, "");
    let retrograde = screen.logical_pixels().to_vec();
    save(&screen, "reticle-retrograde.ppm");
    screen.velocity_markers = false;
    screen.draw(&state, views, None, true, "");
    let without = screen.logical_pixels().to_vec();
    assert!(
        changed(&without, &retrograde, 0, 320, 0, 158) > 10,
        "the retrograde marker did not draw"
    );
}
