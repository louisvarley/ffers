//! The player ship's identity words: the `+0xa0` seed, F791's `+0x124`
//! registration and the crew requirement `+0x502c`.
//!
//! F996 (the new game, `ffe.asm:73975`) sets `+0xa0` to its argument times
//! 0x4a0d, writes F791(0x12, seed) into `+0x124` and F998's caller sets the
//! requirement from the hull statistics (`ffe.asm:74232`). F441 (a purchase,
//! `ffe.asm:30790-30930`) does the same with the bought stock row's word, which
//! F439's View page already shows as the "Registration Code". The crew members
//! are kept: a smaller ship can leave the commander over-crewed.

use crate::flight::Flight;
use ffe_core::crew::Crew;
use ffe_core::names::{self, Names};

/// F996's argument for each start (`DATA_008881`): 2 → 0x4a0d, 3 → 0x941a, and
/// 1 or any other start 0xde27 (`ffe.asm:74058-74162`).
pub fn start_argument(start_type: Option<u8>) -> u32 {
    match start_type {
        Some(2) => 0x4a0d,
        Some(3) => 0x941a,
        _ => 0xde27,
    }
}

/// F996's `+0xa0` for a start: the argument times 0x4a0d.
pub fn start_seed(start_type: Option<u8>) -> u32 {
    start_argument(start_type).wrapping_mul(0x4a0d)
}

/// F791 kind 0x12 for `seed`: the `AB-123` registration. `None` without the
/// cache's name table.
pub fn registration(cache: &ffe_content::VerifiedCache, seed: u32) -> Option<String> {
    let names = Names::new(cache.asset("base:text/names")?).ok()?;
    names
        .generate(names::kind::SHIP, seed)
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .filter(|text| !text.is_empty())
}

/// The hull statistics' crew word (`+0x10` of the 48-byte `base:ship/stats`
/// record, F439's "Crew" line).
pub fn crew_word(cache: &ffe_content::VerifiedCache, model: u32) -> Option<i16> {
    let stats = cache.asset("base:ship/stats")?;
    let at = 48 * model as usize + 0x10;
    let bytes = stats.get(at..at + 2)?;
    Some(i16::from_le_bytes([bytes[0], bytes[1]]))
}

/// The requirement for the player's current hull.
pub fn required(cache: &ffe_content::VerifiedCache, model: u32) -> u8 {
    crew_word(cache, model).map_or(0, Crew::required_for)
}

/// Give `state` the words a save from before them lacks: the start's seed and
/// registration when no script or purchase has set them, and the requirement
/// of the current hull with no members. A state that already has them is left
/// alone.
pub fn ensure(state: &mut Flight, cache: &ffe_content::VerifiedCache, start_type: Option<u8>) {
    if state.script_seed == 0 && state.script_name.is_none() {
        let seed = start_seed(start_type);
        state.script_seed = seed as i32;
        state.script_name = registration(cache, seed);
    } else if state.script_name.is_none() {
        state.script_name = registration(cache, state.script_seed as u32);
    }
    if state.crew.is_none() {
        state.crew = Some(Crew {
            required: required(cache, state.ship),
            ..Crew::default()
        });
    }
}

/// F996 for a new commander: the start's seed, registration and the hull's
/// requirement, with no crew.
pub fn new_game(state: &mut Flight, cache: &ffe_content::VerifiedCache, start_type: Option<u8>) {
    let seed = start_seed(start_type);
    state.script_seed = seed as i32;
    state.script_name = registration(cache, seed);
    state.crew = Some(Crew {
        required: required(cache, state.ship),
        ..Crew::default()
    });
}

/// F441 for a purchase: the bought row's seed and registration and the new
/// hull's requirement; the members stay aboard.
pub fn bought(
    state: &mut Flight,
    cache: &ffe_content::VerifiedCache,
    purchase: &ffe_core::shipyard::Purchase,
) {
    let seed = purchase.ship_seed();
    state.script_seed = seed as i32;
    state.script_name = registration(cache, seed);
    let mut crew = state.crew.take().unwrap_or_default();
    crew.required = required(cache, purchase.model);
    state.crew = Some(crew);
}

/// F381/F1056's launch test, `None` when the launch may go ahead. `ignore` is
/// `enhancement-20` (no crew requirement).
pub fn launch_refusal(state: &Flight, ignore: bool) -> Option<&'static str> {
    if ignore {
        return None;
    }
    let crew = state.crew.as_ref()?;
    (!crew.launch_ok()).then_some("You cannot launch without the correct number of crew.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_starts_seed_their_ships_as_f996_does() {
        assert_eq!(start_seed(Some(2)), 0x4a0d_u32.wrapping_mul(0x4a0d));
        assert_eq!(start_seed(Some(3)), 0x941a_u32.wrapping_mul(0x4a0d));
        assert_eq!(start_seed(Some(1)), 0xde27_u32.wrapping_mul(0x4a0d));
        assert_eq!(start_seed(None), 0xde27_u32.wrapping_mul(0x4a0d));
    }

    #[test]
    fn the_launch_needs_the_exact_crew_unless_the_enhancement_is_on() {
        let mut state = Flight::default();
        assert_eq!(
            launch_refusal(&state, false),
            None,
            "no crew words: no test"
        );
        state.crew = Some(Crew {
            required: 2,
            ..Crew::default()
        });
        assert!(launch_refusal(&state, false).is_some());
        assert_eq!(launch_refusal(&state, true), None);
        let crew = state.crew.as_mut().unwrap();
        crew.members
            .push(ffe_core::crew::Member { seed: 1, wage: 50 });
        crew.members
            .push(ffe_core::crew::Member { seed: 2, wage: 50 });
        assert_eq!(launch_refusal(&state, false), None);
    }
}
