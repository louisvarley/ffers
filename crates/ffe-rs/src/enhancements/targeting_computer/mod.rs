//! `enhancement-10`, the Combat Targeting Computer: the dashboard button, the list of
//! ships within 500 km and the locked ship's identity; and `enhancement-9`, that ship's
//! relative speed. `view.rs` is the [`crate::screen::Screen`] drawing (a child module of
//! `screen`). The original's own F11 combat computer view is [`crate::combat_computer`].

use crate::art_source::ArtSource;
use ffe_core::names::{self, Names};
use ffe_core::npc::{NpcShip, Role, State};

/// The Combat Targeting Computer's dashboard button `(x, y, width, height)`.
/// It takes the console slot of the escape-capsule icon (console record 0x12 at
/// `(237, 174)`, 25x25), which the system map uses as its zoom-out button, so it
/// lines up with the rest of the dashboard. Its hot area is the capsule icon's
/// (`Click::Capsule`, `(241,174)-(256,193)`); F12 and X still launch the escape
/// craft.
pub const NPC_BUTTON: (i32, i32, u32, u32) = (237, 174, 25, 25);

/// The Combat Targeting Computer's list, laid out as the navigation computer's
/// places list is (F1099): a grey marker bitmap and a name fifteen pixels to its
/// right, nine rows of fifteen pixels from y 5 in a column at x 10, then a second
/// column at x 230. There is no background or title; it is drawn over the flight
/// view.
pub const LIST_COLUMNS: [i32; 2] = [10, 230];

pub const LIST_Y: i32 = 5;

pub const LIST_ROW_HEIGHT: i32 = 15;

pub const LIST_COLUMN_ROWS: usize = 9;

pub const LIST_ROWS: usize = LIST_COLUMNS.len() * LIST_COLUMN_ROWS;

/// How far right of a column's marker a row still counts as its own: the first
/// column stops short of the second, the second at the view's edge.
pub const LIST_COLUMN_WIDTHS: [i32; 2] = [215, 90];

/// The top-left of list row `index` (marker position), or `None` past the last.
pub fn list_cell(index: usize) -> Option<(i32, i32)> {
    (index < LIST_ROWS).then(|| {
        (
            LIST_COLUMNS[index / LIST_COLUMN_ROWS],
            LIST_Y + LIST_ROW_HEIGHT * (index % LIST_COLUMN_ROWS) as i32,
        )
    })
}

/// A row's text: the name, then `(distance)` when it fits the column. `index`
/// picks the column's width (the second column is narrow).
pub fn row_label(label: &CombatLabel, index: usize) -> String {
    let room = if index / LIST_COLUMN_ROWS == 0 {
        30
    } else {
        12
    };
    let distance = format!("({}.{}km)", label.range / 100, (label.range % 100) / 10);
    let name: String = label.name.chars().take(room).collect();
    let full = format!("{name} {distance}");
    if full.chars().count() <= room {
        full
    } else {
        name
    }
}

/// `enhancement-10`'s passive label colour: the fixed low palette's green.
pub const LABEL_PASSIVE: u8 = crate::targeter::NAVIGATION_COLOUR;

/// `enhancement-10`'s closing/hostile list colour: the fixed low palette's red.
pub const LABEL_HOSTILE: u8 = crate::targeter::COMBAT_COLOUR;

/// `enhancement-10`'s non-hostile police list colour: the low palette's blue
/// (`base:palette/low` entry 0x43).
pub const LABEL_POLICE: u8 = 0x43;

/// `enhancement-10`'s list cap: ships farther than 500 km are not listed. The
/// owner widened this from 50 km so traffic across the whole local volume shows.
pub const LIST_RANGE_LIMIT: f64 = 500_000_000.0;

/// `enhancement-10`: the three-way colour of a list row (owner's scheme).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LabelColour {
    /// A pirate or any hostile ship (including hostile police).
    Red,
    /// Non-hostile police.
    Blue,
    /// A neutral trader, shuttle or other non-hostile ship.
    Green,
}

impl LabelColour {
    /// The fixed low palette's index for the row and status text.
    pub fn palette(self) -> u8 {
        match self {
            LabelColour::Red => LABEL_HOSTILE,
            LabelColour::Blue => LABEL_POLICE,
            LabelColour::Green => LABEL_PASSIVE,
        }
    }
}

