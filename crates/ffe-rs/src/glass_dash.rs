//! The glass dashboard: an optional second style for the Modern engine's dashboard
//! (`enhancement.glass_dashboard`). A slim brushed-metal console carries one long curved glass
//! screen of engraved keys, a red radar in a metal bezel, our own ship seen from above (with its
//! missiles and fitted systems), the time and ship-system controls, a thrust lever, and a vector
//! monitor that shows the selected target as an orange wireframe of its model.
//!
//! It is presentation only. Every key maps to the logical position of the console button it
//! replaces, so the existing click dispatcher (`console::click`, `console::systems_click`)
//! decides what happens; the ship bay reports the original equipment page's own actions
//! (`combat::f5_action`), and the lever holds the speed-up or slow-down key. Nothing here reads or
//! writes game state. The key glyphs are drawn from path data ([`crate::glass_icons`]) and the
//! wireframes from the game's models ([`crate::glass_wire`]); no art files are needed.
//!
//! The original swaps its left-hand page with F5 (the ship's lamps, or the missiles and ship
//! systems). Both are on this console at once, so the F5 key is left off the flight page.
//!
//! Everything is laid out in a 1280x960 design space (the 4:3 frame) and measured from the
//! console's top edge ([`CON`]). The still parts (metal, bezels, key rail) are drawn once into a
//! cache; keys, radar, scan screen and readouts are drawn every frame.

use crate::{
    console::Console,
    display::{layer_mix, Rect},
    glass_wire::Wire,
    modern_panel::Dashboard,
};
use std::{cell::RefCell, collections::HashMap, sync::Arc};

/// Design-space width and height (the 4:3 frame).
const DESIGN_W: f32 = 1280.0;
const DESIGN_H: f32 = 960.0;
/// Where the console's local y = 0 sits in the design space.
const CON: f32 = 660.0;
/// The first console row that is dashboard (logical row 158 of 200); above it is the view.
const VIS: f32 = 66.0;

const ORANGE: [f32; 3] = [255.0, 161.0, 58.0];
const PALE: [f32; 3] = [198.0, 214.0, 230.0];
const ICE: [f32; 3] = [127.0, 212.0, 255.0];

pub mod bulletin;
pub mod menu;
pub mod projection;

/// The long glass screen of keys along the brow: the first and last key's x, the screen's
/// middle at the centre of the console, and how far it has fallen by [`KEY_REACH`].
const KEY_SPAN: (f32, f32) = (376.0, 904.0);
const KEY_CURVE: (f32, f32) = (102.0, 11.5);
const KEY_REACH: f32 = 280.0;
/// The extra space between groups of keys, in key pitches.
const GAP: f32 = 0.22;
/// Half the key's width and height, for picking and the lit glow.
const KEY_HALF: (f32, f32) = (19.0, 15.0);

const SCANNER_RANGE: f64 = 50_000.0;

/// The logical (320x200) position of the console button each key stands for.
/// The slot row follows `modern_panel::ACTION_POINTS`.
const SLOT_POINTS: [(i32, i32); 15] = [
    (68, 181),
    (81, 174),
    (102, 174),
    (118, 172),
    (136, 172),
    (153, 172),
    (173, 172),
    (192, 172),
    (209, 174),
    (222, 176),
    (235, 178),
    (248, 183),
    (272, 186),
    (287, 187),
    (307, 187),
];
/// The radar disc: centre and radii, as the console picture has it.
const RADAR: (f32, f32, f32, f32) = (639.4, 202.0, 172.0, 51.0);
/// Our ship in the bay: centre, and the pixels its farthest corner reaches.
const SHIP: (f32, f32, f32) = (87.0, 195.0, 42.0);
/// Where the ten missile pylons sit about [`SHIP`], in the original's order (pairs, left then
/// right, from the nose outward and aft).
const PYLONS: [(f32, f32); 10] = [
    (-19.0, -17.0),
    (19.0, -17.0),
    (-30.0, -7.0),
    (30.0, -7.0),
    (-43.0, -1.0),
    (43.0, -1.0),
    (-43.0, 24.0),
    (43.0, 24.0),
    (-25.0, 16.0),
    (25.0, 16.0),
];
/// The fitted systems with a button in the bay: label, F5-page action and console record.
const TOOLS: [(&str, u8, usize); 5] = [
    ("ECM", 0x65, 0x4a),
    ("BOMB", 0x62, 0x4b),
    ("WAKE", 0x2f, 0x4c),
    ("CAM", 0x64, 0x4d),
    ("CHAFF", 0x63, 0x51),
];
/// The F5 page's target action, which the TGT button sends.
const TARGET_ACTION: u8 = 0x74;
/// The thrust lever: the track's x, its middle and the travel either way.
const LEVER: (f32, f32, f32) = (339.2, 205.3, 31.0);
/// The row of time rate `i` (0 = pause, at the bottom).
fn time_row(i: usize) -> f32 {
    236.0 - i as f32 * 17.7
}
/// The row of ship system `i`.
fn system_row(i: usize) -> f32 {
    147.0 + i as f32 * 24.4
}
/// Pause, then 1x, 10x, 100x, 1000x and 10000x (`console::HOT_AREAS`).
const TIME_POINTS: [(i32, i32); 6] = [
    (46, 197),
    (46, 191),
    (47, 185),
    (49, 178),
    (50, 170),
    (51, 162),
];
const TIME_LABELS: [&str; 6] = [
    "||",
    "1\u{d7}",
    "10\u{d7}",
    "100\u{d7}",
    "1K\u{d7}",
    "10K\u{d7}",
];
/// A ship-system light's colour while its system is on.
const SYSTEM_ON: [f32; 3] = [88.0, 210.0, 122.0];
/// The ship-system buttons on the left: engines, gear, autopilot, target, hyperspace.
const SYSTEMS: [(&str, &str, (i32, i32)); 5] = [
    ("ENG", "engines", (6, 191)),
    ("GEAR", "wheels", (9, 177)),
    ("AUTO", "autopilot", (32, 170)),
    ("TGT", "target", (32, 162)),
    ("HYPER", "standby", (23, 181)),
];

/// Names used by the editable key artwork.
const NAMES: [&str; crate::glass_icons::COUNT] = [
    "VIEW", "STATUS", "MAP", "COMMS", "SHIP", "FRONT", "REAR", "TURRET", "EXTERN", "MISSILE",
    "COMBAT", "ESCAPE", "NAV", "TEXT", "JUMP", "TARGETS", "GALAXY", "SYSTEM", "DETAILS", "PICTURE",
    "NEXT", "PREV", "ZOOM+", "ZOOM-", "EQUIP", "PILOT", "CREW", "PASS", "CARGO", "JOBS", "MINING",
    "LAUNCH", "YARD", "BOARD", "MARKET", "UPGRADE", "REPAIR", "SHIPS", "POLICE", "BACK",
];
/// The slot each contextual glyph uses, beginning at slot four for the map and station,
/// and slot five for the status sections (F6 through F12).
const MAP_GLYPHS: std::ops::Range<usize> = 16..24;
const STATUS_GLYPHS: std::ops::Range<usize> = 24..31;
const SERVICES_GLYPHS: std::ops::Range<usize> = 31..35;
const SHIPYARD_GLYPHS: std::ops::Range<usize> = 35..39;
const BACK_GLYPH: usize = 39;

// ---------------------------------------------------------------------------------------------
// What the radar and the scan screen show.

/// What a contact is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Ship,
    Station,
    Planet,
    Missile,
}

/// Whose side a contact is on: it picks the blip's colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Relation {
    Hostile,
    Friendly,
    Neutral,
}

/// One radar contact, in metres in the ship's frame (right, up, ahead).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Contact {
    pub right: f32,
    pub up: f32,
    pub ahead: f32,
    pub kind: Kind,
    pub relation: Relation,
    pub selected: bool,
}

/// The selected target, for the scan screen.
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub name: String,
    pub class: String,
    pub kind: Kind,
    /// Distance from the player, in metres.
    pub range: f64,
    /// Hull as a fraction, when known.
    pub hull: Option<f32>,
    /// Shields as a fraction, when the target has any.
    pub shields: Option<f32>,
    /// The target's model as a wireframe; planets and stars are drawn as a globe without one.
    pub wire: Option<Arc<Wire>>,
}

/// The active jump's status and remaining time for the scan monitor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HyperspaceReadout {
    pub label: String,
    pub countdown: Option<String>,
}

/// Everything the glass dashboard shows that the console alone does not carry.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Data {
    pub contacts: Vec<Contact>,
    pub target: Option<Target>,
    /// Our own ship's wireframe, for the bay.
    pub own: Option<Arc<Wire>>,
    /// The speed-up (+1) or slow-down (-1) key as flight is reading it.
    pub thrust: i8,
    pub hyper: Hyper,
    pub hyperspace: Option<HyperspaceReadout>,
    pub station: Option<crate::station::Screen>,
    pub flight_comms: bool,
    pub planner_root: bool,
    pub latest_messages: Vec<String>,
    pub bulletin: Option<bulletin::Board>,
    /// The navigation computer's places list, as a projection.
    pub places: Option<projection::Panel>,
    /// The Combat Targeting Computer's ships-in-range list, as a projection.
    pub ships: Option<projection::Panel>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Hyper {
    #[default]
    Standby,
    Ready,
    Engaged,
}

impl Hyper {
    pub fn from_flight(selected: bool, charging: bool, in_transit: bool) -> Self {
        if charging || in_transit {
            Self::Engaged
        } else if selected {
            Self::Ready
        } else {
            Self::Standby
        }
    }
}

/// What decides which controls exist besides the console: the Combat Targeting Computer's
/// button (enhancement 10), which takes the escape capsule's slot, and what the ship carries.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Extra {
    pub npc_button: bool,
    pub npc_list_open: bool,
    /// The missile on each pylon (the console record's image), 0 for none.
    pub pylons: [u8; 10],
    /// Bit `i` set while [`TOOLS`]`[i]` is fitted.
    pub tools: u8,
    pub hyper: Hyper,
    pub station: Option<crate::station::Screen>,
    pub flight_comms: bool,
    pub planner_root: bool,
}

impl Extra {
    pub fn of(dashboard: &Dashboard) -> Self {
        // `ship_page` is the original's F5 page, so its records say what is fitted.
        let page = &dashboard.ship_page;
        let mut extra = Self {
            npc_button: dashboard.npc_button,
            npc_list_open: dashboard.npc_list_open,
            hyper: dashboard
                .glass
                .as_ref()
                .map_or(Hyper::Standby, |data| data.hyper),
            station: dashboard.glass.as_ref().and_then(|data| data.station),
            flight_comms: dashboard
                .glass
                .as_ref()
                .is_some_and(|data| data.flight_comms),
            planner_root: dashboard
                .glass
                .as_ref()
                .is_some_and(|data| data.planner_root),
            ..Self::default()
        };
        for (i, pylon) in extra.pylons.iter_mut().enumerate() {
            let id = 0x3b + i;
            if page.is_visible(id) {
                *pylon = page.buttons[id].cur.max(1);
            }
        }
        for (i, (_, _, id)) in TOOLS.iter().enumerate() {
            if page.is_visible(*id) {
                extra.tools |= 1 << i;
            }
        }
        extra
    }
}

/// The logical point that lands on the Combat Targeting Computer's button.
const NPC_POINT: (i32, i32) = (249, 186);

/// What changes under the pointer and the clock, handed in from the panel each frame.
#[derive(Clone, Copy, Debug, Default)]
pub struct Live {
    /// Seconds since the program started: animation only.
    pub seconds: f32,
    /// Where the lever's handle is, -1 (slow down) to 1 (speed up).
    pub lever: f32,
}

// ---------------------------------------------------------------------------------------------
// Where things are.

/// A key's group number: pages, views, combat, then navigation and the rest.
fn group(i: usize) -> usize {
    match i {
        0..=3 => 0,
        4..=8 => 1,
        9..=11 => 2,
        _ => 3,
    }
}

/// The flight page leaves the F5 key off (see the module note).
const FLIGHT_GONE: usize = 4;

/// Where key `i` sits: centre and turn. On the flight page the row closes up over the
/// missing F5 key.
fn key_place(i: usize, flight: bool) -> (f32, f32, f32) {
    let (place, last) = if flight {
        (i - usize::from(i > FLIGHT_GONE), 13)
    } else {
        (i, 14)
    };
    let step = (KEY_SPAN.1 - KEY_SPAN.0) / (last as f32 + 3.0 * GAP);
    let x = KEY_SPAN.0 + (place as f32 + group(i) as f32 * GAP) * step;
    let slope = 2.0 * KEY_CURVE.1 * (x - 640.0) / (KEY_REACH * KEY_REACH);
    (x, key_screen_middle(x), slope.atan().to_degrees())
}

/// The middle of the key screen at `x`.
fn key_screen_middle(x: f32) -> f32 {
    KEY_CURVE.0 + KEY_CURVE.1 * ((x - 640.0) / KEY_REACH).powi(2)
}

/// The slots that have a key on this page.
fn slots(page: usize) -> impl Iterator<Item = usize> {
    (0..15).filter(move |&slot| page != 0 || slot != FLIGHT_GONE)
}

/// The page and button ids of the 15-slot row (`modern_panel::row`).
fn page_ids(console: &Console) -> (usize, [usize; 15]) {
    let (page, last) = if console.is_visible(0x24) {
        (2, 0x24)
    } else if console.is_visible(0x36) || console.buttons[0x0b].cur != 0 {
        (3, 0x36)
    } else if console.is_visible(0x0a) {
        (1, 0x0a)
    } else {
        (0, 0x19)
    };
    let mut ids = [0; 15];
    ids[..4].copy_from_slice(&[0x0e, 0x0d, 0x0c, 0x0b]);
    for (slot, id) in ids[4..].iter_mut().enumerate() {
        *id = last - slot;
    }
    (page, ids)
}

fn glyph_slot(glyph: usize) -> usize {
    match glyph {
        crate::glass_icons::TARGETS => 11,
        16..=23 => glyph - MAP_GLYPHS.start + 4,
        24..=30 => glyph - STATUS_GLYPHS.start + 5,
        31..=34 => glyph - SERVICES_GLYPHS.start + 4,
        35..=38 => glyph - SHIPYARD_GLYPHS.start + 4,
        BACK_GLYPH => 8,
        _ => glyph,
    }
}

/// What a control does when picked.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Role {
    Key(usize),
    Time(usize),
    System(usize),
    Pylon(usize),
    Tool(usize),
    Lever,
}

/// One pickable control: a rectangle (turned by `turn`) in console-local design units and the
/// logical position of the console button it stands for.
#[derive(Clone, Debug, PartialEq)]
pub struct Control {
    pub role: Role,
    pub centre: (f32, f32),
    pub half: (f32, f32),
    pub turn: f32,
    /// What the control sends; `None` while unavailable.
    pub action: Option<Pick>,
    pub lit: bool,
}

