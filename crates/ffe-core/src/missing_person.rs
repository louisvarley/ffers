//! F483's missing-person conversation (adverts 0x981d/0x981e) and F485-F489.
//!
//! F637 posts a fresh person "last seen" in a nearby system; F636 posts one
//! whose seed F638 remembered from a dangerous passenger advert
//! (`DATA_009006..9`, moved one slot older on each system entry by F648). The
//! advert's F646 words are the reward (whole credits), the "has an ad on this
//! board" flag (`+4`, 1 from F637 and F636's oldest slot) and the person's seed.
//!
//! A negative reputation (`DATA_008922`) gets 0x991f and only "Hang up.".
//! Otherwise 0x9941 and the answers:
//! - 0x9847 "<name> is in a cabin on my ship": F485 hands the matching passenger
//!   over (the contract ends, reputation -8) for the reward (0x9943), or 0x9946
//!   (reputation -1);
//! - 0x9848 "I saw <name> in the <system> system", one row for each of the last
//!   three systems with the seed F638 remembered there: F486 pays (0x9942) when
//!   that seed is the person's, else 0x9944 (reputation -1);
//! - 0x9849 "<name> has an ad on this board": F487 pays (0x9948) when the
//!   advert's flag is 1, else 0x9945 (reputation -1);
//! - 0x984a "I will look out for <name>": F489's 0x9947;
//! - 0x983f "Hang up.".
//!
//! A payment (F488) adds the reward, clears the advert (F535) and leaves only
//! "Hang up."; so does every wrong answer.

use crate::bulletin::{render_code, Var, World};

pub const HANG_UP: u16 = 0x983f;

/// One row of the conversation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Cabin,
    /// "I saw <name> in <system>": the seed F638 remembered there and the system.
    Saw {
        remembered: u32,
        system: u32,
    },
    HasAd,
    LookOut,
    HangUp,
}

impl Answer {
    pub fn code(self) -> u16 {
        match self {
            Answer::Cabin => 0x9847,
            Answer::Saw { .. } => 0x9848,
            Answer::HasAd => 0x9849,
            Answer::LookOut => 0x984a,
            Answer::HangUp => HANG_UP,
        }
    }
}

/// What a response does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Step {
    /// The page to print (none for the hang-up).
    pub page: Option<u16>,
    /// F488: the reward is paid (whole credits) and the advert cleared.
    pub reward: Option<u32>,
    /// `DATA_008922`'s change.
    pub reputation: i32,
    /// F485: the passenger contract for the person ends.
    pub hand_over: bool,
    /// Back to the board.
    pub hang_up: bool,
}

/// One conversation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inquiry {
    /// The board row (F535 clears it on a payment).
    pub row: usize,
    /// The person's seed (`+0x24`).
    pub seed: u32,
    /// The reward in whole credits.
    pub reward: u32,
    /// The advert's `+4` word is 1.
    pub has_ad: bool,
    /// F483's rows.
    pub answers: Vec<Answer>,
    /// A refusal, payment or wrong answer: only "Hang up." remains.
    pub closed: bool,
    /// The opening page: 0x9941, or 0x991f for an untrustworthy commander.
    pub intro: u16,
}

impl Inquiry {
    /// F483 for an advert with `reward`, its `+4` flag and the person's `seed`.
    /// `recent` is the systems one, two and three jumps back and `remembered`
    /// `DATA_009006..9` (slots 1..3 pair with them).
    pub fn open(
        row: usize,
        reward: u32,
        flag: u32,
        seed: u32,
        reputation: i32,
        recent: [u32; 3],
        remembered: [u32; 4],
    ) -> Self {
        if reputation < 0 {
            return Self {
                row,
                seed,
                reward,
                has_ad: flag == 1,
                answers: vec![Answer::HangUp],
                closed: true,
                intro: 0x991f,
            };
        }
        let mut answers = vec![Answer::Cabin];
        // F483 stops at the first system it has no record of.
        for (k, system) in recent.iter().enumerate() {
            if *system == 0 {
                break;
            }
            answers.push(Answer::Saw {
                remembered: remembered[k + 1],
                system: *system,
            });
        }
        answers.extend([Answer::HasAd, Answer::LookOut, Answer::HangUp]);
        Self {
            row,
            seed,
            reward,
            has_ad: flag == 1,
            answers,
            closed: false,
            intro: 0x9941,
        }
    }

    pub fn rows(&self) -> Vec<Answer> {
        if self.closed {
            vec![Answer::HangUp]
        } else {
            self.answers.clone()
        }
    }

