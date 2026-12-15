//! The "Preference pages available" screen the original shows on Escape.
//!
//! The pages, their order, labels, values and hot areas are the original's:
//! `ffedat.asm` string table `DATA_004894` (`DATA_004963`..`DATA_004967`), the
//! hot-area lists `DATA_004907` (`DATA_004898`..`DATA_004905`), the per-page
//! state offsets `DATA_004896` and the SysMenu handlers `FUNC_000216`,
//! `FUNC_000225` and `FUNC_000228` in `ffe.asm`. The page list is
//!
//! | page | title | source |
//! |---|---|---|
//! | 0 | `Preference pages available:` | `DATA_004963` |
//! | 1 | `Graphic Detail` | `DATA_004964` |
//! | 2 | `Sound Effects` | `DATA_004965` |
//! | 3 | `Others` | `DATA_004966` |
//! | 4 | `Maps` | `DATA_004967` |
//!
//! The original lays the menu out on the 320x158 upper view: a title at x 32,
//! the left column's icons at x 32 and labels at x 48, the right column's icons
//! at x 112 and labels at x 128 (the string's `0xfe` position codes are twice
//! their pixel x), rows 10 pixels apart. Only the 8x8 icon square is a hot
//! area, exactly as `DATA_004903`..`DATA_004905` list it; this port keeps the
//! same rectangles and adds keyboard navigation (a port addition).
//!
//! Port additions, clearly marked in the UI and in `docs/DEVIATIONS.md`:
//! the `Port Options` page (page 5, modern/classic controls), the
//! `Display Options` page (page 6, presentation only) and the `Quit`
//! label where the original says `Quit to DOS`. The settings this port cannot
//! apply keep the original's labels and defaults but are drawn grey and do not
//! change (the page footer says so).

use crate::display::{DisplaySettings, Filter, FitMode, PixelAspect, MAX_SCALE, MIN_SCALE};

/// Pages, in the original's order, plus the port-only options pages.
pub const MAIN: usize = 0;
pub const GRAPHIC: usize = 1;
pub const SOUND: usize = 2;
pub const OTHERS: usize = 3;
pub const MAPS: usize = 4;
pub const PORT: usize = 5;
pub const DISPLAY: usize = 6;
/// Port addition: where the autopilot asks for docking clearance.
pub const DOCKING: usize = 7;
pub const PAGES: usize = 8;

/// The station approach distances the Docking Options page offers, in km.
/// F741's indoor-station offset is the z word 0xfa0 (4,096 m): index 0.
pub const STATION_APPROACH_KM: [u32; 4] = [4, 3, 2, 1];
/// The starport approach altitudes the page offers, in km. Index 0 is F741's
/// own `0x1770` word along the port's up row (about 6.1 km).
pub const STARPORT_APPROACH_KM: [u32; 5] = [6, 4, 3, 2, 1];
const STATION_APPROACH_LABELS: [&str; 4] = ["4 km (original)", "3 km", "2 km", "1 km"];
const STARPORT_APPROACH_LABELS: [&str; 5] = ["6 km (original)", "4 km", "3 km", "2 km", "1 km"];

/// The original's "Level of Shape Detail" values (`DATA_004964`).
pub const SHAPE_DETAIL: [&str; 4] = ["Low", "Medium", "High", "Very High"];

/// F228 (`FUNC_000228_SysMenuUpdateGfxDetail`, `ffe.asm:18499`): the detail words F1751 adds
/// to an object's scale (`DATA_008812`, `DATA_008813`), from the "Level of Shape Detail"
/// radio. The first radio byte gives `-1, -2`, the second `0, 0`, the third `1, 1`, and none
/// set (the fourth row) `1, 1`; the default game runs High and the executed original reads
/// `1, 1`.
pub fn shape_detail_words(index: usize) -> [i32; 2] {
    match index {
        0 => [-1, -2],
        1 => [0, 0],
        _ => [1, 1],
    }
}
/// The original's "Space Colour" values (`DATA_004964`). The value is the
/// blue of the player's 3-byte background colour `DATA_008815..817`, set as
/// `(0, 0, index)` with four-bit components by `FUNC_001575`.
pub const SPACE_COLOURS: [&str; 5] = [
    "Black",
    "Very Dark Blue",
    "Dark Blue",
    "Medium Blue",
    "Light Blue",
];

/// The original's "Other Options" rows (`DATA_004966`), in order.
pub const OTHER_LABELS: [&str; 10] = [
    "Space dust, clouds etc",
    "Background stars",
    "Lock external view to ship",
    "Reverse left-right controls",
    "Reverse up-down controls",
    "Elite control method in space",
    "Show targeting tunnels",
    "Allow targeting tunnels for ships",
    "Use filename extensions",
    "Video",
];

/// The original's "Map Options" rows (`DATA_004967`).
pub const MAP_LABELS: [&str; 5] = ["Stalks", "Grid", "Trade routes", "Names text", "Orbits"];

/// The port-only Display Options page's rows. The original has no display page
/// and no resolution choice; these are presentation extensions.
pub const WINDOW_SCALE_LABELS: [&str; 5] = ["1x", "2x", "3x", "4x", "5x"];
pub const FIT_LABELS: [&str; 2] = ["Pixel-perfect", "Fill window"];
pub const FILTER_LABELS: [&str; 4] = ["Crisp", "Linear", "xBRZ 2x", "Scale2x"];
pub const ASPECT_LABELS: [&str; 2] = ["4:3 DOS", "Widescreen"];