/// Every control, from the console's current state and what the ship carries.
pub fn controls(console: &Console, extra: Extra) -> Vec<Control> {
    let mut out = Vec::new();
    let (console_page, ids) = page_ids(console);
    let station = extra.station.filter(|_| !matches!(console_page, 1 | 2));
    let page = if station.is_some() { 3 } else { console_page };
    for slot in slots(page) {
        use crate::station::Screen;
        let npc = page == 0 && slot == 11 && extra.npc_button;
        let key = match (page, slot, station) {
            (_, 0..=3, _) | (0, _, _) if !npc => slot,
            (0, _, _) => crate::glass_icons::TARGETS,
            (1, 5..=11, _) => STATUS_GLYPHS.start + slot - 5,
            (2, 7, _) => continue,
            (2, 4, _) if extra.planner_root => continue,
            (2, 4..=11, _) => MAP_GLYPHS.start + slot - 4,
            (3, 4..=7, Some(Screen::Services)) => SERVICES_GLYPHS.start + slot - 4,
            (3, 4..=7, Some(Screen::Shipyard)) => SHIPYARD_GLYPHS.start + slot - 4,
            (3, 8, Some(screen)) if crate::station::layout(screen).back => BACK_GLYPH,
            _ => continue,
        };
        let (x, y, turn) = key_place(slot, page == 0);
        // The keys crowd together toward the ends of the arc: never pick wider than that gap.
        let gap = slots(page)
            .filter(|&n| n != slot)
            .map(|n| {
                let (nx, ny, _) = key_place(n, page == 0);
                (nx - x).hypot(ny - y)
            })
            .fold(f32::INFINITY, f32::min);
        let station_point = match (station, slot) {
            (Some(screen @ (Screen::Services | Screen::Shipyard)), 4..=7) => Some((
                127,
                crate::station::LIST_TOP
                    + (slot as i32 - 4) * crate::station::layout(screen).pitch
                    + 4,
            )),
            (Some(_), 8) => Some((203, 151)),
            _ => None,
        };
        let visible = npc || station_point.is_some() || console.is_visible(ids[slot]);
        out.push(Control {
            role: Role::Key(key),
            centre: (x, y),
            half: (KEY_HALF.0.min(gap / 2.0), KEY_HALF.1),
            turn,
            action: visible.then_some(Pick::Action {
                point: station_point.unwrap_or(if npc { NPC_POINT } else { SLOT_POINTS[slot] }),
            }),
            lit: if npc {
                extra.npc_list_open
            } else if station_point.is_some() {
                false
            } else if (station.is_some() || extra.flight_comms && page == 0) && slot < 4 {
                slot == 3
            } else {
                console.buttons[ids[slot]].visible && console.buttons[ids[slot]].cur != 0
            },
        });
    }
    let flight = console.is_visible(0x26);
    let press = |point| Pick::Action { point };
    let mut add = |role, centre, half, action: Option<Pick>, lit| {
        out.push(Control {
            role,
            centre,
            half,
            turn: 0.0,
            action,
            lit,
        });
    };
    for (i, point) in TIME_POINTS.iter().enumerate() {
        add(
            Role::Time(i),
            (188.0, time_row(i)),
            (31.0, 8.8),
            flight.then_some(press(*point)),
            flight && console.buttons[0x26 + i].cur != 0,
        );
    }
    for (i, (name, _, point)) in SYSTEMS.iter().enumerate() {
        let on = flight
            && match i {
                2 => console.is_visible(0x49),
                4 => extra.hyper != Hyper::Standby || console.is_visible(0x45),
                _ => true,
            };
        // The original's lower lamp toggles the autopilot, so targeting is sent as the F5
        // page's own action.
        let send = if *name == "TGT" {
            Pick::Ship(TARGET_ACTION)
        } else if *name == "HYPER" {
            press(SLOT_POINTS[14])
        } else {
            press(*point)
        };
        add(
            Role::System(i),
            (267.0, system_row(i)),
            (37.0, 11.5),
            on.then_some(send),
            false,
        );
    }
    // The bay's pylons and system buttons (only on the flight page, as F5's own page is).
    for (i, (x, y)) in PYLONS.iter().enumerate() {
        if page == 0 && extra.pylons[i] != 0 {
            add(
                Role::Pylon(i),
                (SHIP.0 + x, SHIP.1 + y),
                (5.0, 8.0),
                Some(Pick::Ship(0x10 + i as u8)),
                false,
            );
        }
    }
    for (i, (_, action, _)) in TOOLS.iter().enumerate() {
        if page == 0 && extra.tools & (1 << i) != 0 {
            add(
                Role::Tool(i),
                (47.0 + i as f32 * 20.0, 244.0),
                (9.6, 6.0),
                Some(Pick::Ship(*action)),
                false,
            );
        }
    }
    add(
        Role::Lever,
        (LEVER.0, LEVER.1),
        (22.0, LEVER.2 + 12.0),
        flight.then_some(Pick::Lever),
        false,
    );
    out
}

/// What a click at a logical point lands on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pick {
    /// Above the console: the ordinary view.
    View,
    /// A control and the logical position of the console button it stands for.
    Action { point: (i32, i32) },
    /// The ship bay: an action of the original's F5 page (`combat::f5_action`).
    Ship(u8),
    /// The thrust lever was taken hold of.
    Lever,
    /// On the console, but not on a control (or a control that is unavailable).
    Dead,
}

/// The design-space point (console-local) under logical (`lx`, `ly`), for the frame in `rect`.
fn design_point(rect: Rect, lx: i32, ly: i32) -> (f32, f32) {
    let k = rect.width as f32 / DESIGN_W;
    (
        (lx as f32 + 0.5) * DESIGN_W / 320.0,
        (ly as f32 + 0.5) * rect.height as f32 / 200.0 / k - console_top(rect),
    )
}

fn inside(control: &Control, x: f32, y: f32) -> bool {
    let (dx, dy) = (x - control.centre.0, y - control.centre.1);
    let (s, c) = control.turn.to_radians().sin_cos();
    let (lx, ly) = (dx * c + dy * s, -dx * s + dy * c);
    lx.abs() <= control.half.0 && ly.abs() <= control.half.1
}

/// Which control, if any, a click at logical (`lx`, `ly`) lands on.
pub fn pick(console: &Console, extra: Extra, rect: Rect, lx: i32, ly: i32) -> Pick {
    if rect.width == 0 || rect.height == 0 {
        return Pick::View;
    }
    let (x, y) = design_point(rect, lx, ly);
    if y < VIS - 2.0 {
        return Pick::View;
    }
    if let Some(control) = controls(console, extra)
        .into_iter()
        .find(|control| inside(control, x, y))
    {
        return control.action.unwrap_or(Pick::Dead);
    }
    if y < edge_y(shell_source_x(x)) && ly < crate::screen::VIEW_HEIGHT as i32 {
        Pick::View
    } else {
        Pick::Dead
    }
}

/// The lever's setting (-1 slow down, 1 speed up) with the mouse at logical row `ly`, which
/// carries its fraction so the handle follows the mouse without steps.
pub fn lever_at(rect: Rect, ly: f32) -> f32 {
    if rect.width == 0 || rect.height == 0 {
        return 0.0;
    }
    let k = rect.width as f32 / DESIGN_W;
    let y = ly * rect.height as f32 / 200.0 / k - console_top(rect);
    ((LEVER.1 - y) / LEVER.2).clamp(-1.0, 1.0)
}

fn console_page(console: &Console) -> usize {
    page_ids(console).0
}

// ---------------------------------------------------------------------------------------------
// Painting primitives.

type Rgba = [f32; 4];

trait Sink {
    fn size(&self) -> (usize, usize);
    fn blend(&mut self, x: usize, y: usize, rgb: [f32; 3], a: f32);
}

/// A straight-alpha float image, used for the cache and the per-frame flat layer.
struct Flat {
    width: usize,
    height: usize,
    px: Vec<Rgba>,
}

impl Flat {
    fn new(width: usize, height: usize) -> Self {
        Self {
            width,
            height,
            px: vec![[0.0; 4]; width * height],
        }
    }
}

impl Sink for Flat {
    fn size(&self) -> (usize, usize) {
        (self.width, self.height)
    }
    fn blend(&mut self, x: usize, y: usize, rgb: [f32; 3], a: f32) {
        let p = &mut self.px[y * self.width + x];
        let out_a = a + p[3] * (1.0 - a);
        if out_a <= 0.0 {
            return;
        }
        for c in 0..3 {
            p[c] = (rgb[c] * a + p[c] * p[3] * (1.0 - a)) / out_a;
        }
        p[3] = out_a;
    }
}

/// The frame itself (a window buffer, or the GPU path's transparent layer).
struct Frame<'a> {
    target: &'a mut [u32],
    width: usize,
    rect: Rect,
    layer: bool,
}

impl Sink for Frame<'_> {
    fn size(&self) -> (usize, usize) {
        (self.rect.width, self.rect.height)
    }
    fn blend(&mut self, x: usize, y: usize, rgb: [f32; 3], a: f32) {
        let at = (self.rect.y + y) * self.width + self.rect.x + x;
        let [r, g, b] = rgb.map(|c| c.clamp(0.0, 255.0) as u32);
        let colour = (r << 16) | (g << 8) | b;
        self.target[at] = layer_mix(
            self.target[at],
            colour,
            (a.clamp(0.0, 1.0) * 65536.0) as u32,
            self.layer,
        );
    }
}

fn rgba(rgb: [f32; 3], a: f32) -> Rgba {
    [rgb[0], rgb[1], rgb[2], a]
}

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

/// Fill (or, with `stroke`, outline) the shape whose signed distance is `sdf`.
fn shape<S: Sink>(
    sink: &mut S,
    bbox: [f32; 4],
    sdf: impl Fn(f32, f32) -> f32,
    colour: impl Fn(f32, f32) -> Rgba,
    stroke: Option<f32>,
) {
    let (w, h) = sink.size();
    let x0 = (bbox[0] - 1.0).floor().max(0.0) as usize;
    let y0 = (bbox[1] - 1.0).floor().max(0.0) as usize;
    let x1 = ((bbox[2] + 1.0).ceil().max(0.0) as usize).min(w);
    let y1 = ((bbox[3] + 1.0).ceil().max(0.0) as usize).min(h);
    for y in y0..y1 {
        for x in x0..x1 {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let d = sdf(fx, fy);
            let cover = match stroke {
                None => (0.5 - d).clamp(0.0, 1.0),
                Some(width) => (width * 0.5 + 0.5 - d.abs()).clamp(0.0, 1.0),
            };
            if cover > 0.0 {
                let c = colour(fx, fy);
                if c[3] > 0.0 {
                    sink.blend(x, y, [c[0], c[1], c[2]], c[3] * cover);
                }
            }
        }
    }
}

fn rrect_sdf(cx: f32, cy: f32, hw: f32, hh: f32, r: f32) -> impl Fn(f32, f32) -> f32 {
    move |x, y| {
        let (qx, qy) = ((x - cx).abs() - hw + r, (y - cy).abs() - hh + r);
        let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
        outside + qx.max(qy).min(0.0) - r
    }
}

fn ellipse_sdf(cx: f32, cy: f32, rx: f32, ry: f32) -> impl Fn(f32, f32) -> f32 {
    move |x, y| {
        let (dx, dy) = (x - cx, y - cy);
        let k0 = ((dx / rx).powi(2) + (dy / ry).powi(2)).sqrt();
        let k1 = ((dx / (rx * rx)).powi(2) + (dy / (ry * ry)).powi(2)).sqrt();
        if k1 <= 1e-6 {
            -rx.min(ry)
        } else {
            k0 * (k0 - 1.0) / k1
        }
    }
}

/// A convex polygon's signed distance (exact inside, a fair bound outside).
fn convex_sdf(points: Vec<(f32, f32)>) -> impl Fn(f32, f32) -> f32 {
    let mut centre = (0.0, 0.0);
    for p in &points {
        centre = (centre.0 + p.0, centre.1 + p.1);
    }
    centre = (
        centre.0 / points.len() as f32,
        centre.1 / points.len() as f32,
    );
    move |x, y| {
        let mut worst = f32::NEG_INFINITY;
        for i in 0..points.len() {
            let (a, b) = (points[i], points[(i + 1) % points.len()]);
            let (ex, ey) = (b.0 - a.0, b.1 - a.1);
            let len = (ex * ex + ey * ey).sqrt().max(1e-6);
            let mut n = (ey / len, -ex / len);
            if n.0 * (centre.0 - a.0) + n.1 * (centre.1 - a.1) > 0.0 {
                n = (-n.0, -n.1);
            }
            worst = worst.max(n.0 * (x - a.0) + n.1 * (y - a.1));
        }
        worst
    }
}

fn segment_sdf(a: (f32, f32), b: (f32, f32)) -> impl Fn(f32, f32) -> f32 {
    move |x, y| {
        let (ex, ey) = (b.0 - a.0, b.1 - a.1);
        let len2 = (ex * ex + ey * ey).max(1e-6);
        let t = (((x - a.0) * ex + (y - a.1) * ey) / len2).clamp(0.0, 1.0);
        let (dx, dy) = (x - (a.0 + ex * t), y - (a.1 + ey * t));
        (dx * dx + dy * dy).sqrt()
    }
}

// Text -----------------------------------------------------------------------------------------

/// A rasterised glyph and its metrics.
type Glyph = (fontdue::Metrics, Vec<u8>);

thread_local! {
    static FONT: fontdue::Font = fontdue::Font::from_bytes(
        epaint_default_fonts::UBUNTU_LIGHT,
        fontdue::FontSettings::default(),
    )
    .expect("the bundled font parses");
    static GLYPHS: RefCell<HashMap<(char, u32), Glyph>> = RefCell::new(HashMap::new());
}

fn glyph(ch: char, size: f32) -> Glyph {
    let key = (ch, (size * 4.0) as u32);
    GLYPHS.with(|cache| {
        cache
            .borrow_mut()
            .entry(key)
            .or_insert_with(|| FONT.with(|font| font.rasterize(ch, size)))
            .clone()
    })
}

/// A character's advance; a space is never narrower than a third of the type size.
fn advance(ch: char, size: f32) -> f32 {
    let width = glyph(ch, size).0.advance_width;
    if ch == ' ' {
        width.max(size * 0.33)
    } else {
        width
    }
}

fn text_width(text: &str, size: f32) -> f32 {
    text.chars().map(|ch| advance(ch, size)).sum()
}

/// The two type sizes used by the Latest Messages projection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProjectionTextSize {
    Caption,
    Body,
}

impl ProjectionTextSize {
    fn design_size(self) -> f32 {
        match self {
            Self::Caption => 10.0,
            Self::Body => 13.0,
        }
    }

    pub(crate) fn logical_width(self, content: &str) -> usize {
        (text_width(content, self.design_size()) * crate::indexed::LOGICAL_WIDTH as f32 / DESIGN_W)
            .ceil() as usize
    }
}

/// Projection type positioned in the map's logical frame, drawn at output resolution.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectionText {
    pub content: String,
    pub x: usize,
    pub baseline: i32,
    pub rows: std::ops::Range<i32>,
    pub size: ProjectionTextSize,
    pub colour: u32,
}

pub(crate) fn draw_projection_text(
    runs: &[ProjectionText],
    target: &mut [u32],
    width: usize,
    rect: Rect,
    layer: bool,
) {
    let k = rect.width as f32 / DESIGN_W;
    let sx = rect.width as f32 / crate::indexed::LOGICAL_WIDTH as f32;
    let sy = rect.height as f32 / crate::indexed::LOGICAL_HEIGHT as f32;
    for run in runs {
        let top = (run.rows.start.max(0) as f32 * sy).floor() as usize;
        let bottom = ((run.rows.end as f32 * sy).ceil() as usize).min(rect.height);
        if top >= bottom {
            continue;
        }
        let mut frame = Frame {
            target,
            width,
            rect: Rect {
                y: rect.y + top,
                height: bottom - top,
                ..rect
            },
            layer,
        };
        let rgb = [16, 8, 0].map(|shift| ((run.colour >> shift) & 0xff) as f32);
        text(
            &mut frame,
            run.x as f32 * sx,
            run.baseline as f32 * sy - top as f32,
            &run.content,
            run.size.design_size() * k,
            rgb,
            1.0,
            Align::Left,
        );
    }
}

#[derive(Clone, Copy)]
enum Align {
    Left,
    Centre,
    Right,
}

/// Draw `text` with its baseline at `y`.
#[allow(clippy::too_many_arguments)]
fn text<S: Sink>(
    sink: &mut S,
    x: f32,
    y: f32,
    content: &str,
    size: f32,
    rgb: [f32; 3],
    alpha: f32,
    align: Align,
) {
    let width = text_width(content, size);
    let mut pen = match align {
        Align::Left => x,
        Align::Centre => x - width / 2.0,
        Align::Right => x - width,
    };
    let (w, h) = sink.size();
    for ch in content.chars() {
        let (metrics, bitmap) = glyph(ch, size);
        let left = (pen + metrics.xmin as f32).round() as i32;
        let top = (y - metrics.ymin as f32 - metrics.height as f32).round() as i32;
        for gy in 0..metrics.height {
            for gx in 0..metrics.width {
                let cover = f32::from(bitmap[gy * metrics.width + gx]) / 255.0;
                if cover <= 0.0 {
                    continue;
                }
                let (px, py) = (left + gx as i32, top + gy as i32);
                if px >= 0 && py >= 0 && (px as usize) < w && (py as usize) < h {
                    sink.blend(px as usize, py as usize, rgb, cover * alpha);
                }
            }
        }
        pen += advance(ch, size);
    }
}

// ---------------------------------------------------------------------------------------------
// A pen that draws in console-local design units.

struct Pen<'a, S: Sink> {
    sink: &'a mut S,
    k: f32,
    /// Where the console's top edge sits in the frame, in design units. It is [`CON`] in a 4:3
    /// frame and rises when the frame is wider, so the console always meets the bottom edge.
    con: f32,
    /// Where the sink's first row sits in the design space (absolute y).
    oy: f32,
}

/// Where the console's top edge is (design units from the frame's top) in the frame `rect`.
fn console_top(rect: Rect) -> f32 {
    let k = rect.width as f32 / DESIGN_W;
    rect.height as f32 / k - (DESIGN_H - CON)
}

/// Pixel rows of forward view before the highest part of the console.
// Only the Windows presenter asks.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn forward_view_rows(rect: Rect) -> usize {
    let scale = rect.width as f32 / DESIGN_W;
    ((console_top(rect) + VIS - 2.0) * scale).floor() as usize
}

