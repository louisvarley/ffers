//! Every optional enhancement, in one list: what the launcher says about it, which
//! graphics engines it supports and what it needs. The on/off switches are
//! [`crate::settings::Enhancements`]; each entry's `key` is one of its `KEYS`.
//!
//! An enhancement acts only while it is switched on **and** supports the engine in
//! use ([`active`]). A choice made for one engine is kept while the other runs.
//! One that changes play (not just the picture) must support both, so that
//! switching engines never changes the rules.

use crate::modern::Graphics;
use crate::settings::Enhancements;

/// The graphics engines an enhancement works with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Engines {
    Both,
    ClassicOnly,
    ModernOnly,
}

impl Engines {
    pub fn supports(self, graphics: Graphics) -> bool {
        match self {
            Self::Both => true,
            Self::ClassicOnly => graphics == Graphics::Classic,
            Self::ModernOnly => graphics == Graphics::Modern,
        }
    }
}

/// One enhancement.
pub struct Entry {
    /// Its `enhancement.<key>` setting.
    pub key: &'static str,
    pub engines: Engines,
    pub title: &'static str,
    pub about: &'static str,
    /// A tip shown under the description.
    pub note: Option<&'static str>,
    /// The key of an enhancement this one has no effect without.
    pub needs: Option<&'static str>,
}

/// A category of related enhancements, in display order.
pub struct Group {
    pub heading: &'static str,
    /// One line under the heading.
    pub blurb: &'static str,
    pub entries: &'static [Entry],
    /// The group ends with the Living galaxy's density and ship-cap settings.
    pub living_settings: bool,
}

/// `Living galaxy`'s key, which its companions and traffic settings need.
pub const LIVING_GALAXY: &str = "living_galaxy";

