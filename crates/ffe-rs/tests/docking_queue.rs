//! `enhancement-30`: a docking request traffic control refused stays queued.
//! Time forwarding asks again, a ship leaving the station frees its bay, and
//! the grant is announced to the player.
//!
//! `FFE_WORLD_CACHE=<data.bin> cargo test -p ffe-rs --test docking_queue -- --ignored`

use ffe_core::traffic::Reply;
use ffe_rs::navigation::{Navigator, PLAYER};

fn cache() -> ffe_content::VerifiedCache {
    ffe_content::read(&std::fs::read(std::env::var_os("FFE_WORLD_CACHE").unwrap()).unwrap())
        .unwrap()
}

#[test]
#[ignore = "Local-only: needs the content cache (FFE_WORLD_CACHE)"]
fn a_refused_request_is_retried_and_granted_when_a_bay_frees() {
    let cache = cache();
    let mut nav = Navigator::new(&cache).unwrap();
    let station = nav.docked.expect("the sandbox starts docked at a station");
    nav.docked = None;
    let position = nav.bodies[station].position;
    nav.player_at = position;
    nav.docking_queue = true;
    // Every bay taken by an NPC, with the traffic record itself free.
    let top = nav.starport(station).bays.min(7) as u8;
    for id in 10..=10 + top {
        assert!(nav.starport(station).allocate(id).is_some());
    }
    nav.starport(station).reset();
    assert_eq!(nav.starport(station).bay_of(PLAYER), None);

    let reply = nav.request_clearance_at(station);
    assert_eq!(reply, Reply::Full, "every bay is taken");
    assert!(nav.clearance_queued(), "the refused request waits");
    assert!(!nav.clearance_granted);

    // A second of game time: still full, so the request is still queued and
    // the player holds no bay.
    nav.tick_traffic(994, 1.0);
    assert!(nav.clearance_queued());
    assert_eq!(nav.starport(station).bay_of(PLAYER), None);
    assert!(!nav.clearance_granted);

    // A docked ship launches (F651 frees its bay). The next retry takes it.
    nav.starport(station).release(10);
    nav.tick_traffic(994, 1.0);
    assert!(!nav.clearance_queued(), "the request was answered");
    assert!(nav.clearance_granted, "F656's music and 1x drop arm");
    assert!(
        nav.starport(station).bay_of(PLAYER).is_some(),
        "the freed bay is the player's"
    );
    let notice = nav.notice.as_deref().expect("the grant is announced");
    assert!(notice.contains("Clearance granted"), "{notice}");
    assert!(notice.contains("Proceed to bay"), "{notice}");

    // Off (the Classic path), F655's refusal stands and nothing waits.
    let mut plain = Navigator::new(&cache).unwrap();
    let station = plain.docked.expect("docked at a station");
    plain.docked = None;
    let position = plain.bodies[station].position;
    plain.player_at = position;
    let top = plain.starport(station).bays.min(7) as u8;
    for id in 10..=10 + top {
        assert!(plain.starport(station).allocate(id).is_some());
    }
    plain.starport(station).reset();
    assert_eq!(plain.request_clearance_at(station), Reply::Full);
    assert!(!plain.clearance_queued());
    plain.tick_traffic(994, 10.0);
    assert!(!plain.clearance_granted);
}