impl<S: Sink> Pen<'_, S> {
    fn shape(
        &mut self,
        bbox: [f32; 4],
        sdf: impl Fn(f32, f32) -> f32,
        colour: impl Fn(f32, f32) -> Rgba,
        stroke: Option<f32>,
    ) {
        let (k, oy, con) = (self.k, self.oy, self.con);
        let dev = [
            bbox[0] * k,
            (con + bbox[1] - oy) * k,
            bbox[2] * k,
            (con + bbox[3] - oy) * k,
        ];
        shape(
            self.sink,
            dev,
            |x, y| sdf(x / k, y / k + oy - con) * k,
            |x, y| colour(x / k, y / k + oy - con),
            stroke.map(|w| w * k),
        );
    }

    fn fill(&mut self, bbox: [f32; 4], sdf: impl Fn(f32, f32) -> f32, rgb: [f32; 3], a: f32) {
        self.shape(bbox, sdf, move |_, _| rgba(rgb, a), None);
    }

    fn outline(
        &mut self,
        bbox: [f32; 4],
        sdf: impl Fn(f32, f32) -> f32,
        rgb: [f32; 3],
        a: f32,
        width: f32,
    ) {
        self.shape(bbox, sdf, move |_, _| rgba(rgb, a), Some(width));
    }

    fn line(&mut self, a: (f32, f32), b: (f32, f32), width: f32, rgb: [f32; 3], alpha: f32) {
        let pad = width + 1.0;
        let bbox = [
            a.0.min(b.0) - pad,
            a.1.min(b.1) - pad,
            a.0.max(b.0) + pad,
            a.1.max(b.1) + pad,
        ];
        let seg = segment_sdf(a, b);
        self.fill(bbox, move |x, y| seg(x, y) - width / 2.0, rgb, alpha);
    }

    #[allow(clippy::too_many_arguments)]
    fn text(&mut self, x: f32, y: f32, content: &str, size: f32, rgb: [f32; 3], a: f32, al: Align) {
        let (k, oy) = (self.k, self.oy);
        text(
            self.sink,
            x * k,
            (self.con + y - oy) * k,
            content,
            size * k,
            rgb,
            a,
            al,
        );
    }

    fn rrect(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, colour: impl Fn(f32, f32) -> Rgba) {
        let sdf = rrect_sdf(x + w / 2.0, y + h / 2.0, w / 2.0, h / 2.0, r);
        self.shape(
            [x - 1.0, y - 1.0, x + w + 1.0, y + h + 1.0],
            sdf,
            colour,
            None,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn rrect_line(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        r: f32,
        rgb: [f32; 3],
        a: f32,
        lw: f32,
    ) {
        let sdf = rrect_sdf(x + w / 2.0, y + h / 2.0, w / 2.0, h / 2.0, r);
        self.outline(
            [x - 2.0, y - 2.0, x + w + 2.0, y + h + 2.0],
            sdf,
            rgb,
            a,
            lw,
        );
    }

    /// A hair line walked pixel by pixel with a faint halo: cheap enough for a whole model.
    fn thin(&mut self, a: (f32, f32), b: (f32, f32), rgb: [f32; 3], alpha: f32) {
        let (k, oy, con) = (self.k, self.oy, self.con);
        let from = (a.0 * k, (con + a.1 - oy) * k);
        let to = (b.0 * k, (con + b.1 - oy) * k);
        let (dx, dy) = (to.0 - from.0, to.1 - from.1);
        let steps = dx.abs().max(dy.abs()).ceil().max(1.0);
        let steep = dy.abs() > dx.abs();
        let half = (k * 0.55).max(0.5);
        let (w, h) = self.sink.size();
        for step in 0..=steps as usize {
            let t = step as f32 / steps;
            let (x, y) = (from.0 + dx * t, from.1 + dy * t);
            // Across the line: full cover within `half`, then a soft fall into the halo.
            let centre = if steep { x } else { y };
            let reach = half + 2.0 * k;
            let first = (centre - reach).floor() as i32;
            let last = (centre + reach).ceil() as i32;
            for across in first..=last {
                let d = (across as f32 + 0.5 - centre).abs();
                let cover = (half + 0.5 - d).clamp(0.0, 1.0);
                let halo = 0.16 * (1.0 - d / reach).clamp(0.0, 1.0);
                let strength = alpha * cover.max(halo);
                let (px, py) = if steep {
                    (across, y.floor() as i32)
                } else {
                    (x.floor() as i32, across)
                };
                if strength > 0.0 && px >= 0 && py >= 0 && (px as usize) < w && (py as usize) < h {
                    self.sink.blend(px as usize, py as usize, rgb, strength);
                }
            }
        }
    }

    fn disc(&mut self, cx: f32, cy: f32, r: f32, rgb: [f32; 3], a: f32) {
        let sdf = ellipse_sdf(cx, cy, r, r);
        self.fill(
            [cx - r - 1.0, cy - r - 1.0, cx + r + 1.0, cy + r + 1.0],
            sdf,
            rgb,
            a,
        );
    }
}

/// Stretch only the outer strips of metal, with a level edge at the cut and
/// the original slope where each strip rejoins the instrument area.
fn shell_source_x(x: f32) -> f32 {
    const STRIP: f32 = 35.0;
    let from_edge = x.min(DESIGN_W - x);
    if from_edge >= STRIP {
        return x;
    }
    let t = (from_edge / STRIP).max(0.0);
    let source = STRIP * (4.0 + t.powi(5)) / 5.0;
    if x < DESIGN_W / 2.0 {
        source
    } else {
        DESIGN_W - source
    }
}

/// The unextended console's outline along the top.
fn edge_y(x: f32) -> f32 {
    const LEFT: [(f32, f32); 14] = [
        (0.0, 300.0),
        (8.0, 290.0),
        (13.0, 160.0),
        (18.0, 134.0),
        (27.0, 122.0),
        (58.0, 102.0),
        (74.0, 99.0),
        (251.0, 97.0),
        (317.0, 95.0),
        (356.0, 80.0),
        (410.0, 75.0),
        (467.0, 72.0),
        (550.0, 69.0),
        (640.0, 68.0),
    ];
    let x = x.min(DESIGN_W - x).max(0.0);
    let i = LEFT
        .partition_point(|point| point.0 < x)
        .clamp(1, LEFT.len() - 1);
    let (x0, y0) = LEFT[i - 1];
    let (x1, y1) = LEFT[i];
    y0 + (y1 - y0) * (x - x0) / (x1 - x0)
}

/// Signed distance to the front edge: negative below it (inside the metal).
fn edge_distance(x: f32, y: f32) -> f32 {
    let slope = (edge_y(x + 0.5) - edge_y(x - 0.5)).abs();
    (edge_y(x) - y) / (1.0 + slope * slope).sqrt()
}

// ---------------------------------------------------------------------------------------------
// The still parts.

/// The console's last row, in console-local design units.
const CONSOLE_H: f32 = 300.0;

fn button_face(y: f32, h: f32) -> impl Fn(f32, f32) -> Rgba {
    move |_, py| {
        rgba(
            mix(
                [66.0, 92.0, 117.0],
                [11.0, 17.0, 24.0],
                ((py - y) / h).clamp(0.0, 1.0),
            ),
            1.0,
        )
    }
}

/// A soft shadow under a rounded box, which lifts it off the metal.
fn shadow(pen: &mut Pen<impl Sink>, x: f32, y: f32, w: f32, h: f32, r: f32, depth: f32) {
    let sdf = rrect_sdf(x + w / 2.0, y + h / 2.0 + depth, w / 2.0, h / 2.0, r);
    pen.shape(
        [
            x - depth * 2.0,
            y - depth,
            x + w + depth * 2.0,
            y + h + depth * 3.0,
        ],
        move |px, py| sdf(px, py) - depth,
        {
            let near = rrect_sdf(x + w / 2.0, y + h / 2.0 + depth, w / 2.0, h / 2.0, r);
            move |px, py| {
                let fade = (1.0 - near(px, py).max(0.0) / depth).clamp(0.0, 1.0);
                rgba([0.0, 0.0, 0.0], 0.55 * fade)
            }
        },
        None,
    );
}

/// A raised button: shadow, lit face, a bright top edge and a dark foot.
fn raised(pen: &mut Pen<impl Sink>, x: f32, y: f32, w: f32, h: f32, rim: [f32; 3]) {
    shadow(pen, x, y, w, h, 4.0, 2.5);
    pen.rrect(x, y, w, h, 4.0, button_face(y, h));
    pen.rrect_line(x, y, w, h, 4.0, rim, 1.0, 1.0);
    pen.line(
        (x + 4.0, y + 1.2),
        (x + w - 4.0, y + 1.2),
        1.0,
        [255.0, 255.0, 255.0],
        0.3,
    );
    pen.line(
        (x + 3.0, y + h - 0.8),
        (x + w - 3.0, y + h - 0.8),
        1.4,
        [0.0, 0.0, 0.0],
        0.7,
    );
}

/// A sunken window: dark glass, a shadow falling from its top edge and a lit lower lip.
fn recess(pen: &mut Pen<impl Sink>, x: f32, y: f32, w: f32, h: f32, r: f32) {
    pen.rrect(x, y, w, h, r, move |_, py| {
        let under = (1.0 - (py - y) / 14.0).clamp(0.0, 1.0);
        let floor = ((py - y) / h).clamp(0.0, 1.0);
        rgba(
            mix(
                mix([6.0, 11.0, 17.0], [13.0, 22.0, 32.0], floor),
                [0.0, 0.0, 0.0],
                under,
            ),
            1.0,
        )
    });
    pen.rrect_line(x, y, w, h, r, [0.0, 0.0, 0.0], 0.9, 1.6);
    pen.line(
        (x + r, y + h + 1.0),
        (x + w - r, y + h + 1.0),
        1.0,
        [175.0, 205.0, 235.0],
        0.28,
    );
}

/// A framed instrument pod.
fn panel_frame(pen: &mut Pen<Flat>, x: f32, y: f32, w: f32, h: f32) {
    shadow(pen, x, y, w, h, 7.0, 3.0);
    pen.rrect(x, y, w, h, 7.0, move |_, py| {
        rgba(
            mix([34.0, 38.0, 43.0], [14.0, 17.0, 21.0], (py - y) / h),
            1.0,
        )
    });
    pen.rrect_line(x, y, w, h, 7.0, [92.0, 100.0, 110.0], 0.8, 1.2);
}

/// The console the code draws when there is no console picture
/// (`assets/Dashboard/glass/console-flight.png`): the same layout, plainer. The
/// keys' spacing is drawn live, so `flight` changes nothing here.
fn render_still(pen: &mut Pen<Flat>, _flight: bool) {
    let full = [0.0, VIS, DESIGN_W, CONSOLE_H];
    pen.shape(
        full,
        edge_distance,
        |x, y| {
            let depth = ((y - edge_y(x)) / 190.0).clamp(0.0, 1.0);
            rgba(mix([72.0, 76.0, 82.0], [24.0, 26.0, 30.0], depth), 1.0)
        },
        None,
    );
    pen.outline(full, edge_distance, [150.0, 160.0, 170.0], 0.8, 1.4);
    for (a, b) in [(74.0, 150.0), (165.0, 243.0)] {
        for (a, b) in [(a, b), (DESIGN_W - b, DESIGN_W - a)] {
            pen.line((a, 125.0), (b, 125.0), 2.0, [47.0, 200.0, 240.0], 0.9);
        }
    }
    // The key screen.
    let screen = |x: f32, y: f32| {
        let across = (x - 640.0).abs() - 297.0;
        across.max((y - key_screen_middle(x)).abs() - 16.0)
    };
    let band = [340.0, 84.0, 940.0, 132.0];
    pen.shape(
        band,
        screen,
        |x, y| {
            let t = ((y - key_screen_middle(x) + 16.0) / 32.0).clamp(0.0, 1.0);
            rgba(mix([11.0, 19.0, 27.0], [4.0, 7.0, 10.0], t), 1.0)
        },
        None,
    );
    pen.outline(band, screen, [60.0, 140.0, 175.0], 0.7, 1.4);

    // The ship bay, the time column and the ship systems.
    recess(pen, 36.0, 144.0, 102.0, 108.0, 7.0);
    recess(pen, 150.0, 144.0, 72.0, 112.0, 7.0);
    pen.text(
        186.0,
        253.0,
        "TIME",
        8.0,
        [150.0, 165.0, 182.0],
        1.0,
        Align::Centre,
    );
    for i in 0..SYSTEMS.len() {
        raised(
            pen,
            230.0,
            system_row(i) - 11.0,
            74.0,
            22.0,
            [70.0, 82.0, 96.0],
        );
    }

    // The thrust lever's pod.
    panel_frame(pen, 318.0, 151.0, 128.0, 105.0);
    recess(
        pen,
        LEVER.0 - 6.0,
        LEVER.1 - LEVER.2 - 12.0,
        12.0,
        LEVER.2 * 2.0 + 24.0,
        6.0,
    );
    let pale = [190.0, 200.0, 214.0];
    for (mark, y) in [("+", LEVER.1 - LEVER.2), ("-", LEVER.1 + LEVER.2)] {
        pen.text(
            LEVER.0 - 14.0,
            y + 3.0,
            mark,
            12.0,
            pale,
            1.0,
            Align::Centre,
        );
    }
    for (name, y, size) in [
        ("THRUST", 163.0, 10.0),
        ("SET", 178.0, 9.0),
        ("ACTUAL", 217.0, 9.0),
    ] {
        pen.text(360.0, y, name, size, pale, 1.0, Align::Left);
    }
    recess(pen, 360.0, 186.0, 80.0, 16.0, 4.0);
    recess(pen, 358.0, 224.0, 82.0, 22.0, 4.0);

    // The radar: bezel, red disc, rings, spokes, scale and our own ship.
    let (cx, cy, rx, ry) = RADAR;
    let around = [
        cx - rx - 24.0,
        cy - ry - 18.0,
        cx + rx + 24.0,
        cy + ry + 22.0,
    ];
    pen.shape(
        around,
        ellipse_sdf(cx, cy, rx + 18.0, ry + 13.0),
        |_, y| {
            let t = ((y - cy + ry) / (2.0 * ry)).clamp(0.0, 1.0);
            rgba(mix([74.0, 80.0, 88.0], [20.0, 23.0, 28.0], t), 1.0)
        },
        None,
    );
    pen.shape(
        around,
        ellipse_sdf(cx, cy, rx, ry),
        |x, y| {
            let d = (((x - cx) / rx).powi(2) + ((y - cy) / ry).powi(2)).sqrt();
            rgba(
                mix([66.0, 8.0, 10.0], [24.0, 2.0, 4.0], d.clamp(0.0, 1.0)),
                1.0,
            )
        },
        None,
    );
    let red = [235.0, 40.0, 44.0];
    for (scale, a) in [(1.0, 0.95), (0.5, 0.8), (0.25, 0.7)] {
        ring(pen, cx, cy, rx * scale, ry * scale, red, a, 1.3);
    }
    for i in 0..8 {
        let th = i as f32 * std::f32::consts::FRAC_PI_8;
        pen.line(
            (cx + th.cos() * rx, cy + th.sin() * ry),
            (cx - th.cos() * rx, cy - th.sin() * ry),
            0.8,
            red,
            0.4,
        );
    }
    for (label, scale) in [("50", 1.0), ("25", 0.5), ("12", 0.25)] {
        pen.text(
            cx + 4.0,
            cy - ry * scale + 9.0,
            label,
            8.0,
            [240.0, 214.0, 160.0],
            0.9,
            Align::Left,
        );
    }
    let me = convex_sdf(vec![
        (cx, cy - 7.0),
        (cx + 6.0, cy + 4.0),
        (cx - 6.0, cy + 4.0),
    ]);
    pen.fill(
        [cx - 8.0, cy - 9.0, cx + 8.0, cy + 6.0],
        me,
        [255.0, 205.0, 20.0],
        1.0,
    );

    // The clock, the target scan and the two bars.
    panel_frame(pen, 846.0, 151.0, 104.0, 109.0);
    recess(pen, 970.0, 141.0, 190.0, 112.0, 8.0);
    for (x, name) in [(1192.8, "NRG"), (1230.0, "HEAT")] {
        recess(pen, x - 11.0, 144.0, 22.0, 93.0, 5.0);
        pen.text(x, 252.0, name, 9.0, pale, 1.0, Align::Centre);
    }
}

// ---------------------------------------------------------------------------------------------
// The per-frame parts.

fn glow_blur(mask: &[u8], side: usize, radius: usize) -> Vec<u8> {
    let mut a: Vec<f32> = mask.iter().map(|v| f32::from(*v) / 255.0).collect();
    let r = radius as i32;
    for _ in 0..2 {
        for horizontal in [true, false] {
            let mut out = vec![0.0; a.len()];
            for y in 0..side {
                for x in 0..side {
                    let mut sum = 0.0;
                    for d in -r..=r {
                        let (sx, sy) = if horizontal {
                            (x as i32 + d, y as i32)
                        } else {
                            (x as i32, y as i32 + d)
                        };
                        if sx >= 0 && sy >= 0 && (sx as usize) < side && (sy as usize) < side {
                            sum += a[sy as usize * side + sx as usize];
                        }
                    }
                    out[y * side + x] = sum / (2 * r + 1) as f32;
                }
            }
            a = out;
        }
    }
    a.iter().map(|v| (v * 255.0).min(255.0) as u8).collect()
}

/// A key glyph's masks: the glyph itself and a softened copy for the glow.
struct KeyArt {
    side: usize,
    mask: Vec<u8>,
    glow: Vec<u8>,
}

/// The owner's repainted parts, from `assets/Dashboard/glass`: the still console for the
/// flight page and for the others, and the key glyphs.
pub struct Art {
    console: [Option<crate::editable_art::Image>; 2],
    sides: Option<crate::editable_art::Image>,
    keys: [Option<crate::editable_art::Image>; crate::glass_icons::COUNT],
}

impl Default for Art {
    fn default() -> Self {
        Self {
            console: Default::default(),
            sides: None,
            keys: std::array::from_fn(|_| None),
        }
    }
}

const CONSOLE_FILES: [&str; 2] = ["console-flight", "console-pages"];
/// The pictures [`editable`] writes are this many pixels to a design unit.
#[cfg(test)]
const EXPORT_SCALE: usize = 3;
#[cfg(test)]
const EXPORT_KEY: usize = 96;

fn key_file(index: usize) -> String {
    let name = match NAMES[index] {
        "ZOOM+" => "zoom-in".to_owned(),
        "ZOOM-" => "zoom-out".to_owned(),
        name => name.to_ascii_lowercase(),
    };
    format!("key-{name}")
}

impl Art {
    pub fn load(sources: &[&crate::art_source::ArtSource]) -> Self {
        let read = |name: &str| {
            let path = format!("Dashboard/glass/{name}.png");
            crate::editable_art::read(sources.iter().copied(), &path)
        };
        Self {
            console: CONSOLE_FILES.map(read),
            sides: read("console-sides"),
            keys: std::array::from_fn(|index| read(&key_file(index))),
        }
    }
}

/// The game's own console and key glyphs as pictures to repaint: name, width, height
/// and RGBA.
#[cfg(test)]
pub(crate) fn editable() -> Vec<(String, usize, usize, Vec<u8>)> {
    let mut out = Vec::new();
    for (flight, name) in [true, false].into_iter().zip(CONSOLE_FILES) {
        let width = DESIGN_W as usize * EXPORT_SCALE;
        let height = (CONSOLE_H - VIS) as usize * EXPORT_SCALE;
        let mut still = Flat::new(width, height);
        let mut pen = Pen {
            sink: &mut still,
            k: EXPORT_SCALE as f32,
            con: 0.0,
            oy: VIS,
        };
        render_still(&mut pen, flight);
        let rgba = still
            .px
            .iter()
            .flat_map(|p| {
                [p[0], p[1], p[2], p[3] * 255.0].map(|v| v.round().clamp(0.0, 255.0) as u8)
            })
            .collect();
        out.push((name.to_owned(), width, height, rgba));
    }
    for index in 0..crate::glass_icons::COUNT {
        let mask = crate::glass_icons::render(index, EXPORT_KEY as u32, 0, 0.0);
        let rgba = mask.iter().flat_map(|a| [255, 255, 255, *a]).collect();
        out.push((key_file(index), EXPORT_KEY, EXPORT_KEY, rgba));
    }
    out
}

/// A repainted glyph's cover, laid out as [`crate::glass_icons::render`] lays its own:
/// `size` pixels across inside `pad` clear ones, turned by `turn` degrees. Only the
/// picture's alpha counts, as the dashboard colours the glyph itself.
fn painted_key(image: &crate::editable_art::Image, size: u32, pad: u32, turn: f32) -> Vec<u8> {
    let (size, pad) = (size.max(2) as usize, pad as usize);
    let side = size + 2 * pad;
    let small = image.resized(size, size);
    let at = |x: isize, y: isize| {
        if x < 0 || y < 0 || x >= size as isize || y >= size as isize {
            0.0
        } else {
            f32::from(small[(y as usize * size + x as usize) * 4 + 3])
        }
    };
    let (sin, cos) = turn.to_radians().sin_cos();
    let middle = size as f32 / 2.0;
    let mut mask = Vec::with_capacity(side * side);
    for y in 0..side {
        for x in 0..side {
            let [dx, dy] = [x, y].map(|v| v as f32 + 0.5 - pad as f32 - middle);
            let u = dx * cos + dy * sin + middle - 0.5;
            let v = dy * cos - dx * sin + middle - 0.5;
            let (left, top) = (u.floor(), v.floor());
            let (fx, fy) = (u - left, v - top);
            let (left, top) = (left as isize, top as isize);
            let upper = at(left, top) * (1.0 - fx) + at(left + 1, top) * fx;
            let lower = at(left, top + 1) * (1.0 - fx) + at(left + 1, top + 1) * fx;
            mask.push((upper * (1.0 - fy) + lower * fy).round() as u8);
        }
    }
    mask
}

/// What [`draw`] keeps between frames.
pub struct Cache {
    size: (usize, usize),
    /// The flight page's key spacing (the other pages keep fifteen keys).
    flight: bool,
    /// Drawn for the GPU path's transparent layer, whose pixels carry their cover.
    layer: bool,
    /// The still console, composed once over what hides the original panel, so a frame
    /// copies most of it. Rows run from `top_row` down.
    still: Vec<u32>,
    /// Runs of `still` that are solid: row, first column, end column.
    solid: Vec<(usize, usize, usize)>,
    /// Its edges, which blend over the view: row, column, colour, cover of 65536.
    soft: Vec<(usize, usize, u32, u32)>,
    top_row: usize,
    keys: Vec<KeyArt>,
}

fn build(rect: Rect, flight: bool, layer: bool, art: &Art) -> Cache {
    let k = rect.width as f32 / DESIGN_W;
    let con = console_top(rect);
    let top_row = ((con + VIS) * k).round().max(0.0) as usize;
    let height = rect.height.saturating_sub(top_row);
    let mut still = Flat::new(rect.width, height.max(1));
    // One picture serves every page unless the other pages have their own.
    let painted = art.console[usize::from(!flight)]
        .as_ref()
        .or(art.console[0].as_ref());
    if let Some(image) = painted {
        let rgba = image.resized(still.width, still.height);
        for (out, texel) in still.px.iter_mut().zip(rgba.chunks_exact(4)) {
            let [r, g, b, a] = [0, 1, 2, 3].map(|c| f32::from(texel[c]));
            *out = [r, g, b, a / 255.0];
        }
        if let Some(sides) = &art.sides {
            // Register the generated casing to the original instrument frame.
            // Only the outer metal is used: the original centre stays untouched.
            for y in 0..still.height {
                for x in 0..still.width {
                    let dx = (x as f32 + 0.5) / k;
                    let edge = dx.min(DESIGN_W - dx);
                    if edge >= 90.0 {
                        continue;
                    }
                    let sx = ((248.0 + dx * 1.31) * sides.width as f32 / 2172.0)
                        .round()
                        .clamp(0.0, (sides.width - 1) as f32) as usize;
                    let sy = ((176.0 + y as f32 / k * 1.39) * sides.height as f32 / 724.0)
                        .round()
                        .clamp(0.0, (sides.height - 1) as f32)
                        as usize;
                    let at = (sy * sides.width + sx) * 4;
                    let p = &sides.rgba[at..at + 4];
                    let front = &mut still.px[y * still.width + x];
                    let back = f32::from(p[3]) / 255.0 * ((90.0 - edge) / 30.0).clamp(0.0, 1.0);
                    let a = front[3] + back * (1.0 - front[3]);
                    if a > 0.0 {
                        for c in 0..3 {
                            front[c] = (front[c] * front[3]
                                + f32::from(p[c]) * back * (1.0 - front[3]))
                                / a;
                        }
                        front[3] = a;
                    }
                }
            }
        }
    } else {
        let mut pen = Pen {
            sink: &mut still,
            k,
            con,
            oy: top_row as f32 / k,
        };
        render_still(&mut pen, flight);
    }
    // Nothing of the original panel may show: not under the console, and not above its
    // curved front edge, which drops below the panel's first row towards the sides.
    let panel = rect.height * crate::screen::VIEW_HEIGHT / 200;
    let columns: Vec<_> = (0..still.width)
        .map(|x| {
            let centre = (x as f32 + 0.5) / k;
            let offset = if painted.is_some() && art.sides.is_some() {
                0.0
            } else {
                shell_source_x(centre) - centre
            };
            let sample = (x as f32 + offset * k).clamp(0.0, (still.width - 1) as f32);
            let left = sample.floor() as usize;
            let right = (left + 1).min(still.width - 1);
            let under =
                (((con + edge_y(x as f32 / k + offset)) * k).max(0.0) as usize + 1).min(panel);
            (left, right, sample.fract(), under)
        })
        .collect();
    let mut pixels = vec![0u32; still.px.len()];
    let mut solid = Vec::new();
    let mut soft = Vec::new();
    for y in 0..still.height.min(rect.height.saturating_sub(top_row)) {
        let mut run = None;
        let row = &still.px[y * still.width..(y + 1) * still.width];
        for (x, &(left, right, fraction, under)) in columns.iter().enumerate() {
            let c = if left == x && fraction == 0.0 {
                row[x]
            } else {
                let (a, b) = (row[left], row[right]);
                let (wa, wb) = (a[3] * (1.0 - fraction), b[3] * fraction);
                let cover = wa + wb;
                if cover > 0.0 {
                    let colour = std::array::from_fn(|i| (a[i] * wa + b[i] * wb) / cover);
                    rgba(colour, cover)
                } else {
                    [0.0; 4]
                }
            };
            let [r, g, b] = [c[0], c[1], c[2]].map(|v| v.clamp(0.0, 255.0) as u32);
            let colour = (r << 16) | (g << 8) | b;
            let cover = (c[3].clamp(0.0, 1.0) * 65536.0) as u32;
            let hides = top_row + y >= under;
            if hides || cover >= 65536 {
                let dark = 0x0b1118 | if layer { 0xff00_0000 } else { 0 };
                let below = if hides { dark } else { 0 };
                pixels[y * still.width + x] = layer_mix(below, colour, cover, layer);
                run.get_or_insert(x);
                continue;
            }
            if let Some(first) = run.take() {
                solid.push((y, first, x));
            }
            if cover > 0 {
                soft.push((y, x, colour, cover));
            }
        }
        if let Some(first) = run {
            solid.push((y, first, still.width));
        }
    }
    let size = (19.0 * k).round().max(8.0) as u32;
    let pad = (4.0 * k).ceil().max(2.0) as u32;
    let keys = (0..crate::glass_icons::COUNT)
        .map(|g| {
            let (_, _, turn) = key_place(glyph_slot(g), flight);
            let mask = match &art.keys[g] {
                Some(image) => painted_key(image, size, pad, turn),
                None => crate::glass_icons::render(g, size, pad, turn),
            };
            let side = (size + 2 * pad) as usize;
            let glow = glow_blur(&mask, side, (2.2 * k).ceil().max(1.0) as usize);
            KeyArt { side, mask, glow }
        })
        .collect();
    Cache {
        size: (rect.width, rect.height),
        flight,
        layer,
        still: pixels,
        solid,
        soft,
        top_row,
        keys,
    }
}

fn blit<S: Sink>(
    sink: &mut S,
    art: &[u8],
    side: usize,
    (left, top): (i32, i32),
    rgb: [f32; 3],
    alpha: f32,
) {
    let (w, h) = sink.size();
    for y in 0..side {
        for x in 0..side {
            let a = art[y * side + x];
            if a == 0 {
                continue;
            }
            let (px, py) = (left + x as i32, top + y as i32);
            if px >= 0 && py >= 0 && (px as usize) < w && (py as usize) < h {
                sink.blend(px as usize, py as usize, rgb, f32::from(a) / 255.0 * alpha);
            }
        }
    }
}

fn blip_colour(relation: Relation) -> [f32; 3] {
    match relation {
        Relation::Hostile => [255.0, 225.0, 74.0],
        Relation::Friendly => [79.0, 208.0, 255.0],
        Relation::Neutral => [109.0, 255.0, 154.0],
    }
}

/// A blip's outline: ship triangle, station square, planet circle, missile diamond.
fn blip_sdf(kind: Kind, x: f32, y: f32, r: f32) -> Box<dyn Fn(f32, f32) -> f32> {
    match kind {
        Kind::Ship => Box::new(convex_sdf(vec![
            (x, y - r),
            (x + r * 0.85, y + r * 0.75),
            (x, y + r * 0.35),
            (x - r * 0.85, y + r * 0.75),
        ])),
        Kind::Station => Box::new(rrect_sdf(x, y, r * 0.8, r * 0.8, 0.5)),
        Kind::Planet => Box::new(ellipse_sdf(x, y, r * 1.05, r * 1.05)),
        Kind::Missile => Box::new(convex_sdf(vec![
            (x, y - r * 0.9),
            (x + r * 0.6, y),
            (x, y + r * 0.9),
            (x - r * 0.6, y),
        ])),
    }
}

/// A distance for the readouts: metres, then kilometres with a thin-space-free grouping.
pub fn format_range(metres: f64) -> String {
    if metres < 1000.0 {
        format!("{metres:.0} m")
    } else if metres < 100_000.0 {
        format!("{:.1} km", metres / 1000.0)
    } else {
        let digits = ((metres / 1000.0).round() as u64).to_string();
        let mut out = String::new();
        for (i, ch) in digits.chars().enumerate() {
            if i > 0 && (digits.len() - i) % 3 == 0 {
                out.push(' ');
            }
            out.push(ch);
        }
        format!("{out} km")
    }
}

/// The key screen's symbols change with the page and active keys are lit.
fn draw_keys(pen: &mut Pen<Frame>, cache: &Cache, console: &Console, extra: Extra) {
    let k = pen.k;
    for control in controls(console, extra) {
        let Role::Key(glyph) = control.role else {
            continue;
        };
        let (x, y) = control.centre;
        let available = control.action.is_some();
        let (rgb, alpha) = if control.lit {
            (ORANGE, 1.0)
        } else if available {
            (PALE, 0.95)
        } else {
            (PALE, 0.3)
        };
        let icon_y = y - 2.0;
        let art = &cache.keys[glyph];
        let half = art.side as f32 / 2.0;
        let at = (
            (x * k - half).round() as i32,
            ((pen.con + icon_y) * k - half).round() as i32,
        );
        if control.lit {
            blit(pen.sink, &art.glow, art.side, at, ORANGE, 0.9);
        }
        blit(pen.sink, &art.mask, art.side, at, rgb, alpha);
        if control.lit {
            pen.line((x - 7.0, y + 13.5), (x + 7.0, y + 13.5), 2.0, ORANGE, 1.0);
        } else if available {
            pen.line((x - 6.0, y + 12.0), (x + 6.0, y + 12.0), 1.5, ORANGE, 0.35);
        }
    }
}

/// A model's edges, projected by `place`, drawn as thin lines with a soft glow. `place` gives
/// each point's screen position and a depth in 0..=1 (near is 1).
fn draw_wire<S: Sink>(
    pen: &mut Pen<S>,
    wire: &Wire,
    rgb: [f32; 3],
    strength: f32,
    place: impl Fn([f32; 3]) -> (f32, f32, f32),
) {
    let at: Vec<(f32, f32, f32)> = wire.points.iter().map(|p| place(*p)).collect();
    for &(a, b) in &wire.edges {
        let (p, q) = (at[a as usize], at[b as usize]);
        let alpha = strength * (0.45 + 0.55 * (p.2 + q.2) / 2.0).clamp(0.3, 1.0);
        pen.thin((p.0, p.1), (q.0, q.1), rgb, alpha);
    }
}

/// A missile on its pylon, nose forward.
fn missile(pen: &mut Pen<Frame>, x: f32, y: f32, kind: u8) {
    let body = match kind {
        0..=2 => [255.0, 190.0, 90.0],
        3 | 4 => [255.0, 112.0, 92.0],
        5 | 6 => [120.0, 220.0, 150.0],
        _ => [205.0, 160.0, 255.0],
    };
    let nose = convex_sdf(vec![(x, y - 8.0), (x + 2.2, y - 3.0), (x - 2.2, y - 3.0)]);
    pen.fill(
        [x - 4.0, y - 10.0, x + 4.0, y - 2.0],
        nose,
        [245.0, 248.0, 255.0],
        1.0,
    );
    pen.line((x, y - 2.5), (x, y + 4.5), 4.0, body, 1.0);
    pen.line((x, y + 3.0), (x - 4.0, y + 7.0), 1.4, body, 1.0);
    pen.line((x, y + 3.0), (x + 4.0, y + 7.0), 1.4, body, 1.0);
}

/// Our ship from above with what it carries, and while docked the warning over it.
fn draw_bay(pen: &mut Pen<Frame>, dashboard: &Dashboard, data: &Data, extra: Extra) {
    let (cx, cy, reach) = SHIP;
    // The original's combat lamp (record 0x37).
    let combat = dashboard.console.is_visible(0x37) && dashboard.console.buttons[0x37].cur != 0;
    let hull = if combat {
        [255.0, 128.0, 112.0]
    } else {
        [127.0, 212.0, 255.0]
    };
    if let Some(own) = &data.own {
        let strength = if dashboard.docked { 0.55 } else { 0.95 };
        draw_wire(pen, own, hull, strength, |p| {
            (cx + p[0] * reach, cy - p[2] * reach, 0.5 + p[1])
        });
    }
    if combat {
        pen.text(
            42.0,
            155.0,
            "COMBAT",
            8.0,
            [255.0, 128.0, 112.0],
            1.0,
            Align::Left,
        );
    }
    for control in controls(&dashboard.console, extra) {
        match control.role {
            Role::Pylon(i) => missile(pen, control.centre.0, control.centre.1, extra.pylons[i]),
            Role::Tool(i) => {
                let (x, y) = (control.centre.0 - 9.5, control.centre.1 - 5.5);
                pen.rrect(x, y, 19.0, 11.0, 2.5, button_face(y, 11.0));
                pen.rrect_line(x, y, 19.0, 11.0, 2.5, [95.0, 140.0, 170.0], 1.0, 1.0);
                let size = (5.8 * 17.0 / text_width(TOOLS[i].0, 5.8).max(17.0)).max(4.0);
                pen.text(
                    control.centre.0,
                    y + 7.8,
                    TOOLS[i].0,
                    size,
                    [214.0, 236.0, 255.0],
                    1.0,
                    Align::Centre,
                );
            }
            _ => {}
        }
    }
    if dashboard.docked {
        // The warning over the ship, as on the original's F5 page while docked.
        let amber = [255.0, 190.0, 70.0];
        let top = (cx, cy - 22.0);
        let left = (cx - 19.0, cy + 13.0);
        let right = (cx + 19.0, cy + 13.0);
        let fill = convex_sdf(vec![top, right, left]);
        pen.shape(
            [cx - 20.0, cy - 23.0, cx + 20.0, cy + 14.0],
            fill,
            |_, _| rgba([30.0, 18.0, 4.0], 0.55),
            None,
        );
        for (from, to) in [(top, right), (right, left), (left, top)] {
            pen.line(from, to, 2.6, amber, 1.0);
        }
        pen.line((cx, cy - 9.0), (cx, cy + 1.0), 2.8, amber, 1.0);
        pen.disc(cx, cy + 7.0, 1.9, amber, 1.0);
        let status = if dashboard.console.is_visible(0x47) {
            "LANDED"
        } else {
            "DOCKED"
        };
        pen.rrect(cx - 30.0, 147.0, 60.0, 13.0, 3.0, |_, _| {
            rgba([8.0, 26.0, 23.0], 0.95)
        });
        pen.disc(cx - 20.0, 153.5, 2.2, SYSTEM_ON, 1.0);
        pen.text(
            cx + 4.0,
            156.8,
            status,
            8.5,
            [173.0, 236.0, 191.0],
            1.0,
            Align::Centre,
        );
    }
}

fn draw_left(pen: &mut Pen<Frame>, dashboard: &Dashboard, extra: Extra) {
    let all = controls(&dashboard.console, extra);
    for (i, label) in TIME_LABELS.iter().enumerate() {
        let on = all.iter().any(|c| c.role == Role::Time(i) && c.lit);
        let rgb = if on {
            [255.0, 190.0, 40.0]
        } else {
            [185.0, 192.0, 200.0]
        };
        let y = time_row(i);
        pen.line((161.0, y + 3.0), (170.0, y - 3.0), 3.2, rgb, 1.0);
        pen.line((170.0, y - 3.0), (179.0, y + 3.0), 3.2, rgb, 1.0);
        pen.text(187.0, y + 3.8, label, 10.5, rgb, 1.0, Align::Left);
    }
    // The ship-system lights: dark until the system is on, then green, as the original's
    // ship lamps show it (the target's once one is picked); the small word says which.
    for control in &all {
        if let Role::System(i) = control.role {
            let picked = dashboard.glass.as_ref().is_some_and(|g| g.target.is_some());
            let state = system_state(&dashboard.console, i)
                .or_else(|| (i == 3 && picked).then_some("selected"));
            let green = [46.0, 224.0, 110.0];
            let (word, lamp, ink) = match (i, extra.hyper, state) {
                (4, Hyper::Engaged, _) => ("engaged", green, green),
                (4, Hyper::Ready, _) => ("ready", [60.0, 153.0, 255.0], ICE),
                (_, _, Some(word)) => (word, green, green),
                _ => (SYSTEMS[i].1, [96.0, 102.0, 110.0], [160.0, 168.0, 178.0]),
            };
            let y = system_row(i);
            pen.rrect(238.5, y - 7.0, 4.5, 14.0, 2.2, move |_, _| rgba(lamp, 1.0));
            let white = [236.0, 240.0, 244.0];
            pen.text(251.0, y - 0.8, SYSTEMS[i].0, 10.5, white, 1.0, Align::Left);
            pen.text(251.0, y + 8.6, word, 8.0, ink, 1.0, Align::Left);
        }
    }
}

/// What system `i` (as [`SYSTEMS`]) is doing, from the original's ship lamps: the engines'
/// record 0x48, the wheels' 0x46 and the autopilot's 0x49 show image 1 while on.
fn system_state(console: &Console, i: usize) -> Option<&'static str> {
    let lit = |id: usize| console.is_visible(id) && console.buttons[id].cur != 0;
    match i {
        0 => lit(0x48).then_some("online"),
        1 => lit(0x46).then_some("wheels down"),
        2 => lit(0x49).then_some("engaged"),
        _ => None,
    }
}

