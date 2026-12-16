//! `--debug-start` against the local content cache.

use ffe_rs::debug_start::{self, DebugStart};
use std::collections::BTreeMap;

#[test]
#[ignore = "Local-only: needs the content cache"]
fn a_new_game_starts_wherever_and_in_whatever_it_is_told() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let content =
        ffe_content::read(&std::fs::read(root.join(".cache/ui11/data.bin")).unwrap()).unwrap();
    // As the launcher does it, quiet about the systems that cannot be made.
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let started = std::time::Instant::now();
    let list = debug_start::catalogue(&content).unwrap();
    std::panic::set_hook(hook);
    let mut kinds = BTreeMap::new();
    for port in &list.ports {
        kinds.entry(port.biome).or_insert_with(Vec::new).push(port);
    }
    println!(
        "{} ports, {} ships in {:?}; skipped {:?}",
        list.ports.len(),
        list.ships.len(),
        started.elapsed(),
        list.skipped
    );
    let find = |name: &str| {
        debug_start::items()
            .find(|(_, item)| item.name == name)
            .unwrap()
            .0
    };
    let kit = vec![
        find("Navigation computer"),
        find("Automatic Pilot"),
        find("1MW Pulse Laser"),
        find("Shield Generator"),
    ];
    let ship = list.ships.iter().find(|ship| ship.cargo > 100).unwrap();
    let mut failures = Vec::new();
    for (kind, ports) in &kinds {
        println!(
            "{kind}: {} e.g. {} in {}",
            ports.len(),
            ports[0].name,
            ports[0].system
        );
        // One in twenty of each kind.
        for port in ports.iter().step_by(20) {
            let debug = DebugStart {
                place: Some(port.place),
                ship: Some(ship.model),
                cash: Some(123_456),
                items: Some(kit.clone()),
                fuel: Some(7),
            };
            let made = debug_start::navigator(&content, 0, Some(&debug)).and_then(|nav| {
                debug_start::new_commander(&content, &nav, 0, Some(&debug))
                    .map(|(state, _)| (nav, state))
            });
            match made {
                Ok((nav, state)) => {
                    let docked = &nav.bodies[nav.docked.unwrap()];
                    assert_eq!(docked.name, port.name);
                    assert_eq!(nav.current_system_code(), port.place.system);
                    assert_eq!(state.credits, 123_456);
                    assert_eq!(state.ship, ship.model);
                    assert_eq!(state.hold[ffe_core::hyperspace::HYDROGEN], 7);
                    assert_eq!(state.loadout.shield_generators, 1);
                    assert!(state.loadout.validate());
                    assert!(nav.hold(&content, state.ship) == ship.cargo);
                    ffe_rs::navigation::Navigator::from_save(&content, &nav.save_state())
                        .unwrap_or_else(|error| panic!("{}: {error}", port.name));
                }
                Err(error) => failures.push(format!("{} ({kind}): {error}", port.name)),
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}
