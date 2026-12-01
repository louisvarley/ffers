//! The player's crew: F471-F482's bulletin-board interview, F313's roster and the
//! launch test of F381/F1056.
//!
//! The original keeps three words in the player record (`DATA_008804`):
//! `+0x502c`, the crew the ship needs (the hull statistics' crew word less one,
//! the commander; set by F996 on a new game and F441 on a purchase), `+0x5030`,
//! the number hired, and from `+0x5034` eight-byte records of the member's name
//! seed and weekly wage (tenths). F381's launch request and F1056's launch action
//! refuse with 0x9938 unless the count equals the requirement, so a ship can be
//! over-crewed after a purchase as well as under-crewed. F296's wage event pays
//! the summed wages from the cash every seventh day of `DATA_008807` (F59's
//! timer); a shortfall is owed (`+0x50d4`) and paid off from later cash.

use crate::bulletin::{render_code, Var, World};

/// One response row's text (the rows have no variables).
pub fn row_text(code: u16) -> String {
    let world = World {
        code: 0,
        name: "",
        population: 0,
        danger: 0,
        allegiance: 0,
        station_name: "",
        destinations: &[],
        names: None,
    };
    let vars = [
        Var::Int(0),
        Var::Int(0),
        Var::Int(0),
        Var::Int(0),
        Var::Int(0),
    ];
    render_code(code, &vars, &world).unwrap_or_default()
}

/// A page with no variables but the member's seed and wage (F313's
/// dismissal lines, F381's launch refusal), with F1343's leading carriage
/// return dropped.
pub fn page(code: u16, seed: u32, wage: u16, world: &World<'_>) -> String {
    let vars = [
        Var::Int(0),
        Var::Int(0),
        Var::Int(i64::from(wage)),
        Var::Seed(seed),
        Var::Int(0),
    ];
    render_code(code, &vars, world)
        .unwrap_or_default()
        .trim_start_matches('\r')
        .to_owned()
}

/// F474's response rows: the two questions, the four wage offers and F348's
/// "Hang up." (`0x983f`).
pub const ROWS: [u16; 7] = [0x9841, 0x9842, 0x9843, 0x9844, 0x9845, 0x9846, HANG_UP];
/// `0x983f` "Hang up.", the only row left after a refusal or a hire.
pub const HANG_UP: u16 = 0x983f;
/// F474's opening page: "Hello, I'm <name>. I would like a job as a crew member".
pub const INTRO: u16 = 0x9931;
/// F475's page for a commander whose reputation the applicant will not accept.
pub const REPUTATION_REFUSAL: u16 = 0x9932;
/// F482: "Thanks. I'll take the job for $<wage> a week."
pub const HIRED: u16 = 0x9933;
/// F482: "I think I can get paid more than $<wage> elsewhere."
pub const REFUSED: u16 = 0x9934;
/// F482: "You have no free crew places."
pub const FULL: u16 = 0x9937;
/// F381/F1056: "You cannot launch without the correct number of crew."
pub const LAUNCH_REFUSED: u16 = 0x9938;
/// F313's dismissal reply: "Good riddance! You're going to regret sacking me."
pub const DISMISSED: u16 = 0x9c1c;
/// F313 away from a dock or pad: "You must be landed or docked to dismiss crew".
pub const NOT_DOCKED: u16 = 0x9c1d;

/// F478-F481: the offer row, the seed threshold below which the applicant
/// accepts (F482 compares `seed & 0xffff` with it) and the weekly wage in
/// tenths ($20, $15, $10 and $5).
pub const OFFERS: [(u16, u32, u16); 4] = [
    (0x9843, 0xffff, 200),
    (0x9844, 0xe000, 150),
    (0x9845, 0x6000, 100),
    (0x9846, 0x4000, 50),
];

/// One crew member: `+0x5034`'s name seed and `+0x5038`'s weekly wage (tenths).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Member {
    pub seed: u32,
    pub wage: u16,
}

/// The player's crew words.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Crew {
    /// `+0x502c`: the crew the ship needs besides the commander.
    #[serde(default)]
    pub required: u8,
    /// `+0x5030`/`+0x5034`: the members hired, in hiring order.
    #[serde(default)]
    pub members: Vec<Member>,
    /// `+0x50d4` (`DATA_009090`): wages owed (tenths) after a week the cash
    /// could not cover; F313's "Cash Owed to crew".
    #[serde(default)]
    pub owed: u32,
    /// The last absolute game day (`DATA_008807`) the weekly wage event was
    /// considered for, so a save or a long jump pays each week once.
    #[serde(default)]
    pub paid_through: Option<u32>,
}