/// The lever's handle and the two speeds.
fn draw_lever(pen: &mut Pen<Frame>, dashboard: &Dashboard, live: Live) {
    let (x, mid, travel) = LEVER;
    let setting = live.lever.clamp(-1.0, 1.0);
    let y = mid - setting * travel;
    if setting.abs() > 0.05 {
        let col = if setting > 0.0 {
            ORANGE
        } else {
            [127.0, 212.0, 255.0]
        };
        pen.line((x, mid), (x, y), 5.0, col, 0.95);
    }
    shadow(pen, x - 17.0, y - 8.0, 34.0, 16.0, 4.0, 4.0);
    pen.rrect(x - 17.0, y - 8.0, 34.0, 16.0, 4.0, move |_, py| {
        let t = ((py - (y - 8.0)) / 16.0).clamp(0.0, 1.0);
        let c = if t < 0.45 {
            mix([205.0, 218.0, 234.0], [112.0, 130.0, 152.0], t / 0.45)
        } else {
            mix([112.0, 130.0, 152.0], [40.0, 50.0, 64.0], (t - 0.45) / 0.55)
        };
        rgba(c, 1.0)
    });
    pen.rrect_line(
        x - 17.0,
        y - 8.0,
        34.0,
        16.0,
        4.0,
        [8.0, 12.0, 18.0],
        1.0,
        1.0,
    );
    pen.line((x - 12.0, y), (x + 12.0, y), 2.4, ORANGE, 1.0);
    let set = dashboard.speed_set.as_deref().unwrap_or("-");
    for (value, y, size, col) in [
        (set, 198.0, 11.0, [255.0, 217.0, 168.0]),
        (
            dashboard.speed_act.as_str(),
            240.0,
            13.5,
            [60.0, 235.0, 130.0],
        ),
    ] {
        let value = readable_speed(value);
        let size = (size * (74.0 / text_width(&value, size).max(74.0))).max(7.0);
        pen.text(399.0, y, &value, size, col, 1.0, Align::Centre);
    }
}