/// The original's "Sound Effects" rows (`DATA_004965`).
pub const SOUND_LABELS: [&str; 10] = [
    "Sound effects on",
    "Music on",
    "Engine sound",
    "Music after hyperspace",
    "Space station",
    "Docking music",
    "Wind noise",
    "Music in battles",
    "Icon beeps",
    "Continuous music",
];

/// The music list's left edge and line pitch.
pub const MUSIC_X: i32 = 160;
pub const MUSIC_PITCH: i32 = 9;

/// The original's music list (`DATA_004965`), bottom right at x 160, 9 pixels
/// apart.
pub const MUSIC: [&str; 16] = [
    "First Encounters Theme - Quality Quartet",
    "Atmosphere - Quality Quartet",
    "Travel - Quality Quartet",
    "Drama - Quality Quartet",
    "Suspense - Quality Quartet",
    "Rock - Quality Quartet",
    "Escape - Quality Quartet",
    "Paradise - Quality Quartet",
    "Alien Encounters - Quality Quartet",
    "In the Hall of the Mountain King - Greig",
    "Frontier Main Theme - Lowe",
    "Baba Yaga - Mussorgsky",
    "Night on the Bare Mountain - Mussorgsky",
    "Frontier Second Theme - Lowe",
    "Ride of the Valkyries - Wagner",
    "Blue Danube - Strauss",
];

/// `DATA_008815..817`: the requested background colour, four-bit components
/// `(r, g, b)`. `FUNC_001575` copies it to `DATA_009223` and `DATA_009214`,
/// `FUNC_001578`/`FUNC_001579` look up the nearest palette entry for the
/// clear colour (`DATA_009222`), and the terrain code mixes the three bytes
/// into the sky. The five settings only change the blue component.
///
/// The original quantises the request to its runtime 256-colour palette (the
/// upper half is rebuilt by `F1330`; see [`crate::palette`]). The captured
/// reference frame's default ("Light Blue", requested index 4) is palette entry
/// 182, six-bit `(3, 3, 19)` = `#0c0c4c`. The owner decision (EXP-013) keeps
/// that captured entry for the default and derives the other four settings
/// linearly from it rather than from the port's own scene-dependent build:
/// each component is rounded to the nearest six-bit value and then expanded with
/// `v * 255 / 63`, which reproduces the capture's `#0c0c4c` and makes index 0
/// exactly `#000000`. The intro's own `F1575` value is resolved through the
/// runtime palette separately (`MODEL_SECOND_BACKGROUND`).
pub fn space_colour_rgb(index: usize) -> u32 {
    /// The captured default: palette entry 182, six-bit `(3, 3, 19)`.
    const LIGHT_BLUE: [u32; 3] = [3, 3, 19];
    let index = index.min(4) as u32;
    let component = |six: u32| {
        let six = (six * index + 2) / 4;
        six * 255 / 63
    };
    (component(LIGHT_BLUE[0]) << 16) | (component(LIGHT_BLUE[1]) << 8) | component(LIGHT_BLUE[2])
}

/// What a row or key does. `Other`, `Map` and `Sound` carry the row index.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    Page(usize),
    ShapeDetail(usize),
    SpaceColour(usize),
    Other(usize),
    Map(usize),
    Sound(usize),
    Modern(bool),
    /// Port addition: the engine that shows the frame (`modern::Graphics`).
    Graphics(crate::modern::Graphics),
    /// Port addition: the Custom control scheme (bindings from the launcher).
    Custom,
    /// Port-only docking approach choices (indices into the tables above).
    StationApproach(usize),
    StarportApproach(usize),
    /// Port-only display choices (window scale 1..=6).
    WindowScale(usize),
    DisplayFit(FitMode),
    DisplayFilter(Filter),
    DisplayAspect(PixelAspect),
    /// `Alt+Enter`'s borderless full-screen toggle (session-only).
    Fullscreen,
    /// CRT scanline effect toggle.
    Scanlines,
    /// Port addition: the mouse steers in flight without holding the right
    /// button.
    MouseSteer,
    /// Scanline intensity adjustment.
    Save,
    Load,
    Delete,
    NewGame,
    /// "Return to Game": close the pages.
    Close,
    /// The port's Quit (the original's "Quit to DOS").
    Quit,
}

/// How the icon before a row is drawn: the original's 0x2c ("on") and 0x2d
/// ("off") bitmaps.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mark {
    Action,
    Radio(bool),
    Toggle(bool),
}

/// One icon+label row. `x`, `y` are the original hot area's top-left (the
/// icon, not the label); the label is drawn at `x + 16`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Row {
    pub x: i32,
    pub y: i32,
    pub label: &'static str,
    pub action: Action,
    pub mark: Mark,
    /// False: the original has the row but this port cannot apply it; the
    /// label and icon are drawn grey.
    pub applied: bool,
    /// Original label colour (palette index): 15 white, 16 red, 18 yellow.
    pub colour: u8,
}

/// Extra text: page headings, the commander line and the page footnotes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Text {
    pub x: i32,
    pub y: i32,
    pub text: &'static str,
    pub colour: u8,
}

/// Keyboard actions (a port addition; the original pages are mouse-driven).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Key {
    Up,
    Down,
    Left,
    Right,
    Enter,
    Backspace,
    Escape,
}

/// The result of a click or key.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Activate {
    None,
    Close,
    Quit,
    Save,
    Load,
    Delete,
    NewGame,
}

