//! F552's "Contact Local Police" conversation and F543-F551's answers.
//!
//! With a fine owed in this jurisdiction (`DATA_009095[DATA_008996]`), F552
//! greets the commander with 0x9949 ("I'm Sergeant <name> of the <station>
//! Police...") and lists 0x984b..0x9852: pay, pay later, deny, plead ignorance,
//! three bribes and hang up. With none it says 0x9953 and offers only "Hang up.".
//! F543 keeps the station's `+0xa0` rotated left 12 (F504) in `+0x48f0`: the
//! sergeant's surname (F791 kind 4) and F551's bribe roll, so a station's
//! sergeant always answers a given bribe the same way.

use crate::bulletin::{render_code, Var, World};
use crate::npc::Legal;

/// F552's rows with a fine owed.
pub const ROWS: [u16; 8] = [
    0x984b, 0x984c, 0x984d, 0x984e, 0x984f, 0x9850, 0x9851, HANG_UP,
];
/// 0x9852 "Hang up.".
pub const HANG_UP: u16 = 0x9852;
/// F552's greeting with a fine owed.
pub const GREETING: u16 = 0x9949;
/// F552's page with nothing owed.
pub const NOTHING_OWED: u16 = 0x9953;
/// F551's offence on a failed bribe: "Attempted bribery".
pub const ATTEMPTED_BRIBERY: usize = 6;
/// F546: "I didn't do it" adds $250.0 (tenths).
pub const DENIAL_FINE: u32 = 0x9c4;
/// F551: a refused bribe adds $2000.0 (tenths).
pub const BRIBE_FINE: u32 = 0x4e20;

/// F548-F550's bribes: the row, F921's range (a bribe works when the roll is
/// 0, so 1 in 20, 1 in 6 and 1 in 2) and the amount in tenths.
pub const BRIBES: [(u16, u32, u32); 3] =
    [(0x984f, 0x14, 0x64), (0x9850, 6, 0x1f4), (0x9851, 2, 0x9c4)];

/// What a response does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Print page `code` with `money` (tenths) in V3; `offence` is an offence
    /// the caller records (F237).
    Say {
        code: u16,
        money: u32,
        offence: Option<usize>,
    },
    /// Back to the services.
    HangUp,
}

/// One visit to the desk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Desk {
    /// `+0x48f0`: the station's `+0xa0` rotated left 12.
    pub seed: u32,
    /// The jurisdiction (`DATA_008996`).
    pub jurisdiction: usize,
    /// Only "Hang up." remains (nothing owed, paid, or put off).
    pub closed: bool,
}

/// F921 for F551: both words start as the seed.
fn roll(range: u32, seed: u32) -> u32 {
    let mut a = seed;
    let mut b = seed;
    a = a.wrapping_add(b);
    b = b.rotate_left(5);
    a = a.wrapping_add(b).rotate_left(16);
    (a & 0xffff).wrapping_mul(range) >> 16
}

impl Desk {
    /// F552 at a station whose `+0xa0` is `station_seed`.
    pub fn open(station_seed: u32, jurisdiction: usize, legal: &Legal) -> Self {
        Self {
            seed: station_seed.rotate_left(12),
            jurisdiction,
            closed: legal.owed(Some(jurisdiction)) == 0,
        }
    }

    /// The opening page and its money.
    pub fn intro(&self, legal: &Legal) -> (u16, u32) {
        let fine = legal.owed(Some(self.jurisdiction));
        if fine == 0 {
            (NOTHING_OWED, 0)
        } else {
            (GREETING, fine)
        }
    }

    pub fn codes(&self) -> Vec<u16> {
        if self.closed {
            vec![HANG_UP]
        } else {
            ROWS.to_vec()
        }
    }

    fn fine(&self, legal: &Legal) -> u32 {
        legal.owed(Some(self.jurisdiction))
    }

    fn set_fine(&self, legal: &mut Legal, fine: u32) {
        let slot = self.jurisdiction % legal.fines.len();
        legal.fines[slot] = fine;
    }

