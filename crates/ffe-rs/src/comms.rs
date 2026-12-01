//! F343's in-flight communications list (F4, or the console's phone icon, away
//! from a dock or pad) and the handlers of its rows, F364-F380.
//!
//! F343 (`ffe.asm:26770-26899`) opens F332's layout 9 (F340): no header,
//! 30-pixel rows with one button at x 0x1e and the text at x 0x32, over the flight
//! view. It lists, in order:
//! - 0x9803 "Broadcast message to all in range..." (F367: the two calls for help);
//! - 0x9802 "Send message to <target>..." when the combat target is a ship (model
//!   0xf..0x3f) or a station (F368: the five phrases to a ship; "Surrender or die"
//!   and the $1 stockmarket listing to a station);
//! - 0x9800/0x9801 docking or landing clearance from each station or starport the
//!   player can ask (F364);
//! - 0x9809 the jurisdiction's fine by remote transfer (F366);
//! - 0x9830 "Set target to source of last message" (F380) once a ship has replied.
//!
//! A ship answers through F372 (sample 0x26, `DATA_008887` = the sender): F369's
//! "What are you doing here?" by its type, F375's destination, F377's "Ha Ha!"
//! (an idle trader then intercepts the player), and nothing for F379's calls for
//! help, which only play the sample.

use ffe_core::bulletin::{render_code, Var, World};
use ffe_core::npc::{NpcShip, Role, State};

/// Who a phrase goes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Recipient {
    /// A ship, by the navigator's id.
    Ship(u32),
    /// A station or starport, by body index.
    Station(usize),
    /// F367's broadcast.
    All,
}

/// One row of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    /// 0x9803: open F367's broadcast list.
    Broadcast,
    /// 0x9802: open F368's list for the target.
    MessageTo(Recipient),
    /// 0x9800/0x9801: F364's clearance request.
    Clearance { station: usize, landing: bool },
    /// 0x9809: F366's remote fine payment of `fine` (tenths).
    PayFine { fine: u32 },
    /// 0x9830: F380.
    LastSender,
    /// A phrase (0x9804..0x9808, 0x9831) sent to a recipient.
    Say { code: u16, to: Recipient },
    /// One line of F378's stockmarket listing (no button).
    Listing,
}

impl Row {
    /// Whether the row has a button.
    pub fn selectable(&self) -> bool {
        !matches!(self, Row::Listing)
    }
}

/// The list on screen: each row and its text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Menu {
    pub rows: Vec<(Row, String)>,
}

/// What F343 needs to know about the player's surroundings.
#[derive(Debug, Clone, Default)]
pub struct Context {
    /// The combat target, when F343 may message it: who and its `+0x124` name.
    pub target: Option<(Recipient, String)>,
    /// Each station (false) or surface starport (true) clearance may be asked
    /// of, nearest first, with its name.
    pub stations: Vec<(usize, String, bool)>,
    /// The fine owed in this jurisdiction (`+0x50f8[+0x43c]`, tenths).
    pub fine: u32,
    /// A ship has replied (`+0x112`).
    pub last_sender: bool,
}

/// Expand row or page `code` with F343's variables: a name in slot 3 (`0xff30
/// 16`) and money in V3 (`0xff30 06`, tenths).
pub fn text(code: u16, name: &str, money: u32) -> String {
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
        Var::Int(i64::from(money)),
        Var::Text(name.to_owned()),
        Var::Int(0),
    ];
    render_code(code, &vars, &world)
        .unwrap_or_default()
        .trim_start_matches('\r')
        .to_owned()
}

/// F343's root list.
pub fn root(context: &Context) -> Menu {
    let mut rows = vec![(Row::Broadcast, text(0x9803, "", 0))];
    if let Some((to, name)) = &context.target {
        rows.push((Row::MessageTo(*to), text(0x9802, name, 0)));
    }
    for (station, name, landing) in &context.stations {
        let code = if *landing { 0x9801 } else { 0x9800 };
        rows.push((
            Row::Clearance {
                station: *station,
                landing: *landing,
            },
            text(code, name, 0),
        ));
    }
    if context.fine > 0 {
        rows.push((
            Row::PayFine { fine: context.fine },
            text(0x9809, "", context.fine),
        ));
    }
    if context.last_sender {
        rows.push((Row::LastSender, text(0x9830, "", 0)));
    }
    Menu { rows }
}