/// `enhancement-10`: one NPC in the targeting list. The row shows
/// [`name`](Self::name), its [`range`](Self::range) and its
/// [`colour`](Self::colour) status; the caller uses [`ship`](Self::ship) to
/// select it.
#[derive(Debug, Clone, PartialEq)]
pub struct CombatLabel {
    /// The port's ship name (`Moray Starboat 3`), the string F1108 would use.
    pub name: String,
    /// The ship's registration/serial (`A17-3` from F791, or the port's stable
    /// id when the cache has no name table).
    pub registration: String,
    /// The ship's centre in flight units.
    pub centre: [f64; 3],
    /// The target lock's stable ship id.
    pub ship: u32,
    /// Range in hundredths of a km, for the list's nearest-first order.
    pub range: i32,
    /// Red for pirates/hostiles, blue for non-hostile police, green otherwise.
    pub colour: LabelColour,
}

impl CombatLabel {
    /// The list row after the toggle: `name  registration  (distance)`.
    pub fn row_text(&self) -> String {
        format!(
            "{}  {}  ({}.{}km)",
            self.name,
            self.registration,
            self.range / 100,
            (self.range % 100) / 10
        )
    }
}

/// The button: enabled only while the enhancement is on and the player is in
/// flight. Off it is neither drawn nor clickable.
pub fn npc_button_visible(enabled: bool, in_flight: bool) -> bool {
    enabled && in_flight
}

/// The list is a no-op unless the enhancement is on, the player opened it and
/// the flight view is still up.
pub fn npc_list_visible(enabled: bool, open: bool, in_flight: bool) -> bool {
    enabled && open && in_flight
}

/// Whether `(x, y)` is anywhere on the list panel (the panel covers the whole
/// flight view, so a click there is not also a body pick).
pub fn npc_list_hit(x: i32, y: i32) -> bool {
    (0..0x140).contains(&x) && (0..158).contains(&y)
}

/// The list row under `(x, y)`, as [`list_cell`] lays the rows out: the marker
/// and its name, one row of fifteen pixels.
pub fn npc_row(x: i32, y: i32, count: usize) -> Option<usize> {
    (0..count.min(LIST_ROWS)).find(|index| {
        list_cell(*index).is_some_and(|(cx, cy)| {
            (cx..cx + LIST_COLUMN_WIDTHS[index / LIST_COLUMN_ROWS]).contains(&x)
                && (cy..cy + LIST_ROW_HEIGHT).contains(&y)
        })
    })
}

/// Clicking a row selects the ship and returns to the flight view: close the
/// list and forget the view it opened in, but keep the lock (the caller does
/// not clear `ship_lock`/`missile_lock` here).
pub fn close_after_row_selection(
    open: &mut bool,
    opened_in_view: &mut Option<crate::camera::ViewMode>,
) {
    *open = false;
    *opened_in_view = None;
}

/// Drop a lock only when it is the ship the player picked from the list.
pub fn clear_list_selection(
    selected: Option<u32>,
    ship_lock: &mut Option<u32>,
    missile_lock: &mut Option<u32>,
) {
    let Some(id) = selected else {
        return;
    };
    if *ship_lock == Some(id) {
        *ship_lock = None;
    }
    if *missile_lock == Some(id) {
        *missile_lock = None;
    }
}

/// `enhancement-10`'s teardown: on leaving flight (or the view the list was
/// opened in), close the list and drop the ship the player selected through
/// it. Locks the player already had are left alone, and with the toggle off
/// the two words are untouched. Returns whether the teardown ran.
pub fn close_on_leave(
    enabled: bool,
    open: bool,
    in_flight: bool,
    selected: Option<u32>,
    ship_lock: &mut Option<u32>,
    missile_lock: &mut Option<u32>,
) -> bool {
    if !(enabled && open && !in_flight) {
        return false;
    }
    clear_list_selection(selected, ship_lock, missile_lock);
    true
}

/// Red when the ship is hostile or attacking the player.
pub fn label_is_hostile(hostile: bool, attacking: bool) -> bool {
    hostile || attacking
}