    /// One response. `cash` is the commander's cash (tenths).
    pub fn respond(&mut self, code: u16, legal: &mut Legal, cash: &mut u32) -> Step {
        let say = |code: u16, money: u32| Step::Say {
            code,
            money,
            offence: None,
        };
        if code == HANG_UP {
            return Step::HangUp;
        }
        let fine = self.fine(legal);
        match code {
            // F544: pay it all, or F545's "until midnight" when the cash is short.
            0x984b if fine > *cash => {
                self.closed = true;
                say(0x994b, fine)
            }
            0x984b => {
                *cash -= fine;
                self.set_fine(legal, 0);
                self.closed = true;
                say(0x994a, fine)
            }
            // F545: put it off.
            0x984c => {
                self.closed = true;
                say(0x994b, fine)
            }
            // F546: denial adds $250.
            0x984d => {
                let fine = fine.saturating_add(DENIAL_FINE);
                self.set_fine(legal, fine);
                say(0x994c, fine)
            }
            // F547: ignorance is no excuse.
            0x984e => say(0x994d, 0),
            _ => match BRIBES.iter().find(|(row, _, _)| *row == code) {
                // F551: a non-zero roll is refused: $2000 more and F237(6).
                Some(&(_, range, amount)) => {
                    if roll(range, self.seed) != 0 {
                        let fine = fine.saturating_add(BRIBE_FINE);
                        self.set_fine(legal, fine);
                        Step::Say {
                            code: 0x994e,
                            money: fine,
                            offence: Some(ATTEMPTED_BRIBERY),
                        }
                    } else if amount > *cash {
                        say(0x9950, 0)
                    } else {
                        *cash -= amount;
                        self.set_fine(legal, 0);
                        self.closed = true;
                        say(0x994f, 0)
                    }
                }
                None => Step::HangUp,
            },
        }
    }

    /// Page `code` with the sergeant's name (F791 kind 4 of the seed), the
    /// station's name and `money` in V3, expanded against `world`.
    pub fn text(&self, code: u16, money: u32, station: &str, world: &World<'_>) -> String {
        let vars = [
            Var::Int(0),
            Var::Int(0),
            Var::Int(i64::from(money)),
            Var::Seed(self.seed),
            Var::Int(0),
        ];
        let text = render_code(code, &vars, world)
            .unwrap_or_default()
            .trim_start_matches('\r')
            .to_owned();
        // 0xff30 16 is FF30WriteStringV4, the station's `+0x124`; the seed holds
        // slot 3 for the name, so the station's name is put in afterwards.
        text.replace(&self.seed.to_string(), station)
    }
}

/// A row's text (no variables).
pub fn row_text(code: u16) -> String {
    crate::crew::row_text(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn legal(fine: u32) -> Legal {
        let mut legal = Legal::default();
        legal.fines[1] = fine;
        legal
    }

    #[test]
    fn paying_putting_off_and_denying() {
        let mut ledger = legal(6000);
        let mut desk = Desk::open(0x1234_5678, 1, &ledger);
        assert!(!desk.closed);
        assert_eq!(desk.intro(&ledger), (GREETING, 6000));
        assert_eq!(desk.codes(), ROWS);
        let mut cash = 100_000;
        // Denial adds $250.
        assert_eq!(
            desk.respond(0x984d, &mut ledger, &mut cash),
            Step::Say {
                code: 0x994c,
                money: 8500,
                offence: None
            }
        );
        assert_eq!(ledger.fines[1], 8500);
        assert_eq!(
            desk.respond(0x984b, &mut ledger, &mut cash),
            Step::Say {
                code: 0x994a,
                money: 8500,
                offence: None
            }
        );
        assert_eq!((cash, ledger.fines[1]), (91_500, 0));
        assert!(desk.closed);
        // Short of cash, paying is F545's warning.
        let mut ledger = legal(6000);
        let mut desk = Desk::open(0, 1, &ledger);
        let mut poor = 100;
        assert_eq!(
            desk.respond(0x984b, &mut ledger, &mut poor),
            Step::Say {
                code: 0x994b,
                money: 6000,
                offence: None
            }
        );
        assert!(desk.closed);
        assert_eq!(
            Desk::open(0, 1, &legal(0)).intro(&legal(0)),
            (NOTHING_OWED, 0)
        );
    }

    #[test]
    fn a_bribe_follows_f921_of_the_stations_seed() {
        // Find a seed whose $250 roll (range 2) is 0 and one whose is not.
        let works = (0u32..)
            .find(|seed| roll(2, seed.rotate_left(12)) == 0)
            .unwrap();
        let fails = (0u32..)
            .find(|seed| roll(2, seed.rotate_left(12)) != 0)
            .unwrap();
        let mut ledger = legal(6000);
        let mut desk = Desk::open(works, 1, &ledger);
        let mut cash = 10_000;
        assert_eq!(
            desk.respond(0x9851, &mut ledger, &mut cash),
            Step::Say {
                code: 0x994f,
                money: 0,
                offence: None
            }
        );
        assert_eq!((cash, ledger.fines[1]), (10_000 - 0x9c4, 0));
        let mut ledger = legal(6000);
        let mut desk = Desk::open(fails, 1, &ledger);
        assert_eq!(
            desk.respond(0x9851, &mut ledger, &mut cash),
            Step::Say {
                code: 0x994e,
                money: 26_000,
                offence: Some(ATTEMPTED_BRIBERY)
            }
        );
        assert!(!desk.closed);
    }
}
