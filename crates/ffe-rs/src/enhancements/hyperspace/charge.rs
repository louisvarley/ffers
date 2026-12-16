//! The drive's charge between H and the jump.
//!
//! It is counted in the frame times the game clock runs on, never the wall clock: a pause,
//! a preference page or lost focus holds it, and a recorded session replays it on the same
//! frame. Time acceleration does not hurry it, because the ship's turn onto its heading
//! and the charge's sound run at 1x too.

use super::streaks::{ALIGN_GIVE_UP_SECONDS, CHARGE_SECONDS};

/// A charge under way, holding what the jump will fly (`legs`).
#[derive(Debug, Clone, PartialEq)]
pub struct Charge<L> {
    pub legs: L,
    waited: f64,
}

impl<L> Charge<L> {
    pub fn new(legs: L) -> Self {
        Self { legs, waited: 0.0 }
    }

    /// One frame of game-clock time, in seconds.
    pub fn advance(&mut self, seconds: f64) {
        self.waited += seconds.max(0.0);
    }

    /// Seconds of charge still to run, for the countdown (negative once past it).
    pub fn left(&self) -> f64 {
        CHARGE_SECONDS - self.waited
    }

    /// Whether the jump starts: charged and on its heading, or given up on turning.
    pub fn ready(&self, aligned: bool) -> bool {
        self.waited >= CHARGE_SECONDS && (aligned || self.waited >= ALIGN_GIVE_UP_SECONDS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Game seconds until an aligned ship jumps at a steady frame time.
    fn jump_after(frame: f64) -> f64 {
        let mut charge = Charge::new(());
        let mut frames = 0u32;
        while !charge.ready(true) {
            charge.advance(frame);
            frames += 1;
        }
        f64::from(frames) * frame
    }

    #[test]
    fn the_jump_comes_at_the_same_game_time_at_any_frame_rate() {
        for frame in [1.0 / 30.0, 1.0 / 60.0, 1.0 / 144.0, 0.1] {
            let at = jump_after(frame);
            assert!((at - CHARGE_SECONDS).abs() <= frame + 1e-9, "{frame}: {at}");
        }
    }

    #[test]
    fn a_charge_that_is_not_advanced_never_jumps() {
        // Paused: the loop does not call `advance`, however long it waits.
        let charge = Charge::new(());
        assert!(!charge.ready(true));
        assert_eq!(charge.left(), CHARGE_SECONDS);
    }

    #[test]
    fn a_ship_still_turning_is_let_go_at_the_give_up_time() {
        let mut charge = Charge::new(());
        charge.advance(CHARGE_SECONDS);
        assert!(charge.ready(true));
        assert!(!charge.ready(false));
        charge.advance(ALIGN_GIVE_UP_SECONDS - CHARGE_SECONDS);
        assert!(charge.ready(false));
    }
}