/// The game's font draws km/h and km/s as one glyph each; spell them out.
fn readable_speed(text: &str) -> String {
    text.replace("km{", "km/h").replace("km|", "km/s")
}

/// A ring (stroked ellipse) on the radar disc.
#[allow(clippy::too_many_arguments)]
fn ring(
    pen: &mut Pen<impl Sink>,
    cx: f32,
    cy: f32,
    rx: f32,
    ry: f32,
    rgb: [f32; 3],
    a: f32,
    w: f32,
) {
    pen.outline(
        [cx - rx - 3.0, cy - ry - 3.0, cx + rx + 3.0, cy + ry + 3.0],
        ellipse_sdf(cx, cy, rx, ry),
        rgb,
        a,
        w,
    );
}

fn draw_radar(pen: &mut Pen<Frame>, data: &Data, live: Live) {
    let (cx, cy, rx, ry) = RADAR;
    let range = SCANNER_RANGE;
    let disc = ellipse_sdf(cx, cy, rx, ry);
    let bb = [cx - rx - 2.0, cy - ry - 2.0, cx + rx + 2.0, cy + ry + 2.0];
    // The disc and its grid are part of the console; only the sweep moves over it.
    let sweep = (live.seconds * 1.2).rem_euclid(std::f32::consts::TAU);
    pen.shape(
        bb,
        &disc,
        move |x, y| {
            let a = ((y - cy) / ry).atan2((x - cx) / rx);
            let behind = (sweep - a).rem_euclid(std::f32::consts::TAU);
            let t = (1.0 - behind / 0.9).max(0.0);
            rgba([255.0, 70.0, 60.0], 0.16 * t)
        },
        None,
    );

    // Contacts, far ones first so near ones sit on top.
    let mut order: Vec<&Contact> = data.contacts.iter().collect();
    order.sort_by(|a, b| b.ahead.total_cmp(&a.ahead));
    let mut picked: Option<(f32, f32)> = None;
    for c in order {
        let rgb = blip_colour(c.relation);
        let horizontal = c.right.hypot(c.ahead);
        let off = f64::from(horizontal) > range;
        let (ux, uz) = if horizontal > 0.0 {
            (c.right / horizontal, c.ahead / horizontal)
        } else {
            (0.0, 1.0)
        };
        let frac = if off {
            1.0
        } else {
            (f64::from(horizontal) / range) as f32
        };
        let (px, py) = (cx + ux * frac * rx, cy - uz * frac * ry);
        if off {
            // Out of range: a chevron on the rim, pointing out.
            let ang = (-uz * ry).atan2(ux * rx);
            let (s, co) = ang.sin_cos();
            let at = |dx: f32, dy: f32| (px + dx * co - dy * s, py + dx * s + dy * co);
            let tri = convex_sdf(vec![
                at(6.0, 0.0),
                at(-3.5, -4.5),
                at(-1.0, 0.0),
                at(-3.5, 4.5),
            ]);
            pen.fill([px - 8.0, py - 8.0, px + 8.0, py + 8.0], tri, rgb, 1.0);
            if c.selected {
                picked = Some((px, py));
            }
            continue;
        }
        let stalk = (c.up / range as f32 * 90.0).clamp(-26.0, 26.0);
        let (bx, by) = (px, py - stalk);
        // A stalk (dashed when below the disc), a base dot, then the blip.
        let steps = (stalk.abs() / 3.0).ceil() as i32;
        for s in 0..steps {
            if stalk < 0.0 && s % 2 == 1 {
                continue;
            }
            let (a, b) = (s as f32 * 3.0, ((s + 1) as f32 * 3.0).min(stalk.abs()));
            let sign = stalk.signum();
            pen.line((px, py - sign * a), (px, py - sign * b), 1.3, rgb, 1.0);
        }
        pen.fill(
            [px - 4.0, py - 3.0, px + 4.0, py + 3.0],
            ellipse_sdf(px, py, 3.2, 1.6),
            rgb,
            0.55,
        );
        let r = if c.kind == Kind::Missile { 4.0 } else { 5.5 };
        let sdf = blip_sdf(c.kind, bx, by, r);
        let sb = [bx - 8.0, by - 8.0, bx + 8.0, by + 8.0];
        pen.fill(sb, &sdf, rgb, 1.0);
        pen.outline(sb, &sdf, [255.0, 255.0, 255.0], 0.9, 1.0);
        if c.selected {
            picked = Some((bx, by));
        }
    }
    // Mark the selected contact here. The scan monitor carries its name and range.
    if let Some((bx, by)) = picked {
        let r = 10.0 + (live.seconds * 6.0).sin() * 1.2;
        for (sx, sy) in [(-1.0_f32, -1.0_f32), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            pen.line(
                (bx + sx * r, by + sy * (r - 5.0)),
                (bx + sx * r, by + sy * r),
                1.6,
                [255.0, 178.0, 94.0],
                1.0,
            );
            pen.line(
                (bx + sx * r, by + sy * r),
                (bx + sx * (r - 5.0), by + sy * r),
                1.6,
                [255.0, 178.0, 94.0],
                1.0,
            );
        }
    }
}

fn add_ring(wire: &mut Wire, points: Vec<[f32; 3]>) {
    let base = wire.points.len() as u32;
    let n = points.len() as u32;
    wire.points.extend(points);
    wire.edges
        .extend((0..n).map(|i| (base + i, base + (i + 1) % n)));
}

/// A globe with a ring plane, for targets that are not a hull or a station (planets and stars).
fn globe() -> Wire {
    let mut wire = Wire::default();
    let r = 0.78_f32;
    let circle = |n: usize, f: &dyn Fn(f32) -> [f32; 3]| -> Vec<[f32; 3]> {
        (0..n)
            .map(|k| f(k as f32 / n as f32 * std::f32::consts::TAU))
            .collect()
    };
    for lat in [-60.0_f32, -30.0, 0.0, 30.0, 60.0] {
        let a = lat.to_radians();
        add_ring(
            &mut wire,
            circle(32, &|t| {
                [r * a.cos() * t.cos(), r * a.sin(), r * a.cos() * t.sin()]
            }),
        );
    }
    for lon in [0.0_f32, 30.0, 60.0, 90.0, 120.0, 150.0] {
        let l = lon.to_radians();
        add_ring(
            &mut wire,
            circle(32, &|t| {
                [r * t.cos() * l.cos(), r * t.sin(), r * t.cos() * l.sin()]
            }),
        );
    }
    add_ring(&mut wire, circle(48, &|t| [t.cos(), 0.0, t.sin()]));
    wire
}