/// F368's list for `to`: the five phrases to a ship; "Surrender or die" and the
/// stockmarket listing to a station.
pub fn message_menu(to: Recipient) -> Menu {
    let codes: &[u16] = match to {
        Recipient::Station(_) => &[0x9806, 0x9831],
        _ => &[0x9804, 0x9805, 0x9807, 0x9808, 0x9806],
    };
    Menu {
        rows: codes
            .iter()
            .map(|&code| (Row::Say { code, to }, text(code, "", 0)))
            .collect(),
    }
}

/// F367's list: the two calls for help.
pub fn broadcast_menu() -> Menu {
    Menu {
        rows: [0x9807, 0x9808]
            .iter()
            .map(|&code| {
                (
                    Row::Say {
                        code,
                        to: Recipient::All,
                    },
                    text(code, "", 0),
                )
            })
            .collect(),
    }
}

/// F378's listing: each commodity's line, read-only.
pub fn listing_menu(lines: Vec<String>) -> Menu {
    Menu {
        rows: lines.into_iter().map(|line| (Row::Listing, line)).collect(),
    }
}

/// The ship's `+0x118` as F369/F375 read it: F697 rewrites a pirate's to 0xfb;
/// otherwise F773's type, or the role's for a ship the port made itself.
pub fn type_byte(ship: &NpcShip) -> u8 {
    if ship.role == Role::Pirate {
        0xfb
    } else if ship.ai_type != 0 {
        ship.ai_type
    } else {
        ship.role.f773_type()
    }
}

/// A ship's answer to a phrase.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reply {
    /// F372 prints page `code` (with the destination's name for 0x99d2).
    Say { code: u16, name: String },
    /// F379: the sample plays and nobody answers.
    None,
}

/// F369/F375/F377/F379: `ship`'s answer to phrase `code`. `destination` is the
/// name of the station the ship is bound for (`+0x100`'s `+0x124`), if any.
pub fn reply(ship: &NpcShip, code: u16, destination: Option<&str>) -> Reply {
    let say = |code: u16| Reply::Say {
        code,
        name: String::new(),
    };
    // State 0x24: F733's docked countdown, the port's `Docked`.
    let docked = ship.state == State::Docked;
    let large = ship.model > 0x24;
    match code {
        // F369: traders (types 1, 0xd, 0x10) say what they carry, or that they
        // wait for a load while docked (F370/F371); police (0xe) are on police
        // business (F374); anyone else says it is none of your business (F373).
        0x9804 => match type_byte(ship) {
            0x01 | 0x0d | 0x10 => say(match (docked, large) {
                (true, true) => 0x99ce,
                (true, false) => 0x99cf,
                (false, true) => 0x99cc,
                (false, false) => 0x99cd,
            }),
            0x0e => say(0x99d1),
            _ => say(0x99d0),
        },
        // F375: pirates (0xfb) and type 0xc refuse, police are on police
        // business, others name their destination, or say it is not decided
        // (or not prudent to reveal, while docked: F376).
        0x9805 => match type_byte(ship) {
            0xfb | 0x0c => say(0x99d0),
            0x0e => say(0x99d1),
            _ => match destination {
                Some(name) => Reply::Say {
                    code: 0x99d2,
                    name: name.to_owned(),
                },
                None => say(if docked { 0x99d3 } else { 0x99d4 }),
            },
        },
        // F377: "Ha Ha!".
        0x9806 => say(0x99d5),
        _ => Reply::None,
    }
}

/// F377's consequence for a ship: a trader (type 1) in state 0, the port's
/// transit, turns to intercept the player (state 4).
pub fn threat_provokes(ship: &NpcShip) -> bool {
    type_byte(ship) == 0x01 && ship.state == State::Transit && ship.alive()
}

/// The list's first row top (F332's header height, 0xf, with no header).
pub const TOP: i32 = 0x0f;
/// Layout 9's row height.
pub const PITCH: i32 = 0x1e;
/// The row button's x.
pub const BUTTON_X: i32 = 0x1e;
/// The row text's x.
pub const TEXT_X: i32 = 0x32;
/// The width the text wraps at (`0x140 - 3 - x`).
pub const TEXT_WIDTH: i32 = 0x140 - 3 - TEXT_X;
/// The list stops above this line.
pub const BOTTOM: i32 = 0x94;

