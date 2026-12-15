//! Features built into Classic and Modern (`docs/notes/enhancements.md`).
//!
//! [`crate::settings::Enhancements::for_graphics`] selects the active features.
//! A feature with code of its own has
//! a folder here. `mod.rs` is what it does; `view.rs` is its drawing (a child module
//! of [`crate::screen`]).
//!
//! | Enhancement | Where its code is |
//! |---|---|
//! | 7 mission fixes | [`mission_fixes`] |
//! | 9 NPC relative speed, 10 Combat Targeting Computer | [`targeting_computer`] |
//! | 11 edge target indicator | [`edge_indicator`] |
//! | 12 enhanced galaxy map | [`galaxy_map`] |
//! | 13 fixed laser sight, 16 velocity markers | `flight_markers/` |
//! | 15 Elite Dangerous hyperspace | [`hyperspace`] |
//! | 17 mission tracker | [`mission_tracker`] |
//! | 19 market price guide | `market_average/` |
//! | 21 living galaxy and its companions | [`living_galaxy`] |
//! | 25 living planets | `living_planets/`, `ffe_core::settlement` |
//! | 27 station interiors | [`station_interiors`] |
//! | 28 holographic videos | [`holographic_video`] |
//!
//! The rest are a branch or two inside the original's own code, so there is nothing to
//! gather; search for the setting's name:
//!
//! | Enhancement | Setting | Mostly in |
//! |---|---|---|
//! | 1 turrets while paused | `turrets_paused` | `camera.rs`, `main.rs` |
//! | 2, 6, 8 missiles and ECM | `missile_launch`, `missile_swept`, `ecm_nn500` | `navigation.rs` |
//! | 3, 4, 5 autopilot | `autopilot_*` | `navigation.rs` |
//! | 18 autosave on docking | `autosave` | `main.rs` |
//! | 20 no crew requirement | `no_crew` | `ship_identity.rs` |
//! | 29 Modern weapon sounds | `weapon_sounds` | `sound.rs` (`WeaponSounds`) |
//! | 30 docking queue | `docking_queue` | `navigation.rs`, `main.rs` |

pub mod edge_indicator;
pub mod galaxy_map;
pub mod holographic_video;
pub mod hyperspace;
pub mod living_galaxy;
pub mod mission_fixes;
pub mod mission_tracker;
pub mod station_interiors;
pub mod targeting_computer;