/// F59's wage week: F58 raises the event every seven days of `DATA_008807`.
pub const WEEK: u32 = 7;

impl Crew {
    /// F996/F441: the requirement for a hull whose statistics' crew word
    /// (`+0x10`) is `crew_word`.
    pub fn required_for(crew_word: i16) -> u8 {
        (i32::from(crew_word) - 1).clamp(0, i32::from(u8::MAX)) as u8
    }

    /// F381/F1056's test: the count equals the requirement.
    pub fn launch_ok(&self) -> bool {
        self.members.len() == usize::from(self.required)
    }

    /// F313's dismissal (`memcpy` down, `+0x5030 -= 1`).
    pub fn dismiss(&mut self, index: usize) -> Option<Member> {
        (index < self.members.len()).then(|| self.members.remove(index))
    }

    /// The weekly wage bill (tenths).
    pub fn wages(&self) -> u32 {
        self.members
            .iter()
            .map(|member| u32::from(member.wage))
            .sum()
    }

    /// F296's wage event (`ffe.asm:23445-23481`): with anyone aboard, the wages
    /// come out of `cash` (tenths, `DATA_008888`); a shortfall is added to
    /// [`Self::owed`] and the cash left at zero; then whatever is owed is paid
    /// from the cash there is. Returns the cash paid out.
    pub fn pay_wages(&mut self, cash: &mut i64) -> i64 {
        if self.members.is_empty() {
            return 0;
        }
        let before = *cash;
        *cash -= i64::from(self.wages());
        if *cash < 0 {
            self.owed = self.owed.saturating_add((-*cash) as u32);
            *cash = 0;
        }
        if self.owed != 0 && *cash != 0 {
            let owed = i64::from(self.owed);
            if owed > *cash {
                self.owed = (owed - *cash) as u32;
                *cash = 0;
            } else {
                *cash -= owed;
                self.owed = 0;
            }
        }
        before - *cash
    }

    /// Run every wage week F59 raises up to absolute day `today`: each day
    /// after [`Self::paid_through`] that is a multiple of seven. The first call
    /// only records the day. Returns how many weeks were paid.
    pub fn weekly(&mut self, today: u32, cash: &mut i64) -> u32 {
        let Some(last) = self.paid_through else {
            self.paid_through = Some(today);
            return 0;
        };
        let mut weeks = 0;
        let mut day = (last / WEEK + 1) * WEEK;
        while day <= today {
            self.pay_wages(cash);
            weeks += 1;
            day += WEEK;
        }
        self.paid_through = Some(today.max(last));
        weeks
    }

    /// F313's "Next wage due at midnight on": today when it is a multiple of
    /// seven, else the next multiple.
    pub fn next_payday(today: u32) -> u32 {
        match today % WEEK {
            0 => today,
            rest => today + WEEK - rest,
        }
    }
}

/// F482's outcome for one wage offer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hire {
    /// 0x9937: the count already reaches the requirement.
    Full,
    /// 0x9934: the applicant wants more.
    Refused,
    /// 0x9933: hired; the member is appended.
    Hired(Member),
}

/// F482: hire the applicant of `seed` at `wage` if there is a place and
/// `seed & 0xffff` is below the offer's `threshold`.
pub fn hire(crew: &mut Crew, seed: u32, threshold: u32, wage: u16) -> Hire {
    if crew.members.len() >= usize::from(crew.required) {
        return Hire::Full;
    }
    if seed & 0xffff >= threshold {
        return Hire::Refused;
    }
    let member = Member { seed, wage };
    crew.members.push(member);
    Hire::Hired(member)
}

/// F471/F472/F473: the reputation (`DATA_008922`) below which the advertiser
/// of `code` refuses (F475); 0x9825/0x9826 never refuse.
pub fn refuses(code: u16, reputation: i32) -> bool {
    match code {
        0x9823 => reputation < 0,
        0x9824 => reputation < -9,
        _ => false,
    }
}

/// What a response asks the interview page to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Print page `code` with the interview's variables (`wage` in slot V3);
    /// the response list stays.
    Say { code: u16, wage: u16 },
    /// F482 hired the applicant: print 0x9933, clear the advertisement (F535)
    /// and leave only "Hang up.".
    Hired { member: Member },
    /// F527: back to the board.
    HangUp,
}

/// F474's interview for one crew advertisement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Interview {
    /// The board row (F535 clears it on a hire).
    pub row: usize,
    /// The advertisement's code, 0x9823..0x9826.
    pub code: u16,
    /// The advertisement's `+0x24` seed: the applicant's name, history and price.
    pub seed: u32,
    /// F475's refusal or F482's hire: only "Hang up." remains.
    pub closed: bool,
}