/// Which settings the port applies. The original's `FUNC_000216` toggles the
/// player flags at `+0x3f51..5a` (`DATA_009018`..`DATA_009027`): the dust
/// gate (F1035), the stars, the external view lock, the two reverses, the
/// Elite control method (F1038's mouse roll), the two targeting-tunnel
/// switches and Video (the clip player's `DATA_009027` test). Only "Use
/// filename extensions" (`DATA_009118 ^= 0x2e`, the DOS save name's
/// extension) has nothing to change in the port's saves.
pub fn other_applied(index: usize) -> bool {
    index != 8 && index < OTHER_LABELS.len()
}

/// `DATA_004898`..`DATA_004901`: the commander name box (x0, y0, x1, y1).
pub const NAME_BOX: (i32, i32, i32, i32) = (0x48, 0x07, 0x96, 0x10);
/// F213's F129 limit: seven characters.
pub const MAX_COMMANDER_LETTERS: usize = 7;

/// A key for F213's name entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameKey {
    Char(char),
    Backspace,
    Enter,
    Cancel,
}

/// The Escape preference state. The defaults are `FUNC_000219_SysMenuInit`'s
/// flags copy `DATA_004895`: shape detail High (index 2), space colour Light
/// Blue (index 4), background stars on, reverse controls off, and every
/// original option on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prefs {
    /// F211's commander name (`DATA_008919`), shown on the main page.
    pub commander: String,
    /// F213's entry while it is open: the text typed so far.
    pub naming: Option<String>,
    pub open: bool,
    pub page: usize,
    /// The row the port's keyboard navigation marks (not in the original).
    pub selected: usize,
    /// True once a key has moved the selection; the marker is not drawn for
    /// a mouse-only user, where it would be a stray dot.
    pub keyboard: bool,
    pub shape_detail: usize,
    pub space_colour: usize,
    pub others: [bool; 10],
    pub maps: [bool; 5],
    pub sound: [bool; 10],
    /// `DATA_009038`: the "Choose Music From" list's enables (F215).
    pub songs: [bool; 16],
    /// The Modern keys are read (Modern and Custom both).
    pub modern: bool,
    /// Port addition: the mouse steers in flight without holding the right
    /// button (Modern only). Persisted in `saves/config.cfg`.
    pub mouse_steer: bool,
    /// The Custom control scheme is selected (`modern` is then true too): the launcher's
    /// Settings > Controls sets its bindings.
    pub custom: bool,
    /// Port addition: [`STATION_APPROACH_KM`] index for the autopilot's
    /// station approach (where clearance is asked, the music starts and the
    /// time acceleration drops).
    pub station_approach: usize,
    /// Port addition: [`STARPORT_APPROACH_KM`] index for the starport approach.
    pub starport_approach: usize,
    /// Port-only presentation choices; persisted in `saves/display.cfg`.
    pub display: DisplaySettings,
    /// Borderless full-screen. The in-game toggle is session-only (`Alt+Enter`
    /// restores a window at once); the launcher's Display setting is what
    /// starts the game full screen (`settings::Config::fullscreen`).
    pub fullscreen: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            // `DATA_004916`: F211's name on a new game.
            commander: "Jameson".to_owned(),
            naming: None,
            open: false,
            page: MAIN,
            selected: 0,
            keyboard: false,
            shape_detail: 2,
            space_colour: 4,
            others: [
                true, true, true, false, false, false, true, false, true, true,
            ],
            maps: [true; 5],
            sound: [true; 10],
            songs: [true; 16],
            modern: false,
            mouse_steer: false,
            custom: false,
            station_approach: 0,
            starport_approach: 0,
            display: DisplaySettings::default(),
            fullscreen: false,
        }
    }
}

/// What the Escape key does, in the original's order (`FUNC_000224`): the first
/// press stops time (`FUNC_000220`), the next opens the preference pages, and
/// Escape in the pages returns to the game with the clock still stopped
/// (`FUNC_000223` calling the flight module's `FUNC_001003`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Escape {
    Pause,
    Open,
    Close,
}

/// `paused` is the port's stopped-time flag, `open` the preference pages.
pub fn escape_action(open: bool, paused: bool) -> Escape {
    if open {
        Escape::Close
    } else if paused {
        Escape::Open
    } else {
        Escape::Pause
    }
}

impl Prefs {
    /// Escape opens the pages; Escape closes them again (the original's
    /// `FUNC_000224` Escape flow, without its separate pause step).
    pub fn escape(&mut self) -> Activate {
        if self.open {
            self.open = false;
            Activate::Close
        } else {
            self.open = true;
            self.page = MAIN;
            self.selected = 0;
            self.keyboard = false;
            Activate::None
        }
    }

    /// Flip the two flight presets. The player reaches this through the
    /// `Port Options` rows ([`Action::Modern`]) only: the source F3 is the
    /// galaxy map, not a preset switch.
    pub fn toggle_modern(&mut self) {
        self.modern = !self.modern;
        self.custom = false;
    }