fn draw_scan(pen: &mut Pen<Frame>, data: &Data, live: Live) {
    let (bx, by, bw, bh) = (973.0, 143.0, 185.0, 108.0);
    let orange = [255.0, 170.0, 30.0];
    let amber = [240.0, 168.0, 40.0];
    // Corner brackets.
    for (x, y, sx, sy) in [
        (bx + 7.0, by + 7.0, 1.0_f32, 1.0_f32),
        (bx + bw - 7.0, by + 7.0, -1.0, 1.0),
        (bx + 7.0, by + bh - 7.0, 1.0, -1.0),
        (bx + bw - 7.0, by + bh - 7.0, -1.0, -1.0),
    ] {
        pen.line((x, y + sy * 9.0), (x, y), 1.6, amber, 1.0);
        pen.line((x, y), (x + sx * 9.0, y), 1.6, amber, 1.0);
    }
    if let Some(jump) = &data.hyperspace {
        let centre = bx + bw / 2.0;
        let label_width = text_width(&jump.label, 13.0 * pen.k) / pen.k;
        let label_size = 13.0 * ((bw - 24.0) / label_width.max(bw - 24.0));
        let label_y = if jump.countdown.is_some() {
            by + 43.0
        } else {
            by + bh / 2.0 + label_size / 3.0
        };
        pen.text(
            centre,
            label_y,
            &jump.label,
            label_size,
            [255.0, 226.0, 180.0],
            1.0,
            Align::Centre,
        );
        if let Some(countdown) = &jump.countdown {
            pen.text(
                centre,
                by + 76.0,
                countdown,
                28.0,
                [255.0, 106.0, 90.0],
                1.0,
                Align::Centre,
            );
        }
        return;
    }
    let Some(target) = &data.target else {
        pen.text(
            bx + bw / 2.0,
            by + bh / 2.0 + 3.0,
            "NO TARGET",
            10.0,
            [140.0, 104.0, 60.0],
            1.0,
            Align::Centre,
        );
        return;
    };
    // Shields and hull along the top for a ship (the locked target and the red square).
    if target.kind == Kind::Ship {
        let mut bar = |row: usize, label: &str, value: Option<f32>, colour: [f32; 3]| {
            let y = by + 8.0 + row as f32 * 10.0;
            pen.text(bx + 12.0, y + 4.0, label, 8.0, amber, 1.0, Align::Left);
            let x0 = bx + 48.0;
            pen.rrect(x0, y, 84.0, 5.0, 1.0, |_, _| rgba([42.0, 27.0, 11.0], 1.0));
            if let Some(value) = value {
                let w = 84.0 * value.clamp(0.0, 1.0);
                if w > 0.5 {
                    pen.rrect(x0, y, w, 5.0, 1.0, move |_, _| rgba(colour, 1.0));
                }
            }
        };
        bar(0, "SHLD", target.shields, amber);
        bar(1, "HULL", target.hull, amber);
    }
    let (cx, cy) = (bx + bw * 0.69, by + bh * 0.56);
    let (sa, ca) = (live.seconds * 0.6).sin_cos();
    let (sb, cb) = 0.45_f32.sin_cos();
    let planet;
    let wire = match &target.wire {
        Some(wire) => Some(wire.as_ref()),
        None if target.kind == Kind::Planet => {
            planet = globe();
            Some(&planet)
        }
        None => None,
    };
    if let Some(wire) = wire {
        // Turning about its own vertical, seen a little from above.
        draw_wire(pen, wire, orange, 1.0, |v| {
            let x1 = v[0] * ca + v[2] * sa;
            let z1 = -v[0] * sa + v[2] * ca;
            let y2 = v[1] * cb + z1 * sb;
            let z2 = z1 * cb - v[1] * sb;
            let k = 3.4 / (3.4 + z2 * 0.5);
            (
                cx + x1 * 52.0 * k,
                cy - y2 * 46.0 * k,
                (0.5 - z2 * 0.5).clamp(0.0, 1.0),
            )
        });
    }
    // Name and class on the left, and the hull when it is known.
    let name_size = (13.0 * (82.0 / text_width(&target.name, 13.0).max(82.0))).max(8.0);
    pen.text(
        bx + 12.0,
        by + 76.0,
        &target.name,
        name_size,
        [255.0, 226.0, 180.0],
        1.0,
        Align::Left,
    );
    pen.text(
        bx + 12.0,
        by + 89.0,
        &target.class,
        10.0,
        amber,
        1.0,
        Align::Left,
    );
    // Distance under the target's class.
    pen.text(
        bx + 12.0,
        by + 101.0,
        &format_range(target.range),
        9.0,
        [244.0, 236.0, 214.0],
        1.0,
        Align::Left,
    );
}

fn draw_gauges(pen: &mut Pen<Frame>, dashboard: &Dashboard) {
    for (i, (x, on)) in [
        (1192.8, [255.0, 190.0, 20.0]),
        (1230.0, [255.0, 80.0, 20.0]),
    ]
    .into_iter()
    .enumerate()
    {
        let steps = dashboard.gauges[i].clamp(0, 11);
        for step in 0..11 {
            let y = 229.5 - step as f32 * 7.8;
            let lit = step < steps;
            if lit {
                pen.rrect(x - 9.5, y - 4.0, 19.0, 8.0, 3.0, move |_, _| rgba(on, 0.22));
            }
            let col = if lit { on } else { [34.0, 36.0, 40.0] };
            pen.rrect(x - 7.5, y - 2.4, 15.0, 4.8, 1.6, move |_, _| rgba(col, 1.0));
        }
    }
}

/// A compact backing keeps each group legible against bright planets and stations.
fn hud_group<'a>(
    pen: &mut Pen<Frame>,
    top: f32,
    side: Align,
    lines: impl Iterator<Item = (&'a str, [f32; 3])> + Clone,
) {
    let (count, widest) = lines
        .clone()
        .fold((0, 0.0_f32), |(count, widest), (line, _)| {
            (
                count + 1,
                widest.max(text_width(line, 15.0 * pen.k) / pen.k),
            )
        });
    if count == 0 || widest == 0.0 {
        return;
    }
    let width = (widest + 16.0).min(DESIGN_W - 32.0);
    let (left, text_x) = match side {
        Align::Right => (DESIGN_W - 16.0 - width, DESIGN_W - 24.0),
        _ => (16.0, 24.0),
    };
    pen.rrect(left, top, width, count as f32 * 20.0 + 6.0, 4.0, |_, _| {
        rgba([5.0, 11.0, 19.0], 0.72)
    });
    for (i, (line, ink)) in lines.enumerate() {
        pen.text(
            text_x,
            top + 18.0 + i as f32 * 20.0,
            line,
            15.0,
            ink,
            1.0,
            side,
        );
    }
}

fn draw_text_over_view(pen: &mut Pen<Frame>, dashboard: &Dashboard) {
    let white = [231.0, 237.0, 245.0];
    let top = 12.0 - pen.con;
    let speeds: Vec<_> = dashboard
        .speeds
        .iter()
        .take(3)
        .map(|s| readable_speed(s))
        .collect();
    let altitude: Vec<_> = dashboard
        .altitude
        .iter()
        .take(3)
        .map(|s| readable_speed(s))
        .collect();
    hud_group(
        pen,
        top,
        Align::Left,
        speeds.iter().map(|s| (s.as_str(), white)),
    );
    hud_group(
        pen,
        top,
        Align::Right,
        altitude.iter().map(|s| (s.as_str(), white)),
    );
}

fn draw_clock(pen: &mut Pen<Frame>, clock: &str) {
    let (date, time) = clock.split_once(' ').unwrap_or(("", clock));
    pen.text(898.0, 173.0, "SHIP TIME", 10.0, PALE, 0.9, Align::Centre);
    let amber = [255.0, 206.0, 110.0];
    pen.text(898.0, 207.0, time, 21.0, amber, 1.0, Align::Centre);
    pen.line((868.0, 218.0), (928.0, 218.0), 1.0, ICE, 0.25);
    pen.text(898.0, 235.0, date, 12.0, PALE, 1.0, Align::Centre);
}

fn projection_sheet<S: Sink>(pen: &mut Pen<S>, left: f32, right: f32, top: f32, bottom: f32) {
    pen.rrect(left, top, right - left, bottom - top, 5.0, |_, y| {
        let line = if (y / 2.0) as i32 % 2 == 0 { 0.05 } else { 0.0 };
        rgba([6.0, 40.0, 62.0], 0.56 + line)
    });
    for (x, sx) in [(left, 1.0_f32), (right, -1.0)] {
        for (y, sy) in [(top, 1.0_f32), (bottom, -1.0)] {
            pen.line((x, y), (x + sx * 16.0, y), 1.3, ICE, 0.9);
            pen.line((x, y), (x, y + sy * 10.0), 1.3, ICE, 0.9);
        }
    }
}

/// The latest messages as a hologram thrown up from the right-hand dash.
fn draw_message_projection(pen: &mut Pen<Frame>, messages: &[String]) {
    if messages.is_empty() {
        return;
    }
    const LEFT: f32 = 912.0;
    const RIGHT: f32 = 1252.0;
    const TOP: f32 = -58.0;
    const FOOT: f32 = 28.0;
    const EMITTER: f32 = 1100.0;
    let emitter_y = edge_y(EMITTER) + 3.0;
    // The beam: widening, brightest where it leaves the dash.
    let beam = convex_sdf(vec![
        (LEFT + 6.0, FOOT),
        (RIGHT - 6.0, FOOT),
        (EMITTER + 27.0, emitter_y),
        (EMITTER - 27.0, emitter_y),
    ]);
    pen.shape(
        [LEFT, FOOT, RIGHT, emitter_y],
        beam,
        move |_, y| {
            let down = ((y - FOOT) / (emitter_y - FOOT)).clamp(0.0, 1.0);
            let line = if (y / 3.0) as i32 % 2 == 0 { 1.0 } else { 0.55 };
            rgba(ICE, (0.05 + 0.25 * down * down) * line)
        },
        None,
    );
    // The sheet of light the words stand on, thin enough to see the view through.
    projection_sheet(pen, LEFT, RIGHT, TOP, FOOT);
    pen.line(
        (LEFT + 10.0, TOP + 21.0),
        (RIGHT - 10.0, TOP + 21.0),
        1.0,
        ICE,
        0.38,
    );
    pen.rrect(EMITTER - 30.0, emitter_y - 2.0, 60.0, 5.0, 2.0, |_, _| {
        rgba([7.0, 24.0, 34.0], 0.94)
    });
    pen.line(
        (EMITTER - 27.0, emitter_y),
        (EMITTER + 27.0, emitter_y),
        2.2,
        ICE,
        1.0,
    );
    pen.text(
        LEFT + 12.0,
        TOP + 15.0,
        "LATEST MESSAGES",
        ProjectionTextSize::Caption.design_size(),
        ICE,
        0.95,
        Align::Left,
    );
    let mut baseline = TOP + 37.0;
    let body_size = ProjectionTextSize::Body.design_size();
    for (i, message) in messages.iter().take(2).enumerate() {
        let lines = crate::station::wrap_words(message, (RIGHT - LEFT - 32.0) as i32, |s| {
            (text_width(s, body_size * pen.k) / pen.k).ceil() as usize
        });
        let ink = if i == 0 {
            [216.0, 247.0, 255.0]
        } else {
            [142.0, 195.0, 215.0]
        };
        pen.disc(LEFT + 12.0, baseline - 4.0, 1.7, ICE, 0.95);
        for (row, line) in lines.iter().take(2).enumerate() {
            let overflow;
            let text = if row == 1 && lines.len() > 2 {
                overflow = format!("{line}…");
                &overflow
            } else {
                line
            };
            let width = text_width(text, body_size * pen.k) / pen.k;
            let size = body_size * ((RIGHT - LEFT - 32.0) / width.max(1.0)).min(1.0);
            pen.text(LEFT + 22.0, baseline, text, size, ink, 1.0, Align::Left);
            baseline += 14.0;
        }
    }
}