impl Interview {
    /// Open the interview for board row `row`; `reputation` is `DATA_008922`.
    pub fn open(code: u16, seed: u32, row: usize, reputation: i32) -> Self {
        Self {
            row,
            code,
            seed,
            closed: refuses(code, reputation),
        }
    }

    /// The opening page: F474's 0x9931, or F475's 0x9932 refusal.
    pub fn intro(&self) -> u16 {
        if self.closed {
            REPUTATION_REFUSAL
        } else {
            INTRO
        }
    }

    /// The response rows.
    pub fn codes(&self) -> Vec<u16> {
        if self.closed {
            vec![HANG_UP]
        } else {
            ROWS.to_vec()
        }
    }

    /// The page variables F474 copies from the advertisement: the wage in V3
    /// (`+0xc`, `0xff30 06`'s tenths) and the seed in slot 3 (`+0x24`, the
    /// `0x9203` name).
    pub fn vars(&self, wage: u16) -> [Var; 5] {
        [
            Var::Int(0),
            Var::Int(0),
            Var::Int(i64::from(wage)),
            Var::Seed(self.seed),
            Var::Int(0),
        ]
    }

    /// Page `code` of this interview, expanded against the board's `world`
    /// (its name table gives the applicant's `0x9203` name).
    pub fn text(&self, code: u16, wage: u16, world: &World<'_>) -> String {
        page(code, self.seed, wage, world)
    }