    /// The rows of the current page, in the original's order.
    pub fn rows(&self) -> Vec<Row> {
        let mut rows = Vec::new();
        match self.page {
            MAIN => {
                rows.push(row(
                    32,
                    28,
                    "Graphic Detail",
                    Action::Page(GRAPHIC),
                    Mark::Action,
                    true,
                    15,
                ));
                rows.push(row(
                    32,
                    38,
                    "Sound Effects",
                    Action::Page(SOUND),
                    Mark::Action,
                    true,
                    15,
                ));
                rows.push(row(
                    32,
                    48,
                    "Others",
                    Action::Page(OTHERS),
                    Mark::Action,
                    true,
                    15,
                ));
                rows.push(row(
                    32,
                    58,
                    "Maps",
                    Action::Page(MAPS),
                    Mark::Action,
                    true,
                    15,
                ));
                // Port addition: a page for the port's own options, in the
                // empty row the original leaves at y 68.
                rows.push(row(
                    32,
                    68,
                    "Advanced Options",
                    Action::Page(PORT),
                    Mark::Action,
                    true,
                    15,
                ));
                rows.push(row(32, 78, "Quit", Action::Quit, Mark::Action, true, 16));
                rows.push(row(112, 28, "Load", Action::Load, Mark::Action, true, 15));
                rows.push(row(112, 38, "Save", Action::Save, Mark::Action, true, 15));
                rows.push(row(
                    112,
                    48,
                    "Delete",
                    Action::Delete,
                    Mark::Action,
                    true,
                    15,
                ));
                rows.push(row(
                    112,
                    58,
                    "Return to Game",
                    Action::Close,
                    Mark::Action,
                    true,
                    15,
                ));
                rows.push(row(
                    112,
                    78,
                    "New Game",
                    Action::NewGame,
                    Mark::Action,
                    true,
                    16,
                ));
            }
            GRAPHIC => {
                for (index, label) in SHAPE_DETAIL.iter().enumerate() {
                    rows.push(row(
                        32,
                        24 + 10 * index as i32,
                        label,
                        Action::ShapeDetail(index),
                        Mark::Radio(self.shape_detail == index),
                        // F228's detail words (`shape_detail_words`).
                        true,
                        15,
                    ));
                }
                for (index, label) in SPACE_COLOURS.iter().enumerate() {
                    rows.push(row(
                        32,
                        80 + 10 * index as i32,
                        label,
                        Action::SpaceColour(index),
                        Mark::Radio(self.space_colour == index),
                        true,
                        15,
                    ));
                }
                rows.push(main_menu(32, 136));
            }
            SOUND => {
                for (index, label) in SOUND_LABELS.iter().enumerate() {
                    rows.push(row(
                        32,
                        28 + 10 * index as i32,
                        label,
                        Action::Sound(index),
                        Mark::Toggle(self.sound[index]),
                        // The port applies all ten switches to its audio player.
                        true,
                        15,
                    ));
                }
                rows.push(main_menu(32, 138));
            }
            OTHERS => {
                for (index, label) in OTHER_LABELS.iter().enumerate() {
                    rows.push(row(
                        32,
                        28 + 10 * index as i32,
                        label,
                        Action::Other(index),
                        Mark::Toggle(self.others[index]),
                        other_applied(index),
                        15,
                    ));
                }
                rows.push(main_menu(32, 136));
            }
            MAPS => {
                for (index, label) in MAP_LABELS.iter().enumerate() {
                    rows.push(row(
                        32,
                        28 + 10 * index as i32,
                        label,
                        Action::Map(index),
                        Mark::Toggle(self.maps[index]),
                        // `DATA_008949`'s bits for the galaxy map and
                        // `DATA_008982`'s for the system map.
                        true,
                        15,
                    ));
                }
                rows.push(main_menu(32, 136));
            }
            PORT => {
                rows.push(row(
                    32,
                    38,
                    "Modern",
                    Action::Modern(true),
                    Mark::Radio(self.modern && !self.custom),
                    true,
                    15,
                ));
                rows.push(row(
                    32,
                    48,
                    "Classic",
                    Action::Modern(false),
                    Mark::Radio(!self.modern),
                    true,
                    15,
                ));
                rows.push(row(
                    32,
                    58,
                    "Custom (set in the launcher)",
                    Action::Custom,
                    Mark::Radio(self.custom),
                    true,
                    15,
                ));
                // Port addition: Classic shows the original's pixels; Modern hands the
                // same frame to the separate modern engine. Presentation only.
                for (index, graphics) in [
                    crate::modern::Graphics::Classic,
                    crate::modern::Graphics::Modern,
                ]
                .into_iter()
                .enumerate()
                {
                    rows.push(row(
                        176,
                        38 + 10 * index as i32,
                        graphics.label(),
                        Action::Graphics(graphics),
                        Mark::Radio(self.display.graphics == graphics),
                        true,
                        15,
                    ));
                }
                // Port addition: steer with the mouse without holding the
                // right button, for dogfighting.
                rows.push(row(
                    32,
                    68,
                    "Mouse always steers",
                    Action::MouseSteer,
                    Mark::Toggle(self.mouse_steer),
                    true,
                    15,
                ));
                // Port addition: the presentation page. The original has no
                // resolution option; this row and page are port extensions.
                rows.push(row(
                    32,
                    104,
                    "Display Options",
                    Action::Page(DISPLAY),
                    Mark::Action,
                    true,
                    15,
                ));

                rows.push(main_menu(32, 136));
            }
            DOCKING => {
                for (index, label) in STATION_APPROACH_LABELS.iter().enumerate() {
                    rows.push(row(
                        32,
                        38 + 10 * index as i32,
                        label,
                        Action::StationApproach(index),
                        Mark::Radio(self.station_approach == index),
                        true,
                        15,
                    ));
                }
                for (index, label) in STARPORT_APPROACH_LABELS.iter().enumerate() {
                    rows.push(row(
                        176,
                        38 + 10 * index as i32,
                        label,
                        Action::StarportApproach(index),
                        Mark::Radio(self.starport_approach == index),
                        true,
                        15,
                    ));
                }
                rows.push(row(
                    32,
                    126,
                    "Advanced Options",
                    Action::Page(PORT),
                    Mark::Action,
                    true,
                    15,
                ));
                rows.push(main_menu(32, 136));
            }
            DISPLAY => {
                for (index, label) in WINDOW_SCALE_LABELS.iter().enumerate() {
                    let scale = index + 1;
                    rows.push(row(
                        32,
                        36 + 10 * index as i32,
                        label,
                        Action::WindowScale(scale),
                        Mark::Radio(self.display.scale as usize == scale),
                        true,
                        15,
                    ));
                }
                for (index, label) in FIT_LABELS.iter().enumerate() {
                    let fit = if index == 0 {
                        FitMode::PixelPerfect
                    } else {
                        FitMode::FillWindow
                    };
                    rows.push(row(
                        176,
                        36 + 10 * index as i32,
                        label,
                        Action::DisplayFit(fit),
                        Mark::Radio(self.display.fit == fit),
                        true,
                        15,
                    ));
                }
                for (index, label) in FILTER_LABELS.iter().enumerate() {
                    let filter = match index {
                        0 => Filter::Nearest,
                        1 => Filter::Linear,
                        2 => Filter::XbrzX2,
                        3 => Filter::Scale2x,
                        _ => Filter::Nearest,
                    };
                    // Software mode offers Crisp alone; Hardware has the rest.
                    if !filter.available(self.display.render) {
                        continue;
                    }
                    rows.push(row(
                        176,
                        66 + 10 * index as i32,
                        label,
                        Action::DisplayFilter(filter),
                        Mark::Radio(self.display.filter == filter),
                        true,
                        15,
                    ));
                }
                rows.push(row(
                    32,
                    86,
                    "Fullscreen",
                    Action::Fullscreen,
                    Mark::Toggle(self.fullscreen),
                    true,
                    15,
                ));
                for (index, label) in ASPECT_LABELS.iter().enumerate() {
                    let aspect = if index == 0 {
                        PixelAspect::Dos43
                    } else {
                        PixelAspect::Wide
                    };
                    rows.push(row(
                        176,
                        116 + 10 * index as i32,
                        label,
                        Action::DisplayAspect(aspect),
                        Mark::Radio(self.display.aspect == aspect),
                        true,
                        15,
                    ));
                }
                rows.push(row(
                    32,
                    96,
                    "Scanlines",
                    Action::Scanlines,
                    Mark::Toggle(self.display.scanlines),
                    true,
                    15,
                ));
                rows.push(main_menu(32, 136));
            }
            _ => {}
        }
        rows
    }

