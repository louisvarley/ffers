//! F1034: live cargo without the Cargo Bay Life Support.
//!
//! F1033 calls F1034 for the player in free flight. Without general bit 17 it
//! turns one tonne of slaves (cargo word 12, `DATA_008900`) into fertiliser
//! (word 9, `DATA_008898`) and one tonne of live animals (word 11,
//! `DATA_008899`) into animal meat (word 4, `DATA_008897`), each call
//! (`ffe.asm:76284-76302`).

/// Cargo words: animal meat, fertiliser, live animals, slaves.
pub const ANIMAL_MEAT: usize = 4;
pub const FERTILISER: usize = 9;
pub const LIVE_ANIMALS: usize = 11;
pub const SLAVES: usize = 12;

/// One F1034 call over the hold.
pub fn spoil(hold: &mut [u16]) {
    let mut turn = |from: usize, to: usize| {
        if hold.get(from).is_some_and(|tonnes| *tonnes > 0) && to < hold.len() {
            hold[from] -= 1;
            hold[to] = hold[to].saturating_add(1);
        }
    };
    turn(SLAVES, FERTILISER);
    turn(LIVE_ANIMALS, ANIMAL_MEAT);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_tonne_of_each_spoils_per_call() {
        let mut hold = vec![0u16; 33];
        hold[SLAVES] = 2;
        hold[LIVE_ANIMALS] = 1;
        spoil(&mut hold);
        assert_eq!((hold[SLAVES], hold[FERTILISER]), (1, 1));
        assert_eq!((hold[LIVE_ANIMALS], hold[ANIMAL_MEAT]), (0, 1));
        spoil(&mut hold);
        spoil(&mut hold);
        assert_eq!((hold[SLAVES], hold[FERTILISER]), (0, 2));
        assert_eq!(hold[ANIMAL_MEAT], 1);
        let mut empty: Vec<u16> = Vec::new();
        spoil(&mut empty);
    }
}
