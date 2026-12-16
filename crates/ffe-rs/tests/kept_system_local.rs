//! The current system is created once and moved on by the clock: it must stay
//! what creating it afresh gives.

use ffe_rs::navigation::{self, Navigator};

#[test]
#[ignore = "Local-only: needs the content cache"]
fn a_kept_system_matches_one_made_afresh() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let content =
        ffe_content::read(&std::fs::read(root.join(".cache/ui11/data.bin")).unwrap()).unwrap();
    ffe_core::earth::set_enabled(true);
    let mut nav = Navigator::new_game(&content, navigation::DEFAULT_START_TYPE).unwrap();
    // A new Navigator has kept nothing, so its first frame creates the system.
    let mut fresh = Navigator::new_game(&content, navigation::DEFAULT_START_TYPE).unwrap();
    for _ in 0..200 {
        nav.advance(&content, 3600.0);
    }
    fresh.advance(&content, 200.0 * 3600.0);
    assert!(nav.bodies.len() > 5);
    for (kept, made) in nav.bodies.iter().zip(&fresh.bodies) {
        assert_eq!(kept.position, made.position, "{}", kept.name);
        assert_eq!(kept.orientation, made.orientation, "{}", kept.name);
    }
    let from = std::time::Instant::now();
    for _ in 0..100 {
        nav.advance(&content, 0.016);
    }
    println!("100 frames in {:?}", from.elapsed());
}