    /// Page headings, the commander line, the music list and the footnotes.
    pub fn texts(&self) -> Vec<Text> {
        let mut texts = Vec::new();
        match self.page {
            MAIN => {
                // `DATA_004963`'s commander line is [`Prefs::commander_line`].
                texts.push(Text {
                    x: 32,
                    y: 18,
                    text: "Preference pages available:",
                    colour: 16,
                });
            }
            GRAPHIC => {
                texts.push(Text {
                    x: 32,
                    y: 14,
                    text: "Level of Shape Detail:",
                    colour: 16,
                });
                texts.push(Text {
                    x: 32,
                    y: 70,
                    text: "Space Colour:",
                    colour: 16,
                });
            }
            SOUND => {
                texts.push(Text {
                    x: 32,
                    y: 18,
                    text: "Sound Effects:",
                    colour: 16,
                });
                texts.push(Text {
                    x: 60,
                    y: 0,
                    text: "Choose Music From:",
                    colour: 16,
                });
                // F215: a song that is not chosen is drawn grey.
                for (index, label) in MUSIC.iter().enumerate() {
                    texts.push(Text {
                        x: 160,
                        y: 9 * index as i32,
                        text: label,
                        colour: if self.songs[index] { 15 } else { 8 },
                    });
                }
                texts.push(Text {
                    x: 32,
                    y: 146,
                    text: "Sound and music use the system MIDI device.",
                    colour: 18,
                });
            }
            OTHERS => {
                texts.push(Text {
                    x: 32,
                    y: 18,
                    text: "Other Options:",
                    colour: 16,
                });
                texts.push(Text {
                    x: 32,
                    y: 146,
                    text: "Grey options are not implemented in this port.",
                    colour: 18,
                });
            }
            MAPS => {
                texts.push(Text {
                    x: 32,
                    y: 18,
                    text: "Map Options:",
                    colour: 16,
                });
                texts.push(Text {
                    x: 32,
                    y: 146,
                    text: "The port's galaxy map uses its own rules.",
                    colour: 18,
                });
            }
            PORT => {
                texts.push(Text {
                    x: 32,
                    y: 18,
                    text: "Advanced options:",
                    colour: 16,
                });
                texts.push(Text {
                    x: 32,
                    y: 28,
                    text: "Controls:",
                    colour: 15,
                });
                texts.push(Text {
                    x: 176,
                    y: 28,
                    text: "Graphics (Ctrl+G):",
                    colour: 15,
                });
            }
            DOCKING => {
                texts.push(Text {
                    x: 32,
                    y: 18,
                    text: "Docking options:",
                    colour: 18,
                });
                texts.push(Text {
                    x: 32,
                    y: 28,
                    text: "Station distance:",
                    colour: 16,
                });
                texts.push(Text {
                    x: 176,
                    y: 28,
                    text: "Starport altitude:",
                    colour: 16,
                });
                texts.push(Text {
                    x: 32,
                    y: 102,
                    text: "Where the autopilot asks for clearance:",
                    colour: 15,
                });
                texts.push(Text {
                    x: 32,
                    y: 110,
                    text: "music, time to 1x, then the approach.",
                    colour: 15,
                });
            }
            DISPLAY => {
                texts.push(Text {
                    x: 32,
                    y: 18,
                    text: "Display options:",
                    colour: 15,
                });
                texts.push(Text {
                    x: 32,
                    y: 26,
                    text: "Window scale:",
                    colour: 16,
                });
                texts.push(Text {
                    x: 176,
                    y: 26,
                    text: "Fit:",
                    colour: 16,
                });
                texts.push(Text {
                    x: 176,
                    y: 56,
                    text: "Filter:",
                    colour: 16,
                });
                texts.push(Text {
                    x: 176,
                    y: 106,
                    text: "Pixels:",
                    colour: 16,
                });
                texts.push(Text {
                    x: 32,
                    y: 148,
                    text: "Alt+Enter: fullscreen. Choices apply at once.",
                    colour: 15,
                });
            }
            _ => {}
        }
        texts
    }