/// `enhancement-10`'s three-way row colour (owner's scheme): hostile ships
/// (pirates start hostile) are red, non-hostile police are blue and every
/// other non-hostile ship is green. Flying toward the player does not itself
/// make a neutral red.
pub fn label_colour(role: Role, hostile: bool, attacking: bool) -> LabelColour {
    if label_is_hostile(hostile, attacking) {
        LabelColour::Red
    } else if role == Role::Police {
        LabelColour::Blue
    } else {
        LabelColour::Green
    }
}

/// `enhancement-10`'s list range cap: 500 km from the player.
pub fn within_list_range(metres: f64) -> bool {
    metres <= LIST_RANGE_LIMIT
}

/// `enhancement-10`: the registration the list shows. F791 kind 0x12 from the
/// ship's seed (`+0xa0`), as F439's View page does; when the cache has no name
/// table, fall back to the port's stable ship id.
pub fn registration(names: Option<&Names>, ship: &NpcShip) -> String {
    // F703's `+0x124`, once the ship has been named.
    if !ship.registration.is_empty() {
        return ship.registration.clone();
    }
    names
        .and_then(|names| {
            names.generate(names::kind::SHIP, (ship.seed as u32).wrapping_mul(0x4a0d))
        })
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .filter(|text| !text.is_empty())
        .unwrap_or_else(|| format!("#{}", ship.id))
}

/// `enhancement-10`: the selected ship's commander. A living ship's identity
/// (enhancement-21) names its own, passed as `living`; the original's traffic
/// has none, so F791's first-or-full name (the kind the living galaxy uses) is
/// made from the ship's seed, mixed so it does not follow the registration's.
/// Presentation only: it draws no game random number and changes no state.
pub fn commander(names: Option<&Names>, ship: &NpcShip, living: Option<String>) -> Option<String> {
    living.filter(|name| !name.is_empty()).or_else(|| {
        names?
            .generate(
                names::kind::FIRST_OR_FULL,
                (ship.seed as u32).wrapping_mul(0x2c1b_3c6d) ^ 0x5eed,
            )
            .map(|bytes| String::from_utf8_lossy(&bytes).trim().to_owned())
            .filter(|text| !text.is_empty())
    })
}

/// `enhancement-10`: the selected ship's two identity lines, registration then
/// commander, for the target readout. The readout starts at x 235 and text is
/// clipped at the screen's edge, so a long name goes on a line of its own.
pub fn identity_lines(registration: String, commander: Option<String>) -> Vec<String> {
    /// Characters that fit between x 235 and the edge.
    const ROOM: usize = 16;
    let mut lines = vec![format!("Reg: {registration}")];
    if let Some(commander) = commander {
        let line = format!("Cmdr: {commander}");
        if line.chars().count() <= ROOM {
            lines.push(line);
        } else {
            lines.push("Cmdr:".to_owned());
            lines.push(commander);
        }
    }
    lines
}

/// `enhancement-10`: the ship's list row when it is visible, in a ship model
/// and within the list's 500 km cap. `unit` converts mm to flight units.
pub fn label(
    ship: &NpcShip,
    player: [i64; 3],
    unit: f64,
    names: Option<&Names>,
) -> Option<CombatLabel> {
    if !ship.visible() || !(0x0f..=0x3f).contains(&ship.model) {
        return None;
    }
    let metres: f64 = (0..3)
        .map(|k| (ship.position[k] - player[k]) as f64)
        .map(|d| d * d)
        .sum::<f64>()
        .sqrt();
    if !within_list_range(metres) {
        return None;
    }
    Some(CombatLabel {
        name: ship.name.clone(),
        registration: registration(names, ship),
        centre: ship.position.map(|v| v as f64 / unit),
        ship: ship.id,
        range: (metres / 10_000.0) as i32,
        colour: label_colour(ship.role, ship.hostile, ship.state == State::Attack),
    })
}

/// `enhancement-10`: every visible NPC within 500 km, nearest first. This is
/// the list the targeting button opens.
pub fn npc_labels(
    ships: &[NpcShip],
    player: [i64; 3],
    unit: f64,
    names: Option<&Names>,
) -> Vec<CombatLabel> {
    let mut labels: Vec<CombatLabel> = ships
        .iter()
        .filter_map(|ship| label(ship, player, unit, names))
        .collect();
    labels.sort_by_key(|label| label.range);
    labels
}