    /// One answer. `aboard` is whether a passenger contract for the person is
    /// active (F485's search).
    pub fn respond(&mut self, answer: Answer, aboard: bool) -> Step {
        let mut step = Step {
            page: None,
            reward: None,
            reputation: 0,
            hand_over: false,
            hang_up: false,
        };
        if self.closed || answer == Answer::HangUp {
            step.hang_up = true;
            return step;
        }
        let paid = |step: &mut Step, page: u16, reward: u32| {
            step.page = Some(page);
            step.reward = Some(reward);
        };
        match answer {
            Answer::Cabin if aboard => {
                step.hand_over = true;
                step.reputation = -8;
                paid(&mut step, 0x9943, self.reward);
                self.closed = true;
            }
            Answer::Cabin => {
                step.page = Some(0x9946);
                step.reputation = -1;
                self.closed = true;
            }
            Answer::Saw { remembered, .. } if remembered == self.seed => {
                paid(&mut step, 0x9942, self.reward);
                self.closed = true;
            }
            Answer::Saw { .. } => {
                step.page = Some(0x9944);
                step.reputation = -1;
                self.closed = true;
            }
            Answer::HasAd if self.has_ad => {
                paid(&mut step, 0x9948, self.reward);
                self.closed = true;
            }
            Answer::HasAd => {
                step.page = Some(0x9945);
                step.reputation = -1;
                self.closed = true;
            }
            Answer::LookOut => step.page = Some(0x9947),
            Answer::HangUp => step.hang_up = true,
        }
        step
    }

    /// A page or row with the person's name (slot 3), the reward (V3) or, for
    /// a sighting row, the system (slot 2).
    pub fn text(&self, code: u16, answer: Option<Answer>, world: &World<'_>) -> String {
        let third = match answer {
            Some(Answer::Saw { system, .. }) => Var::System(system),
            _ => Var::Int(i64::from(self.reward)),
        };
        let vars = [
            Var::Int(i64::from(self.reward)),
            Var::Int(0),
            third,
            Var::Seed(self.seed),
            Var::Int(0),
        ];
        render_code(code, &vars, world)
            .unwrap_or_default()
            .trim_start_matches('\r')
            .to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn f483_lists_a_sighting_per_recent_system() {
        let inquiry = Inquiry::open(2, 120, 0, 77, 0, [10, 20, 0], [0, 77, 5, 6]);
        assert_eq!(inquiry.intro, 0x9941);
        let codes: Vec<u16> = inquiry.rows().iter().map(|a| a.code()).collect();
        assert_eq!(codes, [0x9847, 0x9848, 0x9848, 0x9849, 0x984a, HANG_UP]);
        let refused = Inquiry::open(2, 120, 0, 77, -1, [10, 20, 30], [0; 4]);
        assert_eq!(
            (refused.intro, refused.rows()),
            (0x991f, vec![Answer::HangUp])
        );
    }

    #[test]
    fn the_right_answer_pays_and_a_wrong_one_costs_reputation() {
        let mut inquiry = Inquiry::open(2, 120, 0, 77, 0, [10, 20, 0], [0, 77, 5, 6]);
        let saw = inquiry.rows()[1];
        let step = inquiry.respond(saw, false);
        assert_eq!(
            (step.page, step.reward, step.reputation),
            (Some(0x9942), Some(120), 0)
        );
        assert!(inquiry.closed);

        let mut inquiry = Inquiry::open(2, 120, 0, 77, 0, [10, 20, 0], [0, 77, 5, 6]);
        let wrong = inquiry.rows()[2];
        let step = inquiry.respond(wrong, false);
        assert_eq!(
            (step.page, step.reward, step.reputation),
            (Some(0x9944), None, -1)
        );

        let mut inquiry = Inquiry::open(2, 120, 1, 77, 0, [0; 3], [0; 4]);
        let step = inquiry.respond(Answer::HasAd, false);
        assert_eq!((step.page, step.reward), (Some(0x9948), Some(120)));

        let mut inquiry = Inquiry::open(2, 120, 0, 77, 0, [0; 3], [0; 4]);
        let step = inquiry.respond(Answer::Cabin, true);
        assert!(step.hand_over);
        assert_eq!(
            (step.page, step.reward, step.reputation),
            (Some(0x9943), Some(120), -8)
        );

        let mut inquiry = Inquiry::open(2, 120, 0, 77, 0, [0; 3], [0; 4]);
        assert_eq!(inquiry.respond(Answer::LookOut, false).page, Some(0x9947));
        assert!(!inquiry.closed);
    }
}