    /// Apply an action and report whether the page state should close.
    pub fn apply(&mut self, action: Action) -> Activate {
        match action {
            Action::Page(page) if page < PAGES => {
                self.page = page;
                self.selected = 0;
                Activate::None
            }
            Action::ShapeDetail(index) if index < SHAPE_DETAIL.len() => {
                self.shape_detail = index;
                Activate::None
            }
            Action::SpaceColour(index) if index < SPACE_COLOURS.len() => {
                self.space_colour = index;
                Activate::None
            }
            Action::Other(index) if index < OTHER_LABELS.len() && other_applied(index) => {
                self.others[index] = !self.others[index];
                Activate::None
            }
            // F216's Map Options: `DATA_008949`/`DATA_008982`'s bits.
            Action::Map(index) if index < MAP_LABELS.len() => {
                self.maps[index] = !self.maps[index];
                Activate::None
            }
            Action::Sound(index) if index < SOUND_LABELS.len() => {
                self.sound[index] = !self.sound[index];
                Activate::None
            }
            Action::Modern(modern) => {
                self.modern = modern;
                self.custom = false;
                Activate::None
            }
            Action::Graphics(graphics) => {
                self.display.graphics = graphics;
                Activate::None
            }
            // Custom reads the Modern keys, with the bindings the launcher saved.
            Action::Custom => {
                self.modern = true;
                self.custom = true;
                Activate::None
            }
            Action::StationApproach(index) if index < STATION_APPROACH_KM.len() => {
                self.station_approach = index;
                Activate::None
            }
            Action::StarportApproach(index) if index < STARPORT_APPROACH_KM.len() => {
                self.starport_approach = index;
                Activate::None
            }
            Action::WindowScale(scale) if (MIN_SCALE..=MAX_SCALE).contains(&(scale as u32)) => {
                self.display.scale = scale as u32;
                Activate::None
            }
            Action::DisplayFit(fit) => {
                self.display.fit = fit;
                Activate::None
            }
            Action::DisplayFilter(filter) => {
                self.display.filter = filter;
                Activate::None
            }
            Action::DisplayAspect(aspect) => {
                self.display.aspect = aspect;
                Activate::None
            }
            Action::Fullscreen => {
                self.fullscreen = !self.fullscreen;
                Activate::None
            }
            Action::Scanlines => {
                self.display.scanlines = !self.display.scanlines;
                Activate::None
            }
            Action::MouseSteer => {
                self.mouse_steer = !self.mouse_steer;
                Activate::None
            }
            Action::Close => {
                self.open = false;
                Activate::Close
            }
            Action::Quit => Activate::Quit,
            Action::Save => Activate::Save,
            Action::Load => Activate::Load,
            Action::Delete => Activate::Delete,
            Action::NewGame => Activate::NewGame,
            Action::Page(_)
            | Action::ShapeDetail(_)
            | Action::SpaceColour(_)
            | Action::Other(_)
            | Action::Map(_)
            | Action::Sound(_)
            | Action::StationApproach(_)
            | Action::StarportApproach(_)
            | Action::WindowScale(_) => Activate::None,
        }
    }

    /// `DATA_004963`'s ` Commander <name>` line at (32, 8): the name F211
    /// keeps (`DATA_008919`), or the text being typed with a cursor while
    /// F213's entry is open.
    pub fn commander_line(&self) -> Option<(i32, i32, String, u8)> {
        (self.page == MAIN).then(|| {
            let name = match &self.naming {
                Some(typed) => format!("{typed}_"),
                None => self.commander.clone(),
            };
            (32, 8, format!("Commander {name}"), 17)
        })
    }

    /// F213's entry: a typed character, Backspace, Enter (F211 keeps the
    /// name; an empty entry keeps the old one) or Escape (cancel). Returns
    /// the new name on Enter.
    pub fn name_key(&mut self, key: NameKey) -> Option<String> {
        let typed = self.naming.as_mut()?;
        match key {
            NameKey::Char(character) => {
                if typed.chars().count() < MAX_COMMANDER_LETTERS {
                    typed.push(character);
                }
                None
            }
            NameKey::Backspace => {
                typed.pop();
                None
            }
            NameKey::Cancel => {
                self.naming = None;
                None
            }
            NameKey::Enter => {
                let name = self.naming.take().unwrap_or_default();
                let name = name.trim().to_owned();
                if name.is_empty() {
                    return None;
                }
                self.commander = name.clone();
                Some(name)
            }
        }
    }