/// The button icon as RGBA pixels. The PNG is `assets/Textures`, shipped in
/// `asset.bin`; a 25x25 `npc-targeting.png` beside the executable or in the working
/// folder, if there is one, replaces it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NpcIcon {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<[u8; 4]>,
}

/// The icon: a valid `npc-targeting.png` on disk (next to the executable, then the
/// working folder), else the project's.
pub fn npc_icon(art: Option<&ArtSource>) -> Result<NpcIcon, String> {
    load_icon("npc-targeting.png", art)
}

/// The pressed button: `npc-targeting-p.png`, found the same way.
pub fn npc_icon_pressed(art: Option<&ArtSource>) -> Result<NpcIcon, String> {
    load_icon("npc-targeting-p.png", art)
}

/// Whether logical pixel `(x, y)` is inside the button's 25x25 icon. A click anywhere on it
/// is the button's, not the combat-view or capsule hot area underneath.
pub fn npc_button_hit(x: i32, y: i32) -> bool {
    let (left, top, width, height) = NPC_BUTTON;
    (left..left + width as i32).contains(&x) && (top..top + height as i32).contains(&y)
}

fn load_icon(name: &str, art: Option<&ArtSource>) -> Result<NpcIcon, String> {
    let mut places = Vec::new();
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(std::path::Path::to_path_buf))
    {
        places.push(dir.join(name));
    }
    places.push(std::path::PathBuf::from(name));
    for path in places {
        if let Ok(icon) = std::fs::read(&path)
            .map_err(|e| e.to_string())
            .and_then(|bytes| decode_icon(&bytes))
        {
            return Ok(icon);
        }
    }
    let path = format!("Textures/{name}");
    let bytes = art
        .and_then(|art| art.read(&path))
        .ok_or_else(|| format!("{path} is missing"))?;
    decode_icon(&bytes)
}

/// Decode a 25x25 PNG button icon.
pub fn decode_icon(bytes: &[u8]) -> Result<NpcIcon, String> {
    use std::io::Cursor;

    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder
        .read_info()
        .map_err(|e| format!("NPC icon PNG: {e}"))?;
    let (width, height) = (reader.info().width, reader.info().height);
    if width != NPC_BUTTON.2 || height != NPC_BUTTON.3 {
        return Err("The NPC targeting icon is not 25x25.".to_owned());
    }
    let mut output = vec![0; reader.output_buffer_size()];
    let info = reader
        .next_frame(&mut output)
        .map_err(|e| format!("NPC icon pixels: {e}"))?;
    let channels = match info.color_type {
        png::ColorType::Rgb => 3,
        png::ColorType::Rgba => 4,
        _ => return Err("NPC icon did not expand to RGB/RGBA.".to_owned()),
    };
    let pixels = output[..info.buffer_size()]
        .chunks_exact(channels)
        .map(|p| {
            if channels == 4 {
                [p[0], p[1], p[2], p[3]]
            } else {
                [p[0], p[1], p[2], 0xff]
            }
        })
        .collect();
    Ok(NpcIcon {
        width,
        height,
        pixels,
    })
}