/// Draw the glass dashboard over the frame in `rect` (`target` is the whole window buffer).
#[allow(clippy::too_many_arguments)]
pub fn draw(
    cache: &RefCell<Option<Cache>>,
    target: &mut [u32],
    width: usize,
    rect: Rect,
    dashboard: &Dashboard,
    layer: bool,
    live: Live,
    art: &Art,
) {
    if rect.width == 0 || rect.height == 0 {
        return;
    }
    let extra = Extra::of(dashboard);
    let mut slot = cache.borrow_mut();
    let flight = console_page(&dashboard.console) == 0 && extra.station.is_none();
    if slot.as_ref().is_none_or(|c| {
        c.size != (rect.width, rect.height) || c.flight != flight || c.layer != layer
    }) {
        *slot = Some(build(rect, flight, layer, art));
    }
    let cache = slot.as_ref().expect("just built");
    let k = rect.width as f32 / DESIGN_W;
    let con = console_top(rect);
    let right = rect.x + rect.width;
    for &(row, first, end) in &cache.solid {
        let from = row * rect.width + first;
        let pixels = &mut target[(rect.y + cache.top_row + row) * width..][..width];
        let span = &cache.still[from..from + end - first];
        pixels[rect.x + first..rect.x + end].copy_from_slice(span);
        // Only static shell pixels continue through the side margins.
        if first == 0 {
            pixels[..rect.x].fill(span[0]);
        }
        if end == rect.width {
            pixels[right..].fill(span[span.len() - 1]);
        }
    }
    for &(row, x, colour, cover) in &cache.soft {
        let pixels = &mut target[(rect.y + cache.top_row + row) * width..][..width];
        pixels[rect.x + x] = layer_mix(pixels[rect.x + x], colour, cover, layer);
        let metal = layer_mix(0, colour, cover, layer);
        if x == 0 {
            pixels[..rect.x].fill(metal);
        }
        if x + 1 == rect.width {
            pixels[right..].fill(metal);
        }
    }
    let mut frame = Frame {
        target,
        width,
        rect,
        layer,
    };
    let empty = Data::default();
    let data = dashboard.glass.as_ref().unwrap_or(&empty);
    let mut pen = Pen {
        sink: &mut frame,
        k,
        con,
        oy: 0.0,
    };
    let console = &dashboard.console;
    draw_keys(&mut pen, cache, console, extra);
    draw_bay(&mut pen, dashboard, data, extra);
    draw_left(&mut pen, dashboard, extra);
    draw_lever(&mut pen, dashboard, live);
    draw_radar(&mut pen, data, live);
    draw_scan(&mut pen, data, live);
    draw_gauges(&mut pen, dashboard);
    // The lists projected into the view share one style (`projection`). They go
    // under the HUD readouts so those stay readable.
    if let Some(panel) = &data.ships {
        projection::draw(&mut pen, panel);
    }
    if let Some(panel) = &data.places {
        projection::draw(&mut pen, panel);
    }
    if data.bulletin.is_none() {
        draw_text_over_view(&mut pen, dashboard);
    }
    draw_clock(&mut pen, &dashboard.clock);
    if let Some(board) = &data.bulletin {
        bulletin::draw(&mut pen, board);
    } else {
        draw_message_projection(&mut pen, &data.latest_messages);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A little arrowhead, standing in for a model.
    fn dart() -> Wire {
        Wire {
            points: vec![
                [0.0, 0.0, 1.0],
                [-0.8, 0.0, -0.6],
                [0.8, 0.0, -0.6],
                [0.0, 0.25, -0.5],
            ],
            edges: vec![(0, 1), (0, 2), (0, 3), (1, 3), (2, 3), (1, 2)],
        }
    }

    fn flight_console() -> Console {
        let mut console = Console::new();
        for id in 0x0bu8..=0x0e {
            console.show(usize::from(id));
        }
        for id in 0x0f..=0x19usize {
            console.show(id);
        }
        for id in 0x26..=0x2busize {
            console.show(id);
        }
        console.show(0x49);
        console.show(0x45);
        console
    }

    fn dashboard(console: Console, glass: Option<Data>) -> Dashboard {
        let mut ship_page = console.clone();
        ship_page.apply_engines_off_page(&crate::console::ShipSystems {
            slots: [0x82, 0x82, 0x83, 0, 0, 0, 0, 0, 0, 0],
            general: (1 << 19) | (1 << 26) | (1 << 2),
            ..Default::default()
        });
        Dashboard {
            ship_page,
            docked: false,
            speed_set: Some("120m/s".to_owned()),
            speed_act: "85m/s".to_owned(),
            console,
            top: 132,
            speeds: vec!["SPEED 0.32km|".to_owned(), "THRUST 60%".to_owned()],
            altitude: vec!["ALT 41.2km".to_owned()],
            clock: "9-Dec-3250 21:53:14".to_owned(),
            messages: vec![
                "CONTROL: Path clear to Mars High.".to_owned(),
                "SECURITY: Hostile locked on.".to_owned(),
            ],
            scanner: vec![],
            sprites: vec![],
            gauges: [9, 4, 0],
            npc_button: false,
            npc_list_open: false,
            glass,
            menu: None,
        }
    }

    /// The classic panel is already in the frame the console is drawn over: none of it
    /// may be left from its first row down.
    #[test]
    fn no_pixel_of_the_original_panel_survives() {
        const OLD: u32 = 0x00ff_00ff;
        for (width, height) in [(320, 200), (1280, 960), (1920, 1080)] {
            let mut target = vec![OLD; width * height];
            draw(
                &RefCell::new(None),
                &mut target,
                width,
                Rect {
                    x: 0,
                    y: 0,
                    width,
                    height,
                },
                &dashboard(flight_console(), Some(sample())),
                false,
                Live::default(),
                &Art::default(),
            );
            let panel = height * crate::screen::VIEW_HEIGHT / 200;
            assert_eq!(
                target[panel * width..]
                    .iter()
                    .filter(|p| **p == OLD)
                    .count(),
                0,
                "{width}x{height}"
            );
        }
    }

    fn sample() -> Data {
        let c = |right, up, ahead, kind, relation, selected| Contact {
            right,
            up,
            ahead,
            kind,
            relation,
            selected,
        };
        Data {
            contacts: vec![
                c(
                    9_000.0,
                    2_000.0,
                    20_000.0,
                    Kind::Ship,
                    Relation::Hostile,
                    true,
                ),
                c(
                    -14_000.0,
                    -3_000.0,
                    9_000.0,
                    Kind::Ship,
                    Relation::Friendly,
                    false,
                ),
                c(
                    1_000.0,
                    0.0,
                    -22_000.0,
                    Kind::Station,
                    Relation::Neutral,
                    false,
                ),
                c(
                    30_000.0,
                    4_000.0,
                    30_000.0,
                    Kind::Planet,
                    Relation::Neutral,
                    false,
                ),
                c(
                    200_000.0,
                    0.0,
                    160_000.0,
                    Kind::Ship,
                    Relation::Hostile,
                    false,
                ),
                c(
                    2_000.0,
                    500.0,
                    6_000.0,
                    Kind::Missile,
                    Relation::Hostile,
                    false,
                ),
            ],
            own: Some(Arc::new(dart())),
            thrust: 0,
            target: Some(Target {
                wire: Some(Arc::new(dart())),
                name: "Krait".to_owned(),
                class: "Pirate".to_owned(),
                kind: Kind::Ship,
                range: 21_900.0,
                hull: Some(0.62),
                shields: Some(0.8),
            }),
            latest_messages: vec![
                "TRAFFIC CONTROL: Cleared for approach to Mars High.".to_owned(),
                "SECURITY: Hostile lock detected.".to_owned(),
            ],
            ..Default::default()
        }
    }

    /// The console button an available control stands for.
    fn point(action: Option<Pick>) -> (i32, i32) {
        match action {
            Some(Pick::Action { point, .. }) => point,
            other => panic!("not a console button: {other:?}"),
        }
    }

    fn logical_of(control: &Control) -> (i32, i32) {
        logical_in(full(), control)
    }

    /// The logical pixel under a control's centre in a frame of any shape.
    fn logical_in(rect: Rect, control: &Control) -> (i32, i32) {
        let k = rect.width as f32 / DESIGN_W;
        (
            (control.centre.0 * 320.0 / DESIGN_W) as i32,
            ((console_top(rect) + control.centre.1) * k * 200.0 / rect.height as f32) as i32,
        )
    }

    fn full() -> Rect {
        Rect {
            x: 0,
            y: 0,
            width: 1280,
            height: 960,
        }
    }

    #[test]
    fn the_flight_row_leaves_f5_off_and_its_keys_are_the_console_buttons() {
        let console = flight_console();
        let keys: Vec<_> = controls(&console, Extra::default())
            .into_iter()
            .filter(|c| matches!(c.role, Role::Key(_)))
            .collect();
        assert_eq!(keys.len(), 14);
        assert!(keys.iter().all(|key| key.role != Role::Key(FLIGHT_GONE)));
        for key in keys {
            let (x, y) = point(key.action);
            assert!(
                crate::console::click(x, y).is_some(),
                "{:?} at {x},{y}",
                key.role
            );
        }
    }

    #[test]
    fn the_targets_key_takes_the_capsule_slot_when_the_computer_is_on() {
        let console = flight_console();
        // The row is one key short, so slot 11 is the eleventh control.
        let key = |extra: Extra| controls(&console, extra)[10].clone();
        assert_eq!(key(Extra::default()).role, Role::Key(11));
        let off = key(Extra {
            npc_button: true,
            ..Extra::default()
        });
        let on = key(Extra {
            npc_button: true,
            npc_list_open: true,
            ..Extra::default()
        });
        assert_eq!(
            (off.role, off.lit),
            (Role::Key(crate::glass_icons::TARGETS), false)
        );
        assert!(on.lit);
        // The click is the button's: it lands inside the 25x25 icon the loop checks first.
        let (x, y) = point(on.action);
        assert!(crate::enhancements::targeting_computer::npc_button_hit(
            x, y
        ));
    }

    #[test]
    fn the_systems_and_time_controls_resolve_to_the_dispatchers() {
        let console = flight_console();
        let all = controls(&console, Extra::default());
        let find = |role: Role| point(all.iter().find(|c| c.role == role).unwrap().action);
        let (x, y) = find(Role::System(0));
        assert_eq!(
            crate::console::systems_click(x, y),
            Some(crate::console::SystemsClick::EnginesOn)
        );
        let (x, y) = find(Role::System(2));
        assert_eq!(
            crate::console::systems_click(x, y),
            Some(crate::console::SystemsClick::Autopilot)
        );
        let (x, y) = find(Role::System(4));
        assert_eq!(
            crate::console::click(x, y),
            Some(crate::console::Click::Hyperspace)
        );
        // Targeting is the F5 page's own action: the console's lower lamp is the autopilot.
        assert_eq!(
            all.iter()
                .find(|c| c.role == Role::System(3))
                .unwrap()
                .action,
            Some(Pick::Ship(TARGET_ACTION))
        );
        let (x, y) = find(Role::Time(0));
        assert_eq!(
            crate::console::click(x, y),
            Some(crate::console::Click::Pause)
        );
        let (x, y) = find(Role::Time(1));
        assert_eq!(
            crate::console::click(x, y),
            Some(crate::console::Click::Acceleration(0))
        );
        let (x, y) = find(Role::Time(5));
        assert_eq!(
            crate::console::click(x, y),
            Some(crate::console::Click::Acceleration(4))
        );
    }

    #[test]
    fn a_click_on_a_key_picks_its_button_and_the_view_stays_the_view() {
        let console = flight_console();
        for rect in [
            full(),
            Rect {
                height: 800,
                ..full()
            },
            Rect {
                width: 960,
                height: 720,
                ..full()
            },
        ] {
            assert_eq!(pick(&console, Extra::default(), rect, 160, 40), Pick::View);
            let first = controls(&console, Extra::default())[0].clone();
            let (lx, ly) = logical_in(rect, &first);
            assert_eq!(
                pick(&console, Extra::default(), rect, lx, ly),
                Pick::Action { point: (68, 181) },
                "{rect:?}"
            );
        }
    }

    #[test]
    fn the_scanner_and_clock_are_readouts() {
        let console = flight_console();
        for (x, y) in [(160, 191), (218, 193), (225, 193)] {
            assert_eq!(pick(&console, Extra::default(), full(), x, y), Pick::Dead,);
        }
    }

    #[test]
    fn contextual_icons_send_the_current_pages_actions() {
        use crate::{map_keys, station};

        let clicked = |console: &Console, extra, glyph| {
            let control = controls(console, extra)
                .into_iter()
                .find(|control| control.role == Role::Key(glyph))
                .unwrap();
            let (x, y) = logical_of(&control);
            let hit = pick(console, extra, full(), x, y);
            assert_eq!(hit, control.action.unwrap());
            point(Some(hit))
        };

        let mut map = flight_console();
        map.apply_map(&Default::default());
        for (offset, glyph) in MAP_GLYPHS.enumerate() {
            if offset == 3 {
                assert!(!controls(&map, Extra::default())
                    .iter()
                    .any(|c| c.role == Role::Key(glyph)));
                continue;
            }
            let (x, y) = clicked(&map, Extra::default(), glyph);
            assert_eq!(
                crate::console::click(x, y).and_then(map_keys::click),
                map_keys::action(5 + offset as u8)
            );
        }

        let mut status = flight_console();
        status.apply_status(3, &[true; 7]);
        for (offset, glyph) in STATUS_GLYPHS.enumerate() {
            let (x, y) = clicked(&status, Extra::default(), glyph);
            assert_eq!((x, y), SLOT_POINTS[5 + offset]);
        }

        let mut dock = Console::new();
        dock.apply_station(&Default::default());
        for (screen, icons) in [
            (station::Screen::Services, SERVICES_GLYPHS),
            (station::Screen::Shipyard, SHIPYARD_GLYPHS),
        ] {
            let extra = Extra {
                station: Some(screen),
                ..Default::default()
            };
            for (row, glyph) in icons.enumerate() {
                let (x, y) = clicked(&dock, extra, glyph);
                assert_eq!(
                    station::click_with_heights(screen, 0, 4, None, None, x, y),
                    Some(station::Hot::Row(row))
                );
            }
        }
        let screen = station::Screen::Repairs;
        let extra = Extra {
            station: Some(screen),
            ..Default::default()
        };
        let (x, y) = clicked(&dock, extra, BACK_GLYPH);
        assert_eq!(
            station::click_with_heights(screen, 0, 0, None, None, x, y),
            Some(station::Hot::Back)
        );
    }

    #[test]
    fn hyper_stays_engaged_during_charge_and_transit() {
        assert_eq!(Hyper::from_flight(true, false, false), Hyper::Ready);
        assert_eq!(Hyper::from_flight(true, true, false), Hyper::Engaged);
        assert_eq!(Hyper::from_flight(false, false, true), Hyper::Engaged);
        assert_eq!(Hyper::from_flight(false, false, false), Hyper::Standby);

        let mut console = flight_console();
        console.hide(0x45);
        let hyper_action = |hyper| {
            controls(
                &console,
                Extra {
                    hyper,
                    ..Default::default()
                },
            )
            .into_iter()
            .find(|c| c.role == Role::System(4))
            .unwrap()
            .action
        };
        assert!(hyper_action(Hyper::Standby).is_none());
        for state in [Hyper::Ready, Hyper::Engaged] {
            let (x, y) = point(hyper_action(state));
            assert_eq!(
                crate::console::click(x, y),
                Some(crate::console::Click::Hyperspace)
            );
        }
    }

    #[test]
    fn the_bay_sends_the_original_equipment_pages_actions() {
        let console = flight_console();
        let extra = Extra::of(&dashboard(console.clone(), None));
        assert_eq!(extra.pylons, [2, 2, 3, 0, 0, 0, 0, 0, 0, 0]);
        // E.C.M., the energy bomb and the cameras are fitted in the test ship.
        assert_eq!(extra.tools, 0b01011);
        let all = controls(&console, extra);
        let clicked = |role: Role| {
            let control = all.iter().find(|c| c.role == role).unwrap();
            let (lx, ly) = logical_of(control);
            pick(&console, extra, full(), lx, ly)
        };
        for pylon in 0..3 {
            let Pick::Ship(action) = clicked(Role::Pylon(pylon)) else {
                panic!("pylon {pylon} did not pick");
            };
            assert_eq!(crate::combat::f5_pylon(action), Some(pylon + 1));
        }
        assert!(!all.iter().any(|c| c.role == Role::Pylon(3)));
        assert_eq!(clicked(Role::Tool(0)), Pick::Ship(0x65));
        assert_eq!(clicked(Role::Tool(1)), Pick::Ship(0x62));
        assert_eq!(clicked(Role::Tool(3)), Pick::Ship(0x64));
        assert!(!all.iter().any(|c| c.role == Role::Tool(4)), "no chaff");
    }

    #[test]
    fn the_lever_is_taken_hold_of_and_reads_up_and_down() {
        let console = flight_console();
        let all = controls(&console, Extra::default());
        let lever = all.iter().find(|c| c.role == Role::Lever).unwrap();
        let (lx, ly) = logical_of(lever);
        assert_eq!(
            pick(&console, Extra::default(), full(), lx, ly),
            Pick::Lever
        );
        let ly = ly as f32 + 0.5;
        assert!(lever_at(full(), ly).abs() < 0.2);
        assert!(lever_at(full(), ly - 7.0) > 0.8);
        assert!(lever_at(full(), ly + 7.0) < -0.8);
        // A quarter of a row moves it: the drag has no steps.
        assert!(lever_at(full(), ly - 0.25) > lever_at(full(), ly));
        // Dragged right off the top or bottom, or out of the window, it stays at its stop.
        assert_eq!(lever_at(full(), 0.0), 1.0);
        assert_eq!(lever_at(full(), 199.0), -1.0);
        assert_eq!(lever_at(full(), -40.0), 1.0);
        assert_eq!(lever_at(full(), 260.0), -1.0);
    }

    #[test]
    fn each_view_lights_its_own_key() {
        use crate::camera::ViewMode;
        for (view, slot) in [
            (ViewMode::Front, 5),
            (ViewMode::Rear, 6),
            (ViewMode::External, 8),
        ] {
            let mut console = Console::new();
            console.apply_flight(view, &Default::default(), &Default::default());
            let lit: Vec<Role> = controls(&console, Extra::default())
                .into_iter()
                .filter(|c| c.lit && matches!(c.role, Role::Key(_)))
                .map(|c| c.role)
                .collect();
            // The flight-screen eye stays lit, as the original's F1 button does.
            assert_eq!(lit, [Role::Key(0), Role::Key(slot)], "{view:?}");
        }
    }

    #[test]
    fn the_system_buttons_read_the_originals_ship_lamps() {
        use crate::console::ShipSystems;
        let state = |systems: ShipSystems| {
            let mut console = Console::new();
            console.apply_flight(
                crate::camera::ViewMode::Front,
                &Default::default(),
                &systems,
            );
            [0, 1, 2].map(|i| system_state(&console, i))
        };
        // Free flight, engines on, wheels raised, no autopilot.
        assert_eq!(
            state(ShipSystems {
                e9: 2,
                ..Default::default()
            }),
            [Some("online"), None, None]
        );
        // Engines off, wheels down, autopilot fitted and flying.
        assert_eq!(
            state(ShipSystems {
                e9: 1,
                ec: 1,
                general: 1 << 21,
                ..Default::default()
            }),
            [None, Some("wheels down"), Some("engaged")]
        );
    }

    #[test]
    fn keys_do_not_overlap_each_other() {
        let console = flight_console();
        let keys: Vec<_> = controls(&console, Extra::default())
            .into_iter()
            .filter(|c| matches!(c.role, Role::Key(_)))
            .collect();
        for (i, a) in keys.iter().enumerate() {
            for b in &keys[i + 1..] {
                let d = (a.centre.0 - b.centre.0).hypot(a.centre.1 - b.centre.1);
                assert!(
                    d + 0.01 >= a.half.0 + b.half.0,
                    "{:?} and {:?} are {d} apart",
                    a.role,
                    b.role
                );
            }
        }
    }

    #[test]
    fn range_text_groups_digits() {
        assert_eq!(format_range(640.0), "640 m");
        assert_eq!(format_range(21_900.0), "21.9 km");
        assert_eq!(format_range(1_234_567.0), "1 235 km");
    }

    #[test]
    fn the_console_draws_over_the_bottom_and_leaves_the_view_alone() {
        let rect = Rect {
            x: 0,
            y: 0,
            width: 640,
            height: 480,
        };
        let dashboard = dashboard(flight_console(), Some(sample()));
        let mut target = vec![0x123456u32; 640 * 480];
        let cache = RefCell::new(None);
        draw(
            &cache,
            &mut target,
            640,
            rect,
            &dashboard,
            false,
            Live::default(),
            &Art::default(),
        );
        // The centre of the view is untouched.
        assert_eq!(target[100 * 640 + 320], 0x123456);
        // The bottom row is console.
        assert_ne!(target[478 * 640 + 320], 0x123456);
        // Drawing again, and on a window with no data, does not fail.
        draw(
            &cache,
            &mut target,
            640,
            rect,
            &dashboard,
            true,
            Live {
                seconds: 4.0,
                lever: 1.0,
            },
            &Art::default(),
        );
        let bare = self::dashboard(flight_console(), None);
        draw(
            &cache,
            &mut target,
            640,
            rect,
            &bare,
            false,
            Live::default(),
            &Art::default(),
        );
    }

    #[test]
    fn repainted_pictures_replace_the_consoles_own_and_come_out_the_same_unchanged() {
        let rect = full();
        let dashboard = dashboard(flight_console(), Some(sample()));
        let shot = |art: &Art| {
            let mut target = vec![0x123456u32; rect.width * rect.height];
            draw(
                &RefCell::new(None),
                &mut target,
                rect.width,
                rect,
                &dashboard,
                false,
                Live::default(),
                art,
            );
            target
        };
        let own = shot(&Art::default());
        // The exported pictures, untouched, give back all but the same screen.
        let mut exported = Art::default();
        for (name, width, height, rgba) in editable() {
            let image = Some(crate::editable_art::Image {
                width,
                height,
                rgba,
            });
            if let Some(at) = CONSOLE_FILES.iter().position(|file| *file == name) {
                exported.console[at] = image;
            } else {
                let at = (0..crate::glass_icons::COUNT)
                    .position(|index| key_file(index) == name)
                    .unwrap();
                exported.keys[at] = image;
            }
        }
        let again = shot(&exported);
        let apart: u64 = own
            .iter()
            .zip(&again)
            .map(|(a, b)| {
                (0..3)
                    .map(|c| u64::from(((a >> (8 * c)) & 255).abs_diff((b >> (8 * c)) & 255)))
                    .sum::<u64>()
            })
            .sum();
        let mean = apart as f64 / (own.len() * 3) as f64;
        assert!(mean < 1.0, "{mean}");
        // A console of the owner's own shows where the game's was.
        let mut painted = Art::default();
        painted.console[0] = Some(crate::editable_art::Image {
            width: 1,
            height: 1,
            rgba: vec![255, 0, 255, 255],
        });
        let shown = shot(&painted);
        assert_eq!(shown[(rect.height - 1) * rect.width + 2], 0xff00ff);
        assert_ne!(own[(rect.height - 1) * rect.width + 2], 0xff00ff);
    }

    #[test]
    fn docked_the_bay_shows_a_warning_symbol() {
        let rect = full();
        let amber = |docked: bool| {
            let mut board = dashboard(flight_console(), Some(sample()));
            board.docked = docked;
            let mut target = vec![0x123456u32; rect.width * rect.height];
            draw(
                &RefCell::new(None),
                &mut target,
                rect.width,
                rect,
                &board,
                false,
                Live::default(),
                &Art::default(),
            );
            let mut count = 0;
            for y in 0..rect.height {
                for x in 60..115 {
                    let [_, r, g, b] = target[y * rect.width + x].to_be_bytes();
                    count += usize::from(r > 220 && (150..215).contains(&g) && b < 120);
                }
            }
            count
        };
        let (flying, berthed) = (amber(false), amber(true));
        assert!(berthed > flying + 150, "{flying} {berthed}");
    }

    #[test]
    fn a_wide_frame_still_gets_the_whole_console_at_its_bottom() {
        // Square pixels make a 16:10 frame, shorter than the 4:3 the console was designed for.
        let rect = Rect {
            x: 0,
            y: 0,
            width: 1280,
            height: 800,
        };
        assert_eq!(console_top(full()), CON);
        assert!(console_top(rect) < CON);
        let dashboard = dashboard(flight_console(), Some(sample()));
        let mut target = vec![0x123456u32; 1280 * 800];
        let cache = RefCell::new(None);
        draw(
            &cache,
            &mut target,
            1280,
            rect,
            &dashboard,
            false,
            Live::default(),
            &Art::default(),
        );
        // The console starts about a quarter of the way up from the bottom, not in the last rows.
        let row = |y: usize| &target[y * 1280..(y + 1) * 1280];
        assert!(row(700).iter().all(|&p| p != 0x123456));
        assert!(row(560)[..900].iter().all(|&p| p == 0x123456));
        assert!(row(560)[912..1252].iter().any(|&p| p != 0x123456));
        // Flight readouts stay in the top corners when the console moves up.
        assert!((15..32).any(|y| row(y)[24..150].iter().any(|&p| p & 0xff > 180)));
        assert!((15..32).any(|y| row(y)[1180..1256].iter().any(|&p| (p >> 8) & 0xff > 180)));
        // The time is in the former range pod, with a date line below it.
        let bright = |y: usize| row(y)[848..948].iter().any(|&p| (p >> 16) & 0xff > 180);
        assert!((692..708).any(bright));
        assert!((725..736).any(bright));
        // The radar's well sits in the console, as it does in a 4:3 frame.
        let (_, ly) = logical_in(rect, &controls(&flight_console(), Extra::default())[0]);
        assert!(ly > 150, "keys are on the lower fifth: {ly}");
    }

    #[test]
    fn shell_reaches_the_window_edges_without_moving_the_hud() {
        let local = Rect {
            height: 720,
            ..full()
        };
        let rect = Rect { x: 200, ..local };
        let width = rect.width + 2 * rect.x;
        let mut window = vec![0; width * rect.height];
        let mut viewport = vec![0; local.width * local.height];
        let board = dashboard(flight_console(), Some(sample()));
        let cache = RefCell::new(None);
        let art = Art::default();
        for (target, stride, frame) in [
            (&mut window, width, rect),
            (&mut viewport, local.width, local),
        ] {
            draw(
                &cache,
                target,
                stride,
                frame,
                &board,
                true,
                Live::default(),
                &art,
            );
        }
        for (wide, local) in window
            .chunks_exact(width)
            .zip(viewport.chunks_exact(rect.width))
        {
            assert_eq!(&wide[rect.x..rect.x + rect.width], local);
        }
        for y in [rect.height - 150, rect.height - 1] {
            let row = &window[y * width..(y + 1) * width];
            assert_eq!(row[0], row[rect.x]);
            assert_eq!(row[width - 1], row[rect.x + rect.width - 1]);
            assert_eq!(row[0] >> 24, 255);
            assert_eq!(row[width - 1] >> 24, 255);
        }
        let above = (rect.height - 200) * width;
        assert_eq!(window[above], 0);
        assert_eq!(window[above + width - 1], 0);
    }

    /// `FFE_SHOT_DIR=C:/some/dir cargo test -p ffe-rs glass_picture -- --ignored` writes the
    /// dashboard over a sky-and-planet backdrop, for a look.
    #[test]
    #[ignore = "writes a picture for a person to look at"]
    fn glass_picture() {
        let Some(dir) = std::env::var_os("FFE_SHOT_DIR") else {
            return;
        };
        let height: usize = std::env::var("FFE_SHOT_H")
            .ok()
            .and_then(|h| h.parse().ok())
            .unwrap_or(960);
        let width = 1280usize;
        let rect = Rect { height, ..full() };
        let art = std::env::var_os("FFE_DASH_ART").map_or_else(Art::default, |path| {
            Art::load(&[&crate::art_source::ArtSource::Folder(path.into())])
        });
        let mut console = flight_console();
        console.set_image(0x28, 1);
        let mut data = sample();
        data.hyper = Hyper::Ready;
        // With `FFE_GAME=<game dir>` the wireframes are the real models'.
        let models = std::env::var_os("FFE_GAME").map(|game| {
            let bytes = ffe_tools::cache::build_bytes(std::path::Path::new(&game)).unwrap();
            let cache = ffe_content::read(&bytes).unwrap();
            crate::model_viewer::ModelViewer::new(&cache).unwrap()
        });
        let wire = |model| {
            models
                .as_ref()
                .and_then(|scene| crate::glass_wire::from_model(scene, model))
                .map(Arc::new)
        };
        if let Some(own) = wire(crate::navigation::NEW_GAME_SHIP) {
            data.own = Some(own);
        }
        let mut shots: Vec<(&str, Dashboard, Live)> = Vec::new();
        shots.push((
            "glass",
            dashboard(console.clone(), Some(data.clone())),
            Live {
                seconds: 1.3,
                lever: 0.0,
            },
        ));
        if let Some(t) = data.target.as_mut() {
            t.kind = Kind::Station;
            t.name = "Wicca Town".to_owned();
            t.class = "Station".to_owned();
            t.hull = None;
            if let Some(station) = wire(77) {
                t.wire = Some(station);
            }
        }
        let mut berthed = dashboard(console.clone(), Some(data.clone()));
        berthed.docked = true;
        berthed.glass.as_mut().unwrap().hyper = Hyper::Standby;
        let mut landed = berthed.clone();
        landed.console.show(0x47);
        shots.push(("glass_landed", landed, Live::default()));
        berthed.console.apply_station(&Default::default());
        berthed.glass.as_mut().unwrap().station = Some(crate::station::Screen::Services);
        shots.push((
            "glass_docked",
            berthed.clone(),
            Live {
                seconds: 0.6,
                lever: 0.0,
            },
        ));
        use crate::station::{DockRow, DockView, Screen};
        let stock = [
            ("Water", "$5.2", "40t", "2t"),
            ("Liquid Oxygen", "$8.1", "21t", "-"),
            ("Grain", "$14.9", "18t", "-"),
            ("Fruit and Vegetables", "$19.4", "26t", "1t"),
            ("Animal Meat", "$36.2", "8t", "-"),
            ("Alloys", "$89.3", "22t", "-"),
            ("Machinery", "$128.1", "14t", "-"),
            ("Medical Supplies", "$213.7", "4t", "-"),
            ("Textiles", "$33.1", "16t", "-"),
            ("Computers", "$141.5", "7t", "-"),
            ("Narcotics", "$240.0", "0t", "-"),
            ("Minerals", "$11.6", "54t", "-"),
            ("Precious Metals", "$650.4", "3t", "-"),
        ];
        let mut station_shot = |name, board: bulletin::Board| {
            let mut dash = berthed.clone();
            let data = dash.glass.as_mut().unwrap();
            data.station = Some(board.view.screen);
            data.bulletin = Some(board);
            shots.push((name, dash, Live::default()));
        };
        station_shot(
            "glass_phone_market",
            bulletin::Board {
                view: DockView {
                    screen: Screen::Market,
                    rows: stock
                        .map(|(name, price, stock, cargo)| DockRow {
                            main: name.into(),
                            columns: vec![
                                (crate::station::MARKET_PRICE_X, price.into(), 0x7d),
                                (crate::station::MARKET_STOCK_X, stock.into(), 0x7d),
                                (crate::station::MARKET_CARGO_X, cargo.into(), 0x2b),
                            ],
                            ..Default::default()
                        })
                        .into(),
                    total: 24,
                    status: crate::station::Status {
                        cash: 18300,
                        cargo_used: 3,
                        cargo_capacity: 10,
                        ..Default::default()
                    },
                    ..Default::default()
                },
                port: "Mars High".into(),
                ..Default::default()
            },
        );
        station_shot("glass_phone_preview", bulletin::Board {
            view: DockView {
                screen: Screen::Ships,
                rows: vec![DockRow { main: "Eagle Long Range Fighter".into(), ..Default::default() }],
                total: 1,
                ..Default::default()
            },
            port: "Mars High".into(),
            preview: Some(bulletin::Preview {
                wire: Some(Arc::new(dart())),
                spin: 60_000,
                specifications: "Mass (fully laden)  28t\nInternal Capacity (no drive)  23t\nGun Mountings  2\nCrew  1\nMain Thruster Acceleration  25 Earth g\nDrive Fitted  Class 1 Hyperdrive\nHyperspace Ranges\nClass 1  10.71 ly".into(),
            }),
            ..Default::default()
        });
        station_shot("glass_phone_journal", bulletin::Board {
            view: DockView {
                screen: Screen::Journal,
                title: "Frontier Gazette".into(),
                ..Default::default()
            },
            port: "Mars High".into(),
            issue: Some(bulletin::Issue {
                text: "RESEARCH STATION OPENS\n\nToday the first research crews arrived at the new outpost. The station is expected to accept civilian traffic next month.\n\nThe transport office has invited operators to register for the first supply runs.".into(),
                earlier: true,
                more: true,
            }),
            ..Default::default()
        });
        for (file, screen, title, transmission, rows) in [
            ("glass_bulletin", Screen::Bulletin, "", "", [
                "Urgent delivery of medical supplies to Vega Outpost",
                "Passenger transport to the Alder II Observatory",
                "Wanted: refined metals. Good prices paid.",
                "Contact the Federal military recruitment office",
            ]),
            ("glass_bulletin_reply", Screen::Reply, "", "We require passage to Vega Outpost for four people. We will pay 2,400 credits on arrival.", [
                "How many passengers are there?",
                "What is the destination?",
                "Can you pay more than that?",
                "I agree to your terms.",
            ]),
            ("glass_bulletin_military", Screen::Military, "", "", [
                "Deliver a dispatch to the liaison officer at Mars High",
                "Courier needed for an urgent intelligence delivery",
                "Federal Navy personnel transport to Vega Outpost",
                "Collect a package at the orbital station",
            ]),
            ("glass_bulletin_briefing", Screen::Briefing, "Military Missions", "Deliver this dispatch to our liaison officer at Mars High. You have until the end of the week. Payment will be made on delivery.", [
                "When must I deliver the dispatch?",
                "Can I have payment in advance?",
                "I accept the assignment.",
                "I am not interested.",
            ]),
            ("glass_bulletin_script", Screen::Script, "Video Link", "Thank you for getting in touch. We have new information about the missing courier.\n\nThe last sighting was at Vega Outpost.", [
                "What do you know about the courier?",
                "Who reported the sighting?",
                "Can you send me the details?",
                "Hang up.",
            ]),
        ] {
            let mut dash = berthed.clone();
            let data = dash.glass.as_mut().unwrap();
            data.station = Some(screen);
            data.bulletin = Some(bulletin::Board {
                view: DockView {
                    screen,
                    title: title.into(),
                    rows: rows.map(|text| DockRow { main: text.into(), ..Default::default() }).into(),
                    total: if screen == Screen::Bulletin { 11 } else { rows.len() },
                    ..Default::default()
                },
                port: "Mars High".into(),
                transmission: transmission.into(),
                ..Default::default()
            });
            shots.push((file, dash, Live::default()));
        }
        shots.push((
            "glass_station",
            dashboard(console.clone(), Some(data.clone())),
            Live {
                seconds: 2.1,
                lever: 0.8,
            },
        ));
        // The two view lists projected in the shared style.
        let ships = crate::glass_dash::projection::Panel {
            title: "Local Ships".into(),
            subtitle: "4 in range".into(),
            rows: vec![
                crate::glass_dash::projection::Row {
                    label: "Moray Starboat 3".into(),
                    detail: "A17-3".into(),
                    value: "12.4km".into(),
                    tone: crate::glass_dash::projection::Tone::Friendly,
                    ..Default::default()
                },
                crate::glass_dash::projection::Row {
                    label: "Cobra Mk III".into(),
                    detail: "K92-1".into(),
                    value: "8.1km".into(),
                    tone: crate::glass_dash::projection::Tone::Hostile,
                    selected: true,
                    ..Default::default()
                },
                crate::glass_dash::projection::Row {
                    label: "Viper".into(),
                    detail: "P04-7".into(),
                    value: "21.0km".into(),
                    tone: crate::glass_dash::projection::Tone::Police,
                    ..Default::default()
                },
                crate::glass_dash::projection::Row {
                    label: "Transporter".into(),
                    detail: "T31-9".into(),
                    value: "34.6km".into(),
                    tone: crate::glass_dash::projection::Tone::Paper,
                    ..Default::default()
                },
            ],
            footer: "Click a ship to target it".into(),
            ..Default::default()
        };
        let places = crate::glass_dash::projection::Panel {
            title: "SOL".into(),
            subtitle: "Navigation computer".into(),
            rows: [
                "London",
                "Sirocco Station",
                "Mars High",
                "Vega Outpost",
                "Tokyo",
                "Gateway",
            ]
            .iter()
            .enumerate()
            .map(|(index, name)| crate::glass_dash::projection::Row {
                label: (*name).into(),
                tone: if index == 1 {
                    crate::glass_dash::projection::Tone::Focus
                } else {
                    crate::glass_dash::projection::Tone::Paper
                },
                selected: index == 1,
                ..Default::default()
            })
            .collect(),
            footer: "Click a place to engage the autopilot".into(),
            ..Default::default()
        };
        for (name, panel) in [("glass_ships", ships), ("glass_places", places)] {
            let mut dash = dashboard(console.clone(), Some(data.clone()));
            dash.glass.as_mut().unwrap().ships = (name == "glass_ships").then(|| panel.clone());
            dash.glass.as_mut().unwrap().places = (name == "glass_places").then_some(panel);
            shots.push((name, dash, Live::default()));
        }
        let mut map = dashboard(console.clone(), Some(data.clone()));
        map.console.apply_map(&Default::default());
        shots.push(("glass_map", map, Live::default()));
        let mut status = dashboard(console.clone(), Some(data.clone()));
        status.console.apply_status(3, &[true; 7]);
        shots.push(("glass_status", status, Live::default()));
        if let Some(t) = data.target.as_mut() {
            t.kind = Kind::Planet;
            t.name = "Mars".to_owned();
            t.class = "Planet".to_owned();
            t.wire = None;
        }
        let mut npc = dashboard(console, Some(data));
        npc.glass.as_mut().unwrap().hyper = Hyper::Engaged;
        npc.npc_button = true;
        npc.npc_list_open = true;
        shots.push((
            "glass_planet",
            npc,
            Live {
                seconds: 3.0,
                lever: 0.0,
            },
        ));
        for (name, dashboard, live) in shots {
            let mut target = vec![0u32; width * height];
            for y in 0..height {
                for x in 0..width {
                    let sky = 0x02040a + ((y * 24 / height) as u32) * 0x000102;
                    let dx = x as f32 - 900.0;
                    let dy = y as f32 - 1300.0;
                    target[y * width + x] = if dx * dx + dy * dy < 650.0 * 650.0 {
                        0x2a6aa8
                    } else {
                        sky
                    };
                }
            }
            let cache = RefCell::new(None);
            draw(
                &cache,
                &mut target,
                width,
                rect,
                &dashboard,
                false,
                live,
                &art,
            );
            let mut bytes = Vec::with_capacity(width * height * 3);
            for p in &target {
                bytes.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, *p as u8]);
            }
            let path = std::path::Path::new(&dir).join(format!("{name}.png"));
            let mut encoder = png::Encoder::new(
                std::fs::File::create(path).unwrap(),
                width as u32,
                height as u32,
            );
            encoder.set_color(png::ColorType::Rgb);
            encoder.set_depth(png::BitDepth::Eight);
            encoder
                .write_header()
                .unwrap()
                .write_image_data(&bytes)
                .unwrap();
        }
    }
}