    /// A click at logical (x, y): the original's icon rectangles only, first
    /// match wins (as `FUNC_001440` scans the list). On the main page the
    /// name box (`DATA_004898`..`DATA_004901`, action 0x8c) opens F213's entry.
    pub fn click(&mut self, x: i32, y: i32) -> Activate {
        // F215 (actions 0x8b..): a click on a song of the music list toggles it.
        if self.page == SOUND && x >= MUSIC_X && y >= 0 {
            let index = (y / MUSIC_PITCH) as usize;
            if index < MUSIC.len() {
                self.songs[index] = !self.songs[index];
                return Activate::None;
            }
        }
        if self.page == MAIN && self.naming.is_none() {
            let (x0, y0, x1, y1) = NAME_BOX;
            if (x0..=x1).contains(&x) && (y0..=y1).contains(&y) {
                self.naming = Some(String::new());
                return Activate::None;
            }
        }
        let rows = self.rows();
        let Some((index, row)) = rows
            .iter()
            .enumerate()
            .find(|(_, row)| x >= row.x && x < row.x + 8 && y >= row.y && y < row.y + 8)
        else {
            return Activate::None;
        };
        self.selected = index;
        self.keyboard = false;
        self.apply(row.action)
    }

    /// A key (a port addition). Escape toggles the pages through
    /// [`Prefs::escape`]; the caller should handle it there.
    pub fn key(&mut self, key: Key) -> Activate {
        if !self.open {
            return Activate::None;
        }
        let rows = self.rows();
        if key != Key::Escape {
            self.keyboard = true;
        }
        match key {
            Key::Up | Key::Left => {
                if !rows.is_empty() {
                    self.selected = self.selected.saturating_sub(1);
                }
            }
            Key::Down | Key::Right => {
                if !rows.is_empty() {
                    self.selected = (self.selected + 1).min(rows.len() - 1);
                }
            }
            Key::Backspace => {
                self.page = MAIN;
                self.selected = 0;
            }
            Key::Enter => {
                if let Some(row) = rows.get(self.selected) {
                    return self.apply(row.action);
                }
            }
            Key::Escape => return self.escape(),
        }
        Activate::None
    }
}

fn row(
    x: i32,
    y: i32,
    label: &'static str,
    action: Action,
    mark: Mark,
    applied: bool,
    colour: u8,
) -> Row {
    Row {
        x,
        y,
        label,
        action,
        mark,
        applied,
        colour,
    }
}