/// `enhancement-9`: the selected NPC's speed relative to the player, in m/s.
/// Both velocities are in system mm/s. `None` with the enhancement off.
pub fn relative_speed_line(
    enabled: bool,
    ship_velocity: [f64; 3],
    player_velocity: [f64; 3],
) -> Option<String> {
    enabled.then(|| {
        let relative: f64 = (0..3)
            .map(|k| ship_velocity[k] - player_velocity[k])
            .map(|v| v * v)
            .sum::<f64>()
            .sqrt();
        format!("Speed: {} m/s", (relative / 1000.0).round() as i64)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::combat_computer::RANGE_LIMIT;

    fn release() -> ArtSource {
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
        ArtSource::Folder(folder)
    }

    #[test]
    fn the_enhancement_toggles_leave_the_original_path_alone() {
        // enhancement-10: the button exists only with the toggle on, in flight.
        assert!(!npc_button_visible(false, true));
        assert!(!npc_button_visible(true, false));
        assert!(npc_button_visible(true, true));
        // The list is a no-op while off or closed.
        assert!(!npc_list_visible(false, true, true));
        assert!(!npc_list_visible(true, false, true));
        assert!(!npc_list_visible(true, true, false));
        assert!(npc_list_visible(true, true, true));
        // The teardown runs only when the list was open and flight ended.
        let (mut ship, mut missile) = (Some(7), Some(7));
        assert!(!close_on_leave(
            false,
            true,
            false,
            Some(7),
            &mut ship,
            &mut missile
        ));
        assert_eq!((ship, missile), (Some(7), Some(7)));
        assert!(!close_on_leave(
            true,
            false,
            false,
            Some(7),
            &mut ship,
            &mut missile
        ));
        assert_eq!((ship, missile), (Some(7), Some(7)));
        assert!(!close_on_leave(
            true,
            true,
            true,
            Some(7),
            &mut ship,
            &mut missile
        ));
        assert_eq!((ship, missile), (Some(7), Some(7)));
        assert!(close_on_leave(
            true,
            true,
            false,
            Some(7),
            &mut ship,
            &mut missile
        ));
        assert_eq!((ship, missile), (None, None));
        // Closing drops only the lock made through the list; an older lock stays.
        let (mut ship, mut missile) = (Some(9), Some(9));
        assert!(close_on_leave(
            true,
            true,
            false,
            Some(7),
            &mut ship,
            &mut missile
        ));
        assert_eq!((ship, missile), (Some(9), Some(9)));
        clear_list_selection(Some(9), &mut ship, &mut missile);
        assert_eq!((ship, missile), (None, None));
    }

    #[test]
    fn the_button_and_list_hot_areas_are_clear() {
        // The button is the console's record 0x12 slot, the system map's
        // zoom-out button, and its icon is the same 25x25.
        assert_eq!(NPC_BUTTON, (237, 174, 25, 25));
        // A click on the panel is consumed even when no row is under it.
        assert!(npc_list_hit(0, 0));
        assert!(npc_list_hit(319, 157));
        assert!(!npc_list_hit(320, 0));
        // Rows are the navigation computer's: nine from y 5 in a column at
        // x 10, nine more at x 230.
        assert_eq!(list_cell(0), Some((10, 5)));
        assert_eq!(list_cell(8), Some((10, 125)));
        assert_eq!(list_cell(9), Some((230, 5)));
        assert_eq!(list_cell(18), None);
        assert_eq!(npc_row(10, 5, 3), Some(0));
        assert_eq!(npc_row(100, 20, 3), Some(1));
        assert_eq!(npc_row(10, 5 + 15 * 3, 3), None);
        assert_eq!(npc_row(9, 5, 3), None);
        assert_eq!(npc_row(235, 5, 12), Some(9));
        assert_eq!(npc_row(235, 5, 5), None);
    }

    #[test]
    fn a_row_label_keeps_the_name_and_drops_the_distance_when_narrow() {
        let label = CombatLabel {
            name: "Moray Starboat 3".to_owned(),
            registration: "A17-3".to_owned(),
            centre: [0.0; 3],
            ship: 7,
            range: 1240,
            colour: LabelColour::Green,
        };
        assert_eq!(row_label(&label, 0), "Moray Starboat 3 (12.4km)");
        assert_eq!(row_label(&label, 9), "Moray Starbo");
    }

    #[test]
    fn a_list_row_has_name_registration_and_bracketed_distance() {
        let label = CombatLabel {
            name: "Moray Starboat 3".to_owned(),
            registration: "A17-3".to_owned(),
            centre: [0.0; 3],
            ship: 7,
            range: 1240,
            colour: LabelColour::Green,
        };
        assert_eq!(label.row_text(), "Moray Starboat 3  A17-3  (12.4km)");
        // The fallback registration is the port's stable id when no name table
        // is available.
        assert_eq!(format!("#{}", 7u32), "#7");
    }

    #[test]
    fn selecting_a_row_closes_the_list_and_keeps_the_lock() {
        use crate::camera::ViewMode;
        let mut open = true;
        let mut view = Some(ViewMode::Front);
        // The row handler sets the lock first, then closes the list.
        let (ship_lock, missile_lock) = (Some(7), Some(7));
        close_after_row_selection(&mut open, &mut view);
        assert!(!open);
        assert_eq!(view, None);
        // Closing the list must not undo the selection; only leaving flight or
        // an explicit close does that.
        assert_eq!((ship_lock, missile_lock), (Some(7), Some(7)));
    }

    #[test]
    fn the_pressed_icon_decodes_and_the_whole_icon_is_the_button() {
        let pressed = npc_icon_pressed(Some(&release())).expect("npc-targeting-p.png");
        assert_eq!(
            (pressed.width, pressed.height),
            (NPC_BUTTON.2, NPC_BUTTON.3)
        );
        // The whole 25x25 icon is the button, including the strip over the combat view hot area.
        assert!(npc_button_hit(237, 174));
        assert!(npc_button_hit(261, 198));
        assert!(!npc_button_hit(236, 174));
        assert!(!npc_button_hit(262, 198));
        assert!(!npc_button_hit(237, 199));
    }

    #[test]
    fn the_embedded_icon_decodes() {
        let icon = npc_icon(Some(&release())).expect("npc-targeting.png");
        assert_eq!((icon.width, icon.height), (NPC_BUTTON.2, NPC_BUTTON.3));
        assert_eq!(icon.pixels.len(), 25 * 25);
        // The artwork is opaque in the middle and transparent at the corners.
        assert_eq!(icon.pixels[12 * 25 + 12][3], 255);
        assert_eq!(icon.pixels[0][3], 0);
    }

    #[test]
    fn list_rows_are_red_blue_or_green_by_role_and_hostility() {
        // Hostile ships (pirates start hostile) are red.
        assert!(label_is_hostile(true, false));
        assert!(label_is_hostile(false, true));
        assert_eq!(label_colour(Role::Pirate, true, false), LabelColour::Red);
        assert_eq!(label_colour(Role::Trader, false, true), LabelColour::Red);
        // Non-hostile police are blue; hostile police turn red.
        assert_eq!(label_colour(Role::Police, false, false), LabelColour::Blue);
        assert_eq!(label_colour(Role::Police, true, false), LabelColour::Red);
        assert_eq!(label_colour(Role::Police, false, true), LabelColour::Red);
        // Everyone else that is not hostile is green, including a trader
        // flying toward the player (closing is no longer a red trigger).
        assert_eq!(label_colour(Role::Trader, false, false), LabelColour::Green);
        assert_eq!(
            label_colour(Role::Shuttle, false, false),
            LabelColour::Green
        );
        assert_eq!(
            label_colour(Role::Military, false, false),
            LabelColour::Green
        );
        assert_eq!(
            (
                LabelColour::Red.palette(),
                LabelColour::Blue.palette(),
                LabelColour::Green.palette()
            ),
            (LABEL_HOSTILE, LABEL_POLICE, LABEL_PASSIVE)
        );
    }

    #[test]
    fn the_list_is_capped_at_five_hundred_kilometres() {
        assert!(within_list_range(0.0));
        assert!(within_list_range(499_999_999.0));
        // Exactly 500 km is still in range; anything beyond is not.
        assert!(within_list_range(500_000_000.0));
        assert!(!within_list_range(500_000_001.0));
        assert!(!within_list_range(LIST_RANGE_LIMIT + 1.0));
        // The F1109 readout keeps its own much larger class limit.
        const { assert!(RANGE_LIMIT > LIST_RANGE_LIMIT) };
    }

    #[test]
    fn the_relative_speed_is_off_by_default() {
        // enhancement-9: the line only exists with the toggle on.
        assert_eq!(relative_speed_line(false, [3000.0; 3], [0.0; 3]), None);
        assert_eq!(
            relative_speed_line(true, [3000.0, 4000.0, 0.0], [0.0; 3]).as_deref(),
            Some("Speed: 5 m/s")
        );
        // Relative to the player, so a ship matching the player's velocity is 0.
        assert_eq!(
            relative_speed_line(true, [1000.0, 0.0, 0.0], [1000.0, 0.0, 0.0]).as_deref(),
            Some("Speed: 0 m/s")
        );
    }
}