pub const GROUPS: [Group; 7] = [
    Group {
        heading: "Combat",
        blurb: "Weapons, missiles and targeting.",
        living_settings: false,
        entries: &[
            Entry {
                key: "npc_labels",
                engines: Engines::Both,
                title: "Combat Targeting Computer",
                about: "A dashboard button lists the ships around you, coloured by threat; \
                        click one to target it. The selected ship's readout shows its \
                        registration and commander.",
                note: None,
                needs: None,
            },
            Entry {
                key: "npc_speed",
                engines: Engines::Both,
                title: "NPC relative speed",
                about: "The selected ship's hull and shield readout also shows its speed \
                        relative to yours.",
                note: None,
                needs: None,
            },
            Entry {
                key: "edge_indicator",
                engines: Engines::Both,
                title: "Edge target indicator",
                about: "An arrow at the edge of the view points to the selected target when \
                        it is off screen.",
                note: None,
                needs: None,
            },
            Entry {
                key: "laser_sight",
                engines: Engines::Both,
                title: "Fixed laser sight",
                about: "In first-person views (front, rear and turrets) the laser is drawn as \
                        a clean line from the bottom of the view to the reticle instead of from \
                        the gun mount. External views are unchanged.",
                note: None,
                needs: None,
            },
            Entry {
                key: "turrets_paused",
                engines: Engines::Both,
                title: "Turrets turn while paused",
                about: "Turrets keep tracking their target while time is paused.",
                note: None,
                needs: None,
            },
            Entry {
                key: "missile_launch",
                engines: Engines::Both,
                title: "Missiles ignore their launcher",
                about: "A missile's collision test ignores the ship that fired it, so it never \
                        hits its own launcher as it leaves.",
                note: None,
                needs: None,
            },
            Entry {
                key: "missile_swept",
                engines: Engines::Both,
                title: "Missiles use swept collision",
                about: "A missile is tested along its whole path each frame, so a fast missile \
                        cannot step past a thin target between two checks.",
                note: None,
                needs: None,
            },
            Entry {
                key: "ecm_nn500",
                engines: Engines::Both,
                title: "ECM stops NN500 missiles",
                about: "The ECM can disable NN500-series missiles as well as the standard ones.",
                note: None,
                needs: None,
            },
        ],
    },
    Group {
        heading: "Flight",
        blurb: "What the cockpit shows while you fly.",
        living_settings: false,
        entries: &[Entry {
            key: "velocity_markers",
            engines: Engines::Both,
            title: "Velocity markers",
            about: "The velocity marker shows which way you are moving in every first-person \
                    view, not just the front, and a white ring, open at the top and bottom, marks the opposite \
                    direction: point the nose at it to brake.",
            note: None,
            needs: None,
        }],
    },
    Group {
        heading: "Autopilot",
        blurb: "How the autopilot plans, brakes and avoids collisions.",
        living_settings: false,
        entries: &[
            Entry {
                key: "autopilot_waypoint",
                engines: Engines::Both,
                title: "Route around planets",
                about: "Before each leg the autopilot checks the path against nearby bodies and \
                        adds a waypoint when the direct line would hit one, such as a trip \
                        between two ports on the same planet.",
                note: None,
                needs: None,
            },
            Entry {
                key: "autopilot_braking",
                engines: Engines::Both,
                title: "Brake with retro thrust and gravity",
                about: "The braking point is worked out from the ship's weaker retro thrust and \
                        the local gravity, whatever the time acceleration, so approaches do not \
                        overshoot into the ground.",
                note: None,
                needs: None,
            },
            Entry {
                key: "autopilot_collisions",
                engines: Engines::Both,
                title: "Collision test against every body",
                about: "Collisions are tested against every body in range, not just the one the \
                        ship is flying relative to. A starport's own pads always come first.",
                note: None,
                needs: None,
            },
        ],
    },
    Group {
        heading: "Missions",
        blurb: "Contract fixes and tracking.",
        living_settings: false,
        entries: &[
            Entry {
                key: "mission_tracker",
                engines: Engines::Both,
                title: "Mission tracker",
                about: "Your most urgent contract stays at the top of the flight view: where to \
                        go, how many jumps and how long is left. Every contract's destination is \
                        marked on the galaxy map; click it to plot a course.",
                note: Some("The map markers need the Enhanced galaxy map."),
                needs: None,
            },
            Entry {
                key: "mission_fixes",
                engines: Engines::Both,
                title: "Mission fixes",
                about: "Corrections from the known-issues list: assassination kill credit, \
                        hitch-hiker completion, early medals, the hidden Alioth deadline, \
                        blocked docking bays, and mission dialogues under accelerated time.",
                note: None,
                needs: None,
            },
        ],
    },
    Group {
        heading: "Navigation",
        blurb: "The galaxy map and hyperspace.",
        living_settings: false,
        entries: &[
            Entry {
                key: "enhanced_galaxy_map",
                engines: Engines::Both,
                title: "Enhanced galaxy map",
                about: "A clearer, modern galaxy map with multi-jump route planning, system \
                        information, and markers for Sol and your current location.",
                note: Some("Best with Elite Dangerous hyperspace."),
                needs: None,
            },
            Entry {
                key: "hyperspace_streaks",
                engines: Engines::Both,
                title: "Elite Dangerous hyperspace",
                about: "Hyperspace with streaking stars, a countdown and new sounds, inspired by \
                        Elite Dangerous.",
                note: None,
                needs: None,
            },
        ],
    },
    Group {
        heading: "Stations",
        blurb: "Markets, saving and crew.",
        living_settings: false,
        entries: &[
            Entry {
                key: "market_average",
                engines: Engines::Both,
                title: "Market price guide",
                about: "Each market price is marked against the galactic average: a green down \
                        arrow when it is cheap here, an orange up arrow when it is dear, a dash \
                        when it is within 10%. The average of the commodity you point at shows at \
                        the lower left (the selected one when the pointer is off the list).",
                note: None,
                needs: None,
            },
            Entry {
                key: "autosave",
                engines: Engines::Both,
                title: "Autosave on docking",
                about: "Saves to its own Autosave slot every time you dock at a station or land \
                        at a starport. Your own saves are never touched.",
                note: None,
                needs: None,
            },
            Entry {
                key: "no_crew",
                engines: Engines::Both,
                title: "No crew requirement",
                about: "Larger ships can launch without their full crew. In the original you \
                        must hire exactly the crew the ship needs from the bulletin board before \
                        you may launch.",
                note: None,
                needs: None,
            },
        ],
    },
    Group {
        heading: "Living galaxy",
        blurb: "Named ships with their own journeys, fights and radio.",
        living_settings: true,
        entries: &[
            Entry {
                key: LIVING_GALAXY,
                engines: Engines::Both,
                title: "Living galaxy",
                about: "Ships become people with names, jobs and journeys. Traders fly real \
                        routes between systems and move on whether or not you are there; \
                        liners, freighter convoys, miners, patrols and smugglers have their own \
                        business. Added on top of the original's traffic, never replacing it, \
                        and never touching mission ships.",
                note: Some("Uses its own random numbers: the original's traffic is unchanged."),
                needs: None,
            },
            Entry {
                key: "living_persistent",
                engines: Engines::Both,
                title: "Persistent NPCs",
                about: "Saves remember every ship's identity and journey in a .galaxy.json file \
                        beside the save, so a trader you met is found again where its journey \
                        took it. Off, the galaxy starts afresh each session.",
                note: None,
                needs: Some(LIVING_GALAXY),
            },
            Entry {
                key: "living_conflict",
                engines: Engines::Both,
                title: "NPC conflict",
                about: "Pirates attack traders, police answer distress calls and call for help \
                        when outnumbered, bounty hunters chase wanted ships and navies clash at \
                        borders. Ships value their lives: they dump cargo, flee, eject and \
                        remember who helped or hurt them.",
                note: None,
                needs: Some(LIVING_GALAXY),
            },
            Entry {
                key: "living_radio",
                engines: Engines::Both,
                title: "Radio chatter",
                about: "Radio messages in the message area: clearance requests, maydays, police \
                        warnings, pirate demands, thanks. Every message comes from something \
                        that actually happened, and chatter is rate limited.",
                note: None,
                needs: Some(LIVING_GALAXY),
            },
            Entry {
                key: "living_planets",
                engines: Engines::ModernOnly,
                title: "Living planets",
                about: "Populated planets grow settlements round their starports, made from                         the system's population: a world of billions has dense cities with                         towers and streets, one of thousands a few farms and a hamlet, an                         airless one sealed domes. Every planet is built the same way each                         visit. Seen from low altitude; nothing changes in play.",
                note: Some("Display only. Works on its own, with or without the living galaxy."),
                needs: None,
            },
        ],
    },
];