fn main_menu(x: i32, y: i32) -> Row {
    row(
        x,
        y,
        "Main Menu",
        Action::Page(MAIN),
        Mark::Action,
        true,
        15,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn f213_renames_the_commander_from_the_name_box() {
        let mut prefs = Prefs {
            open: true,
            ..Default::default()
        };
        assert_eq!(prefs.commander_line().unwrap().2, "Commander Jameson");
        // The box at (72,7)-(150,16) opens the entry.
        assert_eq!(prefs.click(100, 10), Activate::None);
        assert_eq!(prefs.naming.as_deref(), Some(""));
        for character in "Rockford".chars() {
            assert_eq!(prefs.name_key(NameKey::Char(character)), None);
        }
        // Seven characters at most (F129's limit).
        assert_eq!(prefs.commander_line().unwrap().2, "Commander Rockfor_");
        prefs.name_key(NameKey::Backspace);
        assert_eq!(prefs.name_key(NameKey::Enter), Some("Rockfo".to_owned()));
        assert_eq!(prefs.commander, "Rockfo");
        assert!(prefs.naming.is_none());
        // Escape cancels; an empty entry keeps the name.
        prefs.click(100, 10);
        prefs.name_key(NameKey::Char('X'));
        prefs.name_key(NameKey::Cancel);
        assert_eq!(prefs.commander, "Rockfo");
        prefs.click(100, 10);
        assert_eq!(prefs.name_key(NameKey::Enter), None);
        assert_eq!(prefs.commander, "Rockfo");
    }

    #[test]
    fn the_page_list_is_the_originals_plus_the_marked_port_page() {
        let prefs = Prefs::default();
        let labels: Vec<&str> = prefs.rows().iter().map(|row| row.label).collect();
        assert_eq!(
            labels,
            [
                "Graphic Detail",
                "Sound Effects",
                "Others",
                "Maps",
                "Advanced Options",
                "Quit",
                "Load",
                "Save",
                "Delete",
                "Return to Game",
                "New Game",
            ]
        );
    }

    #[test]
    fn the_originals_defaults_are_shape_detail_high_and_light_blue() {
        let prefs = Prefs::default();
        assert_eq!(SHAPE_DETAIL[prefs.shape_detail], "High");
        assert_eq!(SPACE_COLOURS[prefs.space_colour], "Light Blue");
        assert_eq!(
            prefs.others,
            [true, true, true, false, false, false, true, false, true, true]
        );
        assert_eq!(prefs.maps, [true; 5]);
        assert_eq!(prefs.sound, [true; 10]);
    }

    /// F228's detail words, as the executed JJFFE 2.8a7 reads them (`DATA_008812/8813`
    /// were `1, 1` with the default High radio set, 2026-11-18).
    #[test]
    fn the_shape_detail_radio_gives_f228s_detail_words() {
        assert_eq!(shape_detail_words(0), [-1, -2]);
        assert_eq!(shape_detail_words(1), [0, 0]);
        assert_eq!(shape_detail_words(2), [1, 1]);
        assert_eq!(shape_detail_words(3), [1, 1]);
        assert_eq!(
            shape_detail_words(Prefs::default().shape_detail),
            [1, 1],
            "the default game runs High"
        );
    }

    #[test]
    fn space_colours_are_the_captured_original_ramp() {
        // The captured default is palette entry 182, six-bit (3,3,19);
        // the rest scale that entry with the requested index.
        assert_eq!(space_colour_rgb(0), 0x00_0000);
        assert_eq!(space_colour_rgb(1), 0x04_0414);
        assert_eq!(space_colour_rgb(2), 0x08_0828);
        assert_eq!(space_colour_rgb(3), 0x08_0838);
        assert_eq!(space_colour_rgb(4), 0x0c_0c4c);
        assert_eq!(space_colour_rgb(99), 0x0c_0c4c);
    }

    #[test]
    fn the_mouse_steer_row_toggles_modern_mouse_steering() {
        let mut prefs = Prefs::default();
        assert!(!prefs.mouse_steer);
        prefs.page = PORT;
        let row = prefs
            .rows()
            .into_iter()
            .find(|row| row.label == "Mouse always steers")
            .expect("the Advanced Options page has the mouse row");
        assert_eq!(row.mark, Mark::Toggle(false));
        prefs.apply(row.action);
        assert!(prefs.mouse_steer);
    }

    #[test]
    fn escape_opens_and_closes_the_pages() {
        let mut prefs = Prefs::default();
        assert!(!prefs.open);
        assert_eq!(prefs.escape(), Activate::None);
        assert!(prefs.open);
        assert_eq!(prefs.page, MAIN);
        assert_eq!(prefs.escape(), Activate::Close);
        assert!(!prefs.open);
    }

    #[test]
    fn return_to_game_closes_and_quit_reports_quit() {
        let mut prefs = Prefs::default();
        prefs.escape();
        assert_eq!(prefs.apply(Action::Close), Activate::Close);
        assert!(!prefs.open);
        assert_eq!(prefs.apply(Action::Quit), Activate::Quit);
    }

    #[test]
    fn the_sound_rows_toggle_their_switches() {
        let mut prefs = Prefs::default();
        prefs.escape();
        prefs.apply(Action::Page(SOUND));
        assert!(prefs.rows().iter().all(|row| row.applied));
        assert_eq!(prefs.apply(Action::Sound(0)), Activate::None);
        assert!(!prefs.sound[0]);
        prefs.apply(Action::Sound(0));
        assert!(prefs.sound[0]);
        // An out-of-range row does nothing.
        prefs.apply(Action::Sound(99));
        assert_eq!(prefs.sound, [true; 10]);
    }

    #[test]
    fn display_page_sets_the_port_only_presentation_choices() {
        let mut prefs = Prefs::default();
        prefs.escape();
        prefs.page = DISPLAY;
        assert_eq!(prefs.display, DisplaySettings::default());
        // Software mode lists Crisp alone; the other filters are Hardware's.
        assert_eq!(
            prefs
                .rows()
                .iter()
                .filter(|row| row.x == 176 && row.y >= 66 && row.y <= 96)
                .count(),
            1
        );
        prefs.display.render = crate::display::RenderMode::Hardware;
        let rows = prefs.rows();
        assert!(!rows
            .iter()
            .any(|row| row.label == "6x" || row.label == "xBRZ 3x"));
        assert_eq!(
            rows.iter().find(|row| row.label == "Fullscreen").unwrap().y,
            86
        );
        assert_eq!(
            rows.iter().find(|row| row.label == "Scale2x").unwrap().y,
            96
        );
        assert_eq!(
            rows.iter().find(|row| row.label == "Widescreen").unwrap().y,
            126
        );
        let texts = prefs.texts();
        assert_eq!(
            texts.iter().find(|text| text.text == "Pixels:").unwrap().y,
            106
        );
        assert!(!texts.iter().any(|text| text.text == "Port extension."));
        // Scale rows at x 32, y 36..76; 3x is the third row.
        prefs.click(34, 56);
        assert_eq!(prefs.display.scale, 3);
        // Fit/filter/aspect rows at x 176.
        prefs.click(178, 46);
        assert_eq!(prefs.display.fit, FitMode::FillWindow);
        prefs.click(178, 80);
        assert_eq!(prefs.display.filter, Filter::Linear);
        prefs.click(178, 126);
        assert_eq!(prefs.display.aspect, PixelAspect::Wide);
        // Fullscreen is a session-only toggle.
        prefs.click(34, 86);
        assert!(prefs.fullscreen);
        prefs.click(34, 86);
        assert!(!prefs.fullscreen);
        prefs.page = MAIN;
        assert_eq!(
            prefs
                .rows()
                .iter()
                .find(|row| row.label == "Advanced Options")
                .unwrap()
                .colour,
            15
        );
        assert!(!prefs
            .texts()
            .iter()
            .any(|text| text.text.contains("Yellow:")));
        prefs.page = PORT;
        let port_rows = prefs.rows();
        assert_eq!(
            port_rows
                .iter()
                .find(|row| row.label == "Display Options")
                .unwrap()
                .colour,
            15
        );
        assert_eq!(
            prefs
                .texts()
                .iter()
                .find(|text| text.text == "Advanced options:")
                .unwrap()
                .colour,
            16
        );
        let pages = [MAIN, GRAPHIC, SOUND, OTHERS, MAPS, PORT, DOCKING, DISPLAY];
        for page in pages {
            prefs.page = page;
            assert!(
                prefs.rows().iter().all(|row| row.colour != 18),
                "page {page} has a yellow menu item"
            );
        }
        prefs.page = DISPLAY;
        assert_eq!(
            prefs
                .texts()
                .iter()
                .find(|text| text.text == "Display options:")
                .unwrap()
                .colour,
            15
        );
        // The main page keeps its original rows; the Port Options page opens
        // the display page from the port-only row at y 104.
        assert_eq!(prefs.click(34, 104), Activate::None);
        assert_eq!(prefs.page, DISPLAY);
        // The Main Menu row returns.
        prefs.click(34, 136);
        assert_eq!(prefs.page, MAIN);
    }
}