    /// One response (F476, F477, F478-F481 through F482, or the hang-up).
    pub fn respond(&mut self, crew: &mut Crew, code: u16) -> Step {
        if code == HANG_UP || self.closed {
            return Step::HangUp;
        }
        match code {
            // F476 tests `seed & 0xffff` for a negative sign, which the masked
            // word can never have: every applicant answers 0x9935 ("No I
            // haven't, but I know what to do."), and 0x9936 is unreachable.
            0x9841 => Step::Say {
                code: 0x9935,
                wage: 0,
            },
            // F477: one of the eight reasons 0x9939..0x9940 by the seed's top
            // three low-word bits.
            0x9842 => Step::Say {
                code: 0x9939 + ((self.seed & 0xffff) >> 13) as u16,
                wage: 0,
            },
            _ => match OFFERS.iter().find(|(row, _, _)| *row == code) {
                Some(&(_, threshold, wage)) => match hire(crew, self.seed, threshold, wage) {
                    Hire::Full => Step::Say { code: FULL, wage },
                    Hire::Refused => Step::Say {
                        code: REFUSED,
                        wage,
                    },
                    Hire::Hired(member) => {
                        self.closed = true;
                        Step::Hired { member }
                    }
                },
                None => Step::HangUp,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_requirement_is_the_crew_word_less_the_commander() {
        assert_eq!(Crew::required_for(1), 0);
        assert_eq!(Crew::required_for(4), 3);
        assert_eq!(Crew::required_for(0), 0);
        let mut crew = Crew {
            required: 1,
            ..Crew::default()
        };
        assert!(!crew.launch_ok(), "under-crewed");
        crew.members.push(Member { seed: 1, wage: 50 });
        assert!(crew.launch_ok());
        crew.members.push(Member { seed: 2, wage: 50 });
        assert!(!crew.launch_ok(), "over-crewed after a purchase");
        assert_eq!(crew.dismiss(0), Some(Member { seed: 1, wage: 50 }));
        assert!(crew.launch_ok());
        assert_eq!(crew.dismiss(5), None);
    }

    #[test]
    fn wages_are_paid_weekly_and_a_shortfall_is_owed() {
        let mut crew = Crew {
            required: 2,
            members: vec![Member { seed: 1, wage: 200 }, Member { seed: 2, wage: 50 }],
            ..Crew::default()
        };
        let mut cash = 1_000;
        assert_eq!(crew.pay_wages(&mut cash), 250);
        assert_eq!((cash, crew.owed), (750, 0));
        // Short by 150: the cash goes to zero and 150 is owed.
        let mut cash = 100;
        crew.pay_wages(&mut cash);
        assert_eq!((cash, crew.owed), (0, 150));
        // The next week pays the wages first, then the debt.
        let mut cash = 300;
        crew.pay_wages(&mut cash);
        assert_eq!((cash, crew.owed), (0, 100));
        let mut cash = 1_000;
        crew.pay_wages(&mut cash);
        assert_eq!((cash, crew.owed), (650, 0));
        // Nobody aboard: nothing happens, not even the debt.
        let mut empty = Crew {
            owed: 40,
            ..Crew::default()
        };
        let mut cash = 1_000;
        assert_eq!(empty.pay_wages(&mut cash), 0);
        assert_eq!((cash, empty.owed), (1_000, 40));
    }

    #[test]
    fn the_wage_week_falls_on_multiples_of_seven() {
        let mut crew = Crew {
            required: 1,
            members: vec![Member { seed: 1, wage: 100 }],
            ..Crew::default()
        };
        let mut cash = 10_000;
        // The first call only records the day.
        assert_eq!(crew.weekly(1_187_063, &mut cash), 0);
        // 1,187,063 % 7 is 3: day 1,187,067 is the first payday.
        assert_eq!(crew.weekly(1_187_066, &mut cash), 0);
        assert_eq!(crew.weekly(1_187_067, &mut cash), 1);
        assert_eq!(cash, 9_900);
        // Three weeks at once (a long jump) pay three times, and only once.
        assert_eq!(crew.weekly(1_187_088, &mut cash), 3);
        assert_eq!(crew.weekly(1_187_088, &mut cash), 0);
        assert_eq!(cash, 9_600);
        assert_eq!(Crew::next_payday(1_187_063), 1_187_067);
        assert_eq!(Crew::next_payday(1_187_067), 1_187_067);
    }

    #[test]
    fn f482_hires_below_the_offer_threshold_and_only_into_a_free_place() {
        let mut crew = Crew {
            required: 1,
            members: Vec::new(),
            ..Crew::default()
        };
        // $5 a week only tempts an applicant whose low word is under 0x4000.
        assert_eq!(hire(&mut crew, 0x1234_5000, 0x4000, 50), Hire::Refused);
        assert_eq!(
            hire(&mut crew, 0x1234_3fff, 0x4000, 50),
            Hire::Hired(Member {
                seed: 0x1234_3fff,
                wage: 50
            })
        );
        assert_eq!(hire(&mut crew, 0, 0xffff, 200), Hire::Full);
        // Even $20 is refused by the 0xffff applicant.
        let mut empty = Crew {
            required: 2,
            ..Crew::default()
        };
        assert_eq!(hire(&mut empty, 0xffff, 0xffff, 200), Hire::Refused);
    }

    #[test]
    fn the_interview_follows_f474_to_f482() {
        let mut crew = Crew {
            required: 1,
            ..Crew::default()
        };
        // F471 refuses a negative reputation; F473/F474's adverts never do.
        assert!(Interview::open(0x9823, 7, 0, -1).closed);
        assert!(!Interview::open(0x9824, 7, 0, -9).closed);
        assert!(Interview::open(0x9824, 7, 0, -10).closed);
        assert!(!Interview::open(0x9826, 7, 0, -100).closed);
        let refused = Interview::open(0x9823, 7, 0, -1);
        assert_eq!(refused.intro(), REPUTATION_REFUSAL);
        assert_eq!(refused.codes(), [HANG_UP]);

        let mut interview = Interview::open(0x9825, 0x0000_a123, 3, 0);
        assert_eq!(interview.intro(), INTRO);
        assert_eq!(interview.codes(), ROWS);
        assert_eq!(
            interview.respond(&mut crew, 0x9841),
            Step::Say {
                code: 0x9935,
                wage: 0
            }
        );
        // 0xa123 >> 13 is 5: the sixth reason.
        assert_eq!(
            interview.respond(&mut crew, 0x9842),
            Step::Say {
                code: 0x993e,
                wage: 0
            }
        );
        // 0xa123 is above $5's and $10's thresholds, under $15's.
        assert_eq!(
            interview.respond(&mut crew, 0x9846),
            Step::Say {
                code: REFUSED,
                wage: 50
            }
        );
        assert_eq!(
            interview.respond(&mut crew, 0x9845),
            Step::Say {
                code: REFUSED,
                wage: 100
            }
        );
        assert_eq!(
            interview.respond(&mut crew, 0x9844),
            Step::Hired {
                member: Member {
                    seed: 0xa123,
                    wage: 150
                }
            }
        );
        assert!(interview.closed);
        assert_eq!(interview.codes(), [HANG_UP]);
        assert_eq!(interview.respond(&mut crew, HANG_UP), Step::HangUp);
        // A second applicant finds no free place.
        let mut next = Interview::open(0x9826, 0, 4, 0);
        assert_eq!(
            next.respond(&mut crew, 0x9843),
            Step::Say {
                code: FULL,
                wage: 200
            }
        );
    }
}