/// Every entry, in display order.
pub fn entries() -> impl Iterator<Item = &'static Entry> {
    GROUPS.iter().flat_map(|group| group.entries)
}

/// The entry for `key`.
pub fn entry(key: &str) -> Option<&'static Entry> {
    entries().find(|entry| entry.key == key)
}

/// The switches that act under `graphics`: those on in `chosen` whose enhancement
/// supports that engine.
pub fn active(mut chosen: Enhancements, graphics: Graphics) -> Enhancements {
    for entry in entries() {
        if !entry.engines.supports(graphics) {
            if let Some(on) = chosen.by_key(entry.key) {
                *on = false;
            }
        }
    }
    chosen
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_setting_is_listed_exactly_once() {
        let mut listed: Vec<&str> = entries().map(|entry| entry.key).collect();
        let mut keys = Enhancements::KEYS.to_vec();
        listed.sort_unstable();
        keys.sort_unstable();
        assert_eq!(listed, keys);
        for needed in entries().filter_map(|entry| entry.needs) {
            assert!(entry(needed).is_some(), "{needed} is not an enhancement");
        }
    }

    #[test]
    fn an_unsupported_enhancement_is_off_under_that_engine_only() {
        let mut chosen = Enhancements::default();
        for key in Enhancements::KEYS {
            *chosen.by_key(key).unwrap() = true;
        }
        for graphics in [Graphics::Classic, Graphics::Modern] {
            let mut acting = active(chosen, graphics);
            for entry in entries() {
                assert_eq!(
                    *acting.by_key(entry.key).unwrap(),
                    entry.engines.supports(graphics),
                    "{} under {graphics:?}",
                    entry.key
                );
            }
        }
    }
}