/// Each drawn row's top, given each row's wrapped line count.
pub fn row_tops(lines: &[usize]) -> Vec<i32> {
    let mut tops = Vec::new();
    let mut y = TOP;
    for count in lines {
        if y + PITCH > BOTTOM {
            break;
        }
        tops.push(y);
        y += (10 * i32::try_from(*count).unwrap_or(1)).max(PITCH);
    }
    tops
}

/// The row whose button (8 by 9 pixels at x 0x1e) is at `(x, y)`.
pub fn click(x: i32, y: i32, tops: &[i32]) -> Option<usize> {
    tops.iter()
        .position(|&top| (BUTTON_X..=BUTTON_X + 8).contains(&x) && (top..=top + 9).contains(&y))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ship(role: Role, ai_type: u8, model: u32, state: State) -> NpcShip {
        let spec = ffe_core::npc::Spec {
            limits: None,
            model,
            name: "Test".to_owned(),
            radius: 10_000,
            collision_radius: 8_000,
            class: 0,
            mass: 25,
            shield_strength: 0x4014,
            thrust: 13_625,
            drive: 2,
            gun_mounts: 1,
            rating: 10,
            missiles: 2,
            cargo: 8,
        };
        let mut ship = NpcShip::new(
            &spec,
            role,
            [0; 3],
            [0; 3],
            &mut ffe_core::npc::Random::new(1, 2),
        );
        ship.ai_type = ai_type;
        ship.state = state;
        ship
    }

    #[test]
    fn f343_lists_its_rows_in_order() {
        let context = Context {
            target: Some((Recipient::Ship(4), "AB-123".to_owned())),
            stations: vec![
                (2, "Hope".to_owned(), false),
                (5, "Old Blackelk".to_owned(), true),
            ],
            fine: 6000,
            last_sender: true,
        };
        let menu = root(&context);
        let texts: Vec<&str> = menu.rows.iter().map(|(_, text)| text.as_str()).collect();
        assert_eq!(
            texts,
            [
                "Broadcast message to all in range...",
                "Send message to AB-123...",
                "Request docking clearance from Hope Traffic Control",
                "Request landing clearance from Old Blackelk Traffic Control",
                "Pay $600.0 fine by remote transfer",
                "Set target to source of last message",
            ]
        );
        assert_eq!(root(&Context::default()).rows.len(), 1);
        assert_eq!(message_menu(Recipient::Station(2)).rows.len(), 2);
        assert_eq!(message_menu(Recipient::Ship(4)).rows.len(), 5);
        assert_eq!(broadcast_menu().rows.len(), 2);
    }

    #[test]
    fn ships_answer_by_type_and_state() {
        let trader = ship(Role::Trader, 1, 0x30, State::Transit);
        assert_eq!(
            reply(&trader, 0x9804, None),
            Reply::Say {
                code: 0x99cc,
                name: String::new()
            }
        );
        let small = ship(Role::Trader, 1, 0x20, State::Docked);
        assert_eq!(
            reply(&small, 0x9804, None),
            Reply::Say {
                code: 0x99cf,
                name: String::new()
            }
        );
        let police = ship(Role::Police, 0, 0x30, State::Transit);
        assert_eq!(
            reply(&police, 0x9805, Some("Hope")),
            Reply::Say {
                code: 0x99d1,
                name: String::new()
            }
        );
        assert_eq!(
            reply(&trader, 0x9805, Some("Hope")),
            Reply::Say {
                code: 0x99d2,
                name: "Hope".to_owned()
            }
        );
        let pirate = ship(Role::Pirate, 0xa, 0x30, State::Attack);
        assert_eq!(
            reply(&pirate, 0x9805, Some("Hope")),
            Reply::Say {
                code: 0x99d0,
                name: String::new()
            }
        );
        assert_eq!(reply(&pirate, 0x9807, None), Reply::None);
        assert!(threat_provokes(&trader));
        assert!(!threat_provokes(&small));
        assert!(!threat_provokes(&police));
        assert_eq!(
            text(0x99d2, "Hope", 0),
            "I'm bound for Hope in this system."
        );
    }

    #[test]
    fn the_buttons_follow_layout_9() {
        let tops = row_tops(&[1, 1, 2, 1, 1, 1]);
        assert_eq!(&tops[..4], &[0x0f, 0x0f + 30, 0x0f + 60, 0x0f + 90]);
        assert_eq!(click(0x1e, 0x0f, &tops), Some(0));
        assert_eq!(click(0x26, 0x0f + 39, &tops), Some(1));
        assert_eq!(click(0x40, 0x0f, &tops), None);
    }
}
