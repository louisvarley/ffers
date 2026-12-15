use crate::camera::{ship_axes, Camera, ViewMode, ViewState};
use crate::console::{Console, ShipSystems};
use crate::flight::{Flight, Mode};
use crate::hud::{
    PlayerHud, AUTOPILOT_POS, HUD_COLOUR, HULL_POS, SHIELDS_POS, TURRET_COLOUR, TURRET_POS,
};
use crate::indexed::{palette_rgb6, BitmapFont, IndexedImage, LOGICAL_HEIGHT, LOGICAL_WIDTH};
use crate::intro_text::IntroText;
use crate::messages::MessageLog;
use crate::model_lab::{LabView, ModelLab};
use crate::model_viewer::{AnimationInputs, Frame, ModelViewer, Shape, Solid, THRUST_GLOBAL};
use crate::modern3d::{HudShape, SurfaceLamps};
use crate::prefs::{self, Mark, Prefs};
use crate::scanner;
use crate::station::{self, DockRow, DockView, Screen as StationScreen, Status};
use crate::targeter;
use ffe_content::{AssetKind, VerifiedCache};
use ffe_core::model::JITTER_SEED;
use ffe_core::model_fill::{fill_polygon, fill_quad, fill_triangle};
use ffe_core::model_lighting::pack;
use ffe_core::model_line::{draw_curve, draw_line};
use std::cell::RefCell;
use std::io::Cursor;

// Each enhancement's drawing lives in its folder under `enhancements/`; the modules
// are declared here so they can reach the screen's own fields.
#[path = "enhancements/edge_indicator/view.rs"]
mod edge_indicator_view;
mod elite_ii;
mod first_intro;
#[path = "enhancements/flight_markers/view.rs"]
mod flight_markers_view;
mod flyby;
#[path = "enhancements/galaxy_map/modern.rs"]
mod galaxy_map_modern;
#[path = "enhancements/galaxy_map/view.rs"]
mod galaxy_map_view;
#[path = "enhancements/hyperspace/modern.rs"]
mod hyperspace_modern;
#[path = "enhancements/hyperspace/view.rs"]
mod hyperspace_view;
#[path = "enhancements/living_planets/traffic.rs"]
mod living_planets_traffic;
#[path = "enhancements/living_planets/view.rs"]
mod living_planets_view;
#[path = "enhancements/market_average/view.rs"]
mod market_average_view;
#[path = "enhancements/mission_tracker/view.rs"]
mod mission_tracker_view;
pub use elite_ii::EliteIi;
pub use flyby::{Flyby, Showcase};
mod modern_scene;
mod ship_flames;
mod stage;
pub use stage::sun_toward;
#[path = "enhancements/targeting_computer/view.rs"]
mod targeting_computer_view;

pub const WIDTH: usize = 640;
pub const HEIGHT: usize = 480;
pub(crate) const VIEW_HEIGHT: usize = 158;
/// The rows [`Screen::draw_pref_list`] has room for above its footer.
pub const PREF_LIST_ROWS: usize = 11;

/// A star, planet or moon seen as a lit disc: flight-space centre and radius, the
/// unit direction toward the light, and the palette indices (lit, dark).
#[derive(Debug, Clone, Copy)]
pub struct Disc {
    /// Original system object type (record +0x0a), when available.
    pub system_type: Option<u16>,
    /// A habitable world in an industrial and mining system: its sky and
    /// ground are polluted.
    pub polluted: bool,
    pub centre: [f64; 3],
    pub radius: f64,
    pub light: [f64; 3],
    pub colours: (u8, u8),
    pub star: bool,
    /// Stellar effective temperature from the generated object, when available.
    pub temperature: Option<u16>,
    /// The body's model and surface seed, when it has a drawable surface.
    pub model: Option<(u32, u32)>,
    /// The object's rows in flight space.
    pub orientation: [[f64; 3]; 3],
}

/// The speed dust's closest spacing: ten flight units (97 m).
const DUST_CELL: f64 = 10.0;
/// How many times farther apart each layer of speed dust is than the one before.
const DUST_SPREAD: f64 = 8.0;
/// How many spacings the speed dust reaches each way from the ship.
const DUST_REACH: u32 = 5;
/// The share of the speed dust's places that hold a mote.
const DUST_CHANCE: f64 = 0.85;
/// The longest a mote's streak may look, as a share of the focal length: about ten of the
/// original's 200 rows, however fast the ship or the clock goes.
const DUST_LONGEST: f64 = 0.04;

/// The pace the speed dust shows (log2 of spacings a second) for the closest layer's true pace:
/// the true one up to eight spacings a second, then rising gently to no more than 32, so a mote
/// never jumps more than about half a spacing between frames.
fn dust_pace(true_pace: f64) -> f64 {
    if true_pace <= 3.0 {
        true_pace
    } else {
        (3.0 + (true_pace - 3.0) * 0.2).min(5.0)
    }
}

/// Where a mote's streak ends: `tail` drawn in towards `head` (view space, `head` ahead of the
/// eye) until it looks no longer than [`DUST_LONGEST`].
fn dust_tail(head: [f64; 3], tail: [f64; 3]) -> [f64; 3] {
    let mut share = 1.0;
    for _ in 0..8 {
        let end: [f64; 3] = std::array::from_fn(|k| head[k] + (tail[k] - head[k]) * share);
        if end[2] <= head[2] * 0.1 {
            share *= 0.5;
            continue;
        }
        let looks =
            (end[0] / end[2] - head[0] / head[2]).hypot(end[1] / end[2] - head[1] / head[2]);
        if looks <= DUST_LONGEST * 1.02 {
            return end;
        }
        share *= DUST_LONGEST / looks;
    }
    head
}

/// A place of the speed dust, hashed (SplitMix64): the same place always holds the same mote.
fn dust_hash(at: [i64; 3], layer: usize) -> u64 {
    let mut z = (at[0] as u64)
        .wrapping_mul(0x9e37_79b9_7f4a_7c15)
        .wrapping_add((at[1] as u64).wrapping_mul(0xc2b2_ae3d_27d4_eb4f))
        .wrapping_add((at[2] as u64).wrapping_mul(0x1656_67b1_9e37_79f9))
        .wrapping_add(layer as u64);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// A star's glow when its colour is not known.
const STAR_WHITE: [u8; 3] = [255, 244, 228];

/// A star's colour from its drawn model: its most saturated colour (an orange or red star's
/// rim), or for a white star its brightest; never a green-led one.
fn star_hue(frame: &Frame) -> Option<[u8; 3]> {
    let mut colours: Vec<[u8; 3]> = frame.solids.iter().flatten().map(|s| s.rgb).collect();
    for shape in &frame.shapes {
        match shape {
            Shape::Fill(_, rgb)
            | Shape::Flat(_, rgb)
            | Shape::Polygon(_, rgb)
            | Shape::Spans(_, rgb)
            | Shape::Point(_, rgb) => colours.push(*rgb),
            Shape::Gouraud(_, corners) => colours.extend(corners.iter().copied()),
            _ => {}
        }
    }
    let value = |c: &[u8; 3]| c.iter().map(|v| f32::from(*v)).fold(0.0, f32::max);
    let saturation = |c: &[u8; 3]| {
        let high = value(c);
        let low = c.iter().map(|v| f32::from(*v)).fold(255.0, f32::min);
        if high > 0.0 {
            (high - low) / high
        } else {
            0.0
        }
    };
    // No star is green: a green-led colour is never its own.
    colours.retain(|[r, g, b]| g <= r || g <= b);
    let vivid = colours
        .iter()
        .filter(|c| saturation(c) > 0.25 && value(c) > 64.0)
        .max_by(|a, b| (saturation(a) * value(a)).total_cmp(&(saturation(b) * value(b))));
    let rgb = vivid.or_else(|| colours.iter().max_by(|a, b| value(a).total_cmp(&value(b))))?;
    Some(*rgb)
}

/// A station of the system in the flight view: its own model at its place in the
/// system, turning about its docking axis as F866 turns it (set by the caller each
/// frame).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SystemStation {
    /// Surface port metadata from the gameplay snapshot.
    pub surface: Option<SurfacePort>,
    pub model: u32,
    /// Centre in flight space.
    pub centre: [f64; 3],
    /// The object's rows in flight space.
    pub orientation: [[f64; 3]; 3],
    /// F866's signed speed byte (`+0xc8`); 0 does not turn.
    pub speed: i8,
    /// The station record's door word (`+0x9e`, global 1): 0 is open, 0xffff
    /// closed (F865).
    pub door: u16,
    /// The game tics the spin and the animation are taken at.
    pub tics: u32,
    /// The object's random seed (`+0xa0`, global words 2 and 3). Global 2's
    /// low bits pick the starport's pad colour (model 29's colour command,
    /// textures 1..17).
    pub seed: u32,
}

/// A station the player is docking at or launching from (`enhancement-27`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StationTunnel {
    /// Its [`SystemStation::centre`].
    pub centre: [f64; 3],
    /// How far its outer door is shown shut: 1 shut, 0 open.
    pub shut: f32,
    /// Docking, rather than launching.
    pub arriving: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SurfacePort {
    /// F650 pad centres in system millimetres. Enclosed ports have no pads.
    pub pads: [Option<[i64; 3]>; 8],
}

/// What a surface port is built for, taken from the system's record: the
/// population band, the market's character and the ground's climate.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PortSite {
    pub allegiance: u16,
    pub band: u8,
    pub character: ffe_core::planet::Character,
    pub tier: ffe_core::planet::Tier,
    pub climate: ffe_core::settlement::Climate,
}

/// The farthest a station is drawn from (millimetres from the eye): the viewer's
/// view space is 32-bit, and an orbital city is under a pixel beyond it.
const STATION_DRAW_RANGE: f64 = 2.0e9;

/// The fireball of a ship's blast in Modern, in flight units (about 90 m).
const BLAST_RADIUS: f64 = 9.0;
/// F942's half-size explosion of a light ship, as Modern draws it.
const SMALL_BLAST: f64 = 0.6;
/// How near the ground (flight units, about 1.5 km) a blast throws up an airless world's dust.
const GROUND_REACH: f64 = 150.0;
/// A hyperspace cloud or a blast the modern engine draws, waiting for its place among the
/// objects: how far it is from the eye, and what it is made of.
type LightShow = (f64, crate::modern_blast::Pieces);

/// The lift scene of a docking or launching stage (`ffe_core::lift`), drawn in the
/// front view after the outside world (or alone, inside the station).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiftView {
    pub objects: Vec<ffe_core::lift::Object>,
    /// Draw the stars, planets, stations and the ship first; false where only
    /// the lift is drawn (every stage view, F1069-F1087 and F1092).
    pub world: bool,
    /// The game tics the models' time word reads.
    pub tics: u32,
    /// The station's random seed (object `+0xa0`, global words 2 and 3): it picks the
    /// posters on the walls, so every station has its own.
    pub seed: u32,
    /// An open-air starport (`+0x14c` bit 5): global word 4 is 0 there, 1 in an orbital
    /// station (F1070).
    pub starport: bool,
}

/// The galaxy map as the screen draws it: the scene's shapes over the cabin art and the corner
/// and console texts (`galaxy_map`).
#[derive(Debug, Clone, Default)]
pub struct MapScene {
    pub shapes: Vec<Shape>,
    /// "Sector: x,y", at the lower left of the view.
    pub sector: String,
    /// The fuel the selected jump needs, or why it cannot be made.
    pub fuel: Option<String>,
    /// The game's date and time, in green at the top of the console text.
    pub date: String,
    /// The selected star's description, wrapped to the console text's width here.
    pub info: String,
    /// F7-F10's page (the system description, ...): drawn over the cabin in
    /// place of the 3D map.
    pub page: Option<crate::map_pages::Page>,
}

/// The system map page as the screen draws it (`system_map`): its frame over the
/// cabin art and the console's date.
#[derive(Debug, Clone, Default)]
pub struct SystemMapScene {
    pub frame: crate::system_map::Frame,
    /// The game's date and time, in green at the top of the console text.
    pub date: String,
}

/// The enhanced (flat) galaxy map as the screen draws it (`enhanced_map`).
#[derive(Debug, Clone, Default)]
pub struct EnhancedGalaxy {
    /// Every star dot: x, y, radius (pixels), colour (faction or danger).
    pub dots: Vec<(i32, i32, i32, u8)>,
    /// Whether the dots are sparse enough for the Modern engine to draw their
    /// soft glow; off when the map is crowded, where the glow costs more than
    /// it shows.
    pub star_glow: bool,
    /// System-name labels at screen points (inhabited systems and the selection).
    pub labels: Vec<(i32, i32, String)>,
    /// The star under the mouse: x, y, radius.
    pub hovered: Option<(i32, i32, i32)>,
    /// The route as projected points: the home first, then each waypoint.
    pub route: Vec<(i32, i32)>,
    /// Whether each leg of the route (the point after `route[i]`) can be flown
    /// with the range and the fuel left; a leg that cannot is drawn red.
    pub leg_ok: Vec<bool>,
    /// Waypoints (screen points) whose arrival strands the player: uninhabited
    /// and without the fuel to leave, drawn with a warning triangle.
    pub warnings: Vec<(i32, i32)>,
    /// The drive's reach circle radius about the home point.
    pub range_radius: i32,
    /// The player's own system: its projected point and the line to it from
    /// the middle of the view.
    pub home: (i32, i32),
    pub home_pointer: crate::enhancements::galaxy_map::Pointer,
    /// Sol's projected point (possibly off-view) and its distance from home.
    pub sol: (i32, i32, i32),
    pub sector: String,
    /// The grid under the stars (see `EnhancedMap::grid_lines`).
    pub grid: Vec<crate::enhancements::galaxy_map::GridLine>,
    pub date: String,
    /// The route's total distance and fuel, when a route is set.
    pub route_summary: Option<(String, u8)>,
    /// What hovering a star says (text and colour), drawn as a panel at the side of
    /// the view: its name and distance, whether it is inhabited, the original map's
    /// facts about it, how dangerous it is, its description and what a jump there needs.
    pub hover: Vec<(String, u8)>,
    /// Docking facilities in the hovered system, shown in the Modern hover card.
    pub hover_ports: Option<String>,
    /// What the jump there needs (the fuel in green, or why not in red): pinned to the
    /// bottom of the hover panel, with a gap above it, while `hover` scrolls.
    pub hover_footer: Vec<(String, u8)>,
    /// Real seconds the pointer has rested on the star: the clock the hover text scrolls on.
    pub hover_seconds: f64,
    /// What the dot colours mean: (colour, name).
    pub legend: Vec<(u8, &'static str)>,
    /// The controls along the top of the view, each kept whole on its line.
    pub hint: Vec<&'static str>,
    /// F7-F10's page (the system description, the sky, ...): drawn over the cabin in
    /// place of the map, as the original map's pages are.
    pub page: Option<crate::map_pages::Page>,
    /// `enhancement-17`: the active contracts' destinations.
    pub missions: Vec<crate::enhancements::galaxy_map::MissionMark>,
}

/// One commodity line of the station's market screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarketRow {
    pub name: String,
    pub price: i32,
    pub stock: i32,
    pub held: u16,
    /// `enhancement-19`: the commodity's galactic average price, when shown.
    pub average: Option<i32>,
}

/// The station's market as the docked screen shows it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MarketView {
    pub station: String,
    pub system: String,
    pub rows: Vec<MarketRow>,
    /// The first visible row (the original's `D9050`).
    pub scroll: usize,
    pub selected: usize,
    /// `enhancement-19`: the row the pointer is over, if any (an index into `rows`).
    pub hover: Option<usize>,
    pub cash: i32,
    pub used: i32,
    pub capacity: i32,
    /// F454's illegal-goods market: `station` holds the `0x98d7` company name
    /// instead of the starport name, and the title is that name alone.
    pub black_market: bool,
}

impl MarketView {
    pub fn dock_view(&self, visible: usize, projected: bool) -> DockView {
        let first = self.scroll.min(self.rows.len().saturating_sub(visible));
        let rows = self
            .rows
            .iter()
            .skip(first)
            .take(visible)
            .map(|row| {
                let columns = vec![
                    (
                        station::MARKET_PRICE_X,
                        format!("${}", crate::trade::credits(row.price)),
                        0x7d,
                    ),
                    (station::MARKET_STOCK_X, format!("{}t", row.stock), 0x7d),
                    (
                        station::MARKET_CARGO_X,
                        if row.held > 0 {
                            format!("{}t", row.held)
                        } else {
                            "-".to_owned()
                        },
                        0x2b,
                    ),
                ];
                DockRow {
                    main: row.name.clone(),
                    detail: row
                        .average
                        .filter(|_| projected)
                        .map(|average| format!("Avg ${}", crate::trade::credits(average))),
                    columns,
                    ..Default::default()
                }
            })
            .collect();
        DockView {
            screen: StationScreen::Market,
            title: if self.black_market {
                self.station.clone()
            } else {
                format!("{} Stockmarket", self.station)
            },
            rows,
            status: Status {
                cargo_used: self.used,
                cargo_capacity: self.capacity,
                cash: self.cash,
                ..Status::default()
            },
            scroll: first,
            selected: self.selected,
            total: self.rows.len(),
        }
    }

    /// The commodity whose galactic average is shown: the row under the pointer, else the
    /// selected one.
    pub fn readout_row(&self) -> usize {
        self.hover
            .filter(|row| *row < self.rows.len())
            .unwrap_or(self.selected)
    }
}

/// Rows of the market list shown at once (the original's 10-pixel rows from
/// y 15 to before y 148).
pub const MARKET_ROWS: usize = 13;

/// The controls button in the top bar: left edge and right edge (logical pixels).
/// F1066's hyperspace tunnel model.
pub const HYPERSPACE_MODEL: u32 = 0xa5;

pub const CONTROLS_BUTTON: (i32, i32) = (118, 236);

/// The autopilot buttons beside them: target the next body, fly to the locked one (and dock
/// at a station), stop.
pub const AUTOPILOT_BUTTONS: [(i32, i32, &str); 3] = [
    (154, 204, "TARGET"),
    (208, 268, "AUTOPILOT"),
    (272, 312, "STOP"),
];

/// Half the side of the Combat Targeting Computer's red target square.
const NPC_SQUARE_HALF: i32 = 10;
/// The length of each corner bracket of the red target square.
const NPC_SQUARE_ARM: i32 = 5;

/// The Modern head-up display's navigation green and combat red, softer than the palette's.
const HUD_NAVIGATION: [u8; 3] = [104, 255, 176];
const HUD_COMBAT: [u8; 3] = [255, 92, 80];

/// Half the side of the third-person aim reticle: smaller than the front view's
/// auto-targetter box (4) and combat circle (radius 6), so it marks the aim
/// without covering the ship the camera follows.
const THIRD_PERSON_RETICLE: i32 = 3;

/// The locked body as it shows in the view: its screen position, a pick radius in pixels,
/// and whether the autopilot is flying to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TargetMark {
    pub x: i32,
    pub y: i32,
    pub radius: i32,
    pub engaged: bool,
}

/// Modern flight cues for the current pirate attacker.
pub struct DogfightHud {
    pub label: String,
    pub detail: String,
    pub mark: Option<(i32, i32, i32)>,
    pub in_range: bool,
}

/// F1100's target readout: the target's screen position (`object+0x98/+0x9a`,
/// unclipped where possible), the converted range (`DATA_008882/3`), and the
/// off-screen state. The range number is in km or AU according to
/// [`TargetHud::au`]; `colour` is the COLPAL index F1099 passes (0x11 for the
/// navigation target's green, 0x10 for the combat target's red).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TargetHud {
    pub x: i32,
    pub y: i32,
    pub value: i32,
    pub au: bool,
    /// The target is behind the camera (F1100's 0x8000 screen words).
    pub behind: bool,
    /// The target is in front but has no valid screen words (F1100's
    /// out-of-range branch). Off-view targets with a projection use the arrow
    /// forms instead.
    pub offscreen: bool,
    /// F1099's COLPAL: [`crate::targeter::NAVIGATION_COLOUR`] or
    /// [`crate::targeter::COMBAT_COLOUR`] (0x5f in the missile view).
    pub colour: u8,
}

/// F1099's target shields/hull readout (`0x8625`/`0x8626`), when a ship target
/// carries them (`docs/notes/npc.md`). Stations and planets have no such state,
/// so this stays `None` for a body target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TargetDamage {
    /// Hull per-mille (`0..=1000`), F1099's `hull * 250 / mass`.
    pub hull: i32,
    /// Shield percent, or `None` when the target has no shield generator
    /// (`0x8626`).
    pub shields: Option<i32>,
    /// The descriptor's shield-strength word (`0x8625`'s last value).
    pub shield_strength: i16,
}

/// An object's name label in the flight view (the original F1108's text from
/// object `+0x124`). `centre` is in flight units, as the camera takes it.
#[derive(Debug, Clone, PartialEq)]
pub struct BodyLabel {
    pub name: String,
    pub centre: [f64; 3],
}

/// An NPC ship to draw in the system view: its model, centre and axes in flight
/// units, and whether F1536's shield-hit flash (model 0x9d) is showing.
#[derive(Debug, Clone, PartialEq)]
pub struct SystemShip {
    pub model: u32,
    pub centre: [f64; 3],
    pub axes: [[f64; 3]; 3],
    pub flash: bool,
    /// A destroyed ship: the ship model is gone; F942's effect draws instead.
    pub dead: bool,
}

/// An NPC's laser shot to draw: F1776's beam at the firing ship's gun
/// ([`crate::combat::npc_beam`]); `model` finds the gun's position words.
#[derive(Debug, Clone, PartialEq)]
pub struct ShipBeam {
    pub model: u32,
    pub centre: [f64; 3],
    pub axes: [[f64; 3]; 3],
    pub code: u8,
    pub length: u16,
}

/// A short-lived system effect to draw: F939's particle (model 0x9e), F942's
/// explosion (0x9b) or F926's debris pod (0x99).
#[derive(Debug, Clone, PartialEq)]
pub struct SystemEffect {
    pub model: u32,
    pub centre: [f64; 3],
    pub axes: [[f64; 3]; 3],
    /// Object global word 4 (`+0xa4`): F708/F709's countdown, which model
    /// 155's fragment branches read.
    pub timer: u16,
    /// Object global word 1 (`+0x9e`): F942's `0xffff` on the explosion,
    /// model 155's fragment size (`global1 >> 7`); 0 otherwise.
    pub size: u16,
    /// A hyperspace cloud (model 0x9a) left by an arrival rather than a departure.
    pub exit: bool,
    /// The effect model's scale shifted by its distance word, or `None` to
    /// draw at the model's own scale.
    pub scale: Option<u32>,
}

impl SystemEffect {
    /// One of the navigator's effects as the renderer draws it. `unit` is the
    /// original units per flight unit. The effect's distance word shifts its
    /// model's own scale (F939's sparks draw at +2 or -1).
    pub fn from_effect(
        scene: Option<&ModelViewer>,
        effect: &ffe_core::effects::Effect,
        unit: f64,
    ) -> Self {
        let scale = scene
            .filter(|_| effect.shift != 0)
            .and_then(|scene| scene.find(effect.model))
            .map(|model| (model.scale as i32 + i32::from(effect.shift)).max(0) as u32);
        Self {
            model: effect.model,
            centre: effect.position.map(|v| v as f64 / unit),
            axes: effect.axes(),
            timer: effect.timer,
            size: match effect.kind {
                ffe_core::effects::Kind::Explosion => ffe_core::effects::EXPLOSION_SIZE,
                // Clouds' ramp, debris pods' and sparks' cloned `+0x9e`.
                _ => effect.size,
            },
            exit: effect.exit,
            scale,
        }
    }
}

/// A missile object (F941, models 4..13) drawn through the same object renderer
/// as the ships. Missiles carry no flash or death marker.
#[derive(Debug, Clone, PartialEq)]
pub struct SystemMissile {
    pub model: u32,
    pub centre: [f64; 3],
    pub axes: [[f64; 3]; 3],
}

/// The retired port-only map buttons. Kept as constants so the integrator's
/// layout tests can see where the non-original UI used to be; nothing draws or
/// clicks them now (the original's navigation is the `n` console icon).
pub const MAP_BUTTONS: [(i32, i32, &str); 2] = [(2, 62, "SYSTEMS"), (66, 150, "THIS SYSTEM")];

/// F1775's background object: the nebula and star field (model 315).
const BACKGROUND_MODEL: u32 = 0x13b;
/// Unverified port depth; DOS F1775 supplies 0x200 directly (see parity-07 handoff).
const BACKGROUND_DEPTH: f64 = 0x2000 as f64;
/// F318's title colour (`DATA_008673`, the executed boot's index 34).
const STATUS_TITLE: u8 = 34;

/// F283's page: everything it prints, resolved by the game loop.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct EquipmentStatus {
    /// `0x9c04`: "SHIP EQUIPMENT STATUS - " and the ship's name.
    pub title: String,
    /// `0x9c12`'s three lines, columns split at F1399's tab stops by '\t'.
    pub status: Vec<String>,
    /// The fitted general equipment's names (`DATA_005106`) and whether each
    /// is damaged.
    pub equipment: Vec<(String, bool)>,
    /// The gun mounts: mount name (`0x9870..`), laser(s), and the tab x.
    pub lasers: Vec<(String, String, usize)>,
    /// `DATA_008686`: the first row each column shows when the list scrolls.
    pub scroll: usize,
}

/// F283's list layout for `count` fitted items: rows shown per column, the
/// column break and the furthest scroll (`DATA_008687`). Up to 16 items show
/// eight to a column; more scroll seven rows of two `(count + 1) / 2` columns.
pub fn equipment_rows(count: usize) -> (usize, usize, usize) {
    if count > 16 {
        let half = count.div_ceil(2);
        (7, half, half - 7)
    } else {
        (8, 8, 0)
    }
}

/// F286's page-0 hot areas (`DATA_005108`): (20..28, 112..123) is action 6,
/// one row on; (32..40, 112..123) is action 5, one row back.
pub fn equipment_scroll_click(x: i32, y: i32) -> Option<i32> {
    if !(112..=123).contains(&y) {
        return None;
    }
    if (20..=28).contains(&x) {
        Some(1)
    } else if (32..=40).contains(&x) {
        Some(-1)
    } else {
        None
    }
}

/// One line of F295's roster (`0x9c15`..`0x9c18`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RosterRow {
    /// The client, or "Fed.Military (by <date>)" / "Imp. Navy (by <date>)".
    pub client: String,
    /// The group size, "Parcel" or "-".
    pub group: String,
    pub destination: String,
    /// Whole credits.
    pub reward: u32,
}

/// One two-line entry of F316's outstanding contracts (`0x9c1e`..`0x9c22`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContractRow {
    /// "Kill <target>, return to <station>", wrapped to 120 pixels.
    pub contract: String,
    pub system: String,
    pub station: String,
    /// The deadline date.
    pub time: String,
    pub reward: u32,
    /// A mission script's record (kind 7): `contract` is the row the
    /// scripts gave, wrapped to 0x13b pixels with no other columns.
    pub wide: bool,
}

/// F313's crew roster page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrewRoster {
    /// Each member's F791 name and weekly salary (`0x9c19`, "$20.0").
    pub rows: Vec<(String, String)>,
    /// `0x9c1a`'s amount owed to the crew, when anything is (`+0x50d4`).
    pub owed: Option<String>,
    /// `0x9c1b`'s next payday ("Next wage due at midnight on ...").
    pub next_due: String,
    /// `0x9c1b`'s "Crew Needed (After Commander)" (`+0x502c`).
    pub needed: u8,
}

/// F313's hot areas: member `i`'s marker, eight pixels wide left of its name.
/// The first twelve names are at x 0x18, the rest at 0x72, from y 0x23 nine
/// pixels apart (`ffe.asm:24953-25006`). The click is action `0x80 + i`.
pub fn crew_click(x: i32, y: i32, count: usize) -> Option<usize> {
    (0..count.min(24)).find(|&i| {
        let column = if i < 12 { 0x18 } else { 0x72 };
        let top = 0x23 + 9 * (i % 12) as i32;
        (column - 20..=column - 12).contains(&x) && (top..=top + 8).contains(&y)
    })
}

/// One line of F317's mining equipment list (0xa200/0xa201).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MiningRow {
    /// The find (0xa202 + `+0x1f`) or "In Cargo Bay".
    pub status: String,
    pub system: String,
    pub planet: String,
    /// The hopper's tonnes; empty for a machine aboard.
    pub hopper: String,
}

/// F286's seven status pages in section order, as the port's console note
/// names them (F318's titles are `0x9c04..0x9c0a`).
pub const STATUS_TITLES: [&str; 7] = [
    "Ship equipment status.",
    "Commander profile.",
    "Crew roster.",
    "Cargo inventory.",
    "Passenger and small items roster.",
    "Outstanding contracts.",
    "Mining equipment list.",
];

/// F292: the sections F6..F12 (actions 0xf6..0xfc) select.
pub const STATUS_KEY_SECTIONS: [u8; 7] = [0, 1, 2, 4, 3, 5, 6];

/// F309's `DATA_005126`: the console record lit for each section (F6's 9
/// through F12's 3).
pub const STATUS_BUTTONS: [usize; 7] = [9, 8, 7, 5, 6, 4, 3];

/// A click on F294's cargo page (its hot areas).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CargoClick {
    /// The Refuel button at (120,15) (action `'r'`).
    Refuel,
    /// The jettison button beside the listed item (actions `0x80 + i`).
    Jettison(usize),
}

/// F294's hot areas for a page listing `items` commodities: the refuel button
/// (120..128, 15..23) and each item's button 12..4 pixels left of its name,
/// rows of 10 from y 35, twelve to a column at x 18 and 106. Edges inclusive.
pub fn cargo_click(x: i32, y: i32, items: usize) -> Option<CargoClick> {
    if (120..=128).contains(&x) && (15..=23).contains(&y) {
        return Some(CargoClick::Refuel);
    }
    (0..items.min(24)).find_map(|index| {
        let column = if index < 12 { 18 } else { 106 };
        let top = 35 + (index % 12) as i32 * 10;
        ((column - 12..=column - 4).contains(&x) && (top..=top + 8).contains(&y))
            .then_some(CargoClick::Jettison(index))
    })
}

/// F308: the page after `current` that has something to show, wrapping to
/// the equipment page. The profile always follows the equipment page.
pub fn next_status_section(current: u8, sections: &[bool; 7]) -> u8 {
    (current.saturating_add(1)..7)
        .find(|section| sections[usize::from(*section)])
        .unwrap_or(0)
}

/// The ship library's issue page (F80/F79): the journal's masthead bitmap,
/// F78's wrapped text, F81's `y` and `0xa601`'s "More ..." text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssueView {
    pub masthead: u32,
    pub text: Vec<u8>,
    pub y: i32,
    pub more: String,
}

impl IssueView {
    pub fn projection(
        &self,
        advance: impl Fn(u8) -> Option<i32>,
    ) -> crate::glass_dash::bulletin::Issue {
        use crate::journal_page::{self, TOP};
        let page = journal_page::layout(&self.text, self.y, advance);
        let mut text = String::new();
        let mut line = None;
        for glyph in page.glyphs.into_iter().filter(|glyph| glyph.y >= TOP) {
            if line.is_some_and(|y| y != glyph.y) {
                text.push('\n');
            }
            line = Some(glyph.y);
            text.push(char::from(glyph.code));
        }
        crate::glass_dash::bulletin::Issue {
            text,
            earlier: self.y < TOP,
            more: page.more_below,
        }
    }
}

/// The cabin pixels a bitmap on a docked or status page must not repeat, for
/// [`IndexedImage::blit_over`]: only Modern graphics replaces them with its own art.
fn behind(capture: bool, cabins: &[Vec<u32>], index: usize) -> &[u32] {
    if capture {
        &cabins[index]
    } else {
        &[]
    }
}

/// What every status page draws under its text: F956's cabin, F288's ship
/// and, on the equipment and cargo pages, F310's cargo/cabins/cash block.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct StatusBackdrop {
    pub hold: Status,
    pub cargo_block: bool,
    pub ship: u32,
    /// The game clock (65536 a second) for the model's animation.
    pub tics: u32,
    /// The time the status screen has been up (65536 a second): F293 turns
    /// the model only while it is.
    pub spin: u32,
    pub gear: u16,
}

/// What F439's View page draws this frame: the page (texts, model) and the
/// clock for the spin and the animation.
pub struct ShipViewFrame {
    pub skin_seed: u16,
    pub page: crate::ship_view::Page,
    /// The game clock (65536 a second) for the model's animation.
    pub tics: u32,
    /// The time the page has been up (65536 a second): F562 turns the model by
    /// it, the status page's spin.
    pub spin: u32,
}

/// A port town's ground: its station's seed and model, and the kind of world.
type PortKey = (u32, u32, u8);

/// What the weather has left lying about over the frames: snow settled on the
/// ground and objects, and how wet the ground is. Presentation only - it reads
/// the game clock and the precipitation at the eye, never a game random number.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct WeatherState {
    /// Settled snow, 0..1.
    snow: f32,
    /// Ground wetness, 0..1.
    wet: f32,
    /// The clock of the last advance, so each frame's own elapsed time is used.
    clock: f64,
}

impl WeatherState {
    /// One frame. `snowing` and `raining` are the precipitation strengths at the
    /// eye; `snow_ground` says the country itself is snow-covered, so snow settles
    /// there even between flurries. Rain soaks the ground quickly and it dries
    /// slowly; snow melts slowly once it stops.
    fn advance(&mut self, seconds: f64, snowing: f32, raining: f32, snow_ground: bool) {
        let dt = (seconds - self.clock).clamp(0.0, 0.1) as f32;
        self.clock = seconds;
        let target = if snowing > 0.0 {
            1.0
        } else if snow_ground {
            0.75
        } else {
            0.0
        };
        let rate = if target > self.snow { 0.6 } else { 0.02 };
        let step = dt * rate;
        self.snow = if self.snow < target {
            (self.snow + step).min(target)
        } else {
            (self.snow - step).max(target)
        };
        if raining > 0.0 {
            self.wet = (self.wet + dt * 0.8 * raining).min(1.0);
        } else {
            // A wet ground takes a few minutes of dry weather to dry.
            self.wet = (self.wet - dt / 150.0).max(0.0);
        }
    }
}

pub struct Screen {
    pub pixels: Vec<u32>,
    frame: Vec<u32>,
    /// `CABIN0..5.BMP`, the backdrops of the station and status screens.
    /// A missing one falls back to `CABIN0`.
    cabins: Vec<Vec<u32>>,
    /// F955's choice for the player's ship (`DATA_007224`).
    cabin_index: usize,
    panel: IndexedImage,
    font: BitmapFont,
    palette: [u32; 128],
    indexed: Box<[u8; 64000]>,
    stars: Vec<[f64; 3]>,
    /// The flight view's background: the original's space colour
    /// (`DATA_008815..817`, set by the Graphic Detail page), RGB.
    pub sky: u32,
    /// `DATA_008812`, the "Level of Shape Detail" the planet surfaces are
    /// generated at. The executed boot's default "High" is 1; the preference
    /// row is stored less one (see [`crate::prefs::SHAPE_DETAIL`]).
    pub surface_detail: i32,
    /// Build the runtime palette once per model render instead of once per frame
    /// (the port's earlier behaviour). Off by default; the before/after comparison in
    /// `docs/notes/palette.md` section 6 and its test switch it on.
    pub palette_build_per_object: bool,
    /// F1877's planet-atmosphere background (`DATA_008814..8817`) from the last
    /// frame's scene. The original clears the next upper view to it and leaves
    /// the stars out while it is set; `None` uses [`Screen::sky`].
    surface_sky: Option<u32>,
    /// The glyphs drawn since the presenter last took them, for the modern
    /// engine's replacement font ([`crate::modern::TextLayer`]).
    text_layer: crate::modern::TextLayer,
    /// The original's "Background stars" option; off leaves the sky empty.
    pub stars_visible: bool,
    /// The original's "Lock external view to ship" option (camera offset axis).
    pub lock_external: bool,
    /// Modern graphics with a GPU: the flight view's model faces are set aside for the modern
    /// engine (`crate::modern3d`) instead of being drawn into the frame. Set by the caller each
    /// frame; Classic leaves it off and the frame is the original's.
    pub capture: bool,
    /// While Modern captures a ship's model: its 2-D shapes with no face of their own
    /// (the landing-gear beams) are left to the FFED3D mesh, which has its own
    /// undercarriage, rather than painted beside it.
    capture_ship: bool,
    /// The Elite II intro's scene, drawn with the flight view's objects; the
    /// console and every readout are then left off.
    director: Option<elite_ii::Director>,
    director_error: Option<String>,
    /// F1751's detail words (`DATA_008812/8813`) from the Graphics page's "Level of Shape
    /// Detail" radio (`prefs::shape_detail_words`); the default High reads `[1, 1]`.
    pub shape_detail: [i32; 2],
    /// The faces set aside so far this frame, one batch per object.
    batches: Vec<Vec<Solid>>,
    city_geometry: Vec<(usize, Vec<ffe_render::MeshInstance>)>,
    glass_shells: Vec<(usize, crate::modern3d::GlassShell)>,
    footprints: Vec<crate::modern3d::Footprint>,
    /// Settlement paving moved with the ground levelled for a port, by the
    /// settlement's floors and how often that ground has changed.
    levelled_floors: std::collections::HashMap<(usize, u64), living_planets_view::LevelledFloors>,
    /// Paving being moved on a worker thread (it can take over a second for a big town), by the
    /// same key; until it arrives the settlement keeps the paving it had.
    levelling: std::collections::HashMap<
        (usize, u64),
        std::sync::mpsc::Receiver<living_planets_view::LevelledFloors>,
    >,
    /// The latest levelled paving of each settlement's floors (by the floors' address).
    levelled_latest: std::collections::HashMap<usize, living_planets_view::LevelledFloors>,
    /// Loose stones and grass round the settlements drawn.
    scatter: crate::modern_scatter::Scatter,
    /// Generated ground of the port towns seen, by station seed, model and kind.
    port_floors:
        std::collections::HashMap<PortKey, std::sync::Arc<Vec<crate::modern_floor::Chunk>>>,
    /// The lamps of the queued settlement faces, by batch.
    lamps: Vec<(usize, Vec<Option<SurfaceLamps>>)>,
    /// How much lamp light the settlements in view give the night air (0..1).
    settlement_glow: f32,
    /// Each batch's object model and view-space placement, for FFED3D's replacement models.
    batch_models: Vec<Option<crate::modern3d::Replacement>>,
    batch_ship_skins: std::collections::HashMap<usize, crate::ffed3d::ShipSkin>,
    facility_parts: std::collections::HashMap<usize, crate::modern3d::FacilityParts>,
    /// The planets' atmospheres so far this frame, by the batch they go over.
    atmospheres: Vec<(usize, crate::model_viewer::Shell)>,
    /// The light each object's batch was drawn in, by batch.
    lights: Vec<(usize, [i32; 3])>,
    /// Modern's clouds and blasts, by batch.
    volumes: Vec<(usize, Vec<ffe_render::Volume>)>,
    /// Those not yet placed among the objects, farthest last.
    light_shows: Vec<LightShow>,
    /// How much of the star each object's batch sees past the planets (1 all), by batch.
    eclipses: Vec<(usize, f32)>,
    /// The batches of the bodies (star, planets, moons) this frame.
    body_batches: Vec<usize>,
    /// The system's bodies this frame for the eclipses: camera-space centre and radius in
    /// flight units, and whether it is the star.
    casters: Vec<([f64; 3], f64, bool)>,
    /// The objects' view units per flight unit (`model_scale`), this frame.
    object_scale: f64,
    local_atmosphere: Option<(usize, f32)>,
    /// The model and seed of each world drawn as red desert (modern).
    arid_air: Vec<(u32, u32)>,
    /// Modern: the loose cover of the world under the port ahead.
    port_cover: u8,
    /// What the port's lit boards read.
    port_names: std::collections::HashMap<(u32, u32), String>,
    port_system_name: String,
    terrain_scales: Vec<(usize, f32)>,
    ground_bases: Vec<(usize, crate::modern3d::GroundBasis)>,
    terrain_streamer: Option<crate::modern_terrain::TerrainStreamer>,
    terrain_meshes: Vec<(usize, Vec<ffe_render::MeshInstance>)>,
    terrain_rivers: Vec<(usize, Vec<crate::modern_terrain::ViewRiver>)>,
    pub terrain_view_width: usize,
    terrain_approach: Option<(u32, u32, [f64; 3])>,
    clouds: Vec<(usize, ffe_render::Clouds)>,
    pub weather_seconds: f64,
    pub water_view: Option<crate::modern_water::WaterView>,
    pub weather_thunder: Option<(u32, u8)>,
    pub weather_override: crate::modern3d::WeatherOverride,
    /// An intro is being drawn: a planet whose ground tiles are not ready is drawn
    /// as Modern's globe, never as the original's model.
    pub(super) showcase: bool,
    /// Sol's bodies for the First Encounters intro's planets in Modern.
    intro_worlds: Option<first_intro::IntroWorlds>,
    /// Draw the next bodies as globes seen from space, without streamed ground.
    globe_only: bool,
    /// Drawing the bodies themselves (they cast the eclipses, and are not shaded by them).
    in_discs: bool,
    /// The star in view this frame, for the modern engine's glare and flare.
    star: Option<crate::modern3d::Star>,
    stellar_batches: Vec<(Option<usize>, crate::modern3d::Star)>,
    orbital_bodies: Vec<(usize, crate::modern_terrain::OrbitalBody)>,
    /// Each star's colour for its glow, glare and flare, by its model and seed: worked out once
    /// from a fixed close render of its model (`star_colour`), so it is the same from any angle
    /// or distance, and when the model is too far away to be drawn.
    star_colours: std::collections::HashMap<(u32, u32), [u8; 3]>,
    /// The Others page's "Space dust, clouds etc": with the modern engine, the speed dust
    /// ([`Self::speed_dust`]) in place of the original's dust clouds.
    pub dust_visible: bool,
    /// How a showcase turns the generated sky (a rotation, applied to the sky's axes).
    pub(crate) sky_turn: Option<[[f32; 3]; 3]>,
    /// The Elite II intro's title as Modern draws it, for the world being collected.
    title: Vec<ffe_render::Batch>,
    /// The Elite II intro's laser beams, held through their blinking.
    held_beams: elite_ii::HeldBeams,
    /// The Elite II intro's explosion in progress.
    blast: elite_ii::HeldBlast,
    /// For tests: the real seconds the next frame's speed dust takes instead of the clock's.
    pub dust_step: Option<f64>,
    /// How far the ship has gone in its own frame, for the speed dust (flight units), and when
    /// the dust was last drawn.
    dust_travel: [f64; 3],
    dust_clock: Option<std::time::Instant>,
    /// The speed dust this frame.
    dust: Vec<crate::modern3d::DustStreak>,
    /// The next object drawn gives off light (a beam, an explosion, a hit's sparks).
    emissive: bool,
    /// The batches that give off light, this frame.
    glowing: Vec<usize>,
    shared_depth: Vec<usize>,
    /// The next object drawn is on fire (an explosion).
    on_fire: bool,
    /// The batches on fire, this frame.
    burning: Vec<usize>,
    /// The generated sky for the modern engine, this frame.
    sky_view: Option<crate::modern3d::SkyView>,
    /// Their textures' bitmaps so far this frame, each once.
    bitmaps: Vec<crate::modern3d::WorldBitmap>,
    /// The bitmaps read so far, so they are not read again every frame.
    bitmap_memory: Vec<crate::modern3d::WorldBitmap>,
    /// Shapes an object draws after its first set-aside face (lights, glows, labels): in the
    /// original's painter order they lie over its faces, so they are drawn after the world
    /// phase, over the 3-D view.
    deferred: Vec<Shape>,
    /// Classic: the flight view's objects' shapes with their F1777 depth keys, in allocation
    /// order, while the original's one queue is being filled (see [`Self::flush_object_queue`]).
    object_queue: Option<Vec<(u32, Shape)>>,
    /// The last flight view's set-aside faces and world-phase frame (`capture` only).
    world: Option<crate::modern3d::World>,
    /// The last flight view's camera and projection, for the Modern engine's temporal
    /// filter: the next frame's reprojection is measured from them.
    modern_view: Option<(crate::camera::Camera, ffe_render::Projection)>,
    /// Snow settled and ground wetness carried between frames.
    weather: WeatherState,
    /// The system's bodies as discs (set by the caller each frame).
    pub discs: Vec<Disc>,
    /// The system's stations (set by the caller each frame, in system flight).
    pub stations: Vec<SystemStation>,
    /// `enhancement-25`: the settlements near the player on a populated planet
    /// (set by the caller each frame; empty when the enhancement is off).
    pub scenery: Vec<crate::navigation::Patch>,
    pub city_models: Option<std::sync::Arc<crate::modern_city::CityModels>>,
    /// Modern only: what a surface starport is built for (set by the caller).
    /// Its town grows on this kind of world, to this level of technology.
    pub port_site: Option<PortSite>,
    /// The seed of the Sol port where Modern stands the Eiffel Tower (Paris), when
    /// in Sol (set by the caller). Classic draws the original layouts.
    pub eiffel_port: Option<u32>,
    port_pads: Option<ffe_core::pads::Pads>,
    /// The system's NPC ships (set by the caller each frame).
    pub ships: Vec<SystemShip>,
    pub npc_ship_skins: Vec<crate::ffed3d::ShipSkin>,
    /// A scripted scene's engines and undercarriages, for the first of `ships`.
    ship_rigs: Vec<stage::Rig>,
    /// Modern's FFED3D ship art, read on demand, and the lift each ship model's
    /// art needs to rest on its collision sphere (model units along up).
    ship_art_source: Option<crate::art_source::ArtSource>,
    model_viewer_skin: Option<(u32, u32)>,
    ship_art: RefCell<Option<crate::ffed3d::Models>>,
    ship_anchors: RefCell<std::collections::HashMap<u32, Option<f64>>>,
    /// See [`stage::Stage::emblem`].
    emblem: Option<u32>,
    /// The system's short-lived visuals: F939 hit particles, F942 explosions
    /// and F926 debris (set by the caller each frame).
    pub effects: Vec<SystemEffect>,
    /// The missiles in flight (F941 objects), drawn by the same object renderer.
    pub missiles: Vec<SystemMissile>,
    /// The NPC ships' laser shots this frame (F1776 for their guns).
    pub ship_beams: Vec<ShipBeam>,
    /// The combat target (`DATA_007247`) is set: F1111 draws F1114's circle at
    /// the view centre.
    pub missile_lock: bool,
    /// The F1111 blink (`DATA_007252`): the circle flashes about once a second.
    pub missile_blink: bool,
    /// Direction toward the local star in flight space (`None` outside a system):
    /// ships, stations and lift objects are lit by it instead of the original's
    /// fixed default light. Planet discs carry their own light.
    pub sun: Option<[f64; 3]>,
    /// The market the docked screen shows; the prototype's one-item screen without it.
    pub market: Option<MarketView>,
    /// The docked services/shipyard/BBS screen of this frame.
    pub dock: Option<DockView>,
    /// The ship library's issue page of this frame (F79/F80), drawn in
    /// place of `dock`.
    pub issue: Option<IssueView>,
    /// F439's View page of a hull: the model spinning in the window at the
    /// left and the text blocks, drawn over the one-row ship list in `dock`.
    pub ship_view: Option<ShipViewFrame>,
    /// F343's services board on a starport pad (`0x30`): the same screen as the
    /// docked view, but drawn over the landed flight view. The console, scanner
    /// and message clock stay live; the flight HUD text is covered like the
    /// source's station screen. The ship's mode stays `Flight`.
    pub pad_services: bool,
    /// The lift scene to draw this frame, in a docking or launching sequence.
    pub lift: Option<LiftView>,
    /// How lit the boosters are, 0 to 1 (eased over a moment, not on and off):
    /// the ship's exhaust turns yellow and grows with it.
    pub boost: f32,
    /// The debug console's loose camera (`noclip`, `gta`): the world is drawn
    /// from it, with the player's ship in view and no cockpit marks.
    pub free_camera: Option<Camera>,
    pub port_preview: Option<crate::modern3d::PortPreview>,
    /// The view is from inside a station (a launch before the ship is in
    /// flight): the port's own status block and map buttons are left out.
    pub station_view: bool,
    /// The system and the station the player is at, for the docked screen and the top bar.
    pub system: String,
    pub station: String,
    /// The locked-on target and its range, for a body or an NPC ship.
    pub lock: String,
    /// Where the locked body shows in the view (set by the caller each frame).
    pub target_mark: Option<TargetMark>,
    /// Modern pirate threat label, range rate, projected bracket and laser range.
    pub dogfight_hud: Option<DogfightHud>,
    /// F274/F275's scanner contacts and the player's frame, when in flight.
    pub scanner: Option<scanner::View>,
    /// F1100's targeting tunnels for the locked target (`DATA_009024`/`025`).
    pub tunnels: Option<targeter::Tunnels>,
    /// F1111's blinking auto-targetter cursor (`DATA_007246`/`247`).
    pub targeter: Option<targeter::Cursor>,
    /// `DATA_007252`: the game second's parity, which blinks the targetter.
    pub blink: bool,
    /// The names the labels toggle draws over the view (the original's F1108).
    pub labels: Vec<BodyLabel>,
    /// F1109's readouts for the combat computer view (6); the caller fills
    /// them only in that view.
    pub combat_readouts: Vec<crate::combat_computer::Readout>,
    /// The galaxy map to draw instead of the flight view, when it is open.
    pub galaxy: Option<MapScene>,
    /// The enhanced (flat) galaxy map, drawn instead of [`Self::galaxy`] when
    /// the enhancement is on.
    pub enhanced_galaxy: Option<EnhancedGalaxy>,
    /// Hardware geometry for this frame's galaxy map (Modern graphics).
    pub map_vectors: Option<crate::galaxy_map::MapVectors>,
    /// The original's 3D system map, drawn in place of the galaxy map.
    pub system_map: Option<SystemMapScene>,
    /// The galaxy map's console selection (`F834`/`F840`), applied on top of
    /// the flight page while [`Screen::galaxy`] is set.
    pub map_console: crate::console::MapConsole,
    /// Whether a body is locked, for the autopilot buttons.
    pub has_lock: bool,
    /// The four mount lasers (`ship+0xd2..+0xd5`), for F1111's gunsight rule.
    pub lasers: [u8; 4],
    /// The beam to draw this frame (F1776's model 0x9c at the gun), when a shot fired.
    pub beam: Option<crate::combat::LaserBeam>,
    /// `enhancement-13`: draw the first-person laser as a fixed bottom-to-reticle
    /// sight line instead of the beam from the gun mount.
    pub fixed_laser: bool,
    /// `fixed_laser`'s line, held until the modern engine's world phase ends.
    pending_sight_line: Option<u32>,
    /// `enhancement-16`: F1112's velocity marker in every first-person view, and a
    /// retrograde marker opposite it.
    pub velocity_markers: bool,
    /// `enhancement-27`: draw Modern's lift and bay with the game's own interior.
    pub station_interiors: bool,
    /// What those interiors' screens show.
    pub station_channel: Option<std::sync::Arc<crate::enhancements::station_interiors::Channel>>,
    station_look: crate::enhancements::station_interiors::Style,
    /// The station whose tunnel those interiors show the player in, for this frame.
    pub station_tunnel: Option<StationTunnel>,
    /// The ship being brought into line for a docking, in that tunnel.
    pub station_align: Option<crate::enhancements::station_interiors::exit::Align>,
    /// `enhancement-17`: the most urgent contract's two tracker lines, and whether it is
    /// overdue (drawn red), for this frame.
    pub mission_tracker: Option<([String; 2], bool)>,
    /// F343's in-flight comms list: each row's text and whether it has a button.
    pub comms: Option<Vec<(String, bool)>>,
    /// The energy pool (`+0x11e`) and heat (`+0xea`) F270's first two bars show.
    pub energy: u32,
    pub heat: u16,
    /// The owner's fuel bar (tank plus hold) in F270's gauge units, for Modern;
    /// Classic keeps the energy bar above.
    pub fuel_gauge: u32,
    /// The Modern weapons reserve (the NRG bar), in F270's gauge units. Only
    /// Modern draws it; Classic keeps the energy bar above.
    pub nrg_gauge: u32,
    /// The drive byte (`+0xd0`) the energy bar scales by.
    pub drive: u8,
    /// F1100's target range text, when a target is locked.
    pub target_hud: Option<TargetHud>,
    /// F1099's target shields/hull text, when the target is a ship with that state.
    pub target_damage: Option<TargetDamage>,
    /// F1099's lines before the hull: the ship type and drive (0x8625/0x8626),
    /// or a hyperspace cloud's (0x8630..0x8632).
    pub target_info: Vec<String>,
    /// F1099's lines after the shields: "Hyp.Analyser" (0x862f), the bounty
    /// (0x8634).
    pub target_notes: Vec<String>,
    /// `enhancement-9`: the selected NPC's relative speed line, after the hull
    /// and shields. `None` (the original path) with the toggle off.
    pub target_speed: Option<String>,
    /// `enhancement-10`: the NPC targeting list's rows. Empty unless the
    /// enhancement is on and the list is open.
    pub combat_labels: Vec<crate::enhancements::targeting_computer::CombatLabel>,
    /// `enhancement-10`: draw the port-only NPC targeting button this frame.
    pub npc_button: bool,
    /// `enhancement-10`: draw the NPC targeting list this frame.
    pub npc_list_open: bool,
    /// The glass dashboard's radar contacts and scan target, set each frame by the main loop
    /// while that enhancement is on.
    pub glass_data: Option<crate::glass_dash::Data>,
    /// `enhancement-10`: the ship selected in the list, for the row highlight.
    pub npc_list_selected: Option<u32>,
    /// `enhancement-10`: the embedded button artwork, decoded once.
    npc_icon: Option<crate::enhancements::targeting_computer::NpcIcon>,
    npc_icon_pressed: Option<crate::enhancements::targeting_computer::NpcIcon>,
    /// `enhancement-11`: the off-view target arrow, when the toggle is on.
    pub edge_indicator: Option<crate::enhancements::edge_indicator::EdgeIndicator>,
    /// `enhancement-7`: draw F312's full medal list (all set bits, in two
    /// columns) instead of the port's first three.
    pub mission_fixes: bool,
    /// F1099's player text: shields, hull, Autopilot, Set/Act/Alt and the turret
    /// angles. The caller sets it each frame.
    pub hud: PlayerHud,
    /// The ship's equipment/status bytes the console lamps and equipment page
    /// read (`ship+0xc6..`, `player+0xe8..`).
    pub systems: ShipSystems,
    /// The message log the console's text window shows (`F271/F272/F273`).
    pub messages: MessageLog,
    /// Draw the log this frame. The navigation list / places screens can hide
    /// it without touching the ring, as the original's console does.
    pub messages_visible: bool,
    /// F312's F2 profile page, when it is open. The original draws it over the
    /// upper view; the console stays below.
    pub profile: Option<ffe_core::status::Profile>,
    /// F294's page: each commodity carried and its tonnes.
    pub cargo_inventory: Option<Vec<(String, u16)>>,
    /// F313's crew roster.
    pub crew_roster: Option<CrewRoster>,
    /// F295's passenger and small items roster.
    pub roster: Option<Vec<RosterRow>>,
    /// F316's outstanding contracts.
    pub contracts: Option<Vec<ContractRow>>,
    /// F317's mining equipment list.
    pub mining_list: Option<Vec<MiningRow>>,
    /// The cabin, model and cargo block under any status page.
    pub status_backdrop: Option<StatusBackdrop>,
    /// F2's page 0, F283's ship equipment status (drawn over the view).
    pub equipment_status: Option<EquipmentStatus>,
    /// The game date and time header `F272` writes before the entries.
    pub clock: String,
    /// The console's mutable `DATA_005100` state, derived from the view and ship
    /// each frame and drawn in table order.
    pub console: Console,
    modern_dashboard: Option<crate::modern_panel::Dashboard>,
    pub modern_console: bool,
    system_map_art: crate::ffed3d::Textures,
    /// F270's three bar bitmaps (primary 275, 274, 273), when cached.
    gauges: [Option<IndexedImage>; 3],
    /// The original console view icons (secondary bitmaps 63..81), when cached.
    icons: Vec<Option<IndexedImage>>,
    /// The navigation list's marker, primary bitmap 0x31.
    marker: Option<IndexedImage>,
    /// The primary bitmaps F851's body diagram blits (ids 11 to 42).
    diagram: Vec<Option<IndexedImage>>,
    diagram_art: crate::ffed3d::Textures,
    /// The docked screen's row button and arrows: primary bitmaps 0x2e, 0x2f
    /// and 0x30 (F328/F330).
    dock_icons: [Option<IndexedImage>; 3],
    /// The journals' masthead bitmaps (primary 0..5), F80's.
    mastheads: Vec<Option<IndexedImage>>,
    /// The SysMenu's on/off icon bitmaps (primary 0x2c/0x2d), when cached.
    prefs_on: Option<IndexedImage>,
    prefs_off: Option<IndexedImage>,
    /// F962's primary bitmap 0x42 (the "FIRST ENCOUNTERS" strip), cache v2+.
    intro_bitmap: Option<IndexedImage>,
    /// The raw credits and F1398 width table (cache v27).
    intro_text: Option<IntroText>,
    /// One-shot report for model 176's undefined-stack child basis (see
    /// `docs/notes/animation.md` section 1.2).
    intro_error_reported: bool,
    /// F1066's hyperspace view: the transit's animation word (model 0xa5's
    /// global 0) while a jump is under way; the caller sets it each frame.
    pub hyperspace: Option<u16>,
    /// `enhancement-15`: the transit's elapsed and whole real seconds, when the
    /// streaking view replaces F1066's tunnel; the caller sets it each frame.
    pub hyperspace_streaks: Option<(f64, f64)>,
    /// `enhancement-15`: real seconds since a streaking jump arrived and the jump's whole
    /// length, while the new view streaks into place
    /// ([`crate::enhancements::hyperspace::streaks::ARRIVAL_SECONDS`]); the caller sets it each frame.
    pub hyperspace_arrival: Option<(f64, f64)>,
    /// `enhancement-15`: real seconds left while the drive charges after H; the caller sets
    /// it each frame.
    pub hyperspace_charge: Option<f64>,
    /// `enhancement-15`: the ship is still turning to the jump's heading; the caller sets it
    /// each frame.
    pub hyperspace_aligning: bool,
    /// The star the drive is charging for, named in the "ALIGNING TO ..." label.
    pub hyperspace_target: Option<String>,
    /// The last flight view drawn (its scene, before the HUD): the streaking jump starts
    /// from it.
    last_view: Option<Vec<u32>>,
    /// The modern engine's: the flight scene a transit left from, and whether one is on.
    departure_scene: Option<Box<crate::modern3d::World>>,
    in_modern_jump: bool,
    jitter: Jitter,
}

/// The F1476 stream the flight scene's jittered vertices draw from (the
/// flickering ends of thruster plumes). The original runs one stream across all
/// drawn objects and frames; here it advances once per flight step, so a paused
/// picture holds still, and it never feeds the simulation (KNOWN_ISSUES).
#[derive(Debug, Clone, Copy)]
struct Jitter {
    /// Flight step the current frame's start state belongs to.
    tick: Option<u64>,
    /// State the current flight step's first object draws from.
    start: [u32; 2],
    /// State after the last drawn object, in draw order.
    cursor: [u32; 2],
}

fn indexed_bitmap(cache: &VerifiedCache, id: &str) -> Option<IndexedImage> {
    let record = cache.manifest().files.iter().find(|r| r.id == id)?;
    match record.asset {
        AssetKind::IndexedBitmap {
            width,
            height,
            offset_x,
            offset_y,
            masked_zero,
            ..
        } => IndexedImage::new(
            width,
            height,
            [offset_x, offset_y],
            masked_zero,
            cache.asset(id)?,
        )
        .ok(),
        _ => None,
    }
}

impl Default for Jitter {
    fn default() -> Self {
        Self {
            tick: None,
            start: JITTER_SEED,
            cursor: JITTER_SEED,
        }
    }
}

impl Screen {
    /// Extend the undercarriage rigs for the NPC models on outdoor pads.
    pub fn set_parked_ship_gear(&mut self, parked: &[bool]) {
        self.ship_rigs.clear();
        if parked.iter().any(|&down| down) {
            self.ship_rigs.extend(parked.iter().map(|&down| stage::Rig {
                thrust: 0.0,
                gear: if down { u16::MAX } else { 0 },
            }));
        }
    }

    pub fn new(cache: &VerifiedCache) -> Result<Self, String> {
        let asset = |id| {
            cache.asset(id).ok_or_else(|| {
                format!("The game content lacks {id}; check the game files in the launcher.")
            })
        };
        let panel_id = "base:bitmap/primary/043";
        let record = cache
            .manifest()
            .files
            .iter()
            .find(|record| record.id == panel_id)
            .ok_or("Cache lacks the original console panel.")?;
        let panel = match record.asset {
            AssetKind::IndexedBitmap {
                width: 320,
                height: 43,
                offset_x,
                offset_y,
                masked_zero,
                ..
            } => IndexedImage::new(320, 43, [offset_x, offset_y], masked_zero, asset(panel_id)?)?,
            _ => return Err("Invalid original console panel descriptor.".to_owned()),
        };
        let mut screen = Self::from_assets(
            asset("base:cockpit/cabin0")?,
            asset("base:font/main")?,
            panel,
            palette_rgb6(asset("base:palette/low")?)?,
        )?;
        screen.port_pads = cache
            .asset("base:gameplay/pads")
            .and_then(|bytes| ffe_core::pads::Pads::from_bytes(bytes).ok());
        for index in 1..6 {
            let cabin = cache
                .asset(&format!("base:cockpit/cabin{index}"))
                .and_then(|png| decode_cabin(png).ok())
                .unwrap_or_else(|| screen.cabins[0].clone());
            screen.cabins.push(cabin);
        }
        // F962's primary bitmap 0x42 and the raw credit/width assets (cache v27).
        screen.intro_bitmap = indexed_bitmap(cache, "base:bitmap/primary/066");
        screen.intro_text = IntroText::new(cache).ok();
        // Console bitmap ids 96 and up are the secondary table; the table has 251
        // entries, so the equipment page's 0x3a (268) and the lamps (up to 287)
        // are loaded too.
        screen.icons = (0..=0x15au32)
            .map(|id| {
                let index = id.checked_sub(96)?;
                let asset_id = format!("base:bitmap/secondary/{index:03}");
                let record = cache.manifest().files.iter().find(|r| r.id == asset_id)?;
                match record.asset {
                    AssetKind::IndexedBitmap {
                        width,
                        height,
                        offset_x,
                        offset_y,
                        masked_zero,
                        ..
                    } => IndexedImage::new(
                        width,
                        height,
                        [offset_x, offset_y],
                        masked_zero,
                        cache.asset(&asset_id)?,
                    )
                    .ok(),
                    _ => None,
                }
            })
            .collect();
        // The navigation list's 10x10 marker button (bitmap 0x31, primary table).
        screen.marker = indexed_bitmap(cache, crate::console::NAV_MARKER_BITMAP);
        screen.diagram = (0..=42)
            .map(|id| indexed_bitmap(cache, &format!("base:bitmap/primary/{id:03}")))
            .collect();
        screen.mastheads = (0..6)
            .map(|index| indexed_bitmap(cache, &format!("base:bitmap/primary/{index:03}")))
            .collect();
        screen.dock_icons = std::array::from_fn(|k| {
            let asset_id = format!("base:bitmap/primary/{:03}", 0x2e + k);
            let record = cache.manifest().files.iter().find(|r| r.id == asset_id)?;
            match record.asset {
                AssetKind::IndexedBitmap {
                    width,
                    height,
                    offset_x,
                    offset_y,
                    masked_zero,
                    ..
                } => IndexedImage::new(
                    width,
                    height,
                    [offset_x, offset_y],
                    masked_zero,
                    cache.asset(&asset_id)?,
                )
                .ok(),
                _ => None,
            }
        });
        // F270's three bars: bitmap ids 275 (energy), 274 (heat) and 273 (the
        // third value, DATA_008921, which this build leaves at zero). Ids 96 and
        // up are the secondary table.
        screen.gauges = crate::combat::GAUGE_BITMAPS.map(|id| {
            let index = id.checked_sub(96)?;
            let asset_id = format!("base:bitmap/secondary/{index:03}");
            let record = cache.manifest().files.iter().find(|r| r.id == asset_id)?;
            match record.asset {
                AssetKind::IndexedBitmap {
                    width,
                    height,
                    offset_x,
                    offset_y,
                    masked_zero,
                    ..
                } => IndexedImage::new(
                    width,
                    height,
                    [offset_x, offset_y],
                    masked_zero,
                    cache.asset(&asset_id)?,
                )
                .ok(),
                _ => None,
            }
        });
        // The SysMenu's own icon bitmaps: primary 0x2c ("on") and 0x2d
        // ("off"), 11x10 masked, drawn at the hot area's origin.
        let primary = |id: &str| -> Option<IndexedImage> {
            let asset_id = format!("base:bitmap/primary/{id}");
            let record = cache.manifest().files.iter().find(|r| r.id == asset_id)?;
            match record.asset {
                AssetKind::IndexedBitmap {
                    width,
                    height,
                    offset_x,
                    offset_y,
                    masked_zero,
                    ..
                } => IndexedImage::new(
                    width,
                    height,
                    [offset_x, offset_y],
                    masked_zero,
                    cache.asset(&asset_id)?,
                )
                .ok(),
                _ => None,
            }
        };
        screen.prefs_on = primary("044");
        screen.prefs_off = primary("045");
        Ok(screen)
    }

    /// The console view button under logical pixel (x, y), if any (`DATA_007684`
    /// hot areas), or the F1 cycle area.
    pub fn view_button(x: i32, y: i32) -> Option<ViewButton> {
        match crate::console::click(x, y)? {
            crate::console::Click::Front => Some(ViewButton::Select(ViewMode::Front)),
            crate::console::Click::Rear => Some(ViewButton::Select(ViewMode::Rear)),
            crate::console::Click::External => Some(ViewButton::Select(ViewMode::External)),
            crate::console::Click::Turret => Some(ViewButton::Turret),
            crate::console::Click::CycleView => Some(ViewButton::Cycle),
            _ => None,
        }
    }

    /// Any console click under logical pixel (x, y): `DATA_007684`'s hot areas.
    /// The port's map/autopilot buttons are retired for the original HUD.
    pub fn console_click(x: i32, y: i32) -> Option<crate::console::Click> {
        crate::console::click(x, y)
    }

    /// The body under logical pixel (x, y): of `bodies` (an index, its centre and radius in
    /// flight units), the one whose screen position is nearest the click and within its
    /// pick radius.
    pub fn pick(
        state: &Flight,
        views: &ViewState,
        scene: Option<&ModelViewer>,
        bodies: &[(usize, [f64; 3], f64)],
        (x, y): (i32, i32),
    ) -> Option<usize> {
        bodies
            .iter()
            .filter_map(|(index, centre, radius)| {
                let (sx, sy, reach) = Self::body_screen(state, views, scene, *centre, *radius)?;
                let miss = f64::from((sx - x).pow(2) + (sy - y).pow(2)).sqrt();
                (miss <= f64::from(reach)).then_some((*index, miss))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(index, _)| index)
    }

    /// Where a body shows in the view `state` and `views` give: its screen position and a
    /// pick radius in pixels (the body's own size, at least 10), when it is in front of
    /// the eye and on the view. `centre` and `radius` are in flight units.
    pub fn body_screen(
        state: &Flight,
        views: &ViewState,
        scene: Option<&ModelViewer>,
        centre: [f64; 3],
        radius: f64,
    ) -> Option<(i32, i32, i32)> {
        let (sx, sy, pixels) = Self::body_projection_pixels(state, views, scene, centre, radius)?;
        ((-20.0..340.0).contains(&sx) && (-20.0..178.0).contains(&sy)).then_some((
            sx as i32,
            sy as i32,
            pixels as i32,
        ))
    }

    /// F1100's target screen words (`object+0x98/+0x9a`) without F989's view
    /// bounds: where the body projects even when it is outside the 320x158 view.
    /// `None` when it is behind the eye. The range readout uses these to pick
    /// the off-view arrow form.
    pub fn body_projection(
        state: &Flight,
        views: &ViewState,
        scene: Option<&ModelViewer>,
        centre: [f64; 3],
    ) -> Option<(i32, i32)> {
        let (sx, sy, _) = Self::body_projection_pixels(state, views, scene, centre, 0.0)?;
        Some((sx as i32, sy as i32))
    }

    /// `centre` (flight units) in the view camera's frame: x right, y up,
    /// z forward, whether or not it is in front.
    pub fn camera_point(
        state: &Flight,
        views: &ViewState,
        scene: Option<&ModelViewer>,
        centre: [f64; 3],
    ) -> [f64; 3] {
        let stats = scene.and_then(|scene| scene.ship_stats(state.ship));
        let scale = scene.and_then(model_scale).unwrap_or(DEFAULT_MODEL_SCALE);
        Camera::new(state, views, stats.as_ref(), scale).point(centre)
    }

    fn body_projection_pixels(
        state: &Flight,
        views: &ViewState,
        scene: Option<&ModelViewer>,
        centre: [f64; 3],
        radius: f64,
    ) -> Option<(f64, f64, f64)> {
        let stats = scene.and_then(|scene| scene.ship_stats(state.ship));
        let scale = scene.and_then(model_scale).unwrap_or(DEFAULT_MODEL_SCALE);
        let camera = Camera::new(state, views, stats.as_ref(), scale);
        let [x, y, z] = camera.point(centre);
        if z <= 2.0 {
            return None;
        }
        let (sx, sy) = (160.0 + 256.0 * x / z, 79.0 - 256.0 * y / z);
        let pixels = (radius * 256.0 / z).clamp(10.0, 120.0);
        Some((sx, sy, pixels))
    }

    /// The logical 320x200 pixel under a mouse position in window client pixels
    /// (`Window::get_unscaled_mouse_pos`), for a client area of `size` showing the
    /// WIDTH x HEIGHT buffer with minifb's aspect-ratio stretch. `None` on the
    /// letterbox bars or outside the window.
    pub fn logical_point(x: f32, y: f32, size: (usize, usize)) -> Option<(i32, i32)> {
        let (window_width, window_height) = (size.0 as i32, size.1 as i32);
        if window_width <= 0 || window_height <= 0 {
            return None;
        }
        // As minifb's WM_PAINT places the picture.
        let aspect = WIDTH as f32 / HEIGHT as f32;
        let (mut width, mut height, mut left, mut top) = (window_width, window_height, 0, 0);
        if aspect > window_width as f32 / window_height as f32 {
            height = (window_width as f32 / aspect) as i32;
            top = (window_height - height) / 2;
        } else {
            width = (window_height as f32 * aspect) as i32;
            left = (window_width - width) / 2;
        }
        let (px, py) = (x - left as f32, y - top as f32);
        if width <= 0 || height <= 0 || px < 0.0 || py < 0.0 {
            return None;
        }
        let (lx, ly) = (
            (px * LOGICAL_WIDTH as f32 / width as f32) as i32,
            (py * LOGICAL_HEIGHT as f32 / height as f32) as i32,
        );
        (lx < LOGICAL_WIDTH as i32 && ly < LOGICAL_HEIGHT as i32).then_some((lx, ly))
    }

    /// F955: the cabin backdrop for the player's ship, chosen by its hull
    /// mass (`DATA_007222`'s bounds 32, 75, 300 and 1000 t); model `0x34`
    /// always gets `CABIN5`.
    pub fn select_cabin(&mut self, model: u32, mass: Option<u16>) {
        const BOUNDS: [i32; 4] = [0x20, 0x4b, 0x12c, 0x3e8];
        let index = if model == 0x34 {
            5
        } else {
            let mass = i32::from(mass.unwrap_or(0) as i16);
            BOUNDS.iter().take_while(|bound| mass >= **bound).count()
        };
        self.cabin_index = index.min(self.cabins.len() - 1);
    }

    pub fn from_assets(
        cabin_png: &[u8],
        font: &[u8],
        panel: IndexedImage,
        palette: [u32; 128],
    ) -> Result<Self, String> {
        let font = BitmapFont::new(font)?;
        let cabin = decode_cabin(cabin_png)?;
        let mut seed = 7u32;
        let mut number = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            f64::from(seed) / f64::from(u32::MAX) * 2.0 - 1.0
        };
        let stars = (0..800)
            .map(|_| [number() * 10000.0, number() * 10000.0, number() * 10000.0])
            .collect();
        Ok(Self {
            pixels: vec![0; WIDTH * HEIGHT],
            frame: vec![0; LOGICAL_WIDTH * LOGICAL_HEIGHT],
            cabins: vec![cabin],
            cabin_index: 0,
            panel,
            font,
            palette,
            indexed: Box::new([0; 64000]),
            stars,
            // `FUNC_000219_SysMenuInit`'s default: "Light Blue" (4), drawn as
            // the captured quantised palette entry (`#0c0c4c`).
            sky: prefs::space_colour_rgb(4),
            surface_detail: 1,
            palette_build_per_object: false,
            surface_sky: None,
            text_layer: Default::default(),
            stars_visible: true,
            lock_external: true,
            capture: false,
            capture_ship: false,
            shape_detail: [1, 1],
            batches: Vec::new(),
            city_geometry: Vec::new(),
            lamps: Vec::new(),
            settlement_glow: 0.0,
            director: None,
            director_error: None,
            batch_models: Vec::new(),
            batch_ship_skins: Default::default(),
            facility_parts: Default::default(),
            atmospheres: Vec::new(),
            lights: Vec::new(),
            volumes: Vec::new(),
            light_shows: Vec::new(),
            eclipses: Vec::new(),
            body_batches: Vec::new(),
            casters: Vec::new(),
            object_scale: 1.0,
            local_atmosphere: None,
            arid_air: Vec::new(),
            port_cover: 0,
            port_names: Default::default(),
            port_system_name: String::new(),
            terrain_scales: Vec::new(),
            ground_bases: Vec::new(),
            terrain_streamer: None,
            terrain_meshes: Vec::new(),
            terrain_rivers: Vec::new(),
            terrain_view_width: 640,
            terrain_approach: None,
            clouds: Vec::new(),
            weather_seconds: 0.0,
            water_view: None,
            weather_thunder: None,
            weather_override: Default::default(),
            showcase: false,
            free_camera: None,
            port_preview: None,
            intro_worlds: None,
            globe_only: false,
            in_discs: false,
            star: None,
            stellar_batches: Vec::new(),
            orbital_bodies: Vec::new(),
            star_colours: std::collections::HashMap::new(),
            dust_visible: true,
            sky_turn: None,
            title: Vec::new(),
            held_beams: Default::default(),
            blast: Default::default(),
            dust_step: None,
            dust_travel: [0.0; 3],
            dust_clock: None,
            dust: Vec::new(),
            emissive: false,
            glowing: Vec::new(),
            shared_depth: Vec::new(),
            on_fire: false,
            burning: Vec::new(),
            sky_view: None,
            bitmaps: Vec::new(),
            bitmap_memory: Vec::new(),
            deferred: Vec::new(),
            object_queue: None,
            world: None,
            modern_view: None,
            weather: WeatherState::default(),
            discs: Vec::new(),
            stations: Vec::new(),
            scenery: Vec::new(),
            city_models: None,
            port_site: None,
            eiffel_port: None,
            glass_shells: Vec::new(),
            footprints: Vec::new(),
            levelled_floors: Default::default(),
            levelling: Default::default(),
            levelled_latest: Default::default(),
            scatter: Default::default(),
            port_floors: Default::default(),
            port_pads: None,
            ships: Vec::new(),
            npc_ship_skins: Vec::new(),
            ship_rigs: Vec::new(),
            ship_art_source: None,
            model_viewer_skin: None,
            ship_art: RefCell::new(None),
            ship_anchors: RefCell::new(std::collections::HashMap::new()),
            emblem: None,
            effects: Vec::new(),
            missiles: Vec::new(),
            ship_beams: Vec::new(),
            missile_lock: false,
            missile_blink: false,
            sun: None,
            market: None,
            dock: None,
            issue: None,
            ship_view: None,
            mastheads: Vec::new(),
            pad_services: false,
            lift: None,
            boost: 0.0,
            station_view: false,
            target_mark: None,
            dogfight_hud: None,
            scanner: None,
            tunnels: None,
            targeter: None,
            blink: false,
            labels: Vec::new(),
            combat_readouts: Vec::new(),
            galaxy: None,
            enhanced_galaxy: None,
            map_vectors: None,
            system_map: None,
            map_console: crate::console::MapConsole::default(),
            has_lock: false,
            lasers: [0; 4],
            beam: None,
            fixed_laser: false,
            pending_sight_line: None,
            velocity_markers: false,
            station_interiors: false,
            station_channel: None,
            station_look: Default::default(),
            station_tunnel: None,
            station_align: None,
            mission_tracker: None,
            comms: None,
            energy: 0,
            heat: 0,
            fuel_gauge: 0,
            nrg_gauge: 0,
            drive: 0,
            target_hud: None,
            target_damage: None,
            target_info: Vec::new(),
            target_notes: Vec::new(),
            target_speed: None,
            combat_labels: Vec::new(),
            npc_button: false,
            npc_list_open: false,
            glass_data: None,
            npc_list_selected: None,
            npc_icon: None,
            npc_icon_pressed: None,
            edge_indicator: None,
            mission_fixes: false,
            hud: PlayerHud::default(),
            systems: ShipSystems::default(),
            messages: MessageLog::new(),
            messages_visible: true,
            profile: None,
            cargo_inventory: None,
            crew_roster: None,
            roster: None,
            contracts: None,
            mining_list: None,
            status_backdrop: None,
            equipment_status: None,
            clock: String::new(),
            console: Console::new(),
            modern_dashboard: None,
            modern_console: false,
            system_map_art: Default::default(),
            gauges: [None, None, None],
            system: String::new(),
            station: String::new(),
            lock: String::new(),
            icons: Vec::new(),
            marker: None,
            diagram: Vec::new(),
            diagram_art: Default::default(),
            dock_icons: [None, None, None],
            prefs_on: None,
            prefs_off: None,
            intro_bitmap: None,
            intro_text: None,
            intro_error_reported: false,
            hyperspace: None,
            hyperspace_streaks: None,
            hyperspace_arrival: None,
            hyperspace_charge: None,
            hyperspace_aligning: false,
            hyperspace_target: None,
            last_view: None,
            departure_scene: None,
            in_modern_jump: false,
            jitter: Jitter::default(),
        })
    }

    fn pixel(&mut self, x: i32, y: i32, colour: u8) {
        if (0..320).contains(&x) && (0..200).contains(&y) {
            self.frame[y as usize * 320 + x as usize] = self.palette[usize::from(colour)];
        }
    }

    /// F270's three bars at y161: the energy pool scaled by the drive, the laser
    /// heat, and the third value (always zero in this build). Each is clipped
    /// from the top at `0xad - (value * 12 >> 16)`.
    fn draw_gauges(&mut self) {
        // Modern's NRG bar is the ship's own reserve (fuel is kept for FTL);
        // Classic keeps F929's shared energy pool.
        let energy = if self.capture {
            self.nrg_gauge
        } else {
            ffe_core::laser::energy_gauge(self.energy, self.drive)
        };
        let values = [energy, u32::from(self.heat), 0];
        for (index, value) in values.into_iter().enumerate() {
            if let Some(icon) = self.gauges[index].as_ref() {
                let ymin = 0xad - ffe_core::laser::gauge_height(value);
                icon.blit_clipped(&mut self.indexed, [249, 242, 237][index], 161, ymin);
            }
        }
    }

    /// The player's firing beam in the flight view: F1776's model, or
    /// `enhancement-13`'s fixed sight line.
    fn draw_flight_beam(
        &mut self,
        state: &Flight,
        view: ViewMode,
        scene: Option<&ModelViewer>,
        camera: &Camera,
    ) {
        let camera = *camera;
        let Some(beam) = self.beam.filter(|_| beam_visible(view)) else {
            return;
        };
        if self.fixed_laser && first_person_view(view) {
            self.draw_fixed_sight(state, scene, &camera, &beam);
        } else if let Some(scene) = scene {
            self.draw_beam(scene, state, &beam, &camera);
        }
    }

    /// `enhancement-13`: a fixed sight line from the foot of the view to the
    /// reticle, the Saker's look, instead of the beam from the gun mount.
    /// Modern lights it as the other shots are, a stroke of light in the 3-D
    /// view that thins to the reticle; without a scene the original 2-D line
    /// takes the laser's colour and waits for the world phase to end.
    fn draw_fixed_sight(
        &mut self,
        state: &Flight,
        scene: Option<&ModelViewer>,
        camera: &Camera,
        beam: &crate::combat::LaserBeam,
    ) {
        if let (true, Some(scene)) = (self.capture, scene) {
            self.draw_modern_beam(scene, state, beam, camera, true);
            return;
        }
        // The line takes the colour of the laser fitted: the beam model's ray
        // is red, orange, white, yellow, blue or green by laser type.
        let colour = scene
            .and_then(|scene| self.render_beam(scene, state, beam, camera))
            .and_then(|frame| ray_colour(&frame.shapes));
        let value = colour.unwrap_or(self.palette[0x5f]);
        if self.capture {
            // Modern without a scene: it lies over the 3-D view, so it waits
            // for the world phase to end.
            self.pending_sight_line = Some(value);
        } else {
            self.draw_sight_line(value);
        }
    }

    /// F1776's visible beam: model 0x9c (156) at the gun, oriented along the
    /// mount's axes. Modern lights the same shot as a stroke of light instead.
    fn draw_beam(
        &mut self,
        scene: &ModelViewer,
        state: &Flight,
        beam: &crate::combat::LaserBeam,
        camera: &Camera,
    ) {
        if self.capture {
            self.draw_modern_beam(scene, state, beam, camera, false);
            return;
        }
        if let Some(frame) = self.render_beam(scene, state, beam, camera) {
            self.emissive = true;
            self.draw_frame(scene, &frame);
            self.emissive = false;
        }
    }

    /// Modern's shot: the beam model still runs, for its colour and so that the jitter stream
    /// advances as drawing it does, but its faces are left out for a stroke of light
    /// ([`crate::modern_laser`]) from the gun to where the ray ended. With `sight` (the fixed
    /// laser sight of the views from the cockpit) the stroke rises from the foot of the view
    /// to the reticle instead, as the same light and no flash at a gun that is not seen.
    fn draw_modern_beam(
        &mut self,
        scene: &ModelViewer,
        state: &Flight,
        beam: &crate::combat::LaserBeam,
        camera: &Camera,
        sight: bool,
    ) {
        let Some(frame) = self.render_beam(scene, state, beam, camera) else {
            return;
        };
        let scale = model_scale(scene).unwrap_or(DEFAULT_MODEL_SCALE);
        let colour = ray_colour(&frame.shapes).map_or([255, 60, 40], |rgb| {
            [(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8]
        });
        let hit = beam.length != crate::combat::MISS_LENGTH;
        // F931 keeps a hit's distance >> 7 in position units; a miss runs on to its range.
        let reach = f64::from(beam.length) * 128.0 / crate::original_flight::UNITS_PER_FLIGHT_UNIT;
        let end: [f64; 3] = std::array::from_fn(|k| beam.origin[k] + beam.axes[2][k] * reach);
        let view = |at: [f64; 3]| camera.point(at).map(|v| (v * scale) as f32);
        let code = beam.code.unwrap_or(self.lasers[beam.mount]);
        let metre = (scale * 1000.0 / crate::original_flight::UNITS_PER_FLIGHT_UNIT) as f32;
        let (from, to) = if sight {
            // The foot of the view is a little under a third of the depth below the eye's
            // line; the reticle is straight ahead.
            let near = metre * crate::modern_laser::SIGHT_FOOT;
            let ahead = (reach * scale) as f32;
            ([0.0, -near * 0.3, near], [0.0, 0.0, ahead.max(near * 2.0)])
        } else {
            (view(beam.origin), view(end))
        };
        let shot = crate::modern_laser::Shot {
            from,
            to,
            colour,
            hit,
            muzzle: !sight,
            beam: code >= ffe_core::laser::BEAM_1MW,
            seed: flight_tics(state),
            metre,
        };
        self.place_light_show(crate::modern_laser::pieces(&shot), None);
    }

    /// The beam model's frame for `beam`, with the jitter stream advanced as drawing it does.
    fn render_beam(
        &mut self,
        scene: &ModelViewer,
        state: &Flight,
        beam: &crate::combat::LaserBeam,
        camera: &Camera,
    ) -> Option<Frame> {
        let scale = model_scale(scene).unwrap_or(DEFAULT_MODEL_SCALE);
        let rows = beam.axes.map(|axis| camera.direction(axis));
        // F1776 copies the firing object (`F1533`, 0x152 bytes) and changes only
        // the model to 0x9c. The copy's `+0x7e` is the object's extra render
        // shift, which is 0 for the player (read from the executed original at
        // the shot, `docs/KNOWN_ISSUES.md`), not the ship's model scale, so the
        // beam is drawn at model 156's *own* scale 17, where its vertices are in
        // position units and the ray ends on the hit point. Drawing it at the
        // ship's scale 8 made the beam 512 times too small: a short stub that
        // pointed wherever the ship did. At the right scale the Eagle's front
        // view shows the original's large wedge from the crosshair to the foot
        // of the view, and the Saker's a one-pixel ray.
        let view_origin = camera.point(beam.origin);
        let origin = view_origin.map(|v| v * scale);
        let light = self.scene_light(scene, camera);
        let code = beam.code.unwrap_or(self.lasers[beam.mount]);
        self.beam_model(
            scene,
            rows,
            origin,
            light,
            flight_tics(state),
            code,
            beam.length,
        )
    }

    /// Model 0x9c from `origin` (view space, model units) along `rows`, for a laser of `code`
    /// whose ray is F931's `length`. Every laser the game shows is drawn by this: flight's and
    /// the intros'.
    #[allow(clippy::too_many_arguments)]
    fn beam_model(
        &mut self,
        scene: &ModelViewer,
        rows: [[f64; 3]; 3],
        origin: [f64; 3],
        light: [f64; 3],
        tics: u32,
        code: u8,
        length: u16,
    ) -> Option<Frame> {
        let mut inputs = AnimationInputs::original(tics, 0, &scene.shades());
        inputs.jitter = self.jitter.cursor;
        // F1776 stores the mount's laser type at `+0xa4` (global 4), which
        // picks the flash and ray; F931 left the shot's length at `+0xe6`
        // (global 37). The ray's far end is the gun plus 0x40 << 17 (the
        // model's own scale, F931's 0x7fffff range) times length / 0x10000,
        // so a hit's `distance >> 7` ends it on the target.
        inputs.globals[4] = u16::from(code);
        inputs.globals[37] = length;
        let frame = scene
            .render_scene_with_scale(
                crate::combat::BEAM_MODEL,
                None,
                rows,
                origin,
                light,
                &inputs,
            )
            .ok()?;
        self.jitter.cursor = frame.jitter;
        Some(frame)
    }

    /// F1111's fixed gunsight: secondary bitmap 1 (id 97) at (129,48), drawn
    /// only in the views F1099 does not skip (not external or combat) and only
    /// when that view's mount has a laser (`ship+0xd2+view`).
    fn gunsight_mount(&self, view: ViewMode) -> Option<usize> {
        let mount = match view {
            ViewMode::Front => 0,
            ViewMode::Rear => 1,
            ViewMode::TopTurret => 2,
            ViewMode::BottomTurret => 3,
            // F1099 skips F1111 in external, the missile view and the combat
            // computer (the missile view jumps over the whole HUD block).
            ViewMode::External | ViewMode::Missile | ViewMode::Combat => return None,
        };
        (self.lasers[mount] != 0).then_some(mount)
    }

    fn draw_gunsight(&mut self, view: ViewMode, state: &Flight, camera: &Camera) {
        if view == ViewMode::External {
            self.draw_third_person_reticle(state, camera);
            return;
        }
        if self.gunsight_mount(view).is_none() {
            return;
        }
        if let Some(Some(icon)) = self.icons.get(crate::combat::GUNSIGHT_BITMAP as usize) {
            let before = self.crisp_start();
            icon.blit_colours(&mut self.frame, &self.palette, 129, 48);
            self.crisp_end(before, || HudShape::gunsight([129.0, 48.0]).to_vec());
        }
        self.draw_targeter_cursor(view);
        // F1111: the combat target (`DATA_007247`) draws F1114's circle at
        // (0x9f,0x4f) with F1612's radius word 0xc (halved to 6) in colour
        // 0x10, while F1113's blink is on (`ffe.asm:81967-81991`).
        if self.missile_lock && self.missile_blink {
            let before = self.crisp_start();
            self.circle(0x9f, 0x4f, 0x0c, targeter::COMBAT_COLOUR);
            let rgb = self.rgb(targeter::COMBAT_COLOUR);
            self.crisp_end(before, || vec![HudShape::circle((0x9f, 0x4f), 6.0, rgb)]);
        }
    }

    /// The third-person aim point: the ship's nose projected on the view, drawn
    /// as a small box reticle instead of the front view's fixed gunsight, which
    /// F1099 skips in the external view. Red while a target is locked, green
    /// otherwise. Modern only; Classic keeps the original's bare external view.
    fn draw_third_person_reticle(&mut self, state: &Flight, camera: &Camera) {
        if !self.modern_hud() {
            return;
        }
        let nose = crate::camera::ship_axes(state)[2];
        let Some((x, y)) = camera.project(nose, false) else {
            return;
        };
        if !(0..320).contains(&x) || !(0..VIEW_HEIGHT as i32).contains(&y) {
            return;
        }
        let (colour, rgb) = if self.has_lock {
            (targeter::COMBAT_COLOUR, HUD_COMBAT)
        } else {
            (targeter::NAVIGATION_COLOUR, HUD_NAVIGATION)
        };
        let value = self.palette[usize::from(colour)];
        let before = self.crisp_start();
        for (from, to) in targeter::box_edges(x, y, THIRD_PERSON_RETICLE) {
            self.line_value(from, to, value);
        }
        self.crisp_end(before, || {
            HudShape::reticle(
                [x as f32 + 0.5, y as f32 + 0.5],
                THIRD_PERSON_RETICLE as f32,
                rgb,
                1.0,
            )
        });
    }

    /// A palette colour as red, green and blue.
    fn rgb(&self, index: u8) -> [u8; 3] {
        let value = self.palette[usize::from(index)];
        [(value >> 16) as u8, (value >> 8) as u8, value as u8]
    }

    /// Whether the modern engine draws this frame's head-up display shapes.
    fn modern_hud(&self) -> bool {
        self.capture && self.world.is_some()
    }

    /// With the modern engine, the frame before a HUD shape that [`Self::crisp_end`] draws crisp.
    fn crisp_start(&self) -> Option<Vec<u32>> {
        (self.capture && self.world.is_some()).then(|| self.frame.clone())
    }

    /// With the modern engine, the HUD shape just drawn is drawn crisp over the 3-D view instead:
    /// the pixels it put down let the 3-D view through (the world's `crisp`), and the
    /// modern engine draws `shapes` over them at the output's resolution.
    fn crisp_end(&mut self, before: Option<Vec<u32>>, shapes: impl FnOnce() -> Vec<HudShape>) {
        let (Some(before), Some(world)) = (before, self.world.as_mut()) else {
            return;
        };
        if world.crisp.is_empty() {
            world.crisp = vec![None; self.frame.len()];
        }
        for ((now, was), crisp) in self.frame.iter().zip(&before).zip(&mut world.crisp) {
            if now != was {
                *crisp = Some(*now);
            }
        }
        world.hud.extend(shapes());
    }

    /// F1111's auto-targetter cursor, drawn after the gunsight: `DATA_007246`'s
    /// navigation box or `DATA_007247`'s combat circle, both only while
    /// `DATA_007252`'s blink phase is on.
    fn draw_targeter_cursor(&mut self, view: ViewMode) {
        if !self.blink || self.gunsight_mount(view).is_none() {
            return;
        }
        let Some(cursor) = self.targeter else {
            return;
        };
        if let (targeter::Cursor::Navigation, true) = (cursor, self.modern_hud()) {
            let ((x, y), half) = targeter::CURSOR_BOX;
            let centre = [x as f32 + 0.5, y as f32 + 0.5];
            if let Some(world) = self.world.as_mut() {
                let shapes = HudShape::reticle(centre, half as f32, HUD_NAVIGATION, 1.0);
                world.hud.extend(shapes);
            }
            return;
        }
        let before = self.crisp_start();
        match cursor {
            targeter::Cursor::Navigation => {
                let value = self.palette[usize::from(targeter::NAVIGATION_COLOUR)];
                let ((x, y), half) = targeter::CURSOR_BOX;
                for (from, to) in targeter::box_edges(x, y, half) {
                    self.line_value(from, to, value);
                }
                let rgb = self.rgb(targeter::NAVIGATION_COLOUR);
                self.crisp_end(before, || vec![HudShape::square((x, y), half, rgb)]);
            }
            targeter::Cursor::Combat => {
                let value = self.palette[usize::from(targeter::COMBAT_COLOUR)];
                let ((x, y), radius) = targeter::CURSOR_CIRCLE;
                for (px, py) in targeter::circle((x, y), radius) {
                    if (0..320).contains(&px) {
                        self.frame[py as usize * 320 + px as usize] = value;
                    }
                }
                let rgb = self.rgb(targeter::COMBAT_COLOUR);
                self.crisp_end(before, || {
                    vec![HudShape::circle((x, y), radius as f32, rgb)]
                });
            }
        }
    }

    /// F1100/F1113's targeting tunnels: four nested squares on the line from the
    /// view centre to the locked target, in the target's colour.
    fn draw_target_tunnels(&mut self) {
        let Some(tunnels) = self.tunnels else {
            return;
        };
        if self.modern_hud() {
            let rgb = if tunnels.colour == targeter::NAVIGATION_COLOUR {
                HUD_NAVIGATION
            } else {
                HUD_COMBAT
            };
            let boxes = targeter::tunnels(tunnels);
            let widest = boxes.iter().map(|b| b.half).max().unwrap_or(1).max(1);
            if let Some(world) = self.world.as_mut() {
                for boxed in boxes {
                    let centre = [boxed.x as f32 + 0.5, boxed.y as f32 + 0.5];
                    // The small boxes by the target are the brightest.
                    let strength = 1.0 - 0.55 * boxed.half as f32 / widest as f32;
                    let shapes = HudShape::reticle(centre, boxed.half as f32, rgb, strength);
                    world.hud.extend(shapes);
                }
            }
            return;
        }
        let value = self.palette[usize::from(tunnels.colour)];
        for boxed in targeter::tunnels(tunnels) {
            for (from, to) in targeter::box_edges(boxed.x, boxed.y, boxed.half) {
                self.line_value(from, to, value);
            }
        }
    }

    /// F272's scanner orientation overlay: secondary 254..261 at (101,175),
    /// selected by `(DATA_008933 >> 9) & 7`. The console panel's rings are the
    /// background; the contacts are drawn over this globe.
    fn draw_scanner_overlay(&mut self) {
        let orientation = self.scanner.as_ref().map_or(0, |view| view.orientation & 7);
        if let Some(Some(overlay)) = self.icons.get(254 + orientation) {
            overlay.blit(&mut self.indexed, 101, 175);
        }
    }

    /// F274/F275's contacts. The console is composed before the view, so the
    /// stalks are painted into the finished frame here: an up stalk may cross
    /// y 158 into the view, which the original allows while the ship module is
    /// active (`DATA_008630` negative, clip flag 0).
    fn draw_scanner_contacts(&mut self) {
        // F272 only calls F274 when `ship+0xca & 4`: the scanner is fitted.
        if self.systems.ca & 4 == 0 {
            return;
        }
        let Some(view) = self.scanner.clone() else {
            return;
        };
        if std::env::var_os("FFE_DBG_SCAN").is_some() {
            eprintln!(
                "scan pos={:?} frame={:?} axes={:?}",
                view.position, view.frame, view.axes
            );
            for c in &view.contacts {
                eprintln!(
                    "  contact {:?} vis={} mark={:?}",
                    c,
                    scanner::visible(c, view.frame),
                    view.mark(c)
                );
            }
        }
        for mark in view.marks() {
            self.draw_scan_mark(mark);
        }
    }

    /// F1569's stalk: two 2-pixel-wide bars above (positive `stalk`, F1570) or
    /// below (negative, F1571) the contact. The downward bars use F1628, which
    /// leaves the scanner grid's colours 0x28..0x2b untouched.
    fn draw_scan_mark(&mut self, mark: scanner::Mark) {
        let (x, y) = (mark.x, mark.y);
        // Both stalk directions clamp the bottom to row 198 (0xc6).
        let bottom = |value: i32| value.min(0xc6);
        if mark.stalk >= 0 {
            let (top, low) = (y - mark.stalk - 1, bottom(y));
            self.scan_box(x - 1, top, x, low, mark.colour, false);
            self.scan_box(x + 1, top, x + 2, low, mark.colour, false);
        } else {
            let (top, low) = (y, bottom(y - mark.stalk + 1));
            self.scan_box(x - 1, top, x, low, mark.colour, true);
            self.scan_box(x + 1, top, x + 2, low, mark.colour, true);
        }
    }

    /// F1627/F1628's box fill: inclusive, clipped to the logical screen, with
    /// F1628's grid mask when `masked`.
    fn scan_box(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, colour: u8, masked: bool) {
        if y0 > y1 {
            return;
        }
        let value = self.palette[usize::from(colour)];
        for y in y0.max(0)..=y1.min(199) {
            for x in x0.max(0)..=x1.min(319) {
                let at = y as usize * 320 + x as usize;
                if masked && self.indexed[at] & 0xfc == 0x28 {
                    continue;
                }
                self.frame[at] = value;
            }
        }
    }

    /// F1112's marker bitmap and its top-left draw position for `direction`.
    /// The caller owns the pixels; this only resolves the pose, from `icons`
    /// alone so the frame can be drawn at the same time.
    fn velocity_marker_at<'a>(
        icons: &'a [Option<IndexedImage>],
        camera: &Camera,
        direction: [f64; 3],
    ) -> Option<((i32, i32), &'a IndexedImage)> {
        let (x, y) = crate::combat::velocity_marker(camera, direction)?;
        let (dx, dy) = crate::combat::VELOCITY_MARKER_OFFSET;
        let icon = icons
            .get(crate::combat::VELOCITY_MARKER_BITMAP as usize)?
            .as_ref()?;
        Some(((x + dx, y + dy), icon))
    }

    /// F1112's velocity marker: bitmap 98 at the velocity direction, offset by
    /// (-19,-18), in the front view only.
    fn draw_velocity_marker(&mut self, state: &Flight, camera: &Camera) {
        let Some((at, icon)) = Self::velocity_marker_at(&self.icons, camera, state.velocity) else {
            return;
        };
        let before = self.crisp_start();
        icon.blit_colours(&mut self.frame, &self.palette, at.0, at.1);
        self.crisp_end(before, || {
            let [mut ring, mut spokes] = HudShape::velocity_marker(
                [at.0 as f32, at.1 as f32],
                [191, 224, 239],
                [125, 176, 201],
            );
            ring.alpha = 0.78;
            ring.width = 0.58;
            spokes.alpha = 0.58;
            spokes.width = 0.5;
            vec![ring, spokes]
        });
    }

    /// F1100's range text, and F1099's target shields/hull (when a ship target
    /// carries them). The on-view number sits at the target minus 5; the original
    /// string's leading newline moves it one 10-row line down, so the glyphs are
    /// at `x-5, y+5`. Off-view targets use the caller's fixed spot ((50,50) for
    /// the navigation target, (50,60) for combat) and the Behind / Out of Range
    /// / arrow strings.
    fn draw_target_hud(&mut self) {
        if let Some(target) = self.target_hud {
            let form = targeter::range_form(target.behind, target.offscreen, target.x, target.y);
            // F1100's fixed spot: the navigation caller's (50,50), the combat
            // caller's (50,60). The colour is the same selector F1099 uses.
            let fixed = if target.colour == targeter::NAVIGATION_COLOUR {
                (50, 50)
            } else {
                (50, 60)
            };
            let square = self.npc_button
                && target.colour == targeter::COMBAT_COLOUR
                && matches!(form, targeter::RangeForm::OnView);
            let (x, y) = if matches!(form, targeter::RangeForm::OnView) {
                // The leading newline in 0x8604/05 moves the text down 10 rows;
                // the Combat Targeting Computer's square moves it below its corners.
                (
                    target.x - 5,
                    target.y - 5 + 10 + if square { NPC_SQUARE_HALF - 2 } else { 0 },
                )
            } else {
                fixed
            };
            let text = targeter::range_text(form, target.value, target.au);
            self.text_bytes(x.max(0) as usize, y.max(0) as usize, &text, target.colour);
            // The Combat Targeting Computer's target square: a red square round
            // the combat target while it is in the view, drawn as four corners.
            if square && self.modern_hud() {
                let centre = [target.x as f32 + 0.5, target.y as f32 + 0.5];
                let half = NPC_SQUARE_HALF as f32;
                if let Some(world) = self.world.as_mut() {
                    let shapes = HudShape::reticle(centre, half, HUD_COMBAT, 1.0);
                    world.hud.extend(shapes);
                }
            } else if square {
                let value = self.palette[usize::from(targeter::COMBAT_COLOUR)];
                let (half, arm) = (NPC_SQUARE_HALF, NPC_SQUARE_ARM);
                for (sx, sy) in [(-1, -1), (1, -1), (-1, 1), (1, 1)] {
                    let corner = (target.x + sx * half, target.y + sy * half);
                    self.line_value(corner, (corner.0 - sx * arm, corner.1), value);
                    self.line_value(corner, (corner.0, corner.1 - sy * arm), value);
                }
            }
        }
        if self.target_damage.is_some() || !self.target_info.is_empty() {
            // F1099: 0x8625/0x8626 open with the ship type and drive (or 0x8630..
            // 0x8632's cloud lines), then the hull and shields, then the notes.
            let mut lines = self.target_info.clone();
            if let Some(damage) = self.target_damage {
                let hull = damage.hull;
                lines.push(format!("Hull: {}.{}%", hull / 10, hull % 10));
                match damage.shields {
                    Some(shields) => {
                        lines.push(format!("Shields: {shields}.0%"));
                        lines.push(format!("Shield Strength {}", damage.shield_strength));
                    }
                    None => lines.push("Shields: None".to_owned()),
                }
            }
            lines.extend(self.target_notes.iter().cloned());
            for (index, line) in lines.iter().enumerate() {
                self.text(235, 1 + index * 10, line, 15);
            }
            // enhancement-9: the relative-speed line follows the hull/shields.
            let speed = self.target_speed.clone();
            if let Some(speed) = speed.filter(|_| self.target_damage.is_some()) {
                self.text(235, 1 + lines.len() * 10, &speed, 15);
            }
        }
    }

    /// Planets and moons as shaded discs, the farthest first (a stand-in for the
    /// surface renderer: size, position and phase are right, the surface is not).
    fn draw_discs(&mut self, camera: &Camera, viewer: Option<&ModelViewer>) {
        let mut order: Vec<(f64, Disc)> = self
            .discs
            .iter()
            .map(|d| (camera.point(d.centre)[2], *d))
            .collect();
        order.sort_by(|a, b| b.0.total_cmp(&a.0));
        for (z, disc) in order {
            let light = disc.light;
            // F1680's set-up: past the model's far class nothing is drawn; from its dot class
            // the body is a dot (a plus-shaped glint for a planet or moon, a particle for a
            // star), not a model a hundredth of a pixel across; otherwise the instance runs
            // with F1680's own shifted position and scales.
            if let (Some((model, seed)), Some(viewer)) = (disc.model, viewer) {
                if let Some(descriptor) = viewer.object_descriptor(model) {
                    match f1680_body(camera, disc.centre, &descriptor) {
                        ffe_core::model_animation::Draw::Far { .. } => continue,
                        ffe_core::model_animation::Draw::Culled { .. } => continue,
                        ffe_core::model_animation::Draw::Dot {
                            screen,
                            depth,
                            radius,
                            ..
                        } => {
                            let classes = viewer.object_model(model);
                            let (Some(screen), Some(classes)) = (screen, classes) else {
                                continue;
                            };
                            match viewer.object_dot_frame(classes, screen, radius, depth) {
                                Ok(Some(frame)) => {
                                    self.draw_frame(viewer, &frame);
                                    continue;
                                }
                                Ok(None) => continue,
                                // A shaded sphere the port cannot draw: the model instead.
                                Err(_) => {}
                            }
                        }
                        ffe_core::model_animation::Draw::Model { instance, .. } => {
                            viewer.surface_seed.set(seed);
                            // The object's `+0xa0` words: global 2 >> 14 picks the ring
                            // (model 134 calls child 314 only when it is non-zero; Saturn's
                            // seed low word 0xffa1 gives 3).
                            let mut inputs = AnimationInputs::test(0);
                            inputs.globals[2] = seed as u16;
                            inputs.globals[3] = (seed >> 16) as u16;
                            let rows = disc.orientation.map(|axis| camera.direction(axis));
                            let light = camera.direction(light);
                            // F1680's instance: the shifted view position (`+0x4`), the
                            // operand scale (`+0x148`, lowered once the precision shift
                            // exceeds the descriptor's offset) and the key scale (`+0x130`).
                            // F1750 subtracts the key scale from every child's scale, so
                            // passing the descriptor offset alone made a ring child `2^e`
                            // too large; folding the shift into the matrix instead had the
                            // same effect and also broke F1777's depth key.
                            if let Ok(frame) = viewer.render_scene_with_instance_scale(
                                model,
                                instance.instance.operand_scale.max(0) as u32,
                                instance.instance.key_scale,
                                rows,
                                instance.instance.position.map(f64::from),
                                light,
                                &inputs,
                            ) {
                                self.draw_frame(viewer, &frame);
                                continue;
                            }
                        }
                    }
                }
            }
            // A model without a descriptor (or one the view space refused): keep the
            // port's descriptor-less fallback, which infers the model-to-world scale
            // from the surface axes and shrinks a distant matrix to fit.
            if let (Some((model, seed)), Some(viewer)) = (disc.model, viewer) {
                // The planet's radius in the model's units is its surface axes' length;
                // one render at the origin reads it (the model's vertices reach farther).
                if viewer.find(model).is_some() {
                    let radius = viewer.probe_surface_extent(model);
                    if radius > 0.0 {
                        let factor = viewer
                            .world_units_per_model_unit(model)
                            .map(|unit| crate::original_flight::UNITS_PER_FLIGHT_UNIT / unit)
                            .unwrap_or(radius / disc.radius);
                        let mut position = camera.point(disc.centre).map(|v| v * factor);
                        viewer.surface_seed.set(seed);
                        // The object's `+0xa0` words: global 2 >> 14 picks the ring
                        // (model 134 calls child 314 only when it is non-zero; Saturn's
                        // seed low word 0xffa1 gives 3). The old test input left it 0,
                        // so no planet ever drew a ring.
                        let mut inputs = AnimationInputs::test(0);
                        inputs.globals[2] = seed as u16;
                        inputs.globals[3] = (seed >> 16) as u16;
                        // F1680's instance +0x130 is the descriptor scale offset, which
                        // F1750 subtracts from the ring child's scale. With 0 the child
                        // shifted by 31 and its geometry overflowed.
                        let key_scale = viewer.model_scale_offset(model).unwrap_or(0);
                        let light = camera.direction(light);
                        // The view space is 32-bit: a distant planet is drawn through a
                        // matrix shrunk by a power of two (the position shrinks with it),
                        // which leaves the picture as it was. The terrain's 32-bit
                        // arithmetic keeps the planet's radius and distance well inside the
                        // range the original runs it in (radii of 2^20 to 2^26).
                        let reach = position.iter().fold(0.0_f64, |m, v| m.max(v.abs()));
                        let shrink = (reach / 1.0e9)
                            .max(radius / 16_777_216.0)
                            .max(1.0)
                            .log2()
                            .ceil()
                            .min(16.0);
                        let shrunk = 0.5_f64.powf(shrink);
                        position = position.map(|v| v * shrunk);
                        let rows = disc
                            .orientation
                            .map(|axis| camera.direction(axis).map(|v| v * shrunk));
                        // The shrink is already in the matrix, which every child call
                        // inherits. The instance key scale must stay F1680's: adding the
                        // shrink to it would shrink the ring child a second time (F1750
                        // subtracts it from the child scale) and collapse the rings.
                        if let Ok(frame) = viewer.render_scene_with_instance(
                            model, rows, position, light, &inputs, key_scale,
                        ) {
                            self.draw_frame(viewer, &frame);
                            continue;
                        }
                    }
                }
            }
            // The Classic disc is an exterior view.
            if z <= 0.0 || z <= disc.radius.max(2.0) {
                continue;
            }
            let ahead = camera.point(disc.centre);
            let [cx, cy, _] = ahead;
            let scale = 256.0 / z;
            let radius = disc.radius * scale;
            if radius < 0.6 {
                self.pixel(
                    (160.0 + cx * scale) as i32,
                    (79.0 - cy * scale) as i32,
                    disc.colours.0,
                );
                continue;
            }
            let light = camera.direction(light);
            let (x0, y0) = (160.0 + cx * scale, 79.0 - cy * scale);
            let top = (y0 - radius).floor().max(0.0) as i32;
            let bottom = (y0 + radius).ceil().min(157.0) as i32;
            for y in top..=bottom {
                let dy = (f64::from(y) + 0.5 - y0) / radius;
                if dy.abs() > 1.0 {
                    continue;
                }
                let half = (1.0 - dy * dy).sqrt() * radius;
                let left = (x0 - half).round().max(0.0) as i32;
                let right = (x0 + half).round().min(319.0) as i32;
                for x in left..=right {
                    let dx = (f64::from(x) + 0.5 - x0) / radius;
                    let depth = (1.0 - dx * dx - dy * dy).max(0.0).sqrt();
                    // The sphere normal in view space (y is up on screen).
                    let lit = dx * light[0] - dy * light[1] + depth * light[2];
                    let colour = if disc.star || lit > 0.0 {
                        disc.colours.0
                    } else {
                        disc.colours.1
                    };
                    self.pixel(x, y, colour);
                }
            }
        }
    }

    fn stellar_view(
        &mut self,
        disc: Disc,
        viewer: Option<&ModelViewer>,
        ahead: [f64; 3],
        distance: f64,
    ) -> crate::modern3d::Star {
        let rgb = disc.temperature.map_or_else(
            || match (disc.model, viewer) {
                (Some((model, seed)), Some(viewer)) => self.star_colour(viewer, model, seed),
                _ => STAR_WHITE,
            },
            crate::modern3d::stellar_colour,
        );
        let bodies: Vec<_> = self
            .casters
            .iter()
            .filter(|caster| !caster.2)
            .map(|caster| (caster.0, caster.1))
            .collect();
        crate::modern3d::Star {
            direction: ahead.map(|c| (c / distance) as f32),
            radius: (256.0 * (disc.radius / distance).clamp(0.0, 0.99).asin().tan()) as f32,
            rgb,
            irradiance: crate::modern3d::stellar_irradiance(
                disc.radius,
                distance,
                disc.temperature,
            ),
            radiance: crate::modern3d::stellar_radiance(disc.temperature),
            seen: crate::modern3d::sunlight([0.0; 3], &bodies, (ahead, disc.radius)),
        }
    }

    fn capture_world_atmospheres(
        &mut self,
        first_shell: usize,
        disc: Disc,
        camera: &Camera,
        view_scale: f64,
    ) {
        let Some((model, seed)) = disc.model else {
            return;
        };
        let dusty = self.arid_air.contains(&(model, seed));
        for (offset, (_, shell)) in self.atmospheres[first_shell..].iter_mut().enumerate() {
            if shell.radius <= 0 || shell.outer <= shell.radius {
                continue;
            }
            if dusty {
                shell.model = crate::modern3d::DUSTY_AIR;
                shell.rgb = crate::modern3d::DUST_RGB;
            }
            let polluted = disc.polluted || model == 447;
            let smog_preview = matches!(
                self.weather_override,
                crate::modern3d::WeatherOverride::Polluted
                    | crate::modern3d::WeatherOverride::PollutedStorm
            );
            if polluted || smog_preview {
                shell.model = crate::modern3d::POLLUTED_AIR;
                shell.rgb = crate::modern3d::POLLUTED_RGB;
                shell.outer = shell.radius + (shell.outer - shell.radius) * 6 / 5;
            }
            let relative = (shell.outer - shell.radius) as f64 / shell.radius as f64;
            let eye = shell
                .centre
                .iter()
                .map(|c| (*c as f64).powi(2))
                .sum::<f64>()
                .sqrt();
            // The rendered sphere follows the terrain model's scale.
            // A valley or landing pad can lie below that reference sphere.
            // In that case let the eye see the sky above its local horizon.
            if eye < shell.radius as f64 && eye > shell.radius as f64 * 0.9 {
                shell.radius = (eye as i64 - 4).max(1);
            }
            shell.outer =
                shell.radius + (shell.radius as f64 * (relative * 0.15).clamp(0.001, 0.09)) as i64;
            // A world shown as dust (Mars) has a dust world's thin, dry sky.
            let weather_model = if polluted || smog_preview {
                447
            } else if dusty {
                130
            } else {
                model
            };
            if let Some(mut clouds) = crate::modern3d::weather(
                weather_model,
                disc.system_type,
                seed,
                disc.temperature,
                relative as f32,
                self.weather_seconds,
                disc.orientation
                    .map(|axis| camera.direction(axis).map(|v| v as f32)),
            ) {
                self.weather_override.apply(&mut clouds, weather_model);
                self.clouds.push((first_shell + offset, clouds));
            }
            if eye < shell.outer as f64 {
                let scale = self.object_scale / view_scale;
                if scale.is_finite() && scale > 0.0 {
                    self.local_atmosphere = Some((first_shell + offset, scale as f32));
                }
            }
        }
    }

    fn capture_ground_basis(
        &mut self,
        first_batch: usize,
        disc: Disc,
        camera: &Camera,
        scale: f64,
    ) {
        let object_units = (self.object_scale / scale) as f32;
        if !object_units.is_finite() || object_units <= 0.0 {
            return;
        }
        self.terrain_scales
            .extend((first_batch..self.batches.len()).map(|index| (index, object_units)));
        let (Some(inverse), Some(body_axes)) = (
            crate::model_viewer::invert(camera.axes),
            Self::body_local_rows(disc.orientation),
        ) else {
            return;
        };
        // The fixed-point flight camera's rows can drift from orthogonal.
        let dot = |a: [f64; 3], b: [f64; 3]| a.into_iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
        let columns = std::array::from_fn::<_, 3, _>(|k| inverse.map(|row| row[k]));
        let from_centre = std::array::from_fn(|k| (camera.position[k] - disc.centre[k]) * scale);
        let basis = crate::modern3d::GroundBasis {
            rows: body_axes.map(|axis| columns.map(|column| dot(axis, column))),
            eye: body_axes.map(|axis| dot(axis, from_centre)),
        };
        self.ground_bases
            .extend((first_batch..self.batches.len()).map(|index| (index, basis)));
    }

    fn body_local_rows(orientation: [[f64; 3]; 3]) -> Option<[[f64; 3]; 3]> {
        // The source's Q31 rows are not exactly orthogonal. The transpose
        // alone shifts body-fixed texture coordinates as the planet turns.
        let inverse = crate::model_viewer::invert(orientation)?;
        Some(std::array::from_fn(|k| inverse.map(|row| row[k])))
    }

    /// Ground cover at a system-frame position, shared by scenery and surface ambience.
    pub fn surface_cover(
        planet: &crate::navigation::Body,
        position: [i64; 3],
    ) -> Option<crate::modern_zones::Cover> {
        let relative: [f64; 3] = std::array::from_fn(|k| (position[k] - planet.position[k]) as f64);
        let eye = Self::body_local_rows(planet.orientation)?.map(|axis| {
            axis.into_iter()
                .zip(relative)
                .map(|(a, b)| a * b)
                .sum::<f64>()
        });
        let length = eye.iter().map(|v| v * v).sum::<f64>().sqrt().max(1.0);
        let direction = eye.map(|v| (v / length) as f32);
        Some(
            crate::modern_terrain::world_of(planet)
                .ground(direction)
                .cover,
        )
    }

    fn terrain_pose(
        disc: Disc,
        camera: &Camera,
        scale: f64,
    ) -> Option<crate::modern_terrain::TerrainPose> {
        let (model, seed) = disc.model?;
        let local = Self::body_local_rows(disc.orientation)?;
        let metres = crate::original_flight::UNITS_PER_FLIGHT_UNIT / 1000.0;
        let relative: [f64; 3] =
            std::array::from_fn(|k| (camera.position[k] - disc.centre[k]) * metres);
        let eye = local.map(|axis| axis.into_iter().zip(relative).map(|(a, b)| a * b).sum());
        Some(crate::modern_terrain::TerrainPose {
            model,
            seed,
            eye,
            rows: disc.orientation.map(|axis| camera.direction(axis)),
            units_per_metre: scale / metres,
        })
    }

    fn disc_colour(&self, disc: Disc) -> [u8; 3] {
        if disc.polluted {
            return [96, 78, 58];
        }
        if let Some((model, _)) = disc.model {
            let kind = crate::modern_world::Kind::from_model(model);
            if kind == crate::modern_world::Kind::Ice {
                return [184, 199, 209];
            }
            if kind.temperate() && disc.system_type.is_none_or(|kind| matches!(kind, 9..=11)) {
                return [92, 120, 77];
            }
        }
        let value = self.palette[usize::from(disc.colours.0)];
        [(value >> 16) as u8, (value >> 8) as u8, value as u8]
    }

    fn draw_modern_planet_disc(
        &mut self,
        disc: Disc,
        ahead: [f64; 3],
        camera: &Camera,
        light: [f64; 3],
    ) {
        let [x, y, z] = ahead;
        let radius = disc.radius;
        let edge = z + radius;
        if radius * 256.0 < z * 0.125
            || x.abs() - radius > edge * (160.0 / 256.0)
            || y.abs() - radius > edge * (79.0 / 256.0)
        {
            return;
        }
        // Depth testing is within a painter batch. Normalise this body's
        // units together so remote systems do not lose precision in the mesh.
        let scale = 16_777_216.0 / edge;
        let centre = ahead.map(|v| v * scale);
        let rows = disc.orientation.map(|axis| camera.direction(axis));
        let light = camera.direction(light);
        let colour = self.disc_colour(disc);
        let index = self.batches.len();
        self.batches.push(Vec::new());
        self.orbital_bodies.push((
            index,
            crate::modern_terrain::OrbitalBody {
                centre,
                radius: radius * scale,
                rows,
                light: light.map(|v| -v as f32),
                colour,
                seed: disc.model.map_or(0, |(_, seed)| seed),
                ring_axes: None,
            },
        ));
        self.body_batches.push(index);
        self.lights
            .push((index, light.map(|v| (v * 32768.0) as i32)));
        self.batch_models.resize(self.batches.len(), None);
        self.batch_models[index] = disc.model.map(|(model, _)| crate::modern3d::Replacement {
            model,
            animation_word: 0,
            facility: false,
            rows: rows.map(|row| row.map(|v| v as f32)),
            origin: centre.map(|v| v as f32),
        });
    }

    fn draw_indexed_body_layers(
        &mut self,
        viewer: &ModelViewer,
        frame: &Frame,
        model: u32,
        axes: [[f64; 3]; 3],
        centre: [f64; 3],
    ) {
        let layers = Frame {
            atmospheres: frame.atmospheres.clone(),
            light: frame.light,
            ..Frame::default()
        };
        let batch = self.batches.len();
        self.draw_frame_model(viewer, &layers, model, axes, centre);
        if self.batches.len() == batch {
            self.batches.push(Vec::new());
            self.body_batches.push(batch);
            self.lights.extend(frame.light.map(|light| (batch, light)));
            self.batch_models.resize(self.batches.len(), None);
            self.batch_models[batch] = Some(crate::modern3d::Replacement {
                model,
                animation_word: 0,
                facility: false,
                rows: axes.map(|axis| axis.map(|v| v as f32)),
                origin: centre.map(|v| v as f32),
            });
        }
    }

    fn rect(&mut self, x: usize, y: usize, width: usize, height: usize, colour: u8) {
        self.rect_value(x, y, width, height, self.palette[usize::from(colour)]);
    }

    fn rect_value(&mut self, x: usize, y: usize, width: usize, height: usize, value: u32) {
        for row in y..y.saturating_add(height).min(200) {
            for col in x..x.saturating_add(width).min(320) {
                self.frame[row * 320 + col] = value;
            }
        }
    }

    fn line(&mut self, start: (i32, i32), end: (i32, i32), colour: u8) {
        let value = self.palette[usize::from(colour)];
        self.line_value(start, end, value);
    }

    /// `FUNC_001612_DrawCircle`, used by F1111's combat target mark: `size` is
    /// the diameter word (it is halved, so F1111's 0xc is a radius of 6) and the
    /// rows are those of [`ffe_core::model_dot::circle`].
    fn circle(&mut self, x: i32, y: i32, size: i32, colour: u8) {
        let value = self.palette[usize::from(colour)];
        for span in ffe_core::model_dot::circle(x, y, size) {
            for px in span.x..span.x + span.width {
                if (0..320).contains(&px) && (0..158).contains(&span.y) {
                    self.frame[span.y as usize * 320 + px as usize] = value;
                }
            }
        }
    }

    /// Bresenham in the 320x158 view, bounded to 4096 steps.
    fn line_value(&mut self, start: (i32, i32), end: (i32, i32), value: u32) {
        let (mut x, mut y) = start;
        let (end_x, end_y) = end;
        let dx = (end_x - x).abs();
        let dy = -(end_y - y).abs();
        let sx = if x < end_x { 1 } else { -1 };
        let sy = if y < end_y { 1 } else { -1 };
        let mut error = dx + dy;
        for _ in 0..4096 {
            if (0..VIEW_HEIGHT as i32).contains(&y) && (0..320).contains(&x) {
                self.frame[y as usize * 320 + x as usize] = value;
            }
            if x == end_x && y == end_y {
                break;
            }
            let twice = 2 * error;
            if twice >= dy {
                error += dy;
                x += sx;
            }
            if twice <= dx {
                error += dx;
                y += sy;
            }
        }
    }

    /// Even-odd scanline fill at pixel centres, clipped to the 320x158 view.
    /// A triangle with the colour blended from its corners (barycentric), clipped to
    /// the view.
    fn gouraud(&mut self, p: [(i32, i32); 3], c: [[u8; 3]; 3]) {
        let (x0, y0) = (f64::from(p[0].0), f64::from(p[0].1));
        let area = (f64::from(p[1].0) - x0) * (f64::from(p[2].1) - y0)
            - (f64::from(p[2].0) - x0) * (f64::from(p[1].1) - y0);
        if area == 0.0 {
            return;
        }
        let top = p.iter().map(|q| q.1).min().unwrap_or(0).max(0);
        let bottom = p
            .iter()
            .map(|q| q.1)
            .max()
            .unwrap_or(0)
            .min(VIEW_HEIGHT as i32 - 1);
        let left = p.iter().map(|q| q.0).min().unwrap_or(0).max(0);
        let right = p.iter().map(|q| q.0).max().unwrap_or(0).min(319);
        for y in top..=bottom {
            for x in left..=right {
                let (px, py) = (f64::from(x) + 0.5, f64::from(y) + 0.5);
                let edge = |a: (i32, i32), b: (i32, i32)| {
                    (f64::from(b.0) - f64::from(a.0)) * (py - f64::from(a.1))
                        - (f64::from(b.1) - f64::from(a.1)) * (px - f64::from(a.0))
                };
                let w = [
                    edge(p[1], p[2]) / area,
                    edge(p[2], p[0]) / area,
                    edge(p[0], p[1]) / area,
                ];
                if w.iter().any(|v| *v < -1e-9) {
                    continue;
                }
                let channel = |k: usize| {
                    (w[0] * f64::from(c[0][k])
                        + w[1] * f64::from(c[1][k])
                        + w[2] * f64::from(c[2][k]))
                    .round()
                    .clamp(0.0, 255.0) as u32
                };
                self.frame[y as usize * 320 + x as usize] =
                    channel(0) << 16 | channel(1) << 8 | channel(2);
            }
        }
    }

    fn fill_value(&mut self, points: &[(i32, i32)], value: u32) {
        let Some(top) = points.iter().map(|p| p.1).min() else {
            return;
        };
        let bottom = points.iter().map(|p| p.1).max().unwrap_or(top);
        let mut crossings = Vec::with_capacity(points.len());
        for y in top.max(0)..=bottom.min(VIEW_HEIGHT as i32 - 1) {
            let centre = f64::from(y) + 0.5;
            crossings.clear();
            for (i, a) in points.iter().enumerate() {
                let b = points[(i + 1) % points.len()];
                let (ay, by) = (f64::from(a.1), f64::from(b.1));
                if (ay <= centre) != (by <= centre) {
                    let t = (centre - ay) / (by - ay);
                    crossings.push(f64::from(a.0) + t * f64::from(b.0 - a.0));
                }
            }
            crossings.sort_by(f64::total_cmp);
            for pair in crossings.chunks_exact(2) {
                let start = (pair[0] - 0.5).ceil().max(0.0) as i32;
                let end = ((pair[1] - 0.5).floor() as i32).min(319);
                for x in start..=end {
                    self.frame[y as usize * 320 + x as usize] = value;
                }
            }
        }
        // Edges as well, so thin and edge-on faces stay visible.
        for (i, a) in points.iter().enumerate() {
            self.line_value(*a, points[(i + 1) % points.len()], value);
        }
    }

    fn text(&mut self, x: usize, y: usize, message: &str, colour: u8) {
        self.text_screen(x, y as i32, message, colour);
    }

    /// F1584's text writer (`FUNC_001587_TextWriteInternal` + `F1598_DrawChar`)
    /// at a signed y, clipped to the logical screen: glyph ink is clipped to
    /// x 0..320 and y 0..200, and no glyph is started at x >= 0x13c (F1587's
    /// right-hand limit, which keeps DrawChar's row writes on the buffer).
    fn text_screen(&mut self, x: usize, y: i32, message: &str, colour: u8) {
        let bytes: Vec<u8> = message
            .chars()
            .map(|letter| self.font.code(letter).unwrap_or(b'?'))
            .collect();
        self.text_bytes_rows(x, y, &bytes, colour, 0, 200);
    }

    /// [`Self::text_screen`] with F1586's y clip (`top..bottom`).
    fn text_bytes_rows(
        &mut self,
        x: usize,
        y: i32,
        message: &[u8],
        colour: u8,
        top: i32,
        bottom: i32,
    ) {
        self.text_value_rows(
            x,
            y,
            message,
            self.palette[usize::from(colour)],
            top,
            bottom,
        );
    }

    fn text_value_rows(
        &mut self,
        x: usize,
        y: i32,
        message: &[u8],
        value: u32,
        top: i32,
        bottom: i32,
    ) {
        let mut cursor = x as i32;
        for &code in message {
            // F1587 stops calling DrawChar once the pen reaches x 0x13c.
            if cursor >= 0x13c {
                break;
            }
            if let Some(glyph) = self.font.glyph(code) {
                let quote: &[u8] = match code {
                    b'\'' if self.modern_console => &[0xc0, 0xc0, 0x80],
                    b'"' if self.modern_console => &[0xd8, 0xd8, 0x90],
                    _ => glyph.rows,
                };
                let glyph = crate::indexed::Glyph {
                    rows: quote,
                    advance: if self.modern_console && code == b'"' {
                        glyph.advance.max(6)
                    } else {
                        glyph.advance
                    },
                };
                if self.text_layer.glyphs.len() >= crate::modern::TextLayer::LIMIT {
                    self.text_layer = Default::default();
                }
                let first = self.text_layer.pixels.len();
                for (col, row) in glyph.pixels() {
                    let px = cursor + col as i32;
                    let py = y + row as i32;
                    if (0..320).contains(&px) && (top..bottom).contains(&py) && py < 200 {
                        let at = py as usize * 320 + px as usize;
                        self.text_layer
                            .pixels
                            .push((at as u32, self.frame[at], value));
                        self.frame[at] = value;
                    }
                }
                let last = self.text_layer.pixels.len();
                if last > first {
                    self.text_layer.glyphs.push(crate::modern::TextGlyph {
                        code,
                        x: cursor,
                        y,
                        advance: glyph.advance as u8,
                        colour: value,
                        top,
                        bottom: bottom.min(200),
                        pixels: first..last,
                    });
                }
                cursor += glyph.advance as i32;
            }
        }
    }

    fn text_bytes(&mut self, x: usize, y: usize, message: &[u8], colour: u8) {
        self.text_bytes_rows(x, y as i32, message, colour, 0, 200);
    }

    fn map_outline_text(&mut self, mut x: i32, y: i32, bytes: &[u8], colour: u8, bottom: i32) {
        if !(0..bottom).contains(&y) || x < 0 {
            return;
        }
        for &code in bytes {
            if x >= 0x13c || self.text_layer.glyphs.len() >= crate::modern::TextLayer::LIMIT {
                break;
            }
            if let Some(advance) = self.font.advance(code) {
                self.text_layer.glyphs.push(crate::modern::TextGlyph {
                    code,
                    x,
                    y,
                    advance: advance as u8,
                    colour: self.palette[usize::from(colour)],
                    top: 0,
                    bottom,
                    pixels: 0..0,
                });
                x += advance as i32;
            }
        }
    }

    fn present(&mut self) {
        for y in 0..HEIGHT {
            for x in 0..WIDTH {
                self.pixels[y * WIDTH + x] = self.frame[(y * 200 / HEIGHT) * 320 + x * 320 / WIDTH];
            }
        }
    }

    /// The glyphs drawn since the last call, for the modern engine's replacement font.
    pub fn take_text(&mut self) -> crate::modern::TextLayer {
        std::mem::take(&mut self.text_layer)
    }

    pub fn logical_pixels(&self) -> &[u32] {
        &self.frame
    }

    pub fn begin_startup_view(&mut self) {
        if let Some(terrain) = &mut self.terrain_streamer {
            terrain.view_pending = false;
        }
    }

    pub fn startup_view_pending(&self) -> bool {
        self.terrain_streamer
            .as_ref()
            .is_some_and(|terrain| terrain.view_pending)
    }

    /// The 320x200 frame to draw over after [`Screen::draw`] (a CD video);
    /// [`Screen::recompose`] then refreshes the presented copy.
    pub fn logical_pixels_mut(&mut self) -> &mut [u32] {
        // A video over the page: no 3-D view for the modern engine.
        self.world = None;
        &mut self.frame
    }

    /// Recompose the presented 640x480 copy from the logical frame.
    pub fn recompose(&mut self) {
        self.present();
    }

    /// The main font's advances by code from 32, for fitting a real font to it.
    pub fn font_advances(&self) -> Vec<u8> {
        (32..=u8::MAX)
            .map_while(|code| self.font.advance(code))
            .map(|advance| advance as u8)
            .collect()
    }

    /// enhancement-10: the port-only NPC targeting button's two icons.
    pub fn load_npc_icons(&mut self, art: Option<&crate::art_source::ArtSource>) {
        use crate::enhancements::targeting_computer::{npc_icon, npc_icon_pressed};
        self.npc_icon = npc_icon(art).map_err(|e| eprintln!("{e}")).ok();
        self.npc_icon_pressed = npc_icon_pressed(art).map_err(|e| eprintln!("{e}")).ok();
    }

    /// The six cabin backdrops (320x158 RGB each), in F955's order.
    pub fn cabin_pixels(&self) -> &[Vec<u32>] {
        &self.cabins
    }

    /// The console panel (primary bitmap 43) as the frame shows it below the view: 320x42 RGB.
    pub fn panel_pixels(&self) -> Vec<u32> {
        let mut frame = vec![0; LOGICAL_WIDTH * LOGICAL_HEIGHT];
        self.panel
            .blit_rgb(&mut frame, &self.palette, 0, VIEW_HEIGHT as i32);
        frame.split_off(VIEW_HEIGHT * LOGICAL_WIDTH)
    }

    /// The expanded fixed low palette, for tests that check a drawn colour.
    pub fn palette(&self) -> &[u32; 128] {
        &self.palette
    }

    /// The labels the original's F989/F1108 would draw this frame.
    pub fn label_positions(&self, camera: &Camera) -> Vec<(String, i32, i32)> {
        body_label_positions(&self.labels, camera)
    }

    /// The main font's width of `text` in pixels, for the combat label's click
    /// box (F1584's glyph advances).
    pub fn text_width(&self, text: &str) -> usize {
        self.font.width(text).unwrap_or(0)
    }

    /// F1109: each ship's range, hull/shields and type in amber below it.
    fn draw_combat_readouts(&mut self, camera: &Camera) {
        let readouts = std::mem::take(&mut self.combat_readouts);
        for readout in &readouts {
            let Some((x, y)) = camera.project(readout.centre, true) else {
                continue;
            };
            let Some((x, y)) = crate::combat_computer::text_origin(x, y) else {
                continue;
            };
            for (row, line) in readout.lines.iter().enumerate() {
                self.text_screen(
                    x.max(0) as usize,
                    y + (row * crate::messages::LINE_HEIGHT) as i32,
                    line,
                    crate::combat_computer::COLOUR,
                );
            }
        }
        self.combat_readouts = readouts;
    }

    fn draw_body_labels(&mut self, camera: &Camera) {
        for (name, x, y) in self.label_positions(camera) {
            self.text_screen(x as usize, y, &name, 15);
        }
    }

    /// `text`, but only the glyph rows inside `top..bottom` (F1586's clip). Used
    /// by the message window, whose text is clipped to the console (ymin 158).
    fn text_clipped(&mut self, x: usize, y: i32, message: &str, colour: u8, top: i32, bottom: i32) {
        let bytes: Vec<u8> = message
            .chars()
            .map(|letter| self.font.code(letter).unwrap_or(b'?'))
            .collect();
        self.text_bytes_rows(x, y, &bytes, colour, top, bottom);
    }

    /// `F273`'s Page Up/Down (actions 0xf/0xe): `older` slides the log up
    /// toward older lines, otherwise down toward the newest.
    pub fn scroll_messages(&mut self, older: bool) -> bool {
        if older {
            let lines = self.messages.lines(&self.font, &self.clock).len();
            self.messages.scroll_older(lines)
        } else {
            self.messages.scroll_newer()
        }
    }

    /// One `F273` frame of the message log with `tics` of `DATA_008799`.
    pub fn tick_messages(&mut self, tics: u32) {
        self.messages.tick(tics, &self.font);
    }

    /// `F272`'s message window at x 196, y 159: the date/time header, the newest
    /// entry and the older dated entries, 8-pixel lines, the text one pixel left
    /// and up of its colour-0 shadow, clipped to the console (y 158..199). `F273`'s scroll
    /// moves the whole block up from the header (`ffe.asm:21075-21097`).
    /// F312's profile page: the title at (30, 5), the two-column status block at
    /// (2, 20) with F1399's `0xfd` tab stops (114 and 150), the current
    /// jurisdiction's record at (4, 75), and medals/permits at (4, 132). The
    /// positions and strings are from `DATA_005136`/`DATA_005189` and the
    /// executed original's frame `docs/evidence/status/original-profile.png`.
    /// F283's ship equipment status page over F956's cabin backdrop, every
    /// string with F1399's drop shadow: F318's title (`0x9c04` and the ship's
    /// name) at (8,5) in `DATA_008673`'s green; F282's `0x9c12` block at (5,15)
    /// in 10-pixel lines with the `0xfd` tab stops at 68 and 130; the fitted
    /// general equipment in two columns at x 5 and 96 from y 47 (9-pixel lines,
    /// colour 0x11, 0x10 when damaged); the gun mounts from (5,125) in 10-pixel
    /// lines (`0x9c0c`, `0x9c0d`'s turret pair); F310's `0x9c3b` cargo, cabins
    /// and cash at (190,138); and F288's spinning ship model in F957's viewport
    /// x 189..317, y 2..130. The positions and colours are the executed
    /// original's F2 frame.
    fn draw_equipment_status(&mut self, page: &EquipmentStatus) {
        const TEXT: u8 = 0x0f;
        self.instrument_text(8, 5, &page.title, STATUS_TITLE);
        for (row, line) in page.status.iter().enumerate() {
            let y = 15 + row as i32 * 10;
            for (column, part) in line.split('\t').enumerate() {
                let x = [5, 68, 130][column.min(2)];
                self.instrument_text(x, y, part, TEXT);
            }
        }
        // F283: the scroll arrows (bitmap 0x30 while more rows follow, 0x2f
        // once scrolled), then each column's visible rows from y 47.
        let (shown, per_column, last) = equipment_rows(page.equipment.len());
        let scroll = page.scroll.min(last);
        let palette = self.palette;
        if last > scroll {
            if let Some(Some(icon)) = self.dock_icons.get(2) {
                icon.blit_over(
                    &mut self.frame,
                    &palette,
                    0x14,
                    0x70,
                    behind(self.capture, &self.cabins, self.cabin_index),
                );
            }
        }
        if scroll > 0 {
            if let Some(Some(icon)) = self.dock_icons.get(1) {
                icon.blit_over(
                    &mut self.frame,
                    &palette,
                    0x20,
                    0x70,
                    behind(self.capture, &self.cabins, self.cabin_index),
                );
            }
        }
        for (index, (name, damaged)) in page.equipment.iter().enumerate() {
            let (x, row) = if index < per_column {
                (5, index)
            } else {
                (0x60, index - per_column)
            };
            if row < scroll || row >= scroll + shown {
                continue;
            }
            let y = 47 + (row - scroll) as i32 * 9;
            self.instrument_text(x, y, name, if *damaged { 0x10 } else { 0x11 });
        }
        for (row, (mount, laser, tab)) in page.lasers.iter().enumerate() {
            let y = 125 + row as i32 * 10;
            self.instrument_text(5, y, &format!("{mount}:"), TEXT);
            self.instrument_text(*tab as i32, y, laser, TEXT);
        }
    }

    /// F956's cabin, F288's turning ship and F310's block for any status page.
    fn draw_status_backdrop(&mut self, backdrop: &StatusBackdrop, scene: Option<&ModelViewer>) {
        // The page covers the view: drop the flight's 3-D scene.
        self.world = None;
        self.clear_modern_readouts();
        self.draw_instrument_backdrop();
        if let Some(scene) = scene {
            self.draw_spinning_model(scene, backdrop);
        }
        if backdrop.cargo_block {
            self.draw_status_hold(&backdrop.hold);
        }
    }

    /// Retain the source cabin in Classic. Modern menus are instrument screens.
    fn draw_instrument_backdrop(&mut self) {
        let view = &mut self.frame[..320 * VIEW_HEIGHT];
        if !self.modern_console {
            view.copy_from_slice(&self.cabins[self.cabin_index][..320 * VIEW_HEIGHT]);
            return;
        }
        self.text_layer.cockpit_font = true;
        for (y, row) in view.chunks_exact_mut(320).enumerate() {
            let shade = (y * 8 / VIEW_HEIGHT) as u32;
            let base = 0x07121d + shade * 0x010101;
            for (x, pixel) in row.iter_mut().enumerate() {
                *pixel = if x % 24 == 0 || y % 24 == 0 {
                    base + 0x030609
                } else {
                    base
                };
            }
        }
    }

    pub fn set_local_art(&mut self, source: Option<&crate::art_source::ArtSource>) {
        self.diagram_art = source
            .cloned()
            .map(crate::ffed3d::Textures::from_source)
            .unwrap_or_default();
    }

    pub fn set_system_map_art(&mut self, source: Option<&crate::art_source::ArtSource>) {
        self.system_map_art = source
            .cloned()
            .map(crate::ffed3d::Textures::from_source)
            .unwrap_or_default();
    }

    /// F295's roster: F318's `0x9c06` title at (30,5) and its headings at
    /// (6,25) with the `0xfd` tab stops 72, 100 and 162 ("Client", "Group",
    /// "Destination", "To pay"), then up to thirteen contracts from (2,35) in
    /// 10-pixel lines: the client, the group at 80 (a passenger's count) or
    /// 72 ("Parcel"; "-" at 84 for a military package), the destination at 100
    /// and the payment at 162.
    fn draw_roster(&mut self, rows: &[RosterRow]) {
        const TEXT: u8 = 0x0f;
        self.instrument_text(30, 5, "PASSENGER AND SMALL ITEMS ROSTER", STATUS_TITLE);
        for (x, heading) in [
            (6, "Client"),
            (72, "Group"),
            (100, "Destination"),
            (162, "To pay"),
        ] {
            self.instrument_text(x, 25, heading, STATUS_TITLE);
        }
        for (index, row) in rows.iter().take(13).enumerate() {
            let y = 35 + index as i32 * 10;
            self.instrument_text(2, y, &row.client, TEXT);
            let group_x = match row.group.as_str() {
                "Parcel" => 72,
                "-" => 84,
                _ => 80,
            };
            let cursor = 2 + self.font.width(&row.client).unwrap_or(0) as i32;
            self.instrument_text(cursor.max(group_x), y, &row.group, TEXT);
            self.instrument_text(100, y, &row.destination, TEXT);
            let pay = format!("${}", row.reward);
            self.instrument_text(162, y, &pay, TEXT);
        }
    }

    /// F313's crew roster: F318's `0x9c08` title and headings, then each member
    /// behind the marker bitmap 0x31 at (x-18,y-1) with its name and salary
    /// (`0x9c19`), twelve to a column from (0x18,0x23) nine pixels apart, the
    /// second column at x 0x72; `0x9c1a`'s money owed at (6,0x82) and `0x9c1b`'s
    /// payday and requirement at (6,0x91). The salary column sits past the
    /// widest name (F1399's tab position is approximated).
    fn draw_crew_roster(&mut self, roster: &CrewRoster) {
        const TEXT: u8 = 0x0f;
        self.instrument_text(30, 5, "CREW ROSTER", STATUS_TITLE);
        /// The salary column past the name's start.
        const SALARY: i32 = 0x46;
        self.instrument_text(1, 0x19, "Dismiss  Crew Member", STATUS_TITLE);
        self.instrument_text(0x18 + SALARY, 0x19, "Salary", STATUS_TITLE);
        for (index, (name, salary)) in roster.rows.iter().take(24).enumerate() {
            let x = if index < 12 { 0x18 } else { 0x72 };
            let y = 0x23 + 9 * (index % 12) as i32;
            if let Some(marker) = &self.marker {
                marker.blit_over(
                    &mut self.frame,
                    &self.palette,
                    x - 0x12,
                    y - 1,
                    behind(self.capture, &self.cabins, self.cabin_index),
                );
            }
            self.instrument_text(x, y, name, TEXT);
            self.instrument_text(x + SALARY, y, salary, TEXT);
        }
        if let Some(owed) = &roster.owed {
            self.instrument_text(6, 0x82, &format!("Cash Owed to crew: {owed}"), TEXT);
        }
        self.instrument_text(
            6,
            0x91,
            &format!("Next wage due at midnight on {}", roster.next_due),
            TEXT,
        );
        self.instrument_text(
            6,
            0x9b,
            &format!("Crew Needed (After Commander): {}", roster.needed),
            TEXT,
        );
    }

    /// F317's mining equipment list: F318's `0x9c0a` title, then up to twelve
    /// machines from (24,35) in 10-pixel lines, each behind the marker bitmap
    /// 0x31 at (x-18,y-1): the find, the system at the 0x28 tab, the planet
    /// and the hopper at the 0x46 tab.
    fn draw_mining_list(&mut self, rows: &[MiningRow]) {
        const TEXT: u8 = 0x0f;
        self.instrument_text(30, 5, "MINING EQUIPMENT LIST", STATUS_TITLE);
        for (index, row) in rows.iter().take(12).enumerate() {
            let y = 0x23 + index as i32 * 10;
            if let Some(marker) = &self.marker {
                marker.blit_over(
                    &mut self.frame,
                    &self.palette,
                    0x18 - 0x12,
                    y - 1,
                    behind(self.capture, &self.cabins, self.cabin_index),
                );
            }
            self.instrument_text(0x18, y, &row.status, TEXT);
            self.instrument_text(0x18 + 0x50, y, &row.system, TEXT);
            self.instrument_text(0x18 + 0x50 + 0x46, y, &row.planet, TEXT);
            self.instrument_text(0x18 + 0x50 + 0x46 + 0x5a, y, &row.hopper, TEXT);
        }
    }

    /// F316's outstanding contracts: F318's `0x9c09` title tabbed to x 120,
    /// its headings at (2,15) with the tab stops 124, 202, 232 and 292
    /// ("Contract", "Location", "Time", "Other Info", "To Pay"), then each
    /// contract from y 27 in 24-pixel entries: the job wrapped to 120 pixels
    /// at x 2 (`0x9c1e`), the system and station at 124 (`0x9c21`), the
    /// deadline at 202 and the payment at 292 (`0x9c22`/`0x9c28`).
    fn draw_contracts(&mut self, rows: &[ContractRow]) {
        const TEXT: u8 = 0x0f;
        self.instrument_text(120, 5, "OUTSTANDING CONTRACTS", STATUS_TITLE);
        for (x, heading) in [
            (2, "Contract"),
            (124, "Location"),
            (202, "Time"),
            (232, "Other Info"),
            (292, "To Pay"),
        ] {
            self.instrument_text(x, 15, heading, STATUS_TITLE);
        }
        for (index, row) in rows.iter().take(5).enumerate() {
            let y = 27 + index as i32 * 24;
            let mut line = String::new();
            let mut line_y = y;
            let wrap = if row.wide { 0x13b } else { 120 };
            for word in row.contract.split(' ') {
                let candidate = if line.is_empty() {
                    word.to_owned()
                } else {
                    format!("{line} {word}")
                };
                if self.font.width(&candidate).unwrap_or(0) > wrap && !line.is_empty() {
                    self.instrument_text(2, line_y, &line, TEXT);
                    line_y += 10;
                    line = word.to_owned();
                } else {
                    line = candidate;
                }
            }
            if !line.is_empty() {
                self.instrument_text(2, line_y, &line, TEXT);
            }
            if row.wide {
                continue;
            }
            self.instrument_text(124, y, &format!("{},", row.system), TEXT);
            self.instrument_text(124, y + 10, &row.station, TEXT);
            self.instrument_text(202, y, &row.time, TEXT);
            self.instrument_text(292, y, &format!("${}", row.reward), TEXT);
        }
    }

    /// F294's cargo inventory: F318's `0x9c05` title at (30,5) with its
    /// "Refuel" heading at (140,15) beside F1621's button (bitmap 0x31) at
    /// (120,15), the two "Jettison" headings at (2,25) and (88,25), and each
    /// commodity carried (`DATA_008896`, up to 24) with its jettison button:
    /// twelve to a column at x 18 and 106 from y 35 in 10-pixel lines, the
    /// tonnage at the `0x9c13`/`0x9c14` tab stops 74 and 162.
    fn draw_cargo_inventory(&mut self, items: &[(String, u16)]) {
        const TEXT: u8 = 0x0f;
        self.instrument_text(30, 5, "CARGO INVENTORY", STATUS_TITLE);
        self.instrument_text(140, 15, "Refuel", STATUS_TITLE);
        self.instrument_text(2, 25, "Jettison", STATUS_TITLE);
        self.instrument_text(88, 25, "Jettison", STATUS_TITLE);
        if let Some(marker) = &self.marker {
            marker.blit_over(
                &mut self.frame,
                &self.palette,
                120,
                15,
                behind(self.capture, &self.cabins, self.cabin_index),
            );
        }
        for (index, (name, tonnes)) in items.iter().take(24).enumerate() {
            let (x, tab) = if index < 12 { (18, 74) } else { (106, 162) };
            let y = 35 + (index % 12) as i32 * 10;
            if let Some(marker) = &self.marker {
                marker.blit_over(
                    &mut self.frame,
                    &self.palette,
                    x - 12,
                    y - 1,
                    behind(self.capture, &self.cabins, self.cabin_index),
                );
            }
            self.instrument_text(x, y, name, TEXT);
            let cursor = x as usize + self.font.width(name).unwrap_or(0);
            self.instrument_text(cursor.max(tab) as i32, y, &format!("{tonnes}t"), TEXT);
        }
    }

    /// F284 + F288 + F293: the player's ship turning in the status viewport.
    /// The view position is from the statistics' `+0xc` word `w`:
    /// `(w·90000 >> 8, w·11000 >> 8, w·1000)`; F293 turns F1675's two angles
    /// by `DATA_009122 >> 3` and `>> 4` a frame (994 per 20 ms), so one full
    /// turn of the first takes about 10.5 s.
    fn draw_spinning_model(&mut self, scene: &ModelViewer, backdrop: &StatusBackdrop) {
        let model = backdrop.ship;
        let Some(stats) = scene.ship_stats(model) else {
            return;
        };
        let w = f64::from(stats.shield_strength);
        let origin = [
            (w * 90_000.0 / 256.0).floor(),
            (w * 11_000.0 / 256.0).floor(),
            w * 1000.0,
        ];
        // `spin` is 65536 per second; F293 adds 994·50/8 and 994·50/16 a second.
        let seconds = f64::from(backdrop.spin) / 65_536.0;
        let a = (seconds * 994.0 * 50.0 / 8.0) as i64 as i32;
        let b = (seconds * 994.0 * 50.0 / 16.0) as i64 as i32;
        let matrix = scene.matrix_yzt(a & 0xffff, b & 0xffff);
        let rows = std::array::from_fn(|k| {
            std::array::from_fn(|j| f64::from(matrix[3 * k + j]) / 2_147_483_648.0)
        });
        let inputs = AnimationInputs::original(backdrop.tics, backdrop.gear, &scene.shades());
        if let Ok(frame) =
            scene.render_scene_with(model, rows, origin, scene.light_direction(), &inputs)
        {
            self.draw_preview(scene, &frame, model, rows, origin, false, None);
        }
    }

    /// A hull turning in a menu's window: drawn into the page, or with Modern
    /// graphics composited by the GPU over it.
    #[allow(clippy::too_many_arguments)]
    fn draw_preview(
        &mut self,
        scene: &ModelViewer,
        frame: &Frame,
        model: u32,
        rows: [[f64; 3]; 3],
        origin: [f64; 3],
        full_screen: bool,
        skin: Option<crate::ffed3d::ShipSkin>,
    ) {
        if !self.capture {
            self.draw_shapes(scene, &frame.shapes);
            return;
        }
        self.begin_scene();
        let page = self.frame.clone();
        self.draw_frame_model(scene, frame, model, rows, origin);
        if full_screen && self.batches.is_empty() {
            self.batches.push(Vec::new());
            self.batch_models.push(Some(crate::modern3d::Replacement {
                model,
                animation_word: frame.animation_word,
                facility: false,
                rows: rows.map(|row| row.map(|v| v as f32)),
                origin: origin.map(|v| v as f32),
            }));
        }
        if let Some(skin) = skin {
            self.batch_ship_skins
                .extend((0..self.batch_models.len()).map(|batch| (batch, skin)));
        }
        // The preview is composited over the page. Classic-only shapes such as
        // wheel outlines must not be painted into that layer.
        self.frame = page;
        self.deferred.clear();
        self.end_scene(scene, full_screen);
        if let Some(world) = self.world.as_mut() {
            world.ship_preview = true;
        }
    }

    /// F439/F559/F562: the hull turning in the window at the left (placed by the
    /// statistics' `+0xc` word `w` at `(-93000 w / 256, -1000 w / 256, 1000 w)`,
    /// the status page's spin), F561's mark at (4,131)-(4,134) (its scale bar's
    /// length word is never set, so it has none), and the text blocks, tabs and
    /// colours as F1397 leaves them for F1399.
    fn draw_ship_view(&mut self, view: &ShipViewFrame, scene: Option<&ModelViewer>) {
        if let Some(scene) = scene {
            let w = i64::from(view.page.shield);
            // `imul`, then `+0xff` when negative and `sar 8`: a division by 256
            // truncating towards zero.
            let div = |value: i64| (value / 256) as f64;
            let origin = [div(w * -93_000), div(-(w * 1000)), (w * 1000) as f64];
            let seconds = f64::from(view.spin) / 65_536.0;
            let a = (seconds * 994.0 * 50.0 / 8.0) as i64 as i32;
            let b = (seconds * 994.0 * 50.0 / 16.0) as i64 as i32;
            let matrix = scene.matrix_yzt(a & 0xffff, b & 0xffff);
            let rows = std::array::from_fn(|k| {
                std::array::from_fn(|j| f64::from(matrix[3 * k + j]) / 2_147_483_648.0)
            });
            let inputs = AnimationInputs::original(view.tics, 0, &scene.shades());
            if let Ok(frame) = scene.render_scene_with(
                view.page.model,
                rows,
                origin,
                scene.light_direction(),
                &inputs,
            ) {
                self.draw_preview(
                    scene,
                    &frame,
                    view.page.model,
                    rows,
                    origin,
                    false,
                    Some(crate::ffed3d::ShipSkin::Player(u32::from(view.skin_seed))),
                );
            }
        }
        self.line((4, 131), (4, 134), 15);
        for text in &view.page.texts {
            self.draw_view_text(text.x, text.y, &text.bytes);
        }
    }

    /// F1399's pen for an expanded string: `0x0d` starts a 10-pixel line at the
    /// line origin, `0xfd XX` moves the pen to `2 * XX`, `0xfe XX YY` to
    /// (`2 * XX`, `YY`) and makes that x the line origin, `0x01 XX` selects
    /// `DATA_007776[XX]`'s colour. Text is in the BBS colour (`DATA_005286`, 0x7d).
    fn draw_view_text(&mut self, x: i32, y: i32, bytes: &[u8]) {
        // DATA_007776's first entries: white, red, red, 0x5f, 0x11, white, 0x12, white, 0x43.
        const COLOURS: [u8; 9] = [0x0f, 0x10, 0x10, 0x5f, 0x11, 0x0f, 0x12, 0x0f, 0x43];
        let (mut pen_x, mut pen_y, mut origin) = (x, y, x);
        let mut colour = 0x7d;
        let mut run = String::new();
        let mut index = 0;
        let flush =
            |screen: &mut Self, run: &mut String, pen_x: &mut i32, pen_y: i32, colour: u8| {
                if !run.is_empty() {
                    screen.shadow_text(*pen_x, pen_y, run, colour);
                    *pen_x += screen.font.width(run).unwrap_or(0) as i32;
                    run.clear();
                }
            };
        while index < bytes.len() {
            let byte = bytes[index];
            match byte {
                0x0d => {
                    flush(self, &mut run, &mut pen_x, pen_y, colour);
                    pen_x = origin;
                    pen_y += 10;
                    index += 1;
                }
                0xfd | 0x1e => {
                    flush(self, &mut run, &mut pen_x, pen_y, colour);
                    pen_x = i32::from(bytes.get(index + 1).copied().unwrap_or(0)) * 2;
                    index += 2;
                }
                0xfe | 0x1f => {
                    flush(self, &mut run, &mut pen_x, pen_y, colour);
                    pen_x = i32::from(bytes.get(index + 1).copied().unwrap_or(0)) * 2;
                    pen_y = i32::from(bytes.get(index + 2).copied().unwrap_or(0));
                    origin = pen_x;
                    index += 3;
                }
                0x01 => {
                    flush(self, &mut run, &mut pen_x, pen_y, colour);
                    colour = bytes
                        .get(index + 1)
                        .and_then(|selector| COLOURS.get(usize::from(*selector)))
                        .copied()
                        .unwrap_or(colour);
                    index += 2;
                }
                byte if byte >= 0x20 => {
                    run.push(char::from(byte));
                    index += 1;
                }
                _ => index += 1,
            }
        }
        flush(self, &mut run, &mut pen_x, pen_y, colour);
    }

    fn draw_profile(&mut self, profile: &ffe_core::status::Profile) {
        const TEXT: u8 = 0x0f;
        // F1399's 0xfd tab: the pen moves on to the stop, never back.
        let tabbed = |screen: &mut Self, x: i32, y: i32, label: &str, tab: i32, value: &str| {
            screen.instrument_text(x, y, label, TEXT);
            let cursor = x + screen.font.width(label).unwrap_or(0) as i32;
            screen.instrument_text(cursor.max(tab), y, value, TEXT);
        };
        self.instrument_text(
            30,
            5,
            &format!("PROFILE FOR COMMANDER {}", profile.commander),
            STATUS_TITLE,
        );
        self.instrument_text(2, 20, "MILITARY STANDING", TEXT);
        self.instrument_text(114, 20, "LEGAL STATUS", TEXT);
        tabbed(self, 2, 30, "Federal Rank: ", 52, profile.federal_rank);
        tabbed(self, 114, 30, "Federal:", 150, profile.federal_status);
        tabbed(self, 2, 40, "Imperial Title: ", 52, profile.imperial_title);
        tabbed(self, 114, 40, "Imperial:", 150, profile.imperial_status);
        tabbed(self, 2, 50, "Elite Rating:", 52, profile.elite_rating);
        tabbed(self, 114, 50, "Interpol:", 150, profile.interpol_status);
        self.instrument_text(
            2,
            65,
            &format!("{} CRIMINAL RECORD", profile.heading()),
            TEXT,
        );
        for (index, offence) in profile.record.iter().take(10).enumerate() {
            let (x, row) = if index < 5 {
                (4, index)
            } else {
                (108, index - 5)
            };
            self.instrument_text(x, 75 + row as i32 * 9, offence, TEXT);
        }
        self.instrument_text(2, 123, "MEDALS AND PERMITS", TEXT);
        if self.mission_fixes {
            // enhancement-7 / F312: every set bit, four rows a column.
            for (index, medal) in profile.medals.iter().enumerate() {
                let (x, y) = ffe_core::status::medal_position(index);
                self.instrument_text(x, y, medal, TEXT);
            }
        } else {
            for (index, medal) in profile.medals.iter().take(3).enumerate() {
                self.instrument_text(4, 132 + index as i32 * 9, medal, TEXT);
            }
        }
    }

    fn draw_messages(&mut self) {
        if !self.messages_visible {
            return;
        }
        let lines = self.messages.lines(&self.font, &self.clock);
        if lines.is_empty() {
            return;
        }
        let scroll = self.messages.scroll();
        for (index, line) in lines.iter().enumerate() {
            let y = crate::messages::TEXT_Y as i32 - scroll
                + (index * crate::messages::LINE_HEIGHT) as i32;
            if y + crate::messages::LINE_HEIGHT as i32 <= crate::messages::CLIP_TOP as i32 {
                continue;
            }
            if y >= crate::messages::CLIP_BOTTOM as i32 {
                break;
            }
            let colour = if line.header { 17 } else { HUD_COLOUR };
            // F272's first pass: colour 0 at (0xc4, y), the shadow.
            self.text_clipped(
                crate::messages::TEXT_X,
                y,
                &line.text,
                0,
                crate::messages::CLIP_TOP as i32,
                crate::messages::CLIP_BOTTOM as i32,
            );
            // The second: the text's own colours at (0xc3, y - 1). The original's warning
            // strings carry `0x01 0x02 WARNING: 0x01 0x03 text`: selector 2 is DATA_007778's
            // 0x10 (red) and selector 3 DATA_007779's 0x5f in F272's second pass.
            let prefix = if line.header {
                None
            } else {
                ["WARNING: ", "ATTENTION: "]
                    .into_iter()
                    .find(|prefix| line.text.starts_with(prefix))
            };
            if let Some(prefix) = prefix {
                let width = self.font.width(prefix).unwrap_or(0);
                self.text_clipped(
                    crate::messages::SHADOW_X,
                    y - 1,
                    prefix,
                    0x10,
                    crate::messages::CLIP_TOP as i32,
                    crate::messages::CLIP_BOTTOM as i32,
                );
                self.text_clipped(
                    crate::messages::SHADOW_X + width,
                    y - 1,
                    &line.text[prefix.len()..],
                    0x5f,
                    crate::messages::CLIP_TOP as i32,
                    crate::messages::CLIP_BOTTOM as i32,
                );
            } else {
                self.text_clipped(
                    crate::messages::SHADOW_X,
                    y - 1,
                    &line.text,
                    colour,
                    crate::messages::CLIP_TOP as i32,
                    crate::messages::CLIP_BOTTOM as i32,
                );
            }
        }
    }

    /// The player's `F1099` text at its original spots. Shields and hull are only
    /// drawn under the original's conditions; the Autopilot line only while the
    /// autopilot flies; the Set/Act/Alt block ending on row 149 and the turret
    /// angles at (5,76) in turret views.
    fn draw_player_hud(&mut self, view: ViewMode) {
        // F1099 jumps to JUMP_004541 in the missile view: only the combat
        // target's range text is drawn there.
        if view == ViewMode::Missile {
            return;
        }
        let hud = self.hud.clone();
        if let Some(text) = hud.shield_text() {
            self.hud_text(SHIELDS_POS, &text, HUD_COLOUR);
        }
        if let Some(text) = hud.hull_text() {
            self.hud_text(HULL_POS, &text, HUD_COLOUR);
        }
        if hud.autopilot && !self.modern_console {
            self.hud_text(AUTOPILOT_POS, "Autopilot", HUD_COLOUR);
        }
        // F1099's `0x8620`..`0x8623`: the strings' own position codes put
        // both columns' last line on row 149, ten rows a line.
        let speeds = if self.modern_console {
            Vec::new()
        } else {
            hud.speed_layout(&self.font)
        };
        for (x, y, line) in speeds {
            self.hud_text((x, y), &line, HUD_COLOUR);
        }
        if view.is_turret() {
            if let Some(lines) = hud.turret_lines() {
                for (index, line) in lines.iter().enumerate() {
                    self.hud_text(
                        (TURRET_POS.0, TURRET_POS.1 + index * crate::hud::LINE_HEIGHT),
                        line,
                        TURRET_COLOUR,
                    );
                }
            }
        }
    }

    /// F1399's text: F1589 draws every glyph through F1588, colour 0 one pixel
    /// right and down, then the glyph in its colour.
    fn hud_text(&mut self, (x, y): (usize, usize), message: &str, colour: u8) {
        self.shadow_text(x as i32, y as i32, message, colour);
    }

    /// F961 + F962 at one `GameTics`: clear to F961's F1575 background, draw
    /// model 177/176 through F1682/F1683, blit primary bitmap 0x42 at y 158,
    /// then the applicable credits (and the version line once V latches it).
    /// The background and the model's unfixed colours resolve through the
    /// runtime upper palette (`F1326`/`F1327`/`F1330`).
    pub fn draw_intro(
        &mut self,
        scene: Option<&ModelViewer>,
        tics: u32,
        version: bool,
    ) -> Result<(), String> {
        self.modern_dashboard = None;
        // With `capture` the model's faces go to the modern engine like the flight
        // view's: the intro's model is drawn in the same 320x158 view.
        self.begin_scene();
        use crate::front_end::{IntroTimeline, PRIMARY_BITMAP_Y, VERSION_LINE};
        let intro = IntroTimeline::at(tics);
        let background = pack(intro.background) & 0xfff;
        if let Some(viewer) = scene {
            viewer.set_background(background);
            // F959 gives the intro object (`DATA_009127`) the surface seed
            // `+0xa0 = 0x789a3456` (ffe.asm:71595). F1876 generates the patch
            // grid from it, so the planet's terrain is that object's, not the
            // zero-filled default.
            viewer
                .surface_seed
                .set(crate::front_end::INTRO_SURFACE_SEED);
            // `DATA_008812` is 1 by the time the intro loop runs (the executed
            // boot's default Shape Detail); the scene was wrongly built at 2,
            // whose finer subdivision aliased the band textures into speckle.
            // The modern engine draws the surface finer, as in flight.
            let finer = if self.capture {
                crate::modern3d::TERRAIN_DETAIL
            } else {
                0
            };
            viewer.set_surface_detail(self.surface_detail + finer);
            viewer.set_modern_terrain(self.capture);
        }
        let model = match scene {
            Some(viewer) if intro.model != 0 => {
                let (frame, rows, origin) = intro_object(viewer, &intro)?;
                if let Some(error) = frame.children_error.as_deref() {
                    // Model 176's late animation calls a child frame that copies
                    // a basis F1750 leaves as stale stack (animation.md §1.2).
                    // The original would draw whatever that stack held; the port
                    // cannot reproduce it, so report once and keep the credits.
                    if !self.intro_error_reported {
                        eprintln!("Intro model {}: {error}", intro.model);
                        self.intro_error_reported = true;
                    }
                }
                Some((frame, rows, origin))
            }
            Some(viewer) => {
                // The loop point draws no model but F961 still clears to the
                // last F1575 colour; build it with the accumulated cube.
                viewer.prepare_palette();
                None
            }
            None => None,
        };
        // F961's clear (F1618) uses the palette entry F1575 resolved.
        let clear = scene
            .and_then(|viewer| viewer.palette_rgb(background))
            .map(|[r, g, b]| u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b))
            .unwrap_or(self.palette[0]);
        self.frame[..LOGICAL_WIDTH * LOGICAL_HEIGHT].fill(clear);
        self.show_still_sky(clear);
        if let (Some(viewer), Some((frame, rows, origin))) = (scene, model) {
            if self.capture && intro.model == crate::front_end::MODEL_SECOND {
                let seconds =
                    f64::from(tics) / (50.0 * f64::from(crate::front_end::TICS_PER_FRAME));
                self.draw_first_intro(viewer, frame, rows, origin, seconds);
            } else {
                self.draw_frame_layered(viewer, &frame, intro.model, rows, origin);
            }
        }
        // The world phase ends here: the bitmap and the credits lie over the model.
        if let Some(viewer) = scene.filter(|_| self.capture) {
            self.end_scene(viewer, intro.model == crate::front_end::MODEL_FIRST);
        }
        if intro.bitmap && self.capture {
            if let Some(world) = self.world.as_mut() {
                world.intro_wordmark = true;
            }
        } else if intro.bitmap {
            let bitmap = self
                .intro_bitmap
                .as_ref()
                .ok_or("Cache lacks base:bitmap/primary/066 (F962's bitmap 0x42).")?;
            let (width, _) = bitmap.size();
            let x = 160 - width as i32 / 2;
            let palette = self.palette;
            bitmap.blit_rgb(&mut self.frame, &palette, x, PRIMARY_BITMAP_Y);
        }
        let text = self
            .intro_text
            .as_ref()
            .ok_or("Cache lacks the intro credits/widths (cache v27).")?;
        for line in &intro.lines {
            text.draw(
                line,
                &self.font,
                &self.palette,
                &mut self.frame,
                &mut self.text_layer,
            )?;
        }
        if version && tics >= crate::front_end::INTRO_INPUT_FROM {
            text.draw(
                &VERSION_LINE,
                &self.font,
                &self.palette,
                &mut self.frame,
                &mut self.text_layer,
            )?;
        }
        self.present();
        Ok(())
    }

    pub fn draw(
        &mut self,
        state: &Flight,
        views: ViewState,
        scene: Option<&ModelViewer>,
        _modern: bool,
        // The port's notices are not drawn: the original's console shows only
        // F272's log and F1099's texts. Prompts and game events reach the log.
        _message: &str,
    ) {
        self.end_staged_ground();
        self.indexed.fill(0);
        self.panel.blit(&mut self.indexed, 0, 158);
        self.modern_dashboard = None;
        self.weather_thunder = None;
        let dying = state
            .death
            .is_some_and(|death| death.phase == crate::death::DeathPhase::Exploding);
        let mut views = views;
        views.lock_external = self.lock_external;
        let free = self.free_camera;
        if free.is_some() {
            views.mode = ViewMode::External;
        }
        self.batches.clear();
        self.batch_models.clear();
        self.batch_ship_skins.clear();
        self.city_geometry.clear();
        self.footprints.clear();
        self.glass_shells.clear();
        self.lamps.clear();
        self.settlement_glow = 0.0;
        self.facility_parts.clear();
        self.atmospheres.clear();
        self.local_atmosphere = None;
        self.terrain_scales.clear();
        self.ground_bases.clear();
        self.terrain_meshes.clear();
        self.terrain_rivers.clear();
        self.clouds.clear();
        self.lights.clear();
        self.volumes.clear();
        self.eclipses.clear();
        self.body_batches.clear();
        self.star = None;
        self.stellar_batches.clear();
        self.orbital_bodies.clear();
        self.dust.clear();
        self.glowing.clear();
        self.shared_depth.clear();
        self.burning.clear();
        self.sky_view = None;
        self.bitmaps.clear();
        self.deferred.clear();
        self.keep_departure_scene();
        self.world = None;
        let view = views.mode;
        // The original registers the effective background (space colour, or the
        // previous frame's haze) with F1326 before building the palette.
        let background = self.surface_sky.unwrap_or(self.sky);
        if let Some(scene) = scene {
            scene.set_background(
                pack([
                    (((background >> 16) & 0xff) as u8) >> 4,
                    (((background >> 8) & 0xff) as u8) >> 4,
                    ((background & 0xff) as u8) >> 4,
                ]) & 0xfff,
            );
            // The modern engine draws the planets' surfaces finer than the setting asks.
            let finer = if self.capture {
                crate::modern3d::TERRAIN_DETAIL
            } else {
                0
            };
            scene.set_surface_detail(self.surface_detail + finer);
            scene.set_modern_terrain(self.capture);
        }
        let stats = scene.and_then(|scene| scene.ship_stats(state.ship));
        let turrets = stats.is_some_and(|stats| stats.gun_mounts > 2);
        // Docked, the status screen (F2) puts the flight console back, as the
        // executed original does.
        // The galaxy map planned from a berth shows the flight console's map page too.
        let flight_console = state.mode != Mode::Docked
            || self.pad_services
            || self.status_backdrop.is_some()
            || self.galaxy.is_some()
            || self.enhanced_galaxy.is_some()
            || self.system_map.is_some();
        if flight_console {
            // F272's order: primary 43 panel, the scanner globe (secondary
            // 254..261), then F261's buttons, then F270's gauges. F274's
            // contacts come last, after the view (see `draw_scanner_contacts`).
            self.draw_scanner_overlay();
            // F261: the visible `DATA_005100` records in index order. The page
            // (screen buttons, meter, view row, lamps or the F1120 equipment
            // page) is derived first; nothing outside the table is drawn.
            let mut systems = self.systems;
            if turrets {
                systems.mounts = systems.mounts.max(3);
            }
            self.console.apply_flight(view, &views.console, &systems);
            if self.galaxy.is_some() || self.enhanced_galaxy.is_some() || self.system_map.is_some()
            {
                // F834/F840: the map's page replaces the view row while the
                // screen buttons, meter, scanner and lamps stay visible.
                self.console.apply_map(&self.map_console);
            }
        } else {
            self.console.apply_station(&views.console);
        }
        // Common screen controls are present on station pages as well as flight.
        for (_, button) in self.console.drawable() {
            let Some(id) = button.image() else {
                continue;
            };
            if let Some(Some(icon)) = self.icons.get(usize::from(id)) {
                icon.blit(&mut self.indexed, button.x, button.y);
            }
        }
        if state.mode != Mode::Docked || self.status_backdrop.is_some() {
            self.draw_gauges();
        }
        let (speeds, altitude) = self.hud.speed_columns(&self.font);
        let mut sprites: Vec<crate::modern_panel::InterfaceSprite> = self
            .console
            .drawable()
            .filter(|(id, _)| *id > 0x24 && !(0x2c..=0x36).contains(id) && *id != 0x3a)
            .filter_map(|(_, button)| {
                let bitmap = button.image()?;
                let icon = self.icons.get(usize::from(bitmap))?.as_ref()?;
                Some(crate::modern_panel::InterfaceSprite {
                    bitmap,
                    bounds: icon.bounds(button.x, button.y),
                    clip_top: 0,
                })
            })
            .collect();
        if self.systems.ca & 4 != 0 {
            let bitmap = 254 + self.scanner.as_ref().map_or(0, |view| view.orientation & 7) as u16;
            if let Some(Some(icon)) = self.icons.get(usize::from(bitmap)) {
                sprites.insert(
                    0,
                    crate::modern_panel::InterfaceSprite {
                        bitmap,
                        bounds: icon.bounds(101, 175),
                        clip_top: 0,
                    },
                );
            }
        }
        if state.mode != Mode::Docked {
            for (index, value) in [self.fuel_gauge, u32::from(self.heat), 0]
                .into_iter()
                .enumerate()
            {
                if let Some(icon) = &self.gauges[index] {
                    sprites.push(crate::modern_panel::InterfaceSprite {
                        bitmap: crate::combat::GAUGE_BITMAPS[index] as u16,
                        bounds: icon.bounds([249, 242, 237][index], 161),
                        clip_top: 0xad - ffe_core::laser::gauge_height(value),
                    });
                }
            }
        }
        // The glass dashboard shows the F5 page's missiles and systems beside the flight page.
        let mut ship_page = self.console.clone();
        ship_page.apply_engines_off_page(&self.systems);
        let (speed_set, speed_act) = self.hud.speed_pair();
        // F1116's warning lamp (0x47) is up while landed; a station berth has no lamps.
        let docked = state.mode == Mode::Docked || self.console.is_visible(0x47);
        let glass = self.glass_data.clone().map(|mut data| {
            data.flight_comms = self.comms.is_some();
            data.planner_root = self.system_map.is_none()
                && self
                    .enhanced_galaxy
                    .as_ref()
                    .is_some_and(|map| map.page.is_none());
            if self.issue.is_none()
                && !self.station_view
                && (state.mode == Mode::Docked || self.pad_services)
            {
                data.station = self
                    .dock
                    .as_ref()
                    .map(|dock| dock.screen)
                    .or_else(|| self.market.as_ref().map(|_| StationScreen::Market));
            }
            if let Some(projection) = &data.bulletin {
                data.station = Some(projection.view.screen);
            }
            if self.status_backdrop.is_some()
                || self.system_map.is_some()
                || self.galaxy.as_ref().is_some_and(|m| m.page.is_some())
                || self
                    .enhanced_galaxy
                    .as_ref()
                    .is_some_and(|m| m.page.is_some())
            {
                data.latest_messages.clear();
            } else if self.messages_visible {
                data.latest_messages = self
                    .messages
                    .entries()
                    .iter()
                    .rev()
                    .take(2)
                    .map(|entry| entry.text.clone())
                    .collect();
            }
            data
        });
        self.modern_dashboard = (!dying).then(|| crate::modern_panel::Dashboard {
            console: self.console.clone(),
            ship_page,
            docked,
            speed_set,
            speed_act,
            top: if state.mode == Mode::Docked || self.pad_services {
                VIEW_HEIGHT
            } else {
                crate::modern_panel::TOP
            },
            speeds,
            altitude,
            gauges: [
                // Modern shows the weapons reserve on the NRG bar; Classic (which
                // never draws this dashboard) keeps the fuel value it had.
                ffe_core::laser::gauge_height(if self.capture {
                    self.nrg_gauge
                } else {
                    self.fuel_gauge
                }),
                ffe_core::laser::gauge_height(u32::from(self.heat)),
                0,
            ],
            npc_button: self.npc_button,
            npc_list_open: self.npc_list_open,
            glass,
            clock: self.clock.clone(),
            messages: self
                .messages
                .lines(&self.font, &self.clock)
                .into_iter()
                .enumerate()
                .filter(|(index, line)| {
                    let y = crate::messages::TEXT_Y as i32 - self.messages.scroll()
                        + (*index * crate::messages::LINE_HEIGHT) as i32;
                    self.messages_visible
                        && !line.header
                        && y >= crate::messages::CLIP_TOP as i32
                        && y < crate::messages::CLIP_BOTTOM as i32
                })
                .map(|(_, line)| line.text)
                .collect(),
            scanner: self
                .scanner
                .as_ref()
                .filter(|_| self.systems.ca & 4 != 0)
                .map_or_else(Vec::new, |scanner| {
                    scanner
                        .marks()
                        .into_iter()
                        .map(|mark| (mark, self.palette[usize::from(mark.colour)]))
                        .collect()
                }),
            sprites,
            menu: None,
        });
        // The lift stages leave the view as the last frame left it (below), so
        // only the console rows come from the indexed layer then.
        let lift_alone = self.lift.as_ref().is_some_and(|lift| !lift.world);
        if lift_alone && self.capture {
            self.frame[..320 * VIEW_HEIGHT].fill(0x070b12);
        }
        let first = if lift_alone { 320 * VIEW_HEIGHT } else { 0 };
        for (pixel, index) in self.frame[first..].iter_mut().zip(&self.indexed[first..]) {
            *pixel = self.palette[usize::from(*index)];
        }
        // The original clears the upper view to the palette entry nearest its
        // space colour (`FUNC_001618_ClearUpperBuf`); the port draws the captured
        // quantised colour (`prefs::space_colour_rgb`, `DATA_008815..817`) and
        // registers the same `(0,0,index)` request with the runtime palette, so
        // the models and FX around it are quantised against it.
        // The lift stages' views (F1069-F1087) draw their objects straight
        // through F1682 and never run F1052, so nothing clears the view: what
        // the lift does not cover keeps the previous frame (the closed door
        // shows through the interior's open end while the lift travels).
        if (state.mode != Mode::Docked || self.pad_services || free.is_some()) && !lift_alone {
            // F1052 clears with the background colour the previous frame's scene
            // left in `DATA_008814..8817`; a planet's haze overrides the space
            // colour until the eye is out of it again.
            // Modern's sky is generated, with the atmosphere over it.
            let background = if self.capture {
                self.sky
            } else {
                self.surface_sky.unwrap_or(self.sky)
            };
            self.frame[..320 * VIEW_HEIGHT].fill(background);
        }
        if let Some(page) = self.system_map.take() {
            self.draw_system_map(&page, scene);
            self.present();
            return;
        }
        if let Some(page) = self.enhanced_galaxy.take() {
            self.draw_enhanced_galaxy(&page);
            self.present();
            return;
        }
        if let Some(map) = self.galaxy.take().filter(|_| scene.is_some()) {
            self.draw_galaxy(scene.unwrap(), &map);
            self.present();
            return;
        }
        if state.mode == Mode::Docked && free.is_none() {
            self.frame[..320 * 158].copy_from_slice(&self.cabins[self.cabin_index]);
            self.draw_station_page(scene, true);
        } else if self.pad_services && free.is_none() {
            // F343 over the landed view (`0x30`): the station screen covers the
            // 3-D view, while the console/scanner page and the message clock
            // above it stay live. The ship's mode is still `Flight`, so closing
            // the board with F1 (F1003) reveals the same landed view and model.
            self.frame[..320 * 158].copy_from_slice(&self.cabins[self.cabin_index]);
            self.draw_station_page(scene, false);
        } else if let Some((elapsed, whole)) = self.hyperspace_streaks.take() {
            // enhancement-15: the stars and dust streak past instead of the tunnel.
            self.draw_hyperspace_transit(elapsed, whole);
        } else if let (Some(word), Some(viewer)) = (self.hyperspace.take(), scene) {
            // F1066: the tunnel replaces the view while the ship is in mode 4.
            // F1575 requests (0, 0, 4) for the clear; model 0xa5 stands at F959's
            // object origin (0, 0, 0x14820) with F1093's 0x7f000000 rows and the
            // transit's progress as global 0.
            let colour = pack([0, 0, 4]) & 0xfff;
            viewer.set_background(colour);
            let clear = viewer
                .palette_rgb(colour)
                .map(|[r, g, b]| u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b))
                .unwrap_or(0);
            self.frame[..320 * VIEW_HEIGHT].fill(clear);
            self.show_still_sky(clear);
            let rows = [
                [127.0 / 128.0, 0.0, 0.0],
                [0.0, 127.0 / 128.0, 0.0],
                [0.0, 0.0, 127.0 / 128.0],
            ];
            let mut inputs = AnimationInputs::original(0, 0, &viewer.shades());
            inputs.globals[0] = word;
            if let Ok(frame) = viewer.render_scene_with(
                HYPERSPACE_MODEL,
                rows,
                [0.0, 0.0, 0x14820 as f64],
                viewer.light_direction(),
                &inputs,
            ) {
                self.draw_frame(viewer, &frame);
            }
            // The tunnel is the whole world phase: what follows lies over it.
            if self.capture {
                let clearings = self.level_ports();
                self.world = Some(crate::modern3d::World {
                    port_preview: self.port_preview.clone(),
                    clearings,
                    batches: std::mem::take(&mut self.batches),
                    city_geometry: Vec::new(),
                    glass_shells: Vec::new(),
                    footprints: Vec::new(),
                    lamps: std::mem::take(&mut self.lamps),
                    settlement_glow: std::mem::take(&mut self.settlement_glow),
                    batch_models: std::mem::take(&mut self.batch_models),
                    batch_ship_skins: std::mem::take(&mut self.batch_ship_skins),
                    facility_parts: std::mem::take(&mut self.facility_parts),
                    atmospheres: std::mem::take(&mut self.atmospheres),
                    local_atmosphere: self.local_atmosphere.take(),
                    terrain_scales: std::mem::take(&mut self.terrain_scales),
                    ground_bases: std::mem::take(&mut self.ground_bases),
                    terrain_meshes: std::mem::take(&mut self.terrain_meshes),
                    terrain_rivers: std::mem::take(&mut self.terrain_rivers),
                    clouds: std::mem::take(&mut self.clouds),
                    lights: std::mem::take(&mut self.lights),
                    volumes: std::mem::take(&mut self.volumes),
                    eclipses: std::mem::take(&mut self.eclipses),
                    bodies: std::mem::take(&mut self.body_batches),
                    star: self.star.take(),
                    stellar_batches: std::mem::take(&mut self.stellar_batches),
                    orbital_bodies: std::mem::take(&mut self.orbital_bodies),
                    glowing: std::mem::take(&mut self.glowing),
                    shared_depth: std::mem::take(&mut self.shared_depth),
                    burning: std::mem::take(&mut self.burning),
                    sky: self.sky_view.take(),
                    bitmaps: std::mem::take(&mut self.bitmaps),
                    snapshot: self.frame.clone(),
                    dust: std::mem::take(&mut self.dust),
                    precipitation: None,
                    overlay: Default::default(),
                    water_view: None,
                    hud: Vec::new(),
                    crisp: Vec::new(),
                    full_screen: false,
                    intro_wordmark: false,
                    title: Vec::new(),
                    ship_preview: false,
                    panel: false,
                    reprojection: None,
                    snow: 0.0,
                    wet: 0.0,
                    up: [0.0, 1.0, 0.0],
                });
                let deferred = std::mem::take(&mut self.deferred);
                self.draw_shapes(viewer, &deferred);
            }
        } else {
            let scale = scene.and_then(model_scale).unwrap_or(DEFAULT_MODEL_SCALE);
            let camera = free.unwrap_or_else(|| Camera::new(state, &views, stats.as_ref(), scale));
            // The generated sky starts with the space colour. Modern applies
            // atmosphere over it according to the current view and altitude.
            let open = self.lift.as_ref().is_none_or(|lift| lift.world);
            if self.capture && open {
                let axis = |k: usize| {
                    let mut unit = [0.0; 3];
                    unit[k] = 1.0;
                    camera.direction(unit).map(|c| c as f32)
                };
                let mut rows = [axis(0), axis(1), axis(2)];
                // A showcase turns its sky: its camera is not a flight camera, so what it
                // turns by comes from the showcase.
                if let Some(turn) = self.sky_turn {
                    rows = std::array::from_fn(|i| {
                        std::array::from_fn(|k| (0..3).map(|j| turn[i][j] * rows[j][k]).sum())
                    });
                }
                self.sky_view = Some(crate::modern3d::SkyView {
                    rows,
                    key: self.sky,
                    stars: self.stars_visible,
                });
            }
            // For the modern engine's eclipses: the bodies where the camera sees them.
            self.object_scale = scale;
            self.casters = self
                .discs
                .iter()
                .map(|disc| (camera.point(disc.centre), disc.radius, disc.star))
                .collect();
            // A new flight step continues the stream where the last frame left it;
            // redrawing the same step replays it.
            if self.jitter.tick != Some(state.ticks) {
                self.jitter.tick = Some(state.ticks);
                self.jitter.start = self.jitter.cursor;
            }
            self.jitter.cursor = self.jitter.start;
            let world = self.lift.as_ref().is_none_or(|lift| lift.world);
            // The original registers every object's colours, builds the palette once
            // (F1330) and then draws the frame (docs/notes/palette.md section 6): the
            // objects are run twice, first only to register, then drawn.
            let eye = stats.map_or([0, 0], |s| s.eye);
            if self.capture {
                self.draw_modern_world(state, &views, scene, &camera, world, eye);
            } else {
                if let Some(scene) = scene.filter(|_| !self.palette_build_per_object) {
                    let saved = (
                        self.frame.clone(),
                        self.jitter,
                        self.object_queue.clone(),
                        self.ship_beams.clone(),
                        self.surface_sky,
                    );
                    scene.begin_registration();
                    self.draw_world_pass(state, view, Some(scene), &camera, world, eye);
                    scene.finish_registration();
                    (
                        self.frame,
                        self.jitter,
                        self.object_queue,
                        self.ship_beams,
                        self.surface_sky,
                    ) = saved;
                }
                self.draw_world_pass(state, view, scene, &camera, world, eye);
                if let Some(scene) = scene.filter(|_| !self.palette_build_per_object) {
                    scene.end_frame_palette();
                }
            }
            // enhancement-15: keep the scene for the next jump to streak away from, then
            // streak the new system's view in after one.
            self.draw_hyperspace_arrival();
            // Text labels (`l`): the original's F989 walks the live objects and
            // F1108 draws each name at its screen position (colour 15).
            // F1099 draws the labels (F1108) only outside view 6, where F1109's
            // readouts take their place.
            if world && views.console.labels && view != ViewMode::Combat {
                self.draw_body_labels(&camera);
            }
            if world && view == ViewMode::Combat {
                self.draw_combat_readouts(&camera);
            }
            // F1104's death hold shows the external view alone: it clears the
            // whole screen once (F1577) and nothing redraws the console, the
            // HUD texts or the scanner (the executed probe's frames).
            if !dying && self.director.is_none() && !self.showcase && free.is_none() {
                // F1100's range and F1099's target shields/hull, then the
                // player's own shields, hull, Autopilot and Set/Act/Alt.
                self.draw_target_hud();
                self.draw_player_hud(view);
                // F1100's targeting tunnels (F1113/F1114), then F1111's fixed
                // gunsight (bitmap 97) and its blinking targetter cursor, then
                // F1112's velocity marker (bitmap 98, front view only).
                self.draw_target_tunnels();
                self.draw_gunsight(view, state, &camera);
                // enhancement-16: the marker in every first-person view, and the
                // retrograde marker opposite it.
                let markers = self.velocity_markers && first_person_view(view);
                if view == ViewMode::Front || markers {
                    self.draw_velocity_marker(state, &camera);
                }
                if markers {
                    self.draw_retrograde_marker(state, &camera);
                }
                // enhancement-11: the off-view target arrow.
                self.draw_edge_indicator();
                if let Some(hud) = self.dogfight_hud.take() {
                    let red = crate::targeter::COMBAT_COLOUR;
                    self.hud_text(
                        (160usize.saturating_sub(self.text_width(&hud.label) / 2), 22),
                        &hud.label,
                        red,
                    );
                    self.hud_text(
                        (
                            160usize.saturating_sub(self.text_width(&hud.detail) / 2),
                            33,
                        ),
                        &hud.detail,
                        0x5f,
                    );
                    if let Some((x, y, radius)) = hud.mark {
                        let r = (radius + 3).clamp(6, 30);
                        let tip = if hud.in_range { 5 } else { 3 };
                        let corners = [(-1, -1), (-1, 1), (1, -1), (1, 1)].map(|(dx, dy)| {
                            let (cx, cy) = (x + dx * r, y + dy * r);
                            [(cx - dx * tip, cy), (cx, cy), (cx, cy - dy * tip)]
                        });
                        if let Some(world) = self.world.as_mut() {
                            world.hud.push(HudShape::lines(
                                HUD_COMBAT,
                                corners
                                    .map(|points| {
                                        points
                                            .map(|(x, y)| [x as f32 + 0.5, y as f32 + 0.5])
                                            .to_vec()
                                    })
                                    .to_vec(),
                            ));
                        } else {
                            for [a, b, c] in corners {
                                self.line(a, b, red);
                                self.line(b, c, red);
                            }
                        }
                    }
                    self.dogfight_hud = Some(hud);
                }
                // F274/F275's scanner contacts own the console's scanner area
                // and may reach over its top row into the view.
                if !self.modern_console {
                    self.draw_scanner_contacts();
                }
            }
            // enhancement-10: the port-only NPC targeting list and button.
            // Both only draw in the flight view; the list covers the HUD too,
            // and the button stays on top so it can close the list.
            if self.npc_list_open {
                self.draw_npc_list();
            }
            if self.npc_button {
                self.draw_npc_button();
            }
            // enhancement-17: the most urgent contract, at the top of the view between
            // the player's and the target's readouts.
            if let Some((lines, overdue)) = self
                .mission_tracker
                .take()
                .filter(|_| !dying && view != ViewMode::Missile)
            {
                self.draw_mission_tracker(&lines, overdue);
            }
            // enhancement-15: the drive charging after H.
            self.draw_hyperspace_charge(dying);
            // F343: the comms list, over the view.
            if let Some(rows) = self.comms.clone().filter(|_| !dying) {
                self.draw_comms(&rows);
            }
        }
        // The original HUD now owns the top rows and the lower left: the port's
        // top bar, controls button, SPEED line and status/map/autopilot block are
        // gone (they covered the shields/hull rows, the Autopilot and Set/Act
        // lines, and the lift's lower rows).
        if state.mode == Mode::Flight || self.status_backdrop.is_some() {
            if let Some(backdrop) = self.status_backdrop.clone() {
                self.draw_status_backdrop(&backdrop, scene);
            }
            if let Some(page) = self.equipment_status.clone() {
                self.draw_equipment_status(&page);
            }
            if let Some(profile) = self.profile.clone() {
                self.draw_profile(&profile);
            }
            if let Some(items) = self.cargo_inventory.clone() {
                self.draw_cargo_inventory(&items);
            }
            if let Some(roster) = self.crew_roster.clone() {
                self.draw_crew_roster(&roster);
            }
            if let Some(rows) = self.roster.clone() {
                self.draw_roster(&rows);
            }
            if let Some(rows) = self.contracts.clone() {
                self.draw_contracts(&rows);
            }
            if let Some(rows) = self.mining_list.clone() {
                self.draw_mining_list(&rows);
            }
        }
        if state.mode == Mode::Docked {
            // The docked screens put the game's console message in the console's
            // message area at the lower right, not over the menu. F272's green
            // date/time header stays live under it (the source's station screen
            // shows the clock advancing).
            self.draw_messages();
        } else {
            // F272's text window: date/time header, ten entries, 124-pixel wrap,
            // shadow at (195, y-1) and text at (196, y), clipped to y 158..199.
            if self.profile.is_none() && !dying && self.director.is_none() {
                // The pad services board keeps it, so the green clock stays visible
                // over the console (F272 runs in the station screens too).
                self.draw_messages();
            }
        }
        if dying || self.director.is_some() {
            self.frame[320 * VIEW_HEIGHT..].fill(0);
        }
        if self.director.is_some() {
            self.modern_dashboard = None;
        }
        self.present();
    }

    /// One pass over the flight view's objects: the background stars, the planets,
    /// stations, ships and effects, the lift and the beam. `Screen::draw` runs it
    /// twice per frame, registering colours and then drawing (see
    /// [`ModelViewer::begin_registration`]).
    fn draw_world_pass(
        &mut self,
        state: &Flight,
        view: ViewMode,
        scene: Option<&ModelViewer>,
        camera: &Camera,
        world: bool,
        eye: [i16; 2],
    ) {
        let camera = *camera;
        // F1052 gates the background on stars and the preceding frame's haze.
        // DOS F1775 (file 0x51cac) transposes the camera basis through F1665
        // (0x4ac60), then F1683 (0x4c164) copies (0, 0, 0x200) unchanged.
        if world && self.stars_visible && self.surface_sky.is_none() {
            if let Some(scene) = scene {
                // F1775 takes the camera object's own rows (F1679's absolute
                // rows inside a rotating frame), so the sky is fixed to the
                // system's axes. It must not follow the star's F866 spin, which
                // turned the sky round the ship under time acceleration.
                const SYSTEM_AXES: [[f64; 3]; 3] =
                    [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
                let rows = SYSTEM_AXES.map(|axis| camera.direction(axis));
                let origin = camera
                    .direction(camera.axes[2])
                    .map(|component| component * BACKGROUND_DEPTH);
                let mut inputs = AnimationInputs::original(0, 0, &scene.shades());
                inputs.depth_detail = true;
                inputs.detail = self.shape_detail;
                if let Ok(frame) = scene.render_scene_with(
                    BACKGROUND_MODEL,
                    rows,
                    origin,
                    scene.light_direction(),
                    &inputs,
                ) {
                    self.draw_frame(scene, &frame);
                }
            }
        }
        if world {
            // F1052 sets `DATA_008814` to 0 before F1536 draws the objects;
            // the scene's planets set it again when their haze holds the eye.
            if let Some(scene) = scene {
                scene.clear_haze_sky();
            }
            // F1536 queues every object of the frame, the planets and
            // the star with the stations and ships, and F1789 draws the
            // one queue by depth key: the setting star at Hope draws over
            // the starport's buildings, as in the original's start frame.
            if state.system_flight && scene.is_some() {
                self.object_queue = Some(Vec::new());
            }
            self.draw_discs(&camera, scene);
            self.surface_sky = scene.and_then(|scene| scene.haze_sky()).map(|colour| {
                u32::from(colour[0]) << 16 | u32::from(colour[1]) << 8 | u32::from(colour[2])
            });
        } else {
            self.surface_sky = None;
        }
        // FUNC_001054 hides the player's own ship only in the front view.
        // Painter's order between the two objects: the farther one first.
        let own_ship = state.death.is_none() && view != ViewMode::Front;
        if state.system_flight && world {
            if let Some(scene) = scene {
                self.draw_system_stations(scene, state, &camera, own_ship);
            }
        }
        let ship_first = own_ship
            && world
            && !state.system_flight
            && distance(camera.position, state.position) > distance(camera.position, [0.0; 3]);
        if ship_first {
            if let Some(scene) = scene {
                self.draw_ship(scene, state, &camera);
            }
        }
        // In a system the prototype's station at the origin is not there.
        let drawn = !world
            || state.system_flight
            || scene.is_some_and(|scene| self.draw_station(scene, state, &camera));
        if !ship_first && own_ship && world && !state.system_flight {
            if let Some(scene) = scene {
                self.draw_ship(scene, state, &camera);
            }
        }
        // Placeholder wireframe when the cache has no drawable model 74.
        let vertices = [
            [-40.0, -40.0, -40.0],
            [40.0, -40.0, -40.0],
            [40.0, 40.0, -40.0],
            [-40.0, 40.0, -40.0],
            [-40.0, -40.0, 40.0],
            [40.0, -40.0, 40.0],
            [40.0, 40.0, 40.0],
            [-40.0, 40.0, 40.0],
        ];
        for (a, b) in [
            (0, 1),
            (1, 2),
            (2, 3),
            (3, 0),
            (4, 5),
            (5, 6),
            (6, 7),
            (7, 4),
            (0, 4),
            (1, 5),
            (2, 6),
            (3, 7),
        ] {
            if drawn {
                break;
            }
            if let (Some(a), Some(b)) = (
                camera.project(vertices[a], true),
                camera.project(vertices[b], true),
            ) {
                self.line(a, b, 12);
            }
        }
        for (a, b) in [
            ([-14.0, -12.0, -41.0], [14.0, -12.0, -41.0]),
            ([14.0, -12.0, -41.0], [14.0, 12.0, -41.0]),
            ([14.0, 12.0, -41.0], [-14.0, 12.0, -41.0]),
            ([-14.0, 12.0, -41.0], [-14.0, -12.0, -41.0]),
        ] {
            if drawn {
                break;
            }
            if let (Some(a), Some(b)) = (camera.project(a, true), camera.project(b, true)) {
                self.line(a, b, if state.docking_requested { 17 } else { 18 });
            }
        }
        if let (Some(lift), Some(scene)) = (self.lift.take(), scene) {
            self.draw_lift(scene, &lift, &camera, eye);
            self.lift = Some(lift);
        }
        self.draw_flight_beam(state, view, scene, &camera);
    }

    /// The Escape preference pages: `FUNC_000225_SysMenuDisplayNonFile`'s
    /// 320x158 upper view over the console. Background palette index 3 is the
    /// original's clear colour for (3,3,3) (`DATA_009222`), the icons are
    /// `0x2c`/`0x2d`, and every rectangle is `DATA_004903`..`DATA_004905`.
    /// A bullet marks the port's keyboard selection (the original is mouse-only).
    pub fn draw_prefs(&mut self, prefs: &Prefs) {
        // A whole screen of its own: no 3-D view for the modern engine.
        self.world = None;
        // Modern replaces the 320x158 page with its own full-screen console
        // (`glass_dash::menu`); Classic keeps the original page below.
        self.modern_dashboard =
            (prefs.display.graphics == crate::modern::Graphics::Modern).then(|| {
                crate::modern_panel::Dashboard::menu(crate::glass_dash::menu::Menu::of(prefs))
            });
        // The original only clears the upper view; the console below it stays
        // visible (`FUNC_000225` calls `FUNC_001618_ClearUpperBuf`).
        self.indexed.fill(0);
        self.panel.blit(&mut self.indexed, 0, VIEW_HEIGHT as i32);
        for y in VIEW_HEIGHT..LOGICAL_HEIGHT {
            for x in 0..LOGICAL_WIDTH {
                let index = self.indexed[y * LOGICAL_WIDTH + x];
                self.frame[y * LOGICAL_WIDTH + x] = self.palette[usize::from(index)];
            }
        }
        self.rect(0, 0, 320, VIEW_HEIGHT, 3);
        let rows = prefs.rows();
        for row in &rows {
            let on = match row.mark {
                Mark::Action => row.applied,
                Mark::Radio(on) | Mark::Toggle(on) => on,
            };
            self.prefs_icon(row.x, row.y, on);
            let colour = if row.applied { row.colour } else { 8 };
            self.shadow_text(row.x + 16, row.y, row.label, colour);
        }
        for text in prefs.texts() {
            self.shadow_text(text.x, text.y, text.text, text.colour);
        }
        if let Some((x, y, line, colour)) = prefs.commander_line() {
            self.shadow_text(x, y, &line, colour);
        }
        if prefs.keyboard {
            if let Some(row) = rows.get(prefs.selected) {
                self.prefs_bullet(row.x - 9, row.y + 2);
            }
        }
        self.present();
    }

    /// A pick-a-commander list (Load, Delete, confirmations) drawn like the
    /// Escape preference pages: the same palette-3 upper view over the console,
    /// the 0x2c/0x2d icons, shadowed labels, a heading and sub-heading in the
    /// pages' colours, and the keyboard bullet. `rows` are (label, selected).
    pub fn draw_pref_list(
        &mut self,
        heading: &str,
        subheading: &str,
        rows: &[(String, bool)],
        footer: &str,
    ) {
        // A whole screen of its own: no 3-D view for the modern engine.
        self.world = None;
        self.modern_dashboard = None;
        self.indexed.fill(0);
        self.panel.blit(&mut self.indexed, 0, VIEW_HEIGHT as i32);
        for y in VIEW_HEIGHT..LOGICAL_HEIGHT {
            for x in 0..LOGICAL_WIDTH {
                let index = self.indexed[y * LOGICAL_WIDTH + x];
                self.frame[y * LOGICAL_WIDTH + x] = self.palette[usize::from(index)];
            }
        }
        self.rect(0, 0, 320, VIEW_HEIGHT, 3);
        self.shadow_text(32, 8, heading, 17);
        self.shadow_text(32, 18, subheading, 16);
        for (index, (label, selected)) in rows.iter().enumerate() {
            let y = 28 + 10 * index as i32;
            self.prefs_icon(32, y, *selected);
            let text: String = label.chars().take(30).collect();
            self.shadow_text(48, y, &text, 15);
            if *selected {
                self.prefs_bullet(23, y + 2);
            }
        }
        self.shadow_text(32, 140, footer, 16);
        self.present();
    }

    /// The row of [`Self::draw_pref_list`] under the logical point (`x`, `y`),
    /// counted from the first row drawn: the icon, the name and the gap to the
    /// next row all belong to it.
    pub fn pref_list_row(x: i32, y: i32, rows: usize) -> Option<usize> {
        if !(20..=300).contains(&x) || y < 27 {
            return None;
        }
        let row = ((y - 27) / 10) as usize;
        (row < rows.min(PREF_LIST_ROWS)).then_some(row)
    }

    /// The save menu's name entry: the preference list's page with one text
    /// box. `name` is what the player types; `suffix` (`.json`) follows it inside
    /// the box in the sub-heading's red and is never part of the edit. `caret`
    /// draws the insertion bar after the name.
    pub fn draw_pref_textbox(
        &mut self,
        heading: &str,
        subheading: &str,
        name: &str,
        suffix: &str,
        caret: bool,
        footer: &str,
    ) {
        // A whole screen of its own: no 3-D view for the modern engine.
        self.world = None;
        self.modern_dashboard = None;
        self.draw_pref_list(heading, subheading, &[], footer);
        let (x, y, width, height) = (32usize, 30usize, 256usize, 14usize);
        self.rect(x, y, width, height, 15);
        self.rect(x + 1, y + 1, width - 2, height - 2, 0);
        let width_of = |screen: &Self, text: &str| -> usize {
            text.bytes()
                .map(|code| screen.font.glyph(code).map_or(0, |glyph| glyph.advance))
                .sum()
        };
        let text_y = y + 3;
        self.shadow_text(x as i32 + 4, text_y as i32, name, 15);
        let after_name = x + 4 + width_of(self, name);
        if caret {
            self.rect(after_name + 1, y + 3, 1, 8, 18);
        }
        self.shadow_text(after_name as i32 + 4, text_y as i32, suffix, 16);
        self.present();
    }

    /// `0x2c` (on) and `0x2d` (off): a red or grey square with a dark border,
    /// as the menu icon bitmap draws it at the hot area's origin.
    fn prefs_icon(&mut self, x: i32, y: i32, on: bool) {
        let bitmap = if on {
            self.prefs_on.as_ref()
        } else {
            self.prefs_off.as_ref()
        };
        if let Some(bitmap) = bitmap {
            bitmap.blit_rgb(&mut self.frame, &self.palette, x, y);
            return;
        }
        // Fallback for a cache without the primary bitmaps: the same 11x10
        // pattern, hand-drawn (the on icon's captured pixel values).
        let (edge, body, shade) = if on { (16u8, 29u8, 26u8) } else { (8, 0, 8) };
        let (x, y) = (x.max(0) as usize, y.max(0) as usize);
        self.rect(x + 2, y + 1, 7, 1, edge);
        self.rect(x + 2, y + 2, 1, 5, edge);
        self.rect(x + 3, y + 2, 6, 5, body);
        self.rect(x + 9, y + 2, 1, 5, shade);
        self.rect(x + 2, y + 7, 7, 1, body);
        self.rect(x + 3, y + 8, 6, 1, shade);
    }

    /// FFE text with its one-pixel black drop shadow.
    /// The keyboard selection's round 4x4 bullet with a drop shadow, its top
    /// left at (x, y).
    fn prefs_bullet(&mut self, x: i32, y: i32) {
        for (dx, dy, colour) in [(1, 1, 0u8), (0, 0, 18)] {
            let (x, y) = ((x + dx) as usize, (y + dy) as usize);
            self.rect(x + 1, y, 2, 1, colour);
            self.rect(x, y + 1, 4, 2, colour);
            self.rect(x + 1, y + 3, 2, 1, colour);
        }
    }

    /// The debug console and its counters over the finished frame: `corner`
    /// at the top right, `status` at the top left, and the console's `lines`
    /// on a dark panel.
    pub fn draw_debug_overlay(&mut self, corner: &str, status: &str, lines: &[String]) {
        if !lines.is_empty() {
            let height = (lines.len() * 10 + 6).min(150);
            self.rect(0, 12, 320, height, 0);
        }
        if !corner.is_empty() {
            let x = 316 - self.text_width(corner) as i32;
            self.shadow_text(x.max(0), 2, corner, 15);
        }
        if !status.is_empty() {
            self.shadow_text(4, 2, status, 15);
        }
        for (row, line) in lines.iter().enumerate() {
            let line: String = line.chars().take(64).collect();
            self.shadow_text(4, 15 + 10 * row as i32, &line, 15);
        }
    }

    pub fn draw_graphics_notice(&mut self, message: &str) {
        let x = (320 - self.text_width(message) as i32).max(0) / 2;
        self.shadow_text(x, 5, message, 15);
    }

    fn instrument_text(&mut self, x: i32, y: i32, message: &str, colour: u8) {
        if !self.modern_console {
            self.shadow_text(x, y, message, colour);
            return;
        }
        if x < 0 || y < 0 {
            return;
        }
        use crate::glass_dash::{ProjectionText, ProjectionTextSize};
        self.text_layer.projection.push(ProjectionText {
            content: message.to_owned(),
            x: x as usize,
            baseline: (y * 4 / 5) + 6,
            rows: 0..VIEW_HEIGHT as i32,
            size: ProjectionTextSize::Body,
            colour: match colour {
                STATUS_TITLE => 0x80d6ff,
                0x10 => 0xff907c,
                _ => 0xd4e8ef,
            },
        });
    }

    fn shadow_text(&mut self, x: i32, y: i32, message: &str, colour: u8) {
        if x < 0 || y < 0 {
            return;
        }
        self.text(x as usize + 1, y as usize + 1, message, 0);
        self.text(x as usize, y as usize, message, colour);
    }

    /// The navigation map: a scrolling list at the left and a plot of the bodies
    /// around the ship (log scale, the ship at the centre) at the right.
    /// The list row of the map under logical pixel (x, y), as `draw_map` lays them out.
    pub fn map_row(selected: usize, count: usize, x: i32, y: i32) -> Option<usize> {
        let rows = 11usize;
        if !(10..=190).contains(&x) || y < 21 {
            return None;
        }
        let row = ((y - 21) / 11) as usize;
        let first = selected
            .saturating_sub(rows / 2)
            .min(count.saturating_sub(rows));
        (row < rows && first + row < count).then_some(first + row)
    }

    /// The row of the navigation list under logical pixel (x, y): the original's two
    /// columns of nine, 15 pixels apart from y 5, the second column from x 230.
    pub fn nav_row(x: i32, y: i32) -> Option<usize> {
        if !(5..140).contains(&y) || !(10..310).contains(&x) {
            return None;
        }
        let row = ((y - 5) / 15) as usize;
        let column = usize::from(x >= 230);
        (row < 9).then_some(column * 9 + row)
    }

    /// The top-left corner of F1099's list entry `index`: nine rows of fifteen
    /// pixels down the first column from (10, 5), then the second from x 230
    /// (ffe.asm 80515-80516, 80575-80579). `None` past the original's eighteen
    /// marker hot areas (`0xd1..=0xe2`).
    pub fn place_cell(index: usize) -> Option<(i32, i32)> {
        const COLUMNS: [i32; 2] = [10, 230];
        const ROWS: usize = 9;
        (index < COLUMNS.len() * ROWS)
            .then(|| (COLUMNS[index / ROWS], 5 + 15 * (index % ROWS) as i32))
    }

    /// The original navigation computer's marker under (x, y): F1099 adds a
    /// hot area at the marker's top-left corner, 10 pixels wide and high
    /// (ffe.asm 80536-80551), in the first column at x 10..=20 and the second
    /// at x 230..=240, nine rows from y 5 every 15 pixels.
    pub fn place_row(x: i32, y: i32) -> Option<usize> {
        (0..18).find(|index| {
            Self::place_cell(*index)
                .is_some_and(|(cx, cy)| (cx..=cx + 10).contains(&x) && (cy..=cy + 10).contains(&y))
        })
    }

    fn modern_place_width(x: i32) -> usize {
        if x == 10 {
            196
        } else {
            85
        }
    }

    pub fn modern_place_row(x: i32, y: i32) -> Option<usize> {
        (0..18).find(|&index| {
            let (left, top) = Self::place_cell(index).unwrap();
            (left..left + Self::modern_place_width(left) as i32).contains(&x)
                && (top..top + 12).contains(&y)
        })
    }

    /// The navigation computer: a marker square and a name per body, nine rows in two
    /// columns; `rows` are (name, selected, locked on).
    pub fn draw_nav_list(&mut self, rows: &[(String, bool, bool)], detail: &str) {
        // A whole screen of its own: no 3-D view for the modern engine.
        self.world = None;
        self.rect(0, 0, 320, 158, 1);
        for (k, (name, selected, locked)) in rows.iter().enumerate() {
            let (x, y) = (if k < 9 { 10 } else { 230 }, 5 + 15 * (k % 9));
            let colour = if *locked {
                17
            } else if *selected {
                18
            } else {
                12
            };
            self.rect(x, y, 10, 10, colour);
            let room = if k < 9 { 28 } else { 10 };
            let text: String = name.chars().take(room).collect();
            self.text(
                x + 15,
                y + 1,
                &text.to_ascii_uppercase(),
                if *selected { 18 } else { 15 },
            );
        }
        self.rect(0, 142, 320, 1, 15);
        self.text(5, 146, detail, 18);
    }

    /// The original navigation computer's list (F1099): the marker bitmap 0x31 and
    /// the name fifteen pixels to its right, nine rows of fifteen pixels from y 5,
    /// then a second column from x 230. It is drawn over the flight view (the
    /// original calls F1100 first and F1099 then draws only the markers and names),
    /// with no title, selection, distance or background. The rows all lie above
    /// y 134, so F272's message window (y 159..199) and F1099's own Set/Act text
    /// (y 148) cannot cover them.
    pub fn draw_places(&mut self, rows: &[String]) {
        if self.modern_console {
            // The glass dashboard projects the list itself
            // (`glass_dash::projection`), in the same style as the services pages.
            if self
                .glass_data
                .as_ref()
                .is_some_and(|data| data.places.is_some())
            {
                self.present();
                return;
            }
            // Keep the flight scene and dashboard active. Cover the view only where
            // we draw a label, and use readable colours independent of the flight palette.
            let mut draw_label = |x: usize, y: usize, name: &str, width: usize| {
                let mut label: String = name
                    .chars()
                    .map(|c| {
                        if c.is_ascii_graphic() || c == ' ' {
                            c
                        } else {
                            '?'
                        }
                    })
                    .collect();
                while self.text_width(&label) > width - 19 {
                    label.pop();
                }
                self.rect_value(x, y, width, 12, 0x101e2b);
                self.rect_value(x + 2, y + 2, 7, 7, 0x6bbcdf);
                self.text_value_rows(x + 15, y as i32 + 1, label.as_bytes(), 0xe4f2fd, 0, 135);
            };
            if rows.is_empty() {
                self.rect_value(10, 5, 140, 12, 0x101e2b);
                self.text_value_rows(15, 6, b"NO LOCAL DESTINATIONS", 0xe4f2fd, 0, 135);
            } else {
                for (index, name) in rows.iter().take(18).enumerate() {
                    let (x, y) = Self::place_cell(index).unwrap();
                    let width = Self::modern_place_width(x);
                    draw_label(x as usize, y as usize, name, width);
                }
            }
            self.present();
            return;
        }
        for (index, name) in rows.iter().take(18).enumerate() {
            let Some((x, y)) = Self::place_cell(index) else {
                break;
            };
            if let Some(marker) = &self.marker {
                marker.blit_over(
                    &mut self.frame,
                    &self.palette,
                    x,
                    y,
                    behind(self.capture, &self.cabins, self.cabin_index),
                );
            }
            self.text((x + 15) as usize, y as usize, name, 0x11);
        }
        self.present();
    }

    pub fn draw_map(
        &mut self,
        title: &str,
        lines: &[String],
        selected: usize,
        points: &[(f32, f32, crate::navigation::Kind, bool)],
        status: &str,
    ) {
        // A whole screen of its own: no 3-D view for the modern engine.
        self.world = None;
        use crate::navigation::Kind;
        self.rect(4, 4, 312, 152, 1);
        self.text(10, 8, title, 18);
        let rows = 11usize;
        let first = selected
            .saturating_sub(rows / 2)
            .min(lines.len().saturating_sub(rows));
        for (row, line) in lines.iter().skip(first).take(rows).enumerate() {
            let colour = if first + row == selected { 18 } else { 15 };
            let clipped: String = line.chars().take(30).collect();
            self.text(10, 22 + row * 11, &clipped, colour);
        }
        // The plot: a frame, the ship at the centre and a dot per body.
        let (cx, cy, half) = (244usize, 80usize, 66.0f32);
        self.rect(cx - 68, cy - 68, 136, 1, 15);
        self.rect(cx - 68, cy + 67, 136, 1, 15);
        self.rect(cx - 68, cy - 68, 1, 136, 15);
        self.rect(cx + 67, cy - 68, 1, 136, 15);
        self.rect(cx - 1, cy - 1, 3, 3, 12);
        for (x, y, kind, chosen) in points {
            let colour = if *chosen {
                18
            } else {
                match kind {
                    Kind::Star => 14,
                    Kind::Planet => 10,
                    Kind::Moon => 9,
                    Kind::Station | Kind::Starport => 13,
                }
            };
            let size = if matches!(kind, Kind::Star) { 3 } else { 2 };
            let px = (cx as f32 + x * half).round() as usize;
            let py = (cy as f32 + y * half).round() as usize;
            self.rect(
                px.saturating_sub(1),
                py.saturating_sub(1),
                size,
                size,
                colour,
            );
        }
        self.text(10, 146, status, 15);
        self.present();
    }

    /// Test support for the whole-frame scene oracle (`v0.48-14`): clear the
    /// 320x200 logical frame to black and draw an already depth-sorted shape
    /// list through the same rasterisers the flight view uses. Not called by
    /// the game.
    #[doc(hidden)]
    pub fn scene_frame_clear(&mut self) {
        self.frame.fill(0);
    }

    /// Test support: the whole-frame draw pass after [`Self::scene_frame_clear`].
    #[doc(hidden)]
    pub fn scene_frame_draw(&mut self, viewer: &ModelViewer, shapes: &[Shape]) {
        self.draw_shapes_full(viewer, shapes);
    }

    /// One object of the flight view. The original's F1680 only queues an object's
    /// primitives; F1789 sorts the whole frame's queue by depth key and draws it, so while
    /// that queue is open the shapes go into it with their keys.
    fn draw_frame(&mut self, viewer: &ModelViewer, frame: &Frame) {
        // Modern graphics set the object's faces aside for the GPU instead.
        if self.capture {
            self.capture_frame(viewer, frame);
            return;
        }
        if let Some(queue) = self.object_queue.as_mut() {
            let mut key = u32::MAX;
            for (index, shape) in frame.shapes.iter().enumerate() {
                key = frame.keys.get(index).copied().unwrap_or(key);
                queue.push((key, shape.clone()));
            }
            return;
        }
        self.draw_shapes(viewer, &frame.shapes);
    }

    /// F6: every imported model executed by the verified port, in original order.
    /// Draw executed-model shapes in order into the 320x158 view.
    fn draw_shapes(&mut self, viewer: &ModelViewer, shapes: &[Shape]) {
        // The executor's view height: 158, or 200 while F917's tombstone raises it.
        let rows = ffe_core::model_execute::view_height().clamp(0, LOGICAL_HEIGHT as i32);
        self.draw_shapes_in(viewer, shapes, rows as usize);
    }

    /// The same drawing without the flight view's y=158 clip, for the game-over
    /// tombstone, whose slab reaches the bottom of the 320x200 logical screen.
    fn draw_shapes_full(&mut self, viewer: &ModelViewer, shapes: &[Shape]) {
        self.draw_shapes_in(viewer, shapes, LOGICAL_HEIGHT);
    }

    fn draw_shapes_in(&mut self, viewer: &ModelViewer, shapes: &[Shape], height: usize) {
        let value = |[r, g, b]: [u8; 3]| (u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b);
        for shape in shapes {
            match shape {
                Shape::Fill(points, rgb) => self.fill_value(points, value(*rgb)),
                Shape::Gouraud(points, colours) => {
                    if let ([a, b, c], [ca, cb, cc]) = (&points[..], &colours[..]) {
                        self.gouraud([*a, *b, *c], [*ca, *cb, *cc]);
                    }
                }
                Shape::Polygon(edges, rgb) => {
                    // F1560 keeps rows in 0..158 and F1600 clips x when an edge
                    // reaches off the view, so every pixel lands in the view.
                    let frame = &mut self.frame;
                    let _ = fill_polygon(edges, |x, y| {
                        if (0..320).contains(&x) && (0..height as i32).contains(&y) {
                            frame[y as usize * 320 + x as usize] = value(*rgb);
                        }
                    });
                }
                Shape::Flat(points, rgb) => {
                    // F1604/F1607 on an on-view entry: every pixel lands in the view.
                    let frame = &mut self.frame;
                    let p: Vec<[i16; 2]> =
                        points.iter().map(|&(x, y)| [x as i16, y as i16]).collect();
                    let plot = |x: i32, y: i32| frame[y as usize * 320 + x as usize] = value(*rgb);
                    if let [a, b, c] = p[..] {
                        fill_triangle([a, b, c], plot);
                    } else if let [a, b, c, d] = p[..] {
                        fill_quad([a, b, c, d], plot);
                    }
                }
                Shape::Line(a, b, rgb) => {
                    let on_view = |(x, y): (i32, i32)| {
                        (0..320).contains(&x) && (0..height as i32).contains(&y)
                    };
                    if on_view(*a) && on_view(*b) {
                        // F1616 on end points F1704 has already put on the view.
                        let frame = &mut self.frame;
                        let point = |(x, y): (i32, i32)| [x as i16, y as i16];
                        draw_line(point(*a), point(*b), |x, y| {
                            frame[y as usize * 320 + x as usize] = value(*rgb);
                        });
                    } else {
                        // Stand-in shapes (two-point faces): bounded Bresenham.
                        self.line_value(*a, *b, value(*rgb));
                    }
                }
                Shape::Curve(points, rgb) => {
                    // F1546 can leave a clipped end off the view; the original then
                    // draws outside it (over the console), which is dropped here.
                    let frame = &mut self.frame;
                    let _ = draw_curve(*points, |x, y| {
                        if (0..320).contains(&x) && (0..height as i32).contains(&y) {
                            frame[y as usize * 320 + x as usize] = value(*rgb);
                        }
                    });
                }
                Shape::Spans(spans, rgb) => {
                    let frame = &mut self.frame;
                    for [x, y, width] in spans {
                        if (0..height as i32).contains(y) {
                            for column in *x..*x + *width {
                                if (0..320).contains(&column) {
                                    frame[*y as usize * 320 + column as usize] = value(*rgb);
                                }
                            }
                        }
                    }
                }
                Shape::Point((x, y), rgb) => {
                    if (0..VIEW_HEIGHT as i32).contains(y) && (0..320).contains(x) {
                        self.frame[*y as usize * 320 + *x as usize] = value(*rgb);
                    }
                }
                Shape::Textured(textured) | Shape::Glow(textured) => {
                    let frame = &mut self.frame;
                    // The rasteriser clips to x 0..320, y 0..158 itself.
                    viewer.rasterise(textured, |x, y, rgb| {
                        frame[y as usize * 320 + x as usize] = value(rgb);
                    });
                }
                Shape::TexturedUv(textured, uv) => {
                    let frame = &mut self.frame;
                    viewer.rasterise_uv(textured, uv, |x, y, rgb| {
                        frame[y as usize * 320 + x as usize] = value(rgb);
                    });
                }
                Shape::Label((x, y), text) => {
                    if *x >= 0 && *y >= 0 {
                        self.text_bytes(*x as usize, *y as usize, text, 15);
                    }
                }
            }
        }
    }

    /// Greedy word wrap at `width` logical pixels, using the same font metrics
    /// F1398 uses. A word longer than the line is kept whole (the original's
    /// wrap does the same).
    /// F343's list (F332's layout 9): a row button at x 0x1e and the text,
    /// wrapped, at x 0x32, from y 0xf in 30-pixel rows (taller when a row wraps).
    fn draw_comms(&mut self, rows: &[(String, bool)]) {
        use crate::comms;
        const TEXT: u8 = 0x0f;
        let wrapped: Vec<Vec<String>> = rows
            .iter()
            .map(|(text, _)| self.wrap_text(text, comms::TEXT_WIDTH))
            .collect();
        let counts: Vec<usize> = wrapped.iter().map(|lines| lines.len().max(1)).collect();
        let tops = comms::row_tops(&counts);
        let palette = self.palette;
        for ((top, lines), (_, button)) in tops.iter().zip(&wrapped).zip(rows) {
            if *button {
                if let Some(Some(icon)) = self.dock_icons.first() {
                    icon.blit_over(
                        &mut self.frame,
                        &palette,
                        comms::BUTTON_X,
                        *top,
                        behind(self.capture, &self.cabins, self.cabin_index),
                    );
                }
            }
            for (line, text) in lines.iter().enumerate() {
                self.shadow_text(comms::TEXT_X, top + 1 + 10 * line as i32, text, TEXT);
            }
        }
    }

    /// The comms list's line counts, for the caller's click test.
    pub fn comms_line_counts(&self, rows: &[(String, bool)]) -> Vec<usize> {
        rows.iter()
            .map(|(text, _)| self.wrap_text(text, crate::comms::TEXT_WIDTH).len().max(1))
            .collect()
    }

    fn wrap_text(&self, message: &str, width: i32) -> Vec<String> {
        station::wrap_words(message, width, |text| self.font.width(text).unwrap_or(0))
    }

    /// The market screen as F536/F538 draw it: the stockmarket screen's column
    /// header at y 2, thirteen ten-pixel rows from y 15 (the Buy and Sell
    /// buttons at x 124 and 136), and the original's cargo/cash/cabins line.
    fn draw_market(&mut self) {
        let Some(view) = self.market.take() else {
            return;
        };
        let visible = station::layout(StationScreen::Market).visible();
        let dock = view.dock_view(visible, false);
        self.draw_dock(&dock);
        self.draw_market_averages(&view, dock.scroll);
        self.market = Some(view);
    }

    /// One trend mark, five pixels wide, in a text row whose top is `top`.
    fn draw_trend(&mut self, x: i32, top: i32, trend: crate::trade::Trend) {
        match trend {
            crate::trade::Trend::Low => self.fill_value(
                &[(x, top + 2), (x + 4, top + 2), (x + 2, top + 6)],
                TREND_LOW,
            ),
            crate::trade::Trend::High => self.fill_value(
                &[(x + 2, top + 1), (x + 4, top + 5), (x, top + 5)],
                TREND_HIGH,
            ),
            crate::trade::Trend::Average => {
                self.line_value((x, top + 4), (x + 4, top + 4), TREND_AVERAGE)
            }
        }
    }

    /// The docked services, shipyard and BBS screens (F327/F329/F330/F558).
    /// The layout constants and hot areas live in [`crate::station`].
    /// A glyph's advance in the main font (F1598's `+9`), `None` without one.
    pub fn glyph_advance(&self, code: u8) -> Option<i32> {
        self.font.advance(code).map(|advance| advance as i32)
    }

    /// F80 and F79: F956's cabin (already drawn), the journal's masthead
    /// centred at y 2, the up arrow and "More ..." while the text is
    /// scrolled, F1585's text from (10, y) clipped to 0x28..0x8c, and the
    /// down arrow and "More ..." while text is below the page.
    fn draw_issue(&mut self, view: &IssueView) {
        use crate::journal_page::{self, COLOUR, DOWN_ARROW, MORE, UP_ARROW};
        let palette = self.palette;
        if let Some(Some(masthead)) = self.mastheads.get(view.masthead as usize) {
            let x = (320 - masthead.width() as i32) / 2;
            masthead.blit_over(
                &mut self.frame,
                &palette,
                x,
                journal_page::MASTHEAD_Y,
                behind(self.capture, &self.cabins, self.cabin_index),
            );
        }
        if view.y < journal_page::TOP {
            if let Some(Some(icon)) = self.dock_icons.get(1) {
                icon.blit_over(
                    &mut self.frame,
                    &palette,
                    UP_ARROW.1,
                    UP_ARROW.2,
                    behind(self.capture, &self.cabins, self.cabin_index),
                );
            }
            self.text(MORE.1 as usize, MORE.2 as usize, &view.more, COLOUR);
        }
        let page = journal_page::layout(&view.text, view.y, |code| self.glyph_advance(code));
        for glyph in &page.glyphs {
            self.text_bytes_rows(
                glyph.x as usize,
                glyph.y,
                &[glyph.code],
                COLOUR,
                journal_page::TOP,
                journal_page::BOTTOM,
            );
        }
        if page.more_below {
            if let Some(Some(icon)) = self.dock_icons.get(2) {
                icon.blit_over(
                    &mut self.frame,
                    &palette,
                    DOWN_ARROW.1,
                    DOWN_ARROW.2,
                    behind(self.capture, &self.cabins, self.cabin_index),
                );
            }
            self.text(MORE.1 as usize, MORE.2 as usize, &view.more, COLOUR);
        }
    }

    fn draw_station_page(&mut self, scene: Option<&ModelViewer>, docked: bool) {
        if self.modern_console
            && self
                .glass_data
                .as_ref()
                .is_some_and(|data| data.bulletin.is_some())
        {
            self.issue = None;
            self.dock = None;
            self.ship_view = None;
        } else if let Some(issue) = self.issue.take() {
            self.dock = None;
            self.draw_issue(&issue);
        } else if let Some(dock) = self.dock.take() {
            self.draw_dock(&dock);
            if docked {
                if let Some(view) = self.ship_view.take() {
                    self.draw_ship_view(&view, scene);
                }
            }
        } else if self.market.is_some() {
            self.draw_market();
        }
    }

    fn draw_dock(&mut self, view: &DockView) {
        let layout = station::layout(view.screen);
        self.text(4, 6, &view.title, 0x7d);
        for &(x, text) in station::header(view.screen) {
            self.text(x as usize, 2, text, 0x7e);
        }
        let pitch = layout.pitch;
        // F327/F329: the entry text wraps at `0x140 - 3 - x` and the next row's
        // top moves by the larger of the screen pitch and F329's
        // `10 * StringDrawWrapShadow lines`, so a long ten-pixel reply occupies
        // two (or more) lines and pushes the rows below it down.
        let width = 0x140 - 3 - layout.entry_x;
        let paragraph = matches!(view.screen, StationScreen::Journal | StationScreen::Comms);
        let palette = self.palette;
        let mut y = station::LIST_TOP;
        let mut drawn = 0;
        for row in &view.rows {
            if y + pitch >= station::LIST_BOTTOM {
                break;
            }
            // F328: an 8x9 button at x 124 (and x 136 for the two-button screens).
            // On Upgrades F329 draws the Remove button only when F383 set the
            // row's fitted bit (F392).
            for button in 0..layout.buttons {
                if button == 1 && view.screen == StationScreen::Upgrades && !row.fitted {
                    continue;
                }
                let x = 124 + button * 12;
                if let Some(Some(icon)) = self.dock_icons.first() {
                    icon.blit_over(
                        &mut self.frame,
                        &palette,
                        x,
                        y,
                        behind(self.capture, &self.cabins, self.cabin_index),
                    );
                }
            }
            if paragraph {
                // The journal/comms page is a paragraph list: each entry wraps
                // across the 320-pixel width (x 4..317) in three 10-pixel
                // lines, as F1399's journal viewer does.
                for (line, text) in self.wrap_text(&row.main, 312).iter().take(3).enumerate() {
                    self.text(
                        layout.entry_x as usize,
                        (y + 1 + 10 * line as i32) as usize,
                        text,
                        0x7d,
                    );
                }
                y += pitch;
            } else {
                let lines = self.wrap_text(&row.main, width);
                for (line, text) in lines.iter().enumerate() {
                    self.text(
                        layout.entry_x as usize,
                        (y + 1 + 10 * line as i32) as usize,
                        text,
                        0x7d,
                    );
                }
                if let Some(detail) = &row.detail {
                    self.text(
                        layout.entry_x as usize,
                        (y + 1 + 10 * i32::try_from(lines.len()).unwrap_or(1)) as usize,
                        detail,
                        0x7d,
                    );
                }
                for (x, text, colour) in &row.columns {
                    self.text(*x as usize, (y + 1) as usize, text, *colour);
                }
                y += (10 * i32::try_from(lines.len()).unwrap_or(1)).max(pitch);
            }
            drawn += 1;
        }
        // F330: the down arrow at (124, 147) while entries remain, the up arrow
        // at (136, 147) once the window is scrolled, and "More..." at (148, 148).
        if view.total > view.scroll + drawn {
            if let Some(Some(icon)) = self.dock_icons.get(2) {
                icon.blit_over(
                    &mut self.frame,
                    &palette,
                    124,
                    147,
                    behind(self.capture, &self.cabins, self.cabin_index),
                );
            }
            self.text(148, 148, "More...", 0x7d);
        }
        if view.scroll > 0 {
            if let Some(Some(icon)) = self.dock_icons.get(1) {
                icon.blit_over(
                    &mut self.frame,
                    &palette,
                    136,
                    147,
                    behind(self.capture, &self.cabins, self.cabin_index),
                );
            }
        }
        // F566: the "Go Back..." button and text.
        if layout.back {
            if let Some(Some(icon)) = self.dock_icons.first() {
                icon.blit_over(
                    &mut self.frame,
                    &palette,
                    200,
                    147,
                    behind(self.capture, &self.cabins, self.cabin_index),
                );
            }
            self.text(210, 147, "Go Back...", 0x7d);
        }
        // F558's cargo/cash/cabins line (0x98e8). The journal/comms text pages
        // use the space, so they omit it.
        if matches!(view.screen, StationScreen::Journal | StationScreen::Comms) {
            return;
        }
        self.draw_cargo_status(&view.status);
    }

    /// F558's cargo/cabins/cash block (`0x98e8`) at the station's lower
    /// left: blue labels (0x43), white values.
    fn draw_cargo_status(&mut self, status: &Status) {
        let money = format!("${}", crate::trade::credits(status.cash));
        let money_x = (station::STATUS_CASH_RIGHT as usize)
            .saturating_sub(self.font.width(&money).unwrap_or(0));
        let label = station::STATUS_LABEL_X as usize;
        let value = station::STATUS_VALUE_X as usize;
        let (row_1, row_2) = (
            station::STATUS_ROW_1 as usize,
            station::STATUS_ROW_2 as usize,
        );
        self.text(label, row_1, "Cargo", 0x43);
        self.text(
            value,
            row_1,
            &format!("{} : {}", status.cargo_used, status.cargo_capacity),
            0x0f,
        );
        self.text(station::STATUS_CASH_LABEL_X as usize, row_1, "Cash", 0x43);
        self.text(label, row_2, "Cabins", 0x43);
        self.text(
            value,
            row_2,
            &format!("{} : {}", status.cabins_used, status.cabins_total),
            0x0f,
        );
        self.text(money_x, row_2, &money, 0x0f);
    }

    /// F310's `0x9c3b` at (190,138), with F1399's drop shadow and its
    /// absolute `0xfd` tab stops: the used tonnes/cabins at 234, the totals
    /// at 252, "Cash" at 272 and the cash at 264, in 10-pixel lines.
    fn draw_status_hold(&mut self, status: &Status) {
        const LABEL: u8 = 0x43;
        const VALUE: u8 = 0x0f;
        let rows = [
            ("Cargo Space", status.cargo_used, status.cargo_capacity, 138),
            ("Cabins", status.cabins_used, status.cabins_total, 148),
        ];
        for (label, used, total, y) in rows {
            self.instrument_text(190, y, label, LABEL);
            let used = format!("{used} :");
            self.instrument_text(234, y, &used, VALUE);
            let cursor = 234 + self.font.width(&used).unwrap_or(0) as i32;
            self.instrument_text(cursor.max(252), y, &total.to_string(), VALUE);
        }
        self.instrument_text(272, 138, "Cash", LABEL);
        let money = format!("${}", crate::trade::credits(status.cash));
        self.instrument_text(264, 148, &money, VALUE);
    }

    /// The station as the original model 74, executed by the verified port and
    /// placed by the synthetic flight camera. False when it cannot be drawn.
    /// The light ships, stations and lift objects are drawn with: the local
    /// star's direction in system flight, else the original's fixed F960 light.
    fn scene_light(&self, scene: &ModelViewer, camera: &Camera) -> [f64; 3] {
        match self.sun {
            // `sun` points toward the star; the original's light vector (F1535,
            // F1481's `dot < 0` test) points from the star toward the observer.
            Some(direction) => camera.direction(direction.map(|value| -value)),
            None => camera.direction(scene.light_direction()),
        }
    }

    fn draw_station(&mut self, scene: &ModelViewer, state: &Flight, camera: &Camera) -> bool {
        let Some(scale) = model_scale(scene) else {
            return false;
        };
        // Station rotation (docs/notes/animation.md): F866 spins the station
        // about its own z (docking) axis at the generated rate; the flight's
        // 50 Hz ticks are 994 game tics each from the new-game GameTics.
        let tics = flight_tics(state);
        let spin = scene.station_rows(tics, STATION_SPEED);
        let axes: [[f64; 3]; 3] = std::array::from_fn(|k| {
            std::array::from_fn(|i| (0..3).map(|j| spin[k][j] * STATION_AXES[j][i]).sum())
        });
        let rows = axes.map(|axis| camera.direction(axis));
        let origin = camera.point([0.0; 3]).map(|v| v * scale);
        // The original default light (F960), fixed in flight space.
        let light = self.scene_light(scene, camera);
        let mut inputs = AnimationInputs::original(tics, 0, &scene.shades());
        inputs.jitter = self.jitter.cursor;
        if self.capture {
            let root = Self::facility_pose(STATION_MODEL, 0, rows, origin);
            self.draw_modern_station(scene, root, light, &inputs);
            self.facility_lamps(scene, STATION_MODEL, rows, origin, light, &inputs);
            return true;
        }
        match scene.render_scene_with(STATION_MODEL, rows, origin, light, &inputs) {
            Ok(frame) => {
                self.jitter.cursor = frame.jitter;
                self.draw_frame(scene, &frame);
                true
            }
            Err(_) => false,
        }
    }

    /// The lift models of a docking or launching stage, the farthest first, in view space.
    fn draw_lift(&mut self, scene: &ModelViewer, lift: &LiftView, camera: &Camera, eye: [i16; 2]) {
        let mut objects = lift.objects.clone();
        objects.sort_by_key(|object| std::cmp::Reverse(object.depth));
        // The lift is inside the station: the original's fixed default light,
        // not the local star (which leaves the door faces black as it closes).
        let light = camera.direction(scene.light_direction());
        let alone = objects.len() == 1;
        for object in objects {
            let mut position = ffe_core::lift::view_position(&object, eye).map(f64::from);
            let mut rows = scene.lift_rows(object.angle);
            if self.capture {
                let cage = object.model == ffe_core::lift::CAGE;
                if let Some(align) = self.station_align.filter(|_| cage) {
                    (rows, position) = align.pose(rows, position);
                }
                let word = if object.model == ffe_core::lift::INTERIOR && object.depth == -1 {
                    u16::MAX
                } else {
                    object.word
                };
                let root = Self::facility_pose(object.model, word, rows, position);
                if self.station_interiors {
                    // The cockpit's distance along the cage, which may be turned about.
                    let along = -(0..3).map(|k| rows[2][k] * position[k]).sum::<f64>();
                    let way_out = cage.then(|| self.way_out(scene, along as f32)).flatten();
                    let geometry = crate::modern_station::Geometry::Interior {
                        style: self.station_style(),
                        alone,
                        channel: self.station_channel.clone(),
                        way_out,
                    };
                    self.submit_facility(root, Vec::new(), geometry, light);
                    continue;
                }
                let children = crate::modern_station::lift_parts(root, lift.starport, lift.seed);
                self.submit_facility(root, children, crate::modern_station::Geometry::Lift, light);
                continue;
            }
            let mut inputs = AnimationInputs::original(lift.tics, object.word, &scene.shades());
            inputs.jitter = self.jitter.cursor;
            inputs.globals[2] = lift.seed as u16;
            inputs.globals[3] = (lift.seed >> 16) as u16;
            inputs.globals[4] = u16::from(!lift.starport);
            let r = scene.render_scene_with(object.model, rows, position, light, &inputs);
            if let Ok(frame) = r {
                self.jitter.cursor = frame.jitter;
                self.draw_frame(scene, &frame);
            }
        }
    }

    /// How the station being drawn looks. It is kept while the screens are not tuned,
    /// as on the way out of the station.
    fn station_style(&mut self) -> crate::enhancements::station_interiors::Style {
        if let Some(channel) = &self.station_channel {
            self.station_look = channel.style();
        }
        self.station_look
    }

    /// The tunnel out of the station being left, for a cockpit `eye` along it.
    fn way_out(
        &self,
        scene: &ModelViewer,
        eye: f32,
    ) -> Option<crate::enhancements::station_interiors::WayOut> {
        use crate::enhancements::station_interiors::{exit, WayOut};
        let tunnel = self.station_tunnel?;
        let station = self.stations.iter().find(|s| s.centre == tunnel.centre)?;
        let run = Self::way_out_run(scene, station)?;
        Some(WayOut {
            length: if tunnel.arriving {
                exit::ARRIVAL
            } else {
                run.length
            },
            shut: tunnel.shut,
            eye,
        })
    }

    /// An orbital station's tunnel. Thargoid stations keep their own look.
    fn way_out_run(
        scene: &ModelViewer,
        station: &SystemStation,
    ) -> Option<crate::enhancements::station_interiors::exit::Run> {
        if station.surface.is_some() || matches!(station.model, 29 | 0x45 | 0x4f | 81..=96) {
            return None;
        }
        use crate::enhancements::station_interiors::exit;
        let model = scene.find(station.model)?;
        Some(exit::run(exit::face(model.front(), model.radius()?)))
    }

    /// Whether this is the station whose tunnel the cockpit is in, which is then drawn in
    /// place of the station: by the lift while it has a cage, and on the way out here
    /// afterwards, standing on the station's docking axis.
    fn draw_way_out(
        &mut self,
        scene: &ModelViewer,
        station: &SystemStation,
        camera: &Camera,
        rows: [[f64; 3]; 3],
        origin: [f64; 3],
    ) -> bool {
        use crate::enhancements::station_interiors::{exit, WayOut};
        let Some(tunnel) = self.station_tunnel else {
            return false;
        };
        if !self.station_interiors || tunnel.centre != station.centre {
            return false;
        }
        let Some(run) = Self::way_out_run(scene, station) else {
            return false;
        };
        // Docking, the lift draws the whole tunnel round a ship held at the entrance.
        if tunnel.arriving {
            return self.lift.is_some();
        }
        // The eye, at the view's origin, in the station's own units.
        let eye: [f32; 3] = std::array::from_fn(|axis| {
            -(0..3).map(|k| rows[axis][k] * origin[k]).sum::<f64>() as f32
        });
        let (along, cockpit) = exit::place(eye, run);
        if !exit::inside(cockpit, run.length) {
            return false;
        }
        if self.lift.is_none() {
            let at = std::array::from_fn(|k| origin[k] + rows[2][k] * f64::from(along));
            let root = Self::facility_pose(ffe_core::lift::CAGE, 0, rows, at);
            let geometry = crate::modern_station::Geometry::Interior {
                style: self.station_style(),
                alone: true,
                channel: None,
                way_out: Some(WayOut {
                    length: run.length,
                    shut: tunnel.shut,
                    eye: cockpit[2],
                }),
            };
            // The lift's fixed light: the tunnel is inside the station.
            let light = camera.direction(scene.light_direction());
            self.submit_facility(root, Vec::new(), geometry, light);
        }
        true
    }

    /// The system's stations, the farthest first, with the player's own ship (when
    /// it shows) in painter's order among them.
    fn draw_system_stations(
        &mut self,
        scene: &ModelViewer,
        state: &Flight,
        camera: &Camera,
        own_ship: bool,
    ) {
        // Classic draws the objects as the original does: each only queues its primitives,
        // and one sort by depth key draws them, so a ship hides the dust behind it and a
        // station hides the ships behind it, whichever class is drawn first.
        if !self.capture {
            self.object_queue.get_or_insert_with(Vec::new);
        }
        self.queue_system_objects(scene, state, camera, own_ship);
        self.flush_object_queue(scene);
        // An intro's lettering stands in front of all of it.
        if let Some(tics) = self.emblem {
            self.draw_emblem(scene, tics);
        }
    }

    /// F1789: draw the queued shapes farthest first. The sort is F1788's: descending unsigned
    /// key, equal keys in allocation order (a stable sort of the queue).
    fn flush_object_queue(&mut self, viewer: &ModelViewer) {
        if let Some(mut queue) = self.object_queue.take() {
            queue.sort_by_key(|entry| std::cmp::Reverse(entry.0));
            let shapes: Vec<Shape> = queue.into_iter().map(|(_, shape)| shape).collect();
            self.draw_shapes(viewer, &shapes);
        }
    }

    fn queue_system_objects(
        &mut self,
        scene: &ModelViewer,
        state: &Flight,
        camera: &Camera,
        own_ship: bool,
    ) {
        let mut order: Vec<(f64, SystemStation)> = self
            .stations
            .iter()
            .map(|s| (distance(camera.position, s.centre), *s))
            .collect();
        order.sort_by(|a, b| b.0.total_cmp(&a.0));
        let ship_range = distance(camera.position, state.position);
        let mut ship_drawn = !own_ship;
        self.light_shows = self.gather_light_shows(scene, camera);
        for (range, station) in order {
            if !ship_drawn && range < ship_range {
                self.place_light_shows(camera, ship_range);
                self.draw_ship(scene, state, camera);
                ship_drawn = true;
            }
            self.place_light_shows(camera, range);
            self.draw_system_station(scene, &station, camera);
        }
        if !ship_drawn {
            self.place_light_shows(camera, ship_range);
            self.draw_ship(scene, state, camera);
        }
        self.queue_scenery(scene, camera);
        self.draw_director(scene);
        self.draw_system_ships(scene, state, camera);
        self.place_light_shows(camera, 0.0);
        self.draw_system_effects(scene, state, camera);
    }

    /// The game's own intro lettering at `tics` of that intro, laid over the view.
    fn draw_emblem(&mut self, viewer: &ModelViewer, tics: u32) {
        let intro = crate::front_end::IntroTimeline::at(tics);
        if let Ok((frame, rows, origin)) = intro_object(viewer, &intro) {
            // It shows by its own light, not the scene's star.
            self.emissive = true;
            self.draw_frame_layered(viewer, &frame, intro.model, rows, origin);
            self.emissive = false;
        }
    }

    /// Modern's hyperspace clouds and ship blasts, farthest last. Those a world hides are
    /// left out.
    fn gather_light_shows(&self, scene: &ModelViewer, camera: &Camera) -> Vec<LightShow> {
        let Some(scale) = model_scale(scene) else {
            return Vec::new();
        };
        if !self.capture {
            return Vec::new();
        }
        let axes = camera.axes.map(|axis| axis.map(|v| v as f32));
        let sun = self.sun.map_or([0.0, 1.0, 0.0], |sun| {
            camera.direction(sun).map(|v| v as f32)
        });
        let mut shows = Vec::new();
        for effect in &self.effects {
            let cloud = effect.model == ffe_core::effects::CLOUD_MODEL;
            if !cloud && effect.model != ffe_core::effects::EXPLOSION_MODEL {
                continue;
            }
            let at = camera.point(effect.centre).map(|v| v * scale);
            if at.iter().any(|v| v.abs() >= STATION_DRAW_RANGE)
                || self.behind_a_world(camera.position, effect.centre)
            {
                continue;
            }
            let centre = at.map(|v| v as f32);
            let own = scene.find(effect.model).map(|model| model.scale);
            let pieces = if cloud {
                // Flight's clouds stand at the model's scale raised by CLOUD_SHIFT; a
                // scripted one may be smaller.
                let flight = own.map(|own| own as i32 + i32::from(ffe_core::effects::CLOUD_SHIFT));
                let shrink = match (effect.scale, flight) {
                    (Some(scale), Some(flight)) => 2f64.powi((scale as i32 - flight).min(0)),
                    _ => 1.0,
                };
                crate::modern_blast::Pieces {
                    solids: Vec::new(),
                    volumes: crate::modern_rift::volumes(&crate::modern_rift::Rift {
                        centre,
                        radius: (crate::modern_rift::RADIUS * shrink * scale) as f32,
                        axes,
                        size: effect.size,
                        exit: effect.exit,
                        seconds: self.weather_seconds,
                    }),
                }
            } else {
                let age =
                    (65_535.0 - f64::from(effect.timer)) * 4.0 / ffe_core::effects::TICS_PER_SECOND;
                // The explosion's own matrix is drawn at random and never turns: a seed
                // that holds while the wreck moves.
                let seed = effect
                    .axes
                    .iter()
                    .flatten()
                    .fold(0x811c_9dc5_u32, |seed, v| {
                        (seed ^ (v * 4096.0) as i32 as u32).wrapping_mul(0x0100_0193)
                    });
                // F942 draws a light ship's explosion at half size (`+0x7e = -1`).
                let small = matches!((effect.scale, own), (Some(a), Some(b)) if a < b);
                let radius = BLAST_RADIUS * if small { SMALL_BLAST } else { 1.0 };
                crate::modern_blast::pieces(&crate::modern_blast::Blast {
                    centre,
                    radius: (radius * scale) as f32,
                    age,
                    seed,
                    axes,
                    sun,
                    surroundings: self.blast_surroundings(camera, effect.centre, scale),
                    metre: (scale * 1000.0 / crate::original_flight::UNITS_PER_FLIGHT_UNIT) as f32,
                })
            };
            if !pieces.volumes.is_empty() || !pieces.solids.is_empty() {
                shows.push((distance(camera.position, effect.centre), pieces));
            }
        }
        shows.sort_by(|a, b| a.0.total_cmp(&b.0));
        shows
    }

    /// Whether a planet or moon stands between the eye and a point (flight space).
    fn behind_a_world(&self, eye: [f64; 3], point: [f64; 3]) -> bool {
        let way: [f64; 3] = std::array::from_fn(|k| point[k] - eye[k]);
        let length = way.iter().map(|v| v * v).sum::<f64>().sqrt().max(1.0);
        self.discs.iter().filter(|disc| !disc.star).any(|disc| {
            let to: [f64; 3] = std::array::from_fn(|k| disc.centre[k] - eye[k]);
            let along = (0..3).map(|k| to[k] * way[k]).sum::<f64>() / length;
            let aside = to.iter().map(|v| v * v).sum::<f64>() - along * along;
            // A little inside the reference sphere, which valleys lie below.
            let radius = disc.radius * 0.998;
            if along <= 0.0 || aside >= radius * radius {
                return false;
            }
            let enter = along - (radius * radius - aside).sqrt();
            enter > 0.0 && enter < length
        })
    }

    /// Whether a blast is in air, over airless ground or in open space.
    fn blast_surroundings(
        &self,
        camera: &Camera,
        centre: [f64; 3],
        scale: f64,
    ) -> crate::modern_blast::Surroundings {
        use crate::modern_blast::Surroundings;
        // The nearest world's ground below the blast.
        let ground = self
            .discs
            .iter()
            .filter(|disc| !disc.star)
            .map(|disc| {
                let out: [f64; 3] = std::array::from_fn(|k| centre[k] - disc.centre[k]);
                let length = out.iter().map(|v| v * v).sum::<f64>().sqrt();
                (length - disc.radius, out.map(|v| v / length.max(1.0)))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0));
        let height = ground.map_or(f64::MAX, |(height, _)| height.max(0.0));
        let up = ground.map(|(_, up)| camera.direction(up).map(|v| v as f32));
        // Air is known where the eye is inside it, which is where a fight is seen from. Airless
        // worlds have a shell too, but no weather.
        let air = self.local_atmosphere.and_then(|(index, k)| {
            self.clouds.iter().find(|(over, _)| *over == index)?;
            let (_, shell) = self.atmospheres.get(index)?;
            let at = camera.point(centre).map(|v| v * scale / f64::from(k));
            let from: [f64; 3] = std::array::from_fn(|i| at[i] - f64::from(shell.centre[i]));
            let length = from.iter().map(|v| v * v).sum::<f64>().sqrt();
            (length < shell.outer as f64).then(|| from.map(|v| (v / length.max(1.0)) as f32))
        });
        match (air, up) {
            (Some(shell_up), _) => Surroundings::Air {
                up: up.unwrap_or(shell_up),
                height: (height * scale).min(f64::from(f32::MAX)) as f32,
            },
            (None, Some(up)) if height < GROUND_REACH => Surroundings::Ground {
                up,
                height: (height * scale) as f32,
            },
            _ => Surroundings::Space,
        }
    }

    /// Draw the waiting clouds and blasts farther than `nearer` flight units, each as a layer
    /// of its own over what is behind it.
    fn place_light_shows(&mut self, camera: &Camera, nearer: f64) {
        while self
            .light_shows
            .last()
            .is_some_and(|(range, _)| *range >= nearer)
        {
            let Some((_, pieces)) = self.light_shows.pop() else {
                break;
            };
            let light = self
                .sun
                .map(|sun| camera.direction(sun).map(|axis| (-axis * 32768.0) as i32));
            self.place_light_show(pieces, light);
        }
    }

    /// One cloud or blast as a glowing layer of its own, lit from `light` if it has solid parts.
    fn place_light_show(&mut self, pieces: crate::modern_blast::Pieces, light: Option<[i32; 3]>) {
        let batch = self.batches.len();
        if pieces
            .volumes
            .iter()
            .any(|v| v.kind == ffe_render::VolumeKind::Rift)
        {
            self.shared_depth.push(batch);
        }
        self.batches.push(pieces.solids);
        self.batch_models.resize(self.batches.len(), None);
        self.volumes.push((batch, pieces.volumes));
        self.glowing.push(batch);
        if let Some(light) = light {
            self.lights.push((batch, light));
        }
    }

    /// F1680's far, cull and dot decisions for one object of the flight view, before its
    /// model runs. The original's frame loop (F1536/F1537) sends every object through
    /// F1680, not only the planets: past its model's far class (descriptor `+0x20`) the
    /// object is not drawn at all, F1686's bounding-sphere cull drops it, and from its
    /// dot class (`+0x28`) it is under a pixel across, so F1700 draws its glint (a lit
    /// body) or particle (an unlit one) instead of a model. `true` when the caller must
    /// draw the model; `false` when F1680 skipped the object or F1700 drew its dot.
    /// A cache without the descriptor tables keeps the old model drawing.
    fn f1680_draws_model(
        &mut self,
        viewer: &ModelViewer,
        camera: &Camera,
        centre: [f64; 3],
        model: u32,
    ) -> bool {
        use ffe_core::model_animation::Draw;
        let Some(descriptor) = viewer.object_descriptor(model) else {
            return true;
        };
        match f1680_body(camera, centre, &descriptor) {
            Draw::Far { .. } | Draw::Culled { .. } => false,
            Draw::Dot {
                screen,
                depth,
                radius,
                ..
            } => {
                // F1479 could not project the centre: F1700's screen clip discards it.
                let (Some(screen), Some(classes)) = (screen, viewer.object_model(model)) else {
                    return false;
                };
                match viewer.object_dot_frame(classes, screen, radius, depth) {
                    Ok(Some(frame)) => {
                        self.draw_frame(viewer, &frame);
                        false
                    }
                    Ok(None) => false,
                    // F1700's lit shaded sphere (nine pixels across or more at the dot
                    // class) is not ported: the model stands in for it.
                    Err(_) => true,
                }
            }
            Draw::Model { .. } => true,
        }
    }

    /// The system's NPC ships, farthest first. A ship whose shields absorbed a
    /// hit also draws F1536's model 0x9d (157) over itself; a destroyed ship
    /// draws no model (F942's effect in `draw_system_effects` replaces it).
    fn draw_system_ships(&mut self, scene: &ModelViewer, state: &Flight, camera: &Camera) {
        let Some(scale) = model_scale(scene) else {
            return;
        };
        let rigs = self.ship_rigs.iter().copied().map(Some);
        let mut order: Vec<_> = self
            .ships
            .iter()
            .cloned()
            .zip(rigs.chain(std::iter::repeat(None)))
            .enumerate()
            .map(|(index, (ship, rig))| (ship, rig, self.npc_ship_skins.get(index).copied()))
            .collect();
        order.extend(self.missiles.iter().map(|missile| {
            let ship = SystemShip {
                model: missile.model,
                centre: missile.centre,
                axes: missile.axes,
                flash: false,
                dead: false,
            };
            (ship, None, None)
        }));
        order.sort_by(|a, b| {
            distance(camera.position, b.0.centre).total_cmp(&distance(camera.position, a.0.centre))
        });
        let light = self.scene_light(scene, camera);
        let first = self.batches.len();
        for (ship, rig, skin) in order {
            self.place_light_shows(camera, distance(camera.position, ship.centre));
            let mut origin = camera.point(ship.centre).map(|v| v * scale);
            if origin.iter().any(|value| value.abs() > STATION_DRAW_RANGE) {
                continue;
            }
            // F1680: a ship past its model's far class is not drawn and one past its
            // dot class is an F1700 glint; F1686 culls it when the sphere is outside
            // the view. A destroyed ship's slot is freed (F924), so it is left to
            // F942's effect in `draw_system_effects`.
            if !self.capture
                && !ship.dead
                && !self.f1680_draws_model(scene, camera, ship.centre, ship.model)
            {
                continue;
            }
            // An NPC can spawn with its hull overlapping the eye at a busy
            // port. The exterior model has no interior to draw in that case.
            if self.capture
                && scene
                    .find(ship.model)
                    .and_then(|model| model.radius())
                    .is_some_and(|radius| {
                        origin.iter().map(|axis| axis * axis).sum::<f64>() < radius * radius
                    })
            {
                continue;
            }
            let rows = ship.axes.map(|axis| camera.direction(axis));
            let gear = rig.map_or(0, |rig| rig.gear);
            if let Some(anchor) = self.ship_art_anchor(scene, ship.model, gear) {
                for (axis, up) in origin.iter_mut().zip(rows[1]) {
                    *axis += up * anchor;
                }
            }
            if !ship.dead {
                let gear = rig.map_or(0, |rig| rig.gear);
                let mut inputs =
                    AnimationInputs::original(flight_tics(state), gear, &scene.shades());
                if let Some(rig) = rig {
                    inputs.globals[THRUST_GLOBAL] = thrust_word(scene, ship.model, rig.thrust);
                }
                inputs.jitter = self.jitter.cursor;
                if let Ok(frame) = self.ship_frame(scene, ship.model, rows, origin, light, &inputs)
                {
                    self.jitter.cursor = frame.jitter;
                    let first = self.batches.len();
                    self.draw_frame_model(scene, &frame, ship.model, rows, origin);
                    if let Some(skin) = skin {
                        self.batch_ship_skins
                            .extend((first..self.batches.len()).map(|batch| (batch, skin)));
                    }
                    let throttle = rig.map_or(0.0, |rig| rig.thrust);
                    self.freighter_flames(ship.model, rows, origin, throttle, 0.0);
                }
            }
            if ship.flash {
                let mut inputs = AnimationInputs::original(flight_tics(state), 0, &scene.shades());
                inputs.jitter = self.jitter.cursor;
                let ship_scale = scene.find(ship.model).map(|model| model.scale);
                if let Ok(frame) = scene.render_scene_with_scale(
                    crate::combat::SHIELD_FLASH_MODEL,
                    ship_scale,
                    rows,
                    origin,
                    light,
                    &inputs,
                ) {
                    self.jitter.cursor = frame.jitter;
                    self.draw_frame(scene, &frame);
                }
            }
        }
        // F1776 for each NPC whose gun fired: model 0x9c at the gun, drawn after the
        // ships as the player's own beam is.
        for shot in std::mem::take(&mut self.ship_beams) {
            let stats = scene.ship_stats(shot.model);
            let beam = crate::combat::npc_beam(
                shot.centre,
                shot.axes,
                stats.as_ref(),
                shot.code,
                shot.length,
            );
            let origin = camera.point(beam.origin).map(|v| v * scale);
            if origin.iter().any(|value| value.abs() > STATION_DRAW_RANGE) {
                continue;
            }
            self.draw_beam(scene, state, &beam, camera);
        }
        // A hull hides what is behind it, another ship's fire included.
        self.shared_depth.extend(first..self.batches.len());
    }

    /// The system's short-lived effects, farthest first: F939's hit particle,
    /// F942's explosion and F926's debris. The explosion passes FFP 1.0 as the
    /// object's global word 4, the value model 155's fragment branches select
    /// its twelve shapes for (see `ffe_core::effects`).
    fn draw_system_effects(&mut self, scene: &ModelViewer, state: &Flight, camera: &Camera) {
        let Some(scale) = model_scale(scene) else {
            return;
        };
        let mut order = self.effects.clone();
        // F1035's dust motes are not drawn from the player's death through the
        // explosion and the death camera (`docs/DEVIATIONS.md`, 2026-10-29).
        if state.death.is_some() || !self.dust_visible {
            order.retain(|effect| effect.model != ffe_core::dust::MODEL);
        }
        order.sort_by(|a, b| {
            distance(camera.position, b.centre).total_cmp(&distance(camera.position, a.centre))
        });
        let light = self.scene_light(scene, camera);
        for effect in order {
            // Modern has drawn the clouds and blasts already (`gather_light_shows`), and the
            // blast has sparks of its own in place of the ones its object throws.
            let thrown_by_blast = effect.model == ffe_core::effects::HIT_MODEL
                && effect.size == ffe_core::effects::EXPLOSION_SIZE;
            if self.capture
                && (thrown_by_blast
                    || effect.model == ffe_core::effects::EXPLOSION_MODEL
                    || effect.model == ffe_core::effects::CLOUD_MODEL)
            {
                continue;
            }
            // The modern engine draws its own speed dust instead of the original's clouds,
            // which all start on the line of flight and spread from one point.
            if self.capture && effect.model == ffe_core::dust::MODEL {
                continue;
            }
            let mut origin = camera.point(effect.centre).map(|v| v * scale);
            let mut effect_scale = effect.scale;
            // F1680's shift, which F1777's depth key puts back (`+0x130`).
            let mut key_scale = 0;
            // F1680 (`ffe.asm:101900-102027`) keeps any distance inside the 32-bit view space:
            // `shift = max(msb - 0x1c, 0)` of the relative position is taken off the position
            // first, then `e = desc[+0x18] + obj[+0x7e] - shift` either lowers the scale (`e`
            // negative: `+0x148 = max(desc[+0x14] + e, 0)`) or shifts the position right by `e`
            // (scale unchanged). Either way size over depth is `2^(scale + bias)` times the
            // model's own. Dust needs both halves: the cloud's `+0x7e` word is the F1035 jitter
            // plus the speed class and the time-acceleration shift less 7, so a fast ship's
            // clouds are many powers of two bigger (`+0x7e` up to about 25), and under time
            // acceleration F1517 leads them `2^shift` times as far ahead. `effect.scale` is
            // `desc[+0x14] + obj[+0x7e]`; model 0x6d's `desc[+0x18]` is 0.
            if effect.model == ffe_core::dust::MODEL {
                if let Some(total) = effect_scale {
                    let base = scene.find(effect.model).map_or(total, |model| model.scale);
                    let bias = total as i32 - base as i32;
                    let reach = origin.iter().fold(0.0f64, |far, v| far.max(v.abs()));
                    let msb = if reach >= 1.0 {
                        reach.log2().floor() as i32
                    } else {
                        0
                    };
                    let shift = (msb - 0x1c).max(0);
                    let e = bias - shift;
                    let moved = shift + e.max(0);
                    origin = origin.map(|v| v / 2.0f64.powi(moved));
                    effect_scale = Some((base as i32 + e.min(0)).max(0) as u32);
                    // `+0x130 = desc[+0x18] - e` for a negative `e`, else `desc[+0x18]` (0):
                    // the depth key and every child model subtract it from their scale.
                    key_scale = (-e).max(0);
                }
            }
            if origin.iter().any(|value| value.abs() > STATION_DRAW_RANGE) {
                continue;
            }
            let rows = effect.axes.map(|axis| camera.direction(axis));
            let mut inputs = AnimationInputs::original(flight_tics(state), 0, &scene.shades());
            // Model 0x6d's chains are detail tiers chosen by F1751 from the cloud's depth: a
            // far cloud draws only its first dots, a near one all of them.
            inputs.depth_detail = effect.model == ffe_core::dust::MODEL;
            inputs.detail = self.shape_detail;
            inputs.globals[ffe_core::effects::EXPLOSION_MASS_GLOBAL] = effect.timer;
            // F942 writes `+0x9e = 0xffff` (global 1) on the explosion: model
            // 155 scales its fragments by it (`global1 >> 7`), so a zero word
            // collapses every fragment onto the centre pixel.
            if effect.size != 0 {
                inputs.globals[1] = effect.size;
            }
            inputs.jitter = self.jitter.cursor;
            if let Ok(frame) = scene.render_scene_with_scale_key(
                effect.model,
                effect_scale,
                key_scale,
                rows,
                origin,
                light,
                &inputs,
            ) {
                if !frame.shapes.is_empty() {
                    self.jitter.cursor = frame.jitter;
                    // Explosions and a hit's sparks give off light in the modern engine.
                    self.emissive = matches!(
                        effect.model,
                        ffe_core::effects::EXPLOSION_MODEL | ffe_core::effects::HIT_MODEL
                    );
                    // And an explosion burns.
                    self.on_fire = effect.model == ffe_core::effects::EXPLOSION_MODEL;
                    self.draw_frame(scene, &frame);
                    self.emissive = false;
                    self.on_fire = false;
                }
            }
        }
    }

    /// One station of the system: F866's spin about its z (docking) axis applied to
    /// the object's rows, lit from the system's star at the origin.
    fn draw_system_station(
        &mut self,
        scene: &ModelViewer,
        station: &SystemStation,
        camera: &Camera,
    ) -> bool {
        let Some(scale) = model_scale(scene) else {
            return false;
        };
        let origin = camera.point(station.centre).map(|v| v * scale);
        if origin.iter().any(|v| v.abs() > STATION_DRAW_RANGE) {
            return false;
        }
        // F1680 applies to the stations too: model 74's dot class is 16 (about 537 km),
        // so a station farther than that is a glint, and past its far class (24, about
        // 137,000 km) it is not drawn. Docking range is far inside the model's class.
        if !self.capture && !self.f1680_draws_model(scene, camera, station.centre, station.model) {
            return false;
        }
        let spin = scene.station_rows(station.tics, station.speed);
        let axes: [[f64; 3]; 3] = std::array::from_fn(|k| {
            std::array::from_fn(|i| (0..3).map(|j| spin[k][j] * station.orientation[j][i]).sum())
        });
        let rows = axes.map(|axis| camera.direction(axis));
        // One frame-wide light from the local star (F1535), not a per-station
        // direction; the sign convention is `scene_light`'s.
        let light = self.scene_light(scene, camera);
        if self.capture && self.draw_way_out(scene, station, camera, rows, origin) {
            return true;
        }
        let mut inputs = AnimationInputs::original(station.tics, station.door, &scene.shades());
        inputs.globals[2] = station.seed as u16;
        inputs.globals[3] = (station.seed >> 16) as u16;
        inputs.jitter = self.jitter.cursor;
        if self.capture {
            use crate::modern_station::{self, Geometry};
            let root = Self::facility_pose(station.model, station.door, rows, origin);
            if station.surface.is_some()
                || (81..=96).contains(&station.model)
                || station.model == 29
            {
                let pads: Vec<_> = match station.surface {
                    Some(site) => site
                        .pads
                        .into_iter()
                        .flatten()
                        .map(|pad| {
                            camera
                                .point(pad.map(|mm| {
                                    mm as f64 / crate::original_flight::UNITS_PER_FLIGHT_UNIT
                                }))
                                .map(|v| (v * scale) as f32)
                        })
                        .collect(),
                    None if station.model <= 90 => self
                        .port_pads
                        .iter()
                        .flat_map(|pads| {
                            let count = if matches!(station.model, 85 | 86 | 89) {
                                2
                            } else {
                                6
                            };
                            (0..count).filter_map(|bay| pads.pad(station.model, bay).ok())
                        })
                        .map(|pad| {
                            let factor = (1024.0 * scale
                                / crate::original_flight::UNITS_PER_FLIGHT_UNIT)
                                as f32;
                            modern_station::point(root, pad.map(|v| v as f32 * factor))
                        })
                        .collect(),
                    None => Vec::new(),
                };
                let authored_skyline = self
                    .port_names
                    .get(&(station.model, station.seed))
                    .is_some_and(|name| modern_station::keeps_authored_skyline(name));
                let site = station.surface.and(self.port_site);
                let landmark = self
                    .port_names
                    .get(&(station.model, station.seed))
                    .and_then(|name| modern_station::earth_landmark(&self.port_system_name, name));
                let planned = site.filter(|_| !pads.is_empty()).map(|site| {
                    let local = Self::port_local_pads(root, &pads);
                    let mut excluded =
                        modern_station::dome_holds(scene, station.model, station.seed);
                    excluded.extend(landmark.map(|(_, lot)| modern_station::landmark_hold(lot)));
                    ffe_core::port_plan::plan_around(
                        &ffe_core::port_plan::Profile {
                            seed: station.seed,
                            band: site.band,
                            character: &site.character,
                            tier: site.tier,
                            airless: site.climate == ffe_core::settlement::Climate::Airless,
                            pads: &local,
                        },
                        &excluded,
                    )
                });
                let mut pavement = station.surface.filter(|_| !pads.is_empty()).map(|surface| {
                    let hub = planned
                        .as_ref()
                        .and_then(|plan| {
                            plan.lots
                                .iter()
                                .find(|lot| lot.role == ffe_core::port_plan::Role::Hall)
                        })
                        .map(|lot| {
                            [
                                lot.at[0] as f32 * 1000.0,
                                modern_station::GENERATED_APRON_HEIGHT_MM,
                                lot.at[1] as f32 * 1000.0,
                            ]
                        });
                    modern_station::PortPavement {
                        bays: surface
                            .pads
                            .iter()
                            .enumerate()
                            .filter_map(|(bay, pad)| pad.is_some().then_some(bay + 1))
                            .collect(),
                        hexagonal: site.is_some_and(|site| {
                            site.tier == ffe_core::planet::Tier::Settled
                                || (site.tier == ffe_core::planet::Tier::Advanced
                                    && crate::modern_world::pcg(station.seed) & 1 == 0)
                        }),
                        grime: site.map_or(0.3, |site| site.character.grime),
                        security: site.map_or(0.4, |site| site.character.security),
                        climate: site.map_or(ffe_core::settlement::Climate::Temperate, |site| {
                            site.climate
                        }),
                        tier: site.map_or(ffe_core::planet::Tier::Settled, |site| site.tier),
                        hub,
                        terminal: planned.as_ref().and_then(|plan| {
                            plan.lots
                                .iter()
                                .copied()
                                .find(|lot| lot.role == ffe_core::port_plan::Role::Hall)
                        }),
                        buildings: Vec::new(),
                        crater: site
                            .filter(|site| site.climate == ffe_core::settlement::Climate::Airless)
                            .and(planned.as_ref())
                            .map(|plan| ffe_core::port_plan::site_radius(&plan.holds)),
                        freight: planned.as_ref().and_then(|plan| {
                            plan.lots
                                .iter()
                                .copied()
                                .find(|lot| lot.role == ffe_core::port_plan::Role::Freight)
                        }),
                    }
                });
                let enclosed_crater = pads.is_empty() && site.is_some();
                if enclosed_crater {
                    let (radius, services) = modern_station::crater_services(station.seed);
                    pavement = Some(modern_station::PortPavement {
                        bays: Vec::new(),
                        hexagonal: false,
                        grime: 0.0,
                        security: 1.0,
                        climate: site.map_or(ffe_core::settlement::Climate::Temperate, |site| {
                            site.climate
                        }),
                        tier: site.map_or(ffe_core::planet::Tier::Settled, |site| site.tier),
                        hub: None,
                        terminal: None,
                        buildings: services.into(),
                        crater: Some(radius),
                        freight: None,
                    });
                }
                use ffe_core::port_plan::Role;
                use modern_station::PortModel;
                let landmark = landmark.and_then(|(model, lot)| {
                    modern_station::retained_port_model(root, &lot, model).map(|mesh| (lot, mesh))
                });
                let mut fitted = Vec::new();
                if let Some((site, plan)) = site.zip(planned.as_ref()) {
                    for &lot in &plan.lots {
                        let model = match lot.role {
                            Role::Hall => modern_station::terminal_model(site, station.seed),
                            Role::Hangar => PortModel::Prop("hangar"),
                            Role::Warehouse => PortModel::Prop("industrial"),
                            Role::Wing => PortModel::Prop("relay"),
                            Role::Tower
                                if site.tier == ffe_core::planet::Tier::Advanced
                                    && site.climate != ffe_core::settlement::Climate::Airless =>
                            {
                                PortModel::AdvancedTower
                            }
                            _ => continue,
                        };
                        let mesh =
                            modern_station::retained_port_model(root, &lot, model).or_else(|| {
                                (lot.role == Role::Hall)
                                    .then(|| {
                                        modern_station::retained_port_model(
                                            root,
                                            &lot,
                                            PortModel::Terminal,
                                        )
                                    })
                                    .flatten()
                            });
                        if let Some(mesh) = mesh {
                            fitted.push((lot, mesh));
                        }
                    }
                }
                let fitted_roles: Vec<_> = fitted.iter().map(|(lot, _)| lot.role).collect();
                let original_eiffel = station.surface.is_some()
                    && self.eiffel_port == Some(station.seed)
                    && landmark.is_none();
                let (mut children, mut ground, buildings, generated_lots) = match &planned {
                    Some(plan) => modern_station::planned_parts(
                        root,
                        scene,
                        station.seed,
                        plan,
                        original_eiffel,
                        &fitted_roles,
                    ),
                    None => {
                        let (children, ground) = modern_station::surface_parts(
                            root,
                            scene,
                            station.seed,
                            pads.is_empty(),
                            self.port_site.is_some() || authored_skyline,
                            original_eiffel,
                            authored_skyline,
                        );
                        (children, ground, Vec::new(), 0)
                    }
                };
                if let Some(pavement) = &mut pavement {
                    pavement.buildings.extend(buildings);
                }
                if pavement.is_some() {
                    if authored_skyline && planned.is_some() {
                        children.extend(modern_station::hope_skyline_parts(
                            root,
                            scene,
                            station.seed,
                        ));
                    }
                    if planned.is_none() && !pads.is_empty() {
                        children.retain(|part| {
                            !matches!(part.model, 29 | 83 | 271 | modern_station::WELCOME_BOARD)
                        });
                    }
                }
                let mut dome_clearings = Vec::new();
                if enclosed_crater {
                    ground.clear();
                    children.retain(|part| modern_station::enclosed_crater_part(part.model));
                    if let Some((radius, dome)) = pavement
                        .as_ref()
                        .and_then(|pavement| pavement.crater)
                        .zip(scene.glass_dome.as_deref())
                    {
                        for (index, child) in children
                            .iter_mut()
                            .filter(|child| child.model == modern_station::GLASS_DOME)
                            .enumerate()
                        {
                            dome_clearings.push(modern_station::clear_crater_dome(
                                root, child, dome, radius, index,
                            ));
                        }
                    }
                }
                let structures = modern_station::surface_structures(root, &children, scene);
                let mut shapes =
                    modern_station::surface_shapes(root, &children, scene, pads.is_empty());
                if pavement.is_some() {
                    shapes.retain(|(owner, _)| *owner != 0);
                }
                let plinths = modern_station::surface_plinths(root, &children, scene);
                // After the layout's own shapes: these stand on open apron.
                if station.surface.is_some() {
                    let mut obstacles = modern_station::board_obstacles(scene, root, &children);
                    if let Some(pavement) = &pavement {
                        obstacles.extend(modern_station::lot_obstacles(
                            pavement.buildings.iter().copied().chain(pavement.freight),
                        ));
                    }
                    obstacles.extend(modern_station::lot_obstacles(
                        fitted.iter().map(|(lot, _)| *lot),
                    ));
                    children.extend(modern_station::welcome_boards(root, &pads, &obstacles, 1.0));
                    // The original Hope commander starts facing the other way.
                    if authored_skyline {
                        children.extend(modern_station::welcome_boards(
                            root, &pads, &obstacles, -1.0,
                        ));
                    }
                }
                let landmark_lot = landmark.as_ref().map(|(lot, _)| *lot);
                let interiors = scene.glass_dome.iter().flat_map(|dome| {
                    children
                        .iter()
                        .copied()
                        .enumerate()
                        .filter(|(_, child)| child.model == modern_station::GLASS_DOME)
                        .flat_map(move |(index, child)| {
                            modern_station::biodome_buildings(
                                dome,
                                child,
                                station.seed ^ index as u32,
                            )
                        })
                });
                let service_vehicles = pavement
                    .as_ref()
                    .and_then(|p| p.freight)
                    .into_iter()
                    .flat_map(|yard| modern_station::freight_vehicles(root, yard, station.seed));
                if let Some(terminal) = pavement.as_ref().and_then(|p| p.terminal) {
                    let apron = modern_station::lot_yard(&terminal);
                    ground.retain(|part| *part != apron);
                }
                self.queue_port_floors(
                    root,
                    station.seed,
                    &ground,
                    fitted
                        .into_iter()
                        .map(|(_, mesh)| mesh)
                        .chain(interiors)
                        .chain(service_vehicles),
                );
                let mut holds = match &planned {
                    Some(plan) => plan.holds.clone(),
                    None if enclosed_crater => Vec::new(),
                    None => modern_station::surface_holds(
                        scene,
                        station.model,
                        station.seed,
                        true,
                        authored_skyline,
                    ),
                };
                if let Some(lot) = landmark_lot.filter(|_| planned.is_none()) {
                    holds.push(modern_station::landmark_hold(lot));
                }
                holds.extend(dome_clearings);
                if let Some(radius) = pavement.as_ref().and_then(|pavement| pavement.crater) {
                    let limit = radius * 1.93;
                    holds.push([[-limit; 2], [limit; 2]]);
                }
                self.submit_facility(
                    root,
                    children,
                    Geometry::Surface {
                        pads,
                        pavement,
                        seed: station.seed,
                        generated_lots,
                        structures,
                        shapes,
                        dome: scene.glass_dome.clone(),
                        plinths,
                        holds,
                    },
                    light,
                );
                if let Some((_, mesh)) = landmark {
                    // A city landmark can be visible with the port itself behind
                    // the camera. Give it a city batch with its own shared depth.
                    let batch = self.batches.len();
                    self.record_eclipse(batch, mesh.origin.map(f64::from));
                    self.batches.push(Vec::new());
                    self.batch_models.resize(self.batches.len(), None);
                    self.shared_depth.push(batch);
                    self.city_geometry.push((batch, vec![mesh]));
                    let length = light.iter().map(|v| v * v).sum::<f64>().sqrt().max(1.0e-9);
                    self.lights
                        .push((batch, light.map(|v| (v / length * 32_768.0) as i32)));
                }
            } else {
                self.draw_modern_station(scene, root, light, &inputs);
            }
            if station.surface.is_none() {
                self.facility_lamps(scene, station.model, rows, origin, light, &inputs);
            }
            return true;
        }
        match scene.render_scene_with(station.model, rows, origin, light, &inputs) {
            Ok(frame) => {
                self.jitter.cursor = frame.jitter;
                self.draw_frame(scene, &frame);
                true
            }
            Err(_) => false,
        }
    }

    fn draw_modern_station(
        &mut self,
        viewer: &ModelViewer,
        root: crate::modern3d::Replacement,
        light: [f64; 3],
        inputs: &AnimationInputs,
    ) {
        // The arm commands turn their mesh by four times F1534's time word.
        let angle = inputs.globals[0].wrapping_mul(4);
        let turn = viewer.matrix_yzt(0, i32::from(angle));
        let turn = [turn[0], turn[6]].map(|v| v as f32 / 2_147_483_648.0);
        self.draw_modern_station_turned(viewer, root, turn, light);
    }

    /// [`Self::draw_modern_station`] with the arms' turn given as its cosine and sine.
    fn draw_modern_station_turned(
        &mut self,
        viewer: &ModelViewer,
        root: crate::modern3d::Replacement,
        [cos, sin]: [f32; 2],
        light: [f64; 3],
    ) {
        let model = viewer.find(root.model);
        let radius = model.and_then(|model| model.radius()).unwrap_or(380_000.0) as f32;
        let front = model
            .and_then(|model| model.front())
            .filter(|front| *front > 0.1 * f64::from(radius))
            .map_or(radius * 0.25, |front| front as f32);
        let parts = crate::modern_station::parts(root, cos, sin, front);
        self.submit_facility(
            root,
            parts,
            crate::modern_station::Geometry::Orbital { radius, front },
            light,
        );
    }

    /// The modern engine builds a station or port from its art parts: run the original
    /// model too, only for its lamps, and add them to the batch just submitted.
    fn facility_lamps(
        &mut self,
        viewer: &ModelViewer,
        model: u32,
        rows: [[f64; 3]; 3],
        origin: [f64; 3],
        light: [f64; 3],
        inputs: &AnimationInputs,
    ) {
        let Ok(frame) = viewer.render_scene_with(model, rows, origin, light, inputs) else {
            return;
        };
        if let Some(batch) = self.batches.last_mut() {
            batch.extend(
                frame
                    .solids
                    .into_iter()
                    .flatten()
                    .filter(|solid| solid.sprite.is_some()),
            );
        }
    }

    fn facility_pose(
        model: u32,
        word: u16,
        rows: [[f64; 3]; 3],
        origin: [f64; 3],
    ) -> crate::modern3d::Replacement {
        crate::modern3d::Replacement {
            model,
            animation_word: word,
            facility: true,
            origin: origin.map(|v| v as f32),
            rows: rows.map(|axis| axis.map(|v| v as f32)),
        }
    }

    /// Pad centres in the port's own frame, metres, from their view positions.
    fn port_local_pads(root: crate::modern3d::Replacement, pads: &[[f32; 3]]) -> Vec<[f64; 2]> {
        pads.iter()
            .map(|&pad| {
                let offset: [f64; 3] = std::array::from_fn(|k| f64::from(pad[k] - root.origin[k]));
                [0, 2].map(|axis| {
                    let row = root.rows[axis].map(f64::from);
                    let length = row.iter().map(|v| v * v).sum::<f64>().sqrt().max(1.0e-12);
                    (0..3).map(|k| row[k] * offset[k]).sum::<f64>() / length / 1000.0
                })
            })
            .collect()
    }

    fn submit_facility(
        &mut self,
        root: crate::modern3d::Replacement,
        children: Vec<crate::modern3d::Replacement>,
        geometry: crate::modern_station::Geometry,
        light: [f64; 3],
    ) {
        let batch = self.batches.len();
        self.batches.push(Vec::new());
        self.batch_models.resize(self.batches.len(), None);
        self.batch_models[batch] = Some(root);
        let banner = match &geometry {
            crate::modern_station::Geometry::Surface { seed, pads, .. } if !pads.is_empty() => {
                self.port_names.get(&(root.model, *seed)).map(|name| {
                    crate::enhancements::station_interiors::signs::welcome_board(
                        name,
                        &self.port_system_name,
                    )
                })
            }
            _ => None,
        };
        self.facility_parts.insert(
            batch,
            crate::modern3d::FacilityParts {
                owners: Vec::new(),
                children,
                geometry: Some(geometry),
                cover: self.port_cover,
                banner,
            },
        );
        let length = light.iter().map(|c| c * c).sum::<f64>().sqrt().max(1.0e-9);
        self.lights
            .push((batch, light.map(|c| (c / length * 32_768.0) as i32)));
        self.record_eclipse(batch, root.origin.map(f64::from));
    }

    /// The generated ground of the port town about to be drawn at `root`: meshes
    /// made once for the port, listed for the batch that will draw it.
    fn queue_port_floors(
        &mut self,
        root: crate::modern3d::Replacement,
        seed: u32,
        ground: &[ffe_core::settlement::Part],
        models: impl Iterator<Item = ffe_render::MeshInstance>,
    ) {
        let chunks = self.port_site.filter(|_| !ground.is_empty()).map(|site| {
            self.port_floors
                .entry((
                    seed,
                    root.model,
                    self.port_cover * 16 + site.climate as u8 * 4 + site.tier as u8,
                ))
                .or_insert_with(|| {
                    let floors = crate::modern_floor::port_yards(
                        ground.iter(),
                        site.climate,
                        site.tier,
                        f64::from(crate::modern_station::GENERATED_APRON_HEIGHT_MM) * 0.001,
                    );
                    std::sync::Arc::new(crate::modern_floor::drifted(floors, self.port_cover))
                })
                .clone()
        });
        // The port's rows are for its own units, millimetres.
        let rows = root.rows.map(|row| row.map(|v| v * 1000.0));
        let meshes: Vec<_> = chunks
            .iter()
            .flat_map(|chunks| chunks.iter())
            .map(|chunk| ffe_render::MeshInstance {
                mesh: chunk.mesh.clone(),
                rows,
                origin: std::array::from_fn(|k| {
                    root.origin[k]
                        + rows[0][k] * chunk.middle[0] as f32
                        + rows[2][k] * chunk.middle[1] as f32
                }),
                map: chunk.slot,
                landscaping: None,
                opacity: 1.0,
                shadow_only: false,
                woodland: None,
                geology: None,
                relief_weight: 0.0,
                windows: 0,
                indices: None,
            })
            .chain(models)
            .collect();
        // `submit_facility` takes the next batch.
        if !meshes.is_empty() {
            self.city_geometry.push((self.batches.len(), meshes));
        }
    }

    /// Where Modern's ship art is read from (the owner's `assets` over the
    /// FFED3D install): its meshes decide how a ship sits over its pad and
    /// over the ground.
    pub fn set_ship_art(&mut self, source: Option<crate::art_source::ArtSource>) {
        self.ship_art_source = source;
        self.model_viewer_skin = None;
        self.ship_art.borrow_mut().take();
        self.ship_anchors.borrow_mut().clear();
    }

    /// How far a ship's art moves along its up row so its lowest point rests on the
    /// collision sphere: Modern only, and not in a scripted showcase scene. The
    /// FFED3D mesh is read the first time its model is drawn; a model without one
    /// keeps the original drawing.
    ///
    /// At full undercarriage extension (`gear` 0xffff) the art is put exactly on
    /// the sphere: on a pad it then sits on the pad. With the gear up, only art
    /// that would reach below the sphere is lifted, so a ship can never draw
    /// inside the ground the collision stops it at.
    fn ship_art_anchor(&self, scene: &ModelViewer, model: u32, gear: u16) -> Option<f64> {
        if !self.capture
            || self.showcase
            || !(crate::ships::FIRST_SHIP..=crate::ships::LAST_SHIP).contains(&model)
        {
            return None;
        }
        let known = self.ship_anchors.borrow().get(&model).copied();
        let anchor = match known {
            Some(anchor) => anchor,
            None => {
                let anchor = self.ship_art_source.as_ref().and_then(|source| {
                    let mut art = self.ship_art.borrow_mut();
                    let art = art
                        .get_or_insert_with(|| crate::ffed3d::Models::from_source(source.clone()));
                    let tris = art.tris(model);
                    let bounds = art.bounds(model)?;
                    let sphere = scene.sphere_bottom(model)?;
                    // FFED3D's own units are 10,000 of the original's (scaled) model units.
                    let bottom = f64::from(
                        (bounds[usize::from(tris.scale[1] < 0.0)][1] * tris.scale[1]
                            + tris.offset[1])
                            * 10_000.0,
                    );
                    Some(sphere - bottom)
                });
                self.ship_anchors.borrow_mut().insert(model, anchor);
                anchor
            }
        }?;
        let clamped = anchor.max(0.0);
        Some(clamped + (anchor - clamped) * f64::from(gear) / f64::from(u16::MAX))
    }

    /// The player's ship (its own model, at the station's scale) seen by `camera`.
    fn draw_ship(&mut self, scene: &ModelViewer, state: &Flight, camera: &Camera) -> bool {
        let Some(scale) = model_scale(scene) else {
            return false;
        };
        let rows = ship_axes(state).map(|axis| camera.direction(axis));
        let mut origin = camera.point(state.position).map(|v| v * scale);
        if let Some(anchor) = self.ship_art_anchor(scene, state.ship, state.gear) {
            for (axis, up) in origin.iter_mut().zip(rows[1]) {
                *axis += up * anchor;
            }
        }
        let light = self.scene_light(scene, camera);
        // The original inputs over flight time, global 1 the undercarriage, global 15 the
        // object's z thrust word the engine glows read: the throttle scaled to the
        // ship's own limits (F600). Without statistics (a cache before v12), full
        // thrust maps to 4095, where ship models stop lengthening the plume.
        let mut inputs = AnimationInputs::original(flight_tics(state), state.gear, &scene.shades());
        let visual_throttle = if self.capture {
            state
                .thrust
                .max(f64::from(self.boost.clamp(0.0, 1.0).sqrt()) * 0.8)
        } else {
            state.thrust
        };
        inputs.globals[THRUST_GLOBAL] = thrust_word(scene, state.ship, visual_throttle);
        // The plume's far end is a jittered vertex: it flickers as the stream runs.
        inputs.jitter = self.jitter.cursor;
        match self.ship_frame(scene, state.ship, rows, origin, light, &inputs) {
            Ok(mut frame) => {
                self.boost_flames(&mut frame);
                let damaged = state
                    .damage
                    .damaged_thrusters()
                    .iter()
                    .filter(|damaged| **damaged)
                    .count() as f32
                    / 6.0;
                self.damage_flames(&mut frame, damaged);
                self.jitter.cursor = frame.jitter;
                let first = self.batches.len();
                self.draw_frame_model(scene, &frame, state.ship, rows, origin);
                if self.batches.len() > first {
                    self.batch_ship_skins
                        .insert(first, crate::ffed3d::ShipSkin::PlayerSlot(0));
                }
                self.freighter_flames(state.ship, rows, origin, visual_throttle, self.boost);
                if self.capture {
                    self.shared_depth.extend(first..self.batches.len());
                }
                true
            }
            Err(_) => false,
        }
    }

    /// The galaxy map (F840, F828, F863): the cabin art behind the scene, the sector and fuel
    /// lines with a shadow at the lower left, and the date and the star's text in the console.
    fn draw_galaxy(&mut self, viewer: &ModelViewer, map: &MapScene) {
        if map.page.is_none() {
            if let Some(vectors) = self.map_vectors.take() {
                self.draw_modern_galaxy(viewer, map, vectors);
                return;
            }
        }
        self.frame[..320 * VIEW_HEIGHT]
            .copy_from_slice(&self.cabins[self.cabin_index][..320 * VIEW_HEIGHT]);
        let shadowed = |screen: &mut Self, x: usize, y: usize, value: &str| {
            screen.text(x + 1, y + 1, value, 0);
            screen.text(x, y, value, 15);
        };
        if let Some(page) = &map.page {
            self.draw_map_page(page);
        } else {
            self.draw_shapes(viewer, &map.shapes);
            shadowed(self, 6, 147, &map.sector);
            if let Some(fuel) = &map.fuel {
                shadowed(self, 6, 137, fuel);
            }
        }
        // The console text: the date, then the description wrapped to 120 pixels.
        self.text(195, 164, &map.date, 17);
        let mut y = 173;
        for paragraph in map.info.split('\r') {
            let mut line = String::new();
            for word in paragraph.split(' ') {
                let trial = if line.is_empty() {
                    word.to_owned()
                } else {
                    format!("{line} {word}")
                };
                if self.font.width(&trial).is_ok_and(|width| width > 120) && !line.is_empty() {
                    self.text(195, y, &line, 15);
                    y += 8;
                    line = word.to_owned();
                } else {
                    line = trial;
                }
            }
            self.text(195, y, &line, 15);
            y += 8;
        }
    }

    /// A solid disc of `radius` pixels about (`x`, `y`), clipped to the view.
    fn fill_disc(&mut self, x: i32, y: i32, radius: i32, colour: u8) {
        let value = self.palette[usize::from(colour)];
        for dy in -radius..=radius {
            for dx in -radius..=radius {
                if dx * dx + dy * dy <= radius * radius + radius / 2 {
                    let (px, py) = (x + dx, y + dy);
                    if (0..320).contains(&px) && (0..VIEW_HEIGHT as i32).contains(&py) {
                        self.frame[py as usize * 320 + px as usize] = value;
                    }
                }
            }
        }
    }

    /// Darken the view's rectangle `x0..x1` by `y0..y1` to `keep` per cent of its
    /// brightness.
    fn dim_rect(&mut self, x0: usize, y0: usize, x1: usize, y1: usize, keep: u32) {
        for y in y0..y1.min(VIEW_HEIGHT) {
            for x in x0..x1.min(320) {
                let pixel = self.frame[y * 320 + x];
                let scale = |shift: u32| (((pixel >> shift) & 0xff) * keep / 100) << shift;
                self.frame[y * 320 + x] = scale(16) | scale(8) | scale(0);
            }
        }
    }

    /// A small solid arrowhead at `tip`, pointing away from `from`.
    fn arrow_head(&mut self, from: (i32, i32), tip: (i32, i32), size: i32, colour: u8) {
        let (dx, dy) = (f64::from(tip.0 - from.0), f64::from(tip.1 - from.1));
        let length = (dx * dx + dy * dy).sqrt();
        if length < 1.0 {
            return;
        }
        let (ux, uy) = (dx / length, dy / length);
        let size = f64::from(size);
        let back = |along: f64, across: f64| {
            (
                (f64::from(tip.0) - ux * along - uy * across).round() as i32,
                (f64::from(tip.1) - uy * along + ux * across).round() as i32,
            )
        };
        let value = self.palette[usize::from(colour)];
        self.fill_value(
            &[tip, back(size, size * 0.5), back(size, -size * 0.5)],
            value,
        );
    }

    /// The system map (F977): the orbit curves, the bodies' dots and names, the
    /// time point at (10, 148) and the console's date, over the cabin art.
    fn draw_system_map(&mut self, page: &SystemMapScene, viewer: Option<&ModelViewer>) {
        self.clear_modern_readouts();
        let frame = &page.frame;
        self.draw_instrument_backdrop();
        let height = crate::system_map::VIEW_HEIGHT;
        let inside = |x: i32, y: i32| (0..320).contains(&x) && (0..height).contains(&y);
        for orbit in &frame.orbits {
            for pair in orbit.windows(2) {
                let (a, b) = (pair[0], pair[1]);
                if (a.0 < -200 && b.0 < -200)
                    || (a.0 > 520 && b.0 > 520)
                    || (a.1 < -200 && b.1 < -200)
                    || (a.1 > 360 && b.1 > 360)
                {
                    continue;
                }
                let colour = if self.modern_console {
                    0x31566c
                } else {
                    self.palette[usize::from(crate::system_map::GREEN)]
                };
                self.clipped_map_line(a, b, colour, height);
            }
        }
        for dot in &frame.dots {
            if self.modern_console && self.draw_system_sprite(dot, height) {
                continue;
            }
            // F1680's far object: the original's sprite for the model's class.
            if let (Some(sprite), Some(viewer)) = (dot.sprite, viewer) {
                if let Some(classes) = viewer.object_model(sprite.model) {
                    if let Ok(drawn) =
                        viewer.object_dot_frame(classes, sprite.screen, sprite.radius, sprite.depth)
                    {
                        if let Some(drawn) = drawn {
                            if self.modern_console {
                                self.draw_shapes_in(viewer, &drawn.shapes, height as usize);
                            } else {
                                self.draw_frame(viewer, &drawn);
                            }
                        }
                        continue;
                    }
                }
            }
            let radius = dot.radius;
            for dy in -radius..=radius {
                for dx in -radius..=radius {
                    if dx * dx + dy * dy <= radius * radius + radius / 2
                        && inside(dot.x + dx, dot.y + dy)
                    {
                        self.pixel(dot.x + dx, dot.y + dy, dot.colour);
                    }
                }
            }
        }
        // F978's marker on the picked body: a yellow box about its dot.
        for dot in frame.dots.iter().filter(|dot| dot.marked) {
            let r = if self.modern_console {
                dot.radius.max(3)
            } else {
                dot.radius
            } + 3;
            let (x0, y0, x1, y1) = (dot.x - r, dot.y - r, dot.x + r, dot.y + r);
            for (a, b) in [
                ((x0, y0), (x1, y0)),
                ((x1, y0), (x1, y1)),
                ((x1, y1), (x0, y1)),
                ((x0, y1), (x0, y0)),
            ] {
                self.clipped_line(a, b, crate::system_map::YELLOW, height);
            }
        }
        for label in &frame.labels {
            if self.modern_console && label.y < 15 {
                continue;
            }
            let colour = if label.marked {
                crate::system_map::YELLOW
            } else {
                crate::system_map::WHITE
            };
            if self.modern_console {
                self.text_layer
                    .projection
                    .push(crate::glass_dash::ProjectionText {
                        x: label.x.max(0) as usize,
                        baseline: label.y + 3,
                        content: label.text.clone(),
                        colour: if label.marked { 0xffbd69 } else { 0xd4e8ef },
                        size: crate::glass_dash::ProjectionTextSize::Body,
                        rows: 13..height,
                    });
            } else {
                self.shadow_text(label.x, label.y, &label.text, colour);
            }
        }
        if self.modern_console {
            self.rect_value(0, 0, 320, 13, 0x0c1c29);
            self.instrument_text(6, 2, "SYSTEM MAP", STATUS_TITLE);
        }
        for (row, line) in frame.details.iter().rev().enumerate() {
            self.instrument_text(10, 138 - 10 * row as i32, line, crate::system_map::YELLOW);
        }
        if self.modern_console {
            self.instrument_text(10, 148, &frame.time_point, 15);
        } else {
            self.text(10, 148, &frame.time_point, 15);
        }
        self.text(195, 164, &page.date, 17);
    }

    /// Paint FFED3D's light/distant-object sprites and textured planet discs.
    fn draw_system_sprite(&mut self, dot: &crate::system_map::Dot, view_height: i32) -> bool {
        use crate::navigation::Kind;
        let planet = matches!(dot.kind, Kind::Planet | Kind::Moon);
        let image = match dot.kind {
            Kind::Star => Some(602),
            Kind::Station | Kind::Starport => Some(356),
            Kind::Planet | Kind::Moon => dot
                .sprite
                .and_then(|sprite| self.system_map_art.skin(sprite.model))
                .and_then(|skin| {
                    (skin.texture != 0)
                        .then_some(skin.texture)
                        .or_else(|| skin.terrain.get("textureHillSide").copied())
                })
                .or(Some(719)),
        };
        let Some(map) = image.and_then(|image| self.system_map_art.texture(image)) else {
            return false;
        };
        let r = dot.radius.clamp(3, 24);
        let rgb = self.palette[usize::from(dot.colour)];
        for y in (dot.y - r).max(0)..=(dot.y + r).min(view_height - 1) {
            for x in (dot.x - r).max(0)..=(dot.x + r).min(319) {
                let px = (x - dot.x) as f32 / r as f32;
                let py = (y - dot.y) as f32 / r as f32;
                let z2 = 1.0 - px * px - py * py;
                let (u, v, light) = if planet {
                    if z2 < 0.0 {
                        continue;
                    }
                    let z = z2.sqrt();
                    (
                        0.5 + px.atan2(z) / std::f32::consts::TAU,
                        0.5 + py.asin() / std::f32::consts::PI,
                        (0.62 - 0.21 * px - 0.19 * py + 0.35 * z).clamp(0.3, 1.0),
                    )
                } else {
                    ((px + 1.0) * 0.5, (py + 1.0) * 0.5, 1.0)
                };
                let tx = (u * (map.width - 1) as f32) as usize;
                let ty = (v * (map.height - 1) as f32) as usize;
                let index = (ty * map.width as usize + tx) * 4;
                let sample = &map.rgba[index..index + 4];
                let mut colour = 0;
                for (channel, shift) in [16, 8, 0].into_iter().enumerate() {
                    let tint = if planet {
                        1.0
                    } else {
                        0.55 + 0.45 * ((rgb >> shift) & 0xff) as f32 / 255.0
                    };
                    colour |= ((f32::from(sample[channel]) * light * tint) as u32) << shift;
                }
                let at = y as usize * 320 + x as usize;
                self.frame[at] = crate::display::layer_mix(
                    self.frame[at],
                    colour,
                    u32::from(sample[3]) * 257,
                    false,
                );
            }
        }
        true
    }

    /// A line cut to the first `height` rows of the view.
    fn clipped_line(&mut self, start: (i32, i32), end: (i32, i32), colour: u8, height: i32) {
        self.clipped_map_line(start, end, self.palette[usize::from(colour)], height);
    }

    fn clipped_map_line(&mut self, start: (i32, i32), end: (i32, i32), colour: u32, height: i32) {
        // Liang-Barsky against the view's rectangle.
        let (x0, y0) = (f64::from(start.0), f64::from(start.1));
        let (dx, dy) = (f64::from(end.0 - start.0), f64::from(end.1 - start.1));
        let (mut t0, mut t1) = (0.0f64, 1.0f64);
        for (p, q) in [
            (-dx, x0),
            (dx, 319.0 - x0),
            (-dy, y0),
            (dy, f64::from(height - 1) - y0),
        ] {
            if p == 0.0 {
                if q < 0.0 {
                    return;
                }
            } else {
                let r = q / p;
                if p < 0.0 {
                    t0 = t0.max(r);
                } else {
                    t1 = t1.min(r);
                }
            }
        }
        if t0 > t1 {
            return;
        }
        let at = |t: f64| ((x0 + t * dx).round() as i32, (y0 + t * dy).round() as i32);
        self.line_value(at(t0), at(t1), colour);
    }

    /// F842's page over the cabin: F851's body sprites (each `BlitIndex`ed at the
    /// pen less its record's offsets, the bitmap's own offset added) and the texts.
    fn draw_map_page(&mut self, page: &crate::map_pages::Page) {
        self.clear_modern_readouts();
        let palette = self.palette;
        if let Some(sky) = &page.background {
            for (pixel, index) in self.frame.iter_mut().zip(sky) {
                *pixel = palette[usize::from(*index)];
            }
        }
        for placed in &page.sprites {
            if let Some(Some(image)) = self.diagram.get(usize::from(placed.bitmap)) {
                if self.modern_console && (11..=42).contains(&placed.bitmap) {
                    if let Some(art) = self.diagram_art.texture(u32::from(placed.bitmap)) {
                        self.text_layer
                            .diagram
                            .push((image.bounds(placed.x, placed.y), art));
                        continue;
                    }
                }
                image.blit_rgb(&mut self.frame, &palette, placed.x, placed.y);
            }
        }
        for text in &page.texts {
            self.draw_page_text(text);
        }
    }

    /// F1399/F1589 for a page string: the pen starts at (x, y); `0x0d` starts a
    /// new 10-pixel line, `0xfd XX` moves the pen to `2 * XX`, `0xfe XX YY` to
    /// (`2 * XX`, `YY`), `0x01 XX` (a colour) is skipped, and a word that would
    /// pass the wrap width starts a new line (F1398).
    fn draw_page_text(&mut self, text: &crate::map_pages::PageText) {
        let (mut x, mut y) = (text.x, text.y);
        let mut run = String::new();
        let mut index = 0;
        let bytes = &text.bytes;
        let width = |screen: &Self, value: &str| {
            if screen.modern_console {
                crate::glass_dash::ProjectionTextSize::Body.logical_width(value) as i32
            } else {
                screen.font.width(value).unwrap_or(0) as i32
            }
        };
        let flush = |screen: &mut Self, run: &mut String, x: &mut i32, y: &mut i32| {
            for (n, word) in run.split_inclusive(' ').enumerate() {
                let word_width = width(screen, word);
                let trimmed = width(screen, word.trim_end());
                // F1398 breaks as soon as the width left drops to zero.
                if text.wrap > 0 && *x > text.x && *x - text.x + trimmed >= text.wrap {
                    *x = text.x;
                    *y += 10;
                }
                let _ = n;
                screen.instrument_text(*x, *y, word, text.colour);
                *x += word_width;
            }
            run.clear();
        };
        while index < bytes.len() {
            let byte = bytes[index];
            match byte {
                0x0d => {
                    flush(self, &mut run, &mut x, &mut y);
                    x = text.x;
                    y += 10;
                    index += 1;
                }
                0xfd | 0x1e => {
                    flush(self, &mut run, &mut x, &mut y);
                    x = i32::from(bytes.get(index + 1).copied().unwrap_or(0)) * 2;
                    index += 2;
                }
                0xfe | 0x1f => {
                    flush(self, &mut run, &mut x, &mut y);
                    x = i32::from(bytes.get(index + 1).copied().unwrap_or(0)) * 2;
                    y = i32::from(bytes.get(index + 2).copied().unwrap_or(0));
                    index += 3;
                }
                0x01 => index += 2,
                byte if byte >= 0x20 => {
                    run.push(char::from(byte));
                    index += 1;
                }
                _ => index += 1,
            }
        }
        flush(self, &mut run, &mut x, &mut y);
    }

    /// The black frame `F1104`/`F915` leave after clearing the buffer.
    pub fn clear_for_game_over(&mut self) {
        self.modern_dashboard = None;
        self.frame[..320 * VIEW_HEIGHT].fill(0x00_00_00_00);
        self.present();
    }

    /// The tombstone screen (`F917`): a black 320x200 frame with the spinning
    /// model and its engraved FF9C text. `remaining` is F917's loop counter.
    ///
    /// F917 builds a stand-alone display object (`F1683`) at the origin,
    /// `remaining` deep along +z (clamped to `TOMBSTONE_NEAREST`) and calls
    /// `F1675_MatBuildYZT(matrix, 0, remaining >> 1)`. The second argument is 0
    /// and the third is the angle, so the slab yaws about its vertical axis; its
    /// countdown also brings it closer for the first 215,000 tics. The light is
    /// `DATA_007201..3` (0x5a82, 0, 0x5a82). F1683 copies the object matrix
    /// straight into the camera frame, so no camera rotation is applied.
    pub fn draw_game_over(
        &mut self,
        viewer: &mut ModelViewer,
        model: u32,
        remaining: i64,
    ) -> Result<(), String> {
        self.modern_dashboard = None;
        // With `capture` the tombstone's faces go to the modern engine's full-screen view.
        self.begin_scene();
        self.frame[..320 * LOGICAL_HEIGHT].fill(0x00_00_00_00);
        self.show_still_sky(0);
        // F917 draws on the full 320x200 logical screen, not the 320x158 flight
        // view: the tombstone's lower text would otherwise be clipped.
        let _full_screen = ffe_core::model_execute::ViewHeightGuard::full_screen();
        let matrix = viewer.matrix_yzt(0, (remaining >> 1) as i32);
        let rows: [[f64; 3]; 3] = std::array::from_fn(|k| {
            std::array::from_fn(|j| f64::from(matrix[3 * k + j]) / 2_147_483_648.0)
        });
        let distance = remaining.max(crate::gameover::TOMBSTONE_NEAREST) as f64;
        let frame = viewer.render_scene(
            model,
            rows,
            [0.0, 0.0, distance],
            crate::gameover::TOMBSTONE_LIGHT,
        )?;
        if self.capture {
            // F917 queues the whole tombstone under one depth key, so the original paints its
            // faces in program order: the slab, then the lettering, the date and the flowers on
            // it, not quite in the slab's plane (the depth test would hide them). A new batch,
            // drawn over the last, starts at each face that overlaps one already in the batch on
            // the screen; faces that do not overlap give the same picture in any order.
            let bounds = |index: usize| {
                let solid = frame.solids.get(index).and_then(Option::as_ref)?;
                let mut low = [f64::MAX; 2];
                let mut high = [f64::MIN; 2];
                for &[x, y, z] in &solid.views {
                    // F1479; a corner behind the eye covers everything.
                    let z = f64::from(z);
                    let point = if z < 64.0 {
                        return Some([[f64::MIN; 2], [f64::MAX; 2]]);
                    } else {
                        [
                            160.0 + 256.0 * f64::from(x) / z,
                            79.0 - 256.0 * f64::from(y) / z,
                        ]
                    };
                    for k in 0..2 {
                        low[k] = low[k].min(point[k]);
                        high[k] = high[k].max(point[k]);
                    }
                }
                Some([low, high])
            };
            let overlap = |a: [[f64; 2]; 2], b: [[f64; 2]; 2]| {
                (0..2).all(|k| a[0][k] <= b[1][k] && b[0][k] <= a[1][k])
            };
            let mut start = 0;
            let mut seen: Vec<[[f64; 2]; 2]> = Vec::new();
            for index in 0..=frame.shapes.len() {
                let area = (index < frame.shapes.len())
                    .then(|| bounds(index))
                    .flatten();
                let end = index == frame.shapes.len();
                if end || area.is_some_and(|area| seen.iter().any(|&b| overlap(area, b))) {
                    let solids =
                        &frame.solids[start.min(frame.solids.len())..index.min(frame.solids.len())];
                    let part = Frame {
                        shapes: frame.shapes[start..index].to_vec(),
                        solids: solids.to_vec(),
                        light: frame.light,
                        origin: frame.origin,
                        ..Frame::default()
                    };
                    self.draw_frame(viewer, &part);
                    start = index;
                    seen.clear();
                }
                seen.extend(area);
            }
            self.end_scene(viewer, true);
        } else {
            self.draw_shapes_full(viewer, &frame.shapes);
        }
        self.present();
        Ok(())
    }

    pub fn cycle_model_viewer_skin(&mut self, model: u32) {
        let Some(source) = self.ship_art_source.as_ref() else {
            return;
        };
        let current = self
            .model_viewer_skin
            .filter(|&(selected, _)| selected == model)
            .map_or(0, |(_, slot)| slot);
        let next = crate::ffed3d::next_preview_skin(source, model, current);
        self.model_viewer_skin = Some((model, next));
    }

    pub fn draw_model_viewer(&mut self, viewer: &ModelViewer) {
        self.modern_dashboard = None;
        // A whole screen of its own: no 3-D view for the modern engine.
        self.world = None;
        // Dark blue backdrop so black (unlit) faces stay visible as silhouettes.
        self.frame[..320 * VIEW_HEIGHT].fill(0x00_00_10_28);
        let model = viewer.model();
        self.model_viewer_skin = self
            .model_viewer_skin
            .filter(|&(selected, _)| selected == model.index);
        let skin_number = self.model_viewer_skin.map_or(0, |(_, slot)| slot);
        // The art's replacement mesh is what Modern draws for this model: show
        // it here too, rather than the original hull underneath it.
        let replaced = self.ship_art_source.clone().is_some_and(|source| {
            let mut art = self.ship_art.borrow_mut();
            let models = art.get_or_insert_with(|| crate::ffed3d::Models::from_source(source));
            let (yaw, pitch, zoom) = viewer.view_angles();
            Self::draw_replacement_model(
                models,
                model.index,
                skin_number,
                (
                    f64::from(yaw).to_radians(),
                    f64::from(pitch).to_radians(),
                    2f64.powf(f64::from(zoom) / 4.0),
                ),
                (0, 0, 320, VIEW_HEIGHT),
                &mut self.frame,
            )
        });
        let status = if replaced {
            "FFED3D REPLACEMENT MESH".to_owned()
        } else {
            let frame = viewer.render();
            match &frame {
                Ok(frame) => {
                    self.draw_shapes(viewer, &frame.shapes);
                    if let Some(error) = &frame.children_error {
                        self.text(3, 23, "PARTS NOT SHOWN YET:", 12);
                        let words: String = error.to_ascii_uppercase().chars().take(60).collect();
                        self.text(3, 34, &words, 12);
                    }
                    let mut status = format!("{} SHAPES", frame.shapes.len());
                    if frame.skipped > 0 {
                        status = format!(
                            "{} SHAPES, {} NOT DRAWN YET",
                            frame.shapes.len(),
                            frame.skipped
                        );
                    }
                    if frame.texts > 0 {
                        status.push_str(&format!(", {} TEXT", frame.texts));
                    }
                    status
                }
                Err(error) => {
                    // Shown on screen, not logged: this runs every frame.
                    self.text(3, 23, "CANNOT SHOW THIS MODEL YET:", 12);
                    let words: String = error.to_ascii_uppercase().chars().take(60).collect();
                    self.text(3, 34, &words, 12);
                    "NOT DRAWN".to_owned()
                }
            }
        };
        self.text(
            3,
            1,
            &format!(
                "MODEL VIEWER {}/{}  MODEL {}  F12 BACK",
                viewer.selected() + 1,
                viewer.len(),
                model.index,
            ),
            18,
        );
        self.text(3, 12, &status, 15);
        // The replacement mesh and skin this model would load, and from which
        // layer of the art (owner's assets first, then the FFED3D install).
        if let Some(source) = &self.ship_art_source {
            let (mesh, skin) =
                crate::ffed3d::model_files_with_skin(source, model.index, skin_number);
            let mut line = format!(
                "MESH {}  SKIN {}",
                mesh.as_deref().unwrap_or("original"),
                skin.as_deref().unwrap_or("none")
            );
            while self.text_width(&line) > 310 {
                line.pop();
            }
            self.text(3, 45, &line, 15);
        }
        // The animation inputs: the test constant, or the original inputs over
        // the viewer's clock (global 0 = tics >> 10, global 1 = gear/door word).
        let (tics, door, rate) = viewer.clock();
        let engines = match viewer.thrust() {
            Some(thrust) => format!("ENGINES {thrust}"),
            None => "ENGINES OFF".to_owned(),
        };
        let inputs = match viewer.animation() {
            Some(value) => format!("TEST INPUT {value}  {engines}"),
            None => format!(
                "TIME {:04X}  DOOR {door:04X}  X{rate}  {engines}",
                ffe_core::model_animation::time_word(tics)
            ),
        };
        self.text(3, 126, &inputs, 15);
        let is_ship = (crate::ships::FIRST_SHIP..=crate::ships::LAST_SHIP).contains(&model.index);
        let controls = if replaced && is_ship {
            "PGUP/PGDN MODEL  ARROWS TURN  +/- ZOOM  V SKIN"
        } else {
            "PGUP/PGDN MODEL  ARROWS TURN  +/- ZOOM"
        };
        self.text(3, 137, controls, 15);
        self.text(3, 148, "0/5/9 TEST C CLOCK G GEAR T RATE E ENGINES", 18);
        self.present();
    }

    pub fn draw_model_lab(&mut self, lab: &ModelLab) -> Result<(), String> {
        self.modern_dashboard = None;
        // A whole screen of its own: no 3-D view for the modern engine.
        self.world = None;
        self.rect(0, 0, 320, 158, 0);
        self.text(3, 1, "STATION MODEL LAB - GAME PAUSED", 18);
        let model = lab.model();
        self.text(
            3,
            12,
            &format!(
                "MODEL {} (0x{:02X})  {} VERTICES  SCALE {}",
                model.index, model.index, model.count, model.scale
            ),
            15,
        );
        let points = lab.points()?;
        let normals = lab.normals()?;
        match (lab.view(), model.program()) {
            (LabView::Points, _) => {
                self.text(
                    3,
                    23,
                    if model.program().is_some() {
                        "POINTS - GREEN = COMPUTED"
                    } else {
                        "POINTS ONLY - CACHE V4 ADDS FACE RECORDS"
                    },
                    12,
                );
                for (x, y, computed) in points {
                    let colour = if computed { 17 } else { 15 };
                    self.pixel(x, y, colour);
                    self.pixel(x + 1, y, colour);
                }
            }
            (view, Some(program)) => {
                self.text(
                    3,
                    23,
                    if view == LabView::Normals {
                        "NORMAL FILTER - NO BRANCH EXECUTION"
                    } else {
                        "DECLARED FACES - NOT A MODEL EXECUTION"
                    },
                    12,
                );
                for (index, face) in program.faces.iter().enumerate() {
                    if view == LabView::Face && lab.selected_face().is_none_or(|(i, _)| i != index)
                    {
                        continue;
                    }
                    if view == LabView::Normals
                        && normals
                            .as_ref()
                            .ok_or("Normal view requires cache v5.")?
                            .get(usize::from(face.normal))
                            .ok_or("Face normal outside imported table.")?
                            .culled
                    {
                        continue;
                    }
                    let colour = if face.reflected { 17 } else { 15 };
                    for edge in 0..face.vertices.len() {
                        let (x1, y1, _) = points[usize::from(face.vertices[edge])];
                        let (x2, y2, _) =
                            points[usize::from(face.vertices[(edge + 1) % face.vertices.len()])];
                        self.line((x1, y1), (x2, y2), colour);
                    }
                }
            }
            _ => return Err("Surface view has no validated program.".to_owned()),
        }
        let detail = if lab.view() == LabView::Face {
            let (index, face) = lab.selected_face().ok_or("No selected surface.")?;
            format!(
                "FACE {} AT {:03X} MAT {:04X} N {}",
                index + 1,
                face.offset,
                face.material,
                face.normal
            )
        } else if lab.view() == LabView::Normals {
            let count = normals
                .as_ref()
                .ok_or("Missing normal evaluation.")?
                .iter()
                .filter(|n| !n.culled)
                .count();
            format!(
                "{} NORMALS FRONT  TAB VIEW  INPUT {}",
                count,
                lab.animation()
            )
        } else {
            format!("INPUT {}   TAB VIEW   ,/. FACE", lab.animation())
        };
        self.text(3, 115, "NO FULL COMMANDS / SUBMODELS / SHADING", 12);
        self.text(3, 126, &detail, 17);
        self.text(3, 137, "1/2 MODEL  ARROWS ROTATE  0/5/9 TEST INPUT", 15);
        self.text(3, 148, "SHIFT+F12 RETURN - NO FLIGHT OR SAVE CHANGES", 18);
        self.present();
        Ok(())
    }

    /// The `shipview` debug box: a framed panel at the middle of the screen with
    /// the selected hull drawn as the game draws it, turned by `view.yaw` about
    /// its up axis and `view.pitch` about its right.
    pub fn draw_shipview(
        &mut self,
        view: &mut crate::debug_console::ShipView,
        scene: Option<&ModelViewer>,
        modern: bool,
        gpu_preview: bool,
    ) {
        // The box is a screen of its own: no 3-D view or glass dashboard over it.
        self.world = None;
        self.modern_dashboard = None;
        self.text_layer = Default::default();
        if modern {
            self.frame.fill(0x111820);
        }
        let (left, top, width, height) = if modern {
            (20, 8, 280, 180)
        } else {
            (20, 8, 280, 146)
        };
        self.rect(left, top, width, height, 1);
        for (x, y, w, h) in [
            (left, top, width, 1),
            (left, top + height - 1, width, 1),
            (left, top, 1, height),
            (left + width - 1, top, 1, height),
        ] {
            self.rect(x, y, w, h, 15);
        }
        let mut title = view.title();
        while self.text_width(&title) > width - 12 {
            title.pop();
        }
        self.text(left + 6, top + 4, &title, 18);
        // The model and skin the art loads for this hull, and from which layer.
        let mut art_line = view.art_line();
        while self.text_width(&art_line) > width - 12 {
            art_line.pop();
        }
        self.text(left + 6, top + 15, &art_line, 15);
        if let Some(scene) = scene {
            view.ensure_models(scene);
        }
        let (yaw, pitch, zoom) = (view.yaw, view.pitch, view.zoom());
        let skin_slot = view.skin_slot();
        let area = (left, top, width, height);
        match (scene, view.model()) {
            (Some(scene), Some(model)) => {
                // A hull's child parts (a lifter's platform, a ship's gear) can
                // reach past its own bounds: keep the drawing in the box.
                let under = self.frame.clone();
                let replaced = !gpu_preview
                    && view.models().is_some_and(|models| {
                        Self::draw_replacement_model(
                            models,
                            model,
                            skin_slot,
                            (yaw, pitch, zoom),
                            area,
                            &mut self.frame,
                        )
                    });
                if !replaced {
                    let art_bounds = if gpu_preview {
                        view.models().and_then(|models| {
                            let tris = models.tris(model);
                            if tris.skip {
                                return None;
                            }
                            models.bounds(model).map(|bounds| {
                                bounds.map(|corner| {
                                    std::array::from_fn(|axis| {
                                        (corner[axis] * tris.scale[axis] + tris.offset[axis])
                                            * 10_000.
                                    })
                                })
                            })
                        })
                    } else {
                        None
                    };
                    let capture = std::mem::replace(&mut self.capture, gpu_preview);
                    self.draw_ship_model(
                        scene,
                        model,
                        (yaw, pitch, zoom),
                        area,
                        art_bounds,
                        skin_slot,
                    );
                    self.capture = capture;
                }
                for y in 0..200 {
                    for x in 0..320 {
                        if x < left || x >= left + width || y < top || y >= top + height {
                            self.frame[y * 320 + x] = under[y * 320 + x];
                        }
                    }
                }
            }
            _ => self.text(left + 6, top + 40, "NO MODEL TO SHOW", 12),
        }
        self.text(
            left + 6,
            top + height - 11,
            "PGUP/PGDN  V SKIN  M MODE  WHEEL ZOOM  DRAG TURN  R RELOAD  ESC",
            12,
        );
        self.present();
    }

    /// One hull at the middle of the box, drawn with its textures: the model's
    /// own frame, its bounds fitted to the panel by the original's
    /// `160 + 256x/z` projection.
    fn draw_ship_model(
        &mut self,
        scene: &ModelViewer,
        model: u32,
        (yaw, pitch, zoom): (f64, f64, f64),
        box_area: (usize, usize, usize, usize),
        art_bounds: Option<[[f32; 3]; 2]>,
        skin_slot: u32,
    ) {
        let Some([low, high]) = art_bounds.or_else(|| {
            scene
                .find(model)?
                .bounds()
                .map(|bounds| bounds.map(|p| p.map(|v| v as f32)))
        }) else {
            return;
        };
        let rows = Self::turn_rows(yaw, pitch);
        // The model's eight bounds corners, turned into the view.
        let corners: Vec<[f64; 3]> = (0..8)
            .map(|corner| {
                let point: [f64; 3] = std::array::from_fn(|k| {
                    f64::from(if corner >> k & 1 == 0 {
                        low[k]
                    } else {
                        high[k]
                    })
                });
                Self::turn(rows, point)
            })
            .collect();
        let (middle, allowed) = Self::box_target(box_area, zoom);
        let origin = Self::fitted_origin(&corners, middle, allowed);
        let inputs = AnimationInputs::original(0, 0, &scene.shades());
        let frame = scene.render_scene_with(model, rows, origin, scene.light_direction(), &inputs);
        let skin = (crate::ships::FIRST_SHIP..=crate::ships::LAST_SHIP)
            .contains(&model)
            .then_some(crate::ffed3d::ShipSkin::PreviewSlot(skin_slot));
        if let Ok(frame) = frame {
            self.draw_preview(scene, &frame, model, rows, origin, true, skin);
        } else if self.capture && art_bounds.is_some() {
            self.draw_preview(scene, &Frame::default(), model, rows, origin, true, skin);
        }
    }

    /// The FFED3D replacement mesh of `model` with its skin, when the art has
    /// one, drawn into `frame`: the models are read through the ship view's
    /// cache (which `R` refreshes) or the screen's own. Returns whether it drew.
    fn draw_replacement_model(
        models: &mut crate::ffed3d::Models,
        model: u32,
        skin_number: u32,
        (yaw, pitch, zoom): (f64, f64, f64),
        box_area: (usize, usize, usize, usize),
        frame: &mut [u32],
    ) -> bool {
        let tris = models.tris(model);
        if tris.skip {
            return false;
        }
        let skin = models.skin(model, skin_number);
        let Some(mesh) = models.mesh(model).filter(|mesh| !mesh.triangles.is_empty()) else {
            return false;
        };
        // FFED3D's own placement of the mesh: `tris.ini`'s scale and offset.
        let place = |p: [f32; 3]| -> [f64; 3] {
            std::array::from_fn(|k| f64::from(p[k] * tris.scale[k] + tris.offset[k]))
        };
        let rows = Self::turn_rows(yaw, pitch);
        let mut low = [f64::INFINITY; 3];
        let mut high = [f64::NEG_INFINITY; 3];
        for point in mesh
            .triangles
            .iter()
            .flat_map(|triangle| triangle.positions)
            .map(place)
        {
            for k in 0..3 {
                low[k] = low[k].min(point[k]);
                high[k] = high[k].max(point[k]);
            }
        }
        if !low[0].is_finite() {
            return false;
        }
        let corners: Vec<[f64; 3]> = (0..8)
            .map(|corner| {
                let point: [f64; 3] = std::array::from_fn(|k| {
                    if corner >> k & 1 == 0 {
                        low[k]
                    } else {
                        high[k]
                    }
                });
                Self::turn(rows, point)
            })
            .collect();
        let (middle, allowed) = Self::box_target(box_area, zoom);
        let origin = Self::fitted_origin(&corners, middle, allowed);
        let mut depth = vec![f64::NEG_INFINITY; box_area.2 * box_area.3];
        // The light comes from the eye's upper left.
        let light = [-0.35f64, 0.45, -0.82];
        let light_length = (light[0] * light[0] + light[1] * light[1] + light[2] * light[2]).sqrt();
        for triangle in &mesh.triangles {
            let view_points: [[f64; 3]; 3] = triangle.positions.map(place).map(|point| {
                let turned = Self::turn(rows, point);
                [
                    turned[0] + origin[0],
                    turned[1] + origin[1],
                    turned[2] + origin[2],
                ]
            });
            // Behind or at the eye: left out whole (a ship at the box fit is
            // never there; only a deep zoom can bring a part close).
            if view_points.iter().any(|point| point[2] <= 1.0) {
                continue;
            }
            let screen: [[f64; 2]; 3] =
                view_points.map(|p| [160.0 + 256.0 * p[0] / p[2], 79.0 - 256.0 * p[1] / p[2]]);
            let colour = triangle
                .material
                .and_then(|index| mesh.materials.get(index))
                .map_or([0.8, 0.8, 0.8, 1.0], |material| material.colour);
            // The face's light from its turned normal, both sides lit.
            let [a, b, c] = view_points;
            let e1: [f64; 3] = std::array::from_fn(|k| b[k] - a[k]);
            let e2: [f64; 3] = std::array::from_fn(|k| c[k] - a[k]);
            let normal = [
                e1[1] * e2[2] - e1[2] * e2[1],
                e1[2] * e2[0] - e1[0] * e2[2],
                e1[0] * e2[1] - e1[1] * e2[0],
            ];
            let length =
                (normal[0] * normal[0] + normal[1] * normal[1] + normal[2] * normal[2]).sqrt();
            let lit = if length > 0.0 {
                let facing = (normal[0] * light[0] + normal[1] * light[1] + normal[2] * light[2])
                    .abs()
                    / (length * light_length);
                0.42 + 0.58 * facing
            } else {
                1.0
            };
            Self::draw_mesh_triangle(
                frame,
                screen,
                view_points.map(|point| point[2]),
                triangle.uvs.unwrap_or([[0.0, 0.0]; 3]),
                colour,
                lit,
                skin.as_ref(),
                &mut depth,
                box_area,
            );
        }
        true
    }

    /// One triangle of a replacement mesh, textured by `map` and tinted by its
    /// material, the nearest face winning each pixel.
    #[allow(clippy::too_many_arguments)]
    fn draw_mesh_triangle(
        frame: &mut [u32],
        points: [[f64; 2]; 3],
        depths: [f64; 3],
        uvs: [[f32; 2]; 3],
        colour: [f32; 4],
        lit: f64,
        map: Option<&ffe_render::ColourMap>,
        depth: &mut [f64],
        box_area: (usize, usize, usize, usize),
    ) {
        if colour[3] < 0.05 {
            return;
        }
        let (left, top, width, height) = box_area;
        let cross = |a: [f64; 2], b: [f64; 2], c: [f64; 2]| {
            (b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1])
        };
        let area = cross(points[0], points[1], points[2]);
        if area.abs() < 1e-9 {
            return;
        }
        let bounds = |axis: usize| {
            let (low, high) = points
                .iter()
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), point| {
                    (low.min(point[axis]), high.max(point[axis]))
                });
            (low, high)
        };
        let (low_x, high_x) = bounds(0);
        let (low_y, high_y) = bounds(1);
        let min_x = low_x.floor().max(left as f64) as usize;
        let max_x = high_x.ceil().min((left + width - 1) as f64) as usize;
        let min_y = low_y.floor().max(top as f64) as usize;
        let max_y = high_y.ceil().min((top + height - 1) as f64) as usize;
        if min_x > max_x || min_y > max_y {
            return;
        }
        let inverse = depths.map(|z| 1.0 / z.max(1e-9));
        let uv: [[f64; 2]; 3] = uvs.map(|uv| [f64::from(uv[0]), f64::from(uv[1])]);
        for y in min_y..=max_y {
            for x in min_x..=max_x {
                let p = [x as f64 + 0.5, y as f64 + 0.5];
                let w0 = cross(points[1], points[2], p) / area;
                let w1 = cross(points[2], points[0], p) / area;
                let w2 = 1.0 - w0 - w1;
                if w0 < -1e-9 || w1 < -1e-9 || w2 < -1e-9 {
                    continue;
                }
                let cell = (y - top) * width + (x - left);
                let near = w0 * inverse[0] + w1 * inverse[1] + w2 * inverse[2];
                if near <= depth[cell] {
                    continue;
                }
                let across = |k: usize| {
                    (w0 * uv[0][k] * inverse[0]
                        + w1 * uv[1][k] * inverse[1]
                        + w2 * uv[2][k] * inverse[2])
                        / near
                };
                let texel = match map {
                    Some(map) => {
                        let tx = ((across(0) * f64::from(map.width)) as i64)
                            .rem_euclid(i64::from(map.width))
                            as usize;
                        let ty = ((across(1) * f64::from(map.height)) as i64)
                            .rem_euclid(i64::from(map.height))
                            as usize;
                        let at = (ty * map.width as usize + tx) * 4;
                        let Some(texel) = map.rgba.get(at..at + 4) else {
                            continue;
                        };
                        if f64::from(texel[3]) / 255.0 * f64::from(colour[3]) < 0.4 {
                            continue;
                        }
                        [texel[0], texel[1], texel[2]]
                    }
                    None => [255, 255, 255],
                };
                depth[cell] = near;
                let channel = |c: u8, tint: f32| {
                    ((f64::from(c) / 255.0 * f64::from(tint) * lit).clamp(0.0, 1.0) * 255.0) as u32
                };
                frame[y * 320 + x] = channel(texel[0], colour[0]) << 16
                    | channel(texel[1], colour[1]) << 8
                    | channel(texel[2], colour[2]);
            }
        }
    }

    /// The rows of the turn from a model's axes to the view's: yaw about its up
    /// axis, then pitch about its right.
    fn turn_rows(yaw: f64, pitch: f64) -> [[f64; 3]; 3] {
        let (sin_yaw, cos_yaw) = yaw.sin_cos();
        let (sin_pitch, cos_pitch) = pitch.sin_cos();
        [
            [cos_yaw, 0.0, sin_yaw],
            [sin_pitch * sin_yaw, cos_pitch, -sin_pitch * cos_yaw],
            [-cos_pitch * sin_yaw, sin_pitch, cos_pitch * cos_yaw],
        ]
    }

    fn turn(rows: [[f64; 3]; 3], p: [f64; 3]) -> [f64; 3] {
        std::array::from_fn(|k| (0..3).map(|i| rows[k][i] * p[i]).sum())
    }

    /// Where the model goes and how big: the box's middle, and its half size
    /// under the title and over the footer, scaled by `zoom`.
    fn box_target(box_area: (usize, usize, usize, usize), zoom: f64) -> ((f64, f64), (f64, f64)) {
        let (left, top, width, height) = box_area;
        let area_top = (top + 26) as f64;
        let area_bottom = (top + height - 16) as f64;
        (
            (
                left as f64 + width as f64 / 2.0,
                (area_top + area_bottom) / 2.0,
            ),
            (
                (width as f64 / 2.0 - 8.0) * zoom,
                ((area_bottom - area_top) / 2.0 - 3.0) * zoom,
            ),
        )
    }

    /// The view-space origin that puts a turned model's corners in the box:
    /// their middle at `middle`, filling it up to `allowed`, and never behind
    /// the eye.
    fn fitted_origin(corners: &[[f64; 3]], middle: (f64, f64), allowed: (f64, f64)) -> [f64; 3] {
        let reach = corners
            .iter()
            .map(|q| (q[0] * q[0] + q[1] * q[1] + q[2] * q[2]).sqrt())
            .fold(1.0, f64::max);
        let mut origin = [0.0, 0.0, reach * 2.0];
        for _ in 0..4 {
            let mut bounds = [
                f64::INFINITY,
                f64::NEG_INFINITY,
                f64::INFINITY,
                f64::NEG_INFINITY,
            ];
            for q in corners {
                let z = q[2] + origin[2];
                let x = 160.0 + 256.0 * (q[0] + origin[0]) / z;
                let y = 79.0 - 256.0 * (q[1] + origin[1]) / z;
                bounds[0] = bounds[0].min(x);
                bounds[1] = bounds[1].max(x);
                bounds[2] = bounds[2].min(y);
                bounds[3] = bounds[3].max(y);
            }
            let centre = ((bounds[0] + bounds[1]) / 2.0, (bounds[2] + bounds[3]) / 2.0);
            origin[0] += (middle.0 - centre.0) * origin[2] / 256.0;
            origin[1] -= (middle.1 - centre.1) * origin[2] / 256.0;
            let fit = (((bounds[1] - bounds[0]) / 2.0) / allowed.0)
                .max(((bounds[3] - bounds[2]) / 2.0) / allowed.1)
                .max(0.05);
            origin[2] = (origin[2] * fit).max(reach * 1.05);
        }
        origin
    }
}

/// The labels the original's F989/F1108 would draw: each object's name at its
/// screen position, skipping the ones F989's bounds reject (x <= 0,
/// x + 3 >= 316, y <= 0, y - 4 >= 149) and anything behind the eye. F1108
/// writes the name at the object's projected point plus `(+4, -4)`: F989 hands
/// the text writer `x + 3, y - 4`, and F1108 adds the final `+1` to x. The y
/// may be negative near the top edge; F1584 clips those rows.
pub fn body_label_positions(labels: &[BodyLabel], camera: &Camera) -> Vec<(String, i32, i32)> {
    labels
        .iter()
        .filter_map(|label| {
            let (x, y) = camera.project(label.centre, true)?;
            (x > 0 && x + 3 < 0x13c && y > 0 && y - 4 < 0x95)
                .then(|| (label.name.clone(), x + 4, y - 4))
        })
        .collect()
}

/// Original model table slot drawn as the flight station.
const STATION_MODEL: u32 = 74;
/// Flight-space radius the station model is scaled to (the old placeholder size).
const STATION_RADIUS: f64 = 40.0;
/// Station object axes in flight space: model 74's docking port is at its +z end,
/// turned to face the approach from -z.
const STATION_AXES: [[f64; 3]; 3] = [[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, -1.0]];
/// F866 rotation speed of a generated station with model 74 (F892 case 2,
/// template `DATA_008795`: hand-coded Abraham Lincoln, speed 10).
const STATION_SPEED: i8 = ffe_core::model_animation::ORBITAL_CITY_SPEED;

/// The game clock the flight view shows: the new-game `GameTics` plus 994 tics
/// (20 ms at acceleration 1) per 50 Hz flight step.
pub fn flight_tics(state: &Flight) -> u32 {
    ffe_core::model_animation::START_TICS
        .wrapping_add((state.ticks as u32).wrapping_mul(ffe_core::model_animation::TICS_PER_FRAME))
}

/// F1776 submits model 0x9c in cockpit, turret, external and combat views. The
/// camera clips its geometry; do not suppress the whole shot by muzzle depth.
fn beam_visible(view: ViewMode) -> bool {
    matches!(
        view,
        ViewMode::Front
            | ViewMode::Rear
            | ViewMode::TopTurret
            | ViewMode::BottomTurret
            | ViewMode::External
            | ViewMode::Combat
    )
}

/// The colour of a beam model's ray: its line shape's, which the model sets by laser type.
fn ray_colour(shapes: &[Shape]) -> Option<u32> {
    shapes.iter().find_map(|shape| match shape {
        Shape::Line(_, _, [r, g, b]) => {
            Some((u32::from(*r) << 16) | (u32::from(*g) << 8) | u32::from(*b))
        }
        _ => None,
    })
}

/// `enhancement-19`'s market marks: cheap (green), dear (orange), about average (grey).
const TREND_LOW: u32 = 0x0040_d060;
const TREND_HIGH: u32 = 0x00f0_7030;
const TREND_AVERAGE: u32 = 0x00a0_a0a0;

fn first_person_view(view: ViewMode) -> bool {
    matches!(
        view,
        ViewMode::Front | ViewMode::Rear | ViewMode::TopTurret | ViewMode::BottomTurret
    )
}

/// A model's frame with the rows and origin it was drawn with.
type Posed = (Frame, [[f64; 3]; 3], [f64; 3]);

/// The model F961 draws at this moment of the intro, with the rows and origin it stands at.
fn intro_object(
    viewer: &ModelViewer,
    intro: &crate::front_end::IntroFrame,
) -> Result<Posed, String> {
    // F959's DATA_007235/DATA_007236: object origin (0, 0, 0x14820)
    // and the 0x7f000000 row scale (127/128), with the F961 animation
    // word as global 0, not a raw tic count.
    let rows = [
        [127.0 / 128.0, 0.0, 0.0],
        [0.0, 127.0 / 128.0, 0.0],
        [0.0, 0.0, 127.0 / 128.0],
    ];
    let inputs = AnimationInputs::original(u32::from(intro.animation) << 10, 0, &viewer.shades());
    let origin = [0.0, 0.0, 0x14820 as f64];
    let frame =
        viewer.render_scene_with(intro.model, rows, origin, viewer.light_direction(), &inputs)?;
    Ok((frame, rows, origin))
}

/// The word a ship model's engine plume reads for a throttle of -1 to 1.
fn thrust_word(scene: &ModelViewer, model: u32, throttle: f64) -> u16 {
    match scene.ship_stats(model) {
        Some(stats) => stats.thrust_word(throttle),
        None => (throttle.max(0.0) * 4095.0) as u16,
    }
}

/// Model units per flight unit: station 74's extent fills the old 40-unit
/// placeholder (docking and safety distances unchanged), and every other model
/// shares that scale, so ships keep their true size relative to the station.
pub fn model_scale(scene: &ModelViewer) -> Option<f64> {
    scene
        .find(STATION_MODEL)
        .and_then(|m| m.radius())
        .map(|radius| radius / STATION_RADIUS)
}

/// Model units per flight unit when the cache has no station model.
const DEFAULT_MODEL_SCALE: f64 = 9700.0;

/// A console button click: select a view (F6/F7/F9), the turret (F8) or cycle
/// (F1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewButton {
    Select(ViewMode),
    Turret,
    Cycle,
}

/// A model's bounding radius in flight units, at the shared model scale.
pub fn model_radius(scene: &ModelViewer, model: u32) -> Option<f64> {
    Some(scene.find(model)?.radius()? / model_scale(scene)?)
}

/// F1680's set-up for a body in the camera's frame of reference: the distance class
/// against the model's far and dot classes, the precision shift, and the instance's
/// position/operand/key scales. The body is at `centre` (flight units, the camera's
/// space); the object's own scale (`+0x7e`) is 0 for a system body.
fn f1680_body(
    camera: &Camera,
    centre: [f64; 3],
    descriptor: &ffe_core::model_animation::Descriptor,
) -> ffe_core::model_animation::Draw {
    use ffe_core::model_animation::{setup_object, Camera as ObjectCamera, ObjectState};
    let unit = crate::original_flight::UNITS_PER_FLIGHT_UNIT;
    let q31 = |v: f64| (v * 2_147_483_648.0).clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32;
    let matrix: [i32; 9] = std::array::from_fn(|k| q31(camera.axes[k / 3][k % 3]));
    let object = ObjectState {
        position: centre.map(|v| (v * unit) as i64),
        ..ObjectState::default()
    };
    let camera = ObjectCamera {
        matrix,
        position: camera.position.map(|v| (v * unit) as i64),
    };
    setup_object(&object, &camera, descriptor, [0; 3], &[[0; 3]; 8])
}

fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f64>().sqrt()
}

/// One `CABINn.BMP`, exported as a 320x158 PNG, as RGB pixels.
fn decode_cabin(png: &[u8]) -> Result<Vec<u32>, String> {
    let mut decoder = png::Decoder::new(Cursor::new(png));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().map_err(|e| format!("Cabin PNG: {e}"))?;
    if reader.info().width != 320
        || reader.info().height != 158
        || reader.output_buffer_size() > 320 * 158 * 4
    {
        return Err("Expected a bounded 320x158 cabin PNG.".to_owned());
    }
    let mut output = vec![0; reader.output_buffer_size()];
    let info = reader
        .next_frame(&mut output)
        .map_err(|e| format!("Cabin pixels: {e}"))?;
    let channels = match info.color_type {
        png::ColorType::Rgb => 3,
        png::ColorType::Rgba => 4,
        _ => return Err("Cabin PNG did not expand to RGB/RGBA.".to_owned()),
    };
    Ok(output[..info.buffer_size()]
        .chunks_exact(channels)
        .map(|p| (u32::from(p[0]) << 16) | (u32::from(p[1]) << 8) | u32::from(p[2]))
        .collect())
}

#[cfg(test)]
mod modern_screen_isolation_tests {
    use super::*;

    fn blank_screen() -> Screen {
        let mut cabin = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut cabin, 320, 158);
            encoder.set_color(png::ColorType::Rgb);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().unwrap();
            writer.write_image_data(&vec![0; 320 * 158 * 3]).unwrap();
        }
        let mut font = vec![0; 116 * 10];
        for glyph in font.chunks_exact_mut(10) {
            glyph[0] = 0x80;
            glyph[9] = 5;
        }
        let panel = IndexedImage::new(1, 1, [0, 0], false, &[0]).unwrap();
        Screen::from_assets(&cabin, &font, panel, [0; 128]).unwrap()
    }

    #[test]
    fn accented_letters_draw_the_game_glyph_not_a_question_mark() {
        let mut screen = blank_screen();
        screen.text_screen(0, 0, "é", 1);
        let layer = screen.take_text();
        assert_eq!(layer.glyphs.len(), 1);
        assert_eq!(layer.glyphs[0].code, 131);
        assert_eq!(layer.glyphs[0].advance, 5);
        // The Latin-1 form a save may hold is the same glyph.
        let mut saved = blank_screen();
        saved.text_screen(0, 0, "\u{83}", 1);
        assert_eq!(saved.take_text().glyphs[0].code, 131);
    }

    #[test]
    fn hyperspace_countdown_uses_the_glass_monitor_when_available() {
        let mut screen = blank_screen();
        let flight = Flight {
            mode: Mode::Flight,
            ..Flight::default()
        };
        let draw = |screen: &mut Screen, flight: &Flight| {
            screen.draw(flight, ViewState::default(), None, false, "");
            screen
                .modern_dashboard()
                .and_then(|dashboard| dashboard.glass.as_ref())
                .and_then(|glass| glass.hyperspace.clone())
                .map(|readout| (readout.label, readout.countdown))
        };

        screen.glass_data = Some(crate::glass_dash::Data::default());
        screen.hyperspace_target = Some("HOPE".into());
        screen.hyperspace_aligning = true;
        screen.hyperspace_charge = Some(4.5);
        assert_eq!(
            draw(&mut screen, &flight),
            Some(("ALIGNING TO HOPE".into(), Some("004.500".into())))
        );
        assert!(!screen.frame[..320 * VIEW_HEIGHT]
            .contains(&crate::enhancements::hyperspace::streaks::INK_RED));

        screen.hyperspace_aligning = false;
        screen.hyperspace_charge = Some(2.0);
        assert_eq!(
            draw(&mut screen, &flight),
            Some(("CHARGING".into(), Some("002.000".into())))
        );

        let accelerate = crate::enhancements::hyperspace::streaks::Profile::new(8.0).accelerate;
        screen.hyperspace_streaks = Some((accelerate - 0.01, 8.0));
        assert_eq!(
            draw(&mut screen, &flight),
            Some(("JUMP INITIATED".into(), None))
        );

        screen.hyperspace_streaks = Some((accelerate, 8.0));
        assert_eq!(
            draw(&mut screen, &flight),
            Some(("ARRIVAL IN".into(), Some("005.800".into())))
        );

        assert_eq!(draw(&mut screen, &flight), None);

        screen.glass_data = None;
        screen.hyperspace_charge = Some(2.0);
        assert_eq!(draw(&mut screen, &flight), None);
        assert!(screen.frame[..320 * VIEW_HEIGHT]
            .contains(&crate::enhancements::hyperspace::streaks::INK_RED));
    }

    #[test]
    fn modern_places_keep_the_scene_and_dashboard_visible() {
        let mut screen = blank_screen();
        screen.modern_console = true;
        screen.draw(&Flight::default(), ViewState::default(), None, false, "");
        assert!(screen.modern_dashboard().is_some());
        screen.world = Some(crate::modern3d::World::default());
        screen.draw_places(&["Hope".into()]);
        assert!(screen.world().is_some());
        assert!(screen.modern_dashboard().is_some());
        assert_eq!(screen.frame[5 * 320 + 10], 0x101e2b);
        assert!(screen
            .text_layer
            .glyphs
            .iter()
            .any(|glyph| glyph.colour == 0xe4f2fd));
        assert_eq!(Screen::modern_place_row(100, 6), Some(0));
        assert_eq!(Screen::modern_place_row(250, 6), Some(9));
        assert_eq!(Screen::modern_place_row(100, 17), None);
    }

    #[test]
    fn whole_screen_navigation_pages_drop_the_previous_modern_world() {
        let mut screen = blank_screen();
        screen.world = Some(crate::modern3d::World::default());
        screen.draw_map("SYSTEMS", &[], 0, &[], "ENTER TO SELECT");
        assert!(screen.world().is_none());

        screen.world = Some(crate::modern3d::World::default());
        screen.draw_nav_list(&[], "NO TARGET");
        assert!(screen.world().is_none());

        screen.world = Some(crate::modern3d::World::default());
        screen.batches.push(Vec::new());
        screen.begin_scene();
        assert!(screen.world().is_none());
        assert!(screen.batches.is_empty());
    }

    #[test]
    fn weather_settles_soaks_and_dries_slowly() {
        let mut weather = WeatherState::default();
        let mut now = 0.0_f64;
        let mut step = |snowing: f32, raining: f32, ground: bool, weather: &mut WeatherState| {
            now += 0.1;
            weather.advance(now, snowing, raining, ground);
        };
        // Snow settles while it falls.
        for _ in 0..40 {
            step(1.0, 0.0, false, &mut weather);
        }
        assert!(weather.snow > 0.9, "{}", weather.snow);
        // A country under snow keeps a layer even without a flurry.
        for _ in 0..40 {
            step(0.0, 0.0, true, &mut weather);
        }
        assert!(weather.snow > 0.75, "{}", weather.snow);
        // Rain soaks the ground quickly...
        for _ in 0..20 {
            step(0.0, 1.0, true, &mut weather);
        }
        assert_eq!(weather.wet, 1.0);
        // ...and it dries far more slowly than it soaked.
        for _ in 0..20 {
            step(0.0, 0.0, true, &mut weather);
        }
        assert!(weather.wet > 0.95, "{}", weather.wet);
        // A few minutes of dry weather clear it.
        for _ in 0..2_000 {
            step(0.0, 0.0, true, &mut weather);
        }
        assert_eq!(weather.wet, 0.0);
    }
}

#[cfg(test)]
mod cargo_page_tests {
    use super::{cargo_click, equipment_rows, equipment_scroll_click, CargoClick};

    #[test]
    fn f283_scrolls_a_long_equipment_list() {
        assert_eq!(equipment_rows(16), (8, 8, 0));
        // 21 items: two columns of 11, seven rows showing, four rows to scroll.
        assert_eq!(equipment_rows(21), (7, 11, 4));
        assert_eq!(equipment_scroll_click(24, 115), Some(1));
        assert_eq!(equipment_scroll_click(36, 112), Some(-1));
        assert_eq!(equipment_scroll_click(36, 124), None);
    }

    #[test]
    fn f294_hot_areas() {
        assert_eq!(cargo_click(124, 19, 0), Some(CargoClick::Refuel));
        // Item 0's button is 12..4 pixels left of x 18 on row 35.
        assert_eq!(cargo_click(6, 35, 1), Some(CargoClick::Jettison(0)));
        assert_eq!(cargo_click(14, 43, 1), Some(CargoClick::Jettison(0)));
        assert_eq!(cargo_click(15, 35, 1), None);
        // Row 2 of the first column and the second column's first item.
        assert_eq!(cargo_click(10, 56, 3), Some(CargoClick::Jettison(2)));
        assert_eq!(cargo_click(98, 36, 13), Some(CargoClick::Jettison(12)));
        assert_eq!(cargo_click(98, 36, 12), None);
    }
}

#[cfg(test)]
mod beam_view_tests {
    use super::*;

    #[test]
    fn muzzle_model_is_submitted_in_source_laser_views() {
        for view in [
            ViewMode::Front,
            ViewMode::Rear,
            ViewMode::TopTurret,
            ViewMode::BottomTurret,
            ViewMode::External,
            ViewMode::Combat,
        ] {
            assert!(beam_visible(view), "missing muzzle model in {view:?}");
        }
        assert!(!beam_visible(ViewMode::Missile));
    }
}

#[cfg(test)]
mod f1680_scale_tests {
    use super::*;
    use ffe_core::model_animation::{Descriptor, Draw};

    /// Hope's surface descriptor: vertex scale 22, scale offset 4 (16 mm per
    /// model unit), with far/dot classes well outside these ranges.
    fn planet() -> Descriptor {
        Descriptor {
            scale: 22,
            scale_offset: 4,
            radius: 0x4000,
            far: 0x3f,
            dot: 0x30,
        }
    }

    fn instance_at(centre_mm: f64) -> (i32, i32, [i32; 3]) {
        let unit = crate::original_flight::UNITS_PER_FLIGHT_UNIT;
        let camera = Camera {
            position: [0.0; 3],
            axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        };
        match f1680_body(&camera, [0.0, 0.0, centre_mm / unit], &planet()) {
            Draw::Model { instance, .. } => (
                instance.instance.operand_scale,
                instance.instance.key_scale,
                instance.instance.position,
            ),
            other => panic!("expected a model, got {other:?}"),
        }
    }

    /// F1680's `e = desc[+0x18] + obj[+0x7e] - shift`: while `shift` is at or
    /// below the descriptor's offset the model keeps its scale and the position
    /// absorbs the whole offset; past that the operand scale falls by `e` and the
    /// key scale rises by the same amount.
    #[test]
    fn f1680_lowers_the_scale_and_raises_the_key_past_the_precision_shift() {
        // 100 km: shift 0, e = 4. The flight-unit round trip truncates one mm.
        let (operand, key, position) = instance_at(100_000_000.0);
        assert_eq!((operand, key), (22, 4));
        assert!((position[2] - 6_250_000).abs() <= 1, "{position:?}");

        // 1,000 km: shift 1, e = 3, so the whole offset still applies.
        let (operand, key, position) = instance_at(1_000_000_000.0);
        assert_eq!((operand, key), (22, 4));
        assert!((position[2] - 62_500_000).abs() <= 1, "{position:?}");

        // 10,000 km: shift 5, e = -1, so the operand scale drops a bit and the
        // key scale takes it back.
        let (operand, key, position) = instance_at(10_000_000_000.0);
        assert_eq!((operand, key), (21, 5));
        assert!((position[2] - 312_500_000).abs() <= 1, "{position:?}");

        // 20,000 km: shift 6, e = -2.
        let (operand, key, position) = instance_at(20_000_000_000.0);
        assert_eq!((operand, key), (20, 6));
        assert!((position[2] - 312_500_000).abs() <= 1, "{position:?}");
    }

    /// The pair `(+0x148, +0x130)` exists so F1777's depth key stays the object's
    /// true depth. F1680's two shifts truncate at the shifted position's
    /// granularity, so the key is the plain `P >> 3` within a few units; using the
    /// descriptor offset alone (the old `shrink` path) halves it at 10,000 km.
    #[test]
    fn f1680_keeps_the_depth_key_at_the_true_depth() {
        for distance_mm in [100_000_000.0, 1_000_000_000.0, 10_000_000_000.0] {
            let (_, key, position) = instance_at(distance_mm);
            let shifted = ffe_core::model_depth::key(position, key);
            let plain = (distance_mm / 8.0) as u32;
            assert!(
                shifted.abs_diff(plain) <= 4,
                "at {distance_mm} mm: {shifted} vs {plain}"
            );
        }
        let (_, _, position) = instance_at(10_000_000_000.0);
        let descriptor_only = ffe_core::model_depth::key(position, planet().scale_offset);
        let source = ffe_core::model_depth::key(position, 5);
        assert_eq!(source, descriptor_only * 2);
    }
}

#[cfg(test)]
mod f1680_transition_tests {
    use super::*;
    use ffe_core::model_animation::{Descriptor, Draw};

    /// A ship-sized descriptor: vertex scale 8, dot class 10, far class 19 and a
    /// 16 m cull radius. The classes are the distance class `max(msb - 0xd, 0)`, so
    /// class 10 starts at 2^23 mm (8.39 km) and class 19 at 2^32 mm (4,295 km).
    fn ship() -> Descriptor {
        Descriptor {
            scale: 8,
            scale_offset: 0,
            radius: 0x40,
            far: 19,
            dot: 10,
        }
    }

    fn at(centre_mm: [f64; 3]) -> Draw {
        let unit = crate::original_flight::UNITS_PER_FLIGHT_UNIT;
        let camera = Camera {
            position: [0.0; 3],
            axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        };
        f1680_body(&camera, centre_mm.map(|v| v / unit), &ship())
    }

    /// F1680's distance class crosses the descriptor's classes exactly where the
    /// original does: the model runs below the dot class, the body is an F1700 dot
    /// from it (F1680's `+0x28`) and nothing is drawn from the far class.
    #[test]
    fn f1680_switches_to_a_dot_at_its_dot_class_and_stops_at_its_far_class() {
        // 4.19 km (2^22 mm): class 9, still the model.
        assert!(matches!(
            at([0.0, 0.0, 4.194_304e6]),
            Draw::Model { distance: 9, .. }
        ));
        // 8.39 km (2^23 mm): class 10, the first dot.
        assert!(matches!(
            at([0.0, 0.0, 8.388_608e6]),
            Draw::Dot { distance: 10, .. }
        ));
        // 4,295 km (2^32 mm): class 19, past the far class.
        assert!(matches!(
            at([0.0, 0.0, 4.294_967_296e9]),
            Draw::Far { distance: 19, .. }
        ));
    }

    /// F1686's cull is part of the same decision and runs before the dot test: a body
    /// whose bounding sphere is wholly outside the view is dropped, so a ship at the
    /// screen edge never runs its model.
    #[test]
    fn f1686_culls_a_body_whose_sphere_is_outside_the_view() {
        // 1 km ahead but 100 km to the side: outside the 45-degree planes.
        assert!(matches!(at([1.0e8, 0.0, 1.0e6]), Draw::Culled { .. }));
        // Behind the eye: `z + radius < 0x40`.
        assert!(matches!(at([0.0, 0.0, -1.0e6]), Draw::Culled { .. }));
    }
}

#[cfg(test)]
mod laser_sight_tests {
    use super::{ray_colour, Shape};

    /// The fixed laser sight is drawn in the colour of the fitted laser: the beam model's
    /// ray (its line shape), not its flash or its wedge.
    #[test]
    fn the_sight_takes_the_rays_colour() {
        let shapes = |ray: [u8; 3]| {
            vec![
                Shape::Flat(vec![(0, 0), (1, 0), (1, 1)], [228, 4, 4]),
                Shape::Line((0, 0), (5, 5), ray),
                Shape::Polygon(Vec::new(), [244, 196, 68]),
            ]
        };
        // The colours the pulse, beam, military and mining lasers' rays have.
        let colours = [
            [244, 68, 68],
            [244, 148, 36],
            [240, 240, 240],
            [244, 244, 100],
            [4, 4, 244],
            [0, 240, 0],
        ];
        let seen: Vec<u32> = colours
            .iter()
            .map(|ray| ray_colour(&shapes(*ray)).unwrap())
            .collect();
        for (i, a) in seen.iter().enumerate() {
            for b in &seen[i + 1..] {
                assert_ne!(a, b, "two laser types drew the same sight colour");
            }
        }
        assert_eq!(seen[5], 0x00f000);
        assert_eq!(ray_colour(&[Shape::Point((0, 0), [1, 2, 3])]), None);
    }
}

#[cfg(test)]
mod market_readout_tests {
    use super::*;

    fn view(rows: usize, selected: usize, hover: Option<usize>) -> MarketView {
        MarketView {
            rows: (0..rows)
                .map(|n| MarketRow {
                    name: format!("Good {n}"),
                    price: 100,
                    stock: 1,
                    held: 0,
                    average: Some(100),
                })
                .collect(),
            selected,
            hover,
            ..MarketView::default()
        }
    }

    #[test]
    fn the_average_follows_the_pointer_and_falls_back_to_the_selected_row() {
        assert_eq!(view(10, 3, None).readout_row(), 3);
        assert_eq!(view(10, 3, Some(7)).readout_row(), 7);
        // Leaving the list returns to the selected row.
        assert_eq!(view(10, 3, None).readout_row(), 3);
        // A stale hover past the end of the list is ignored.
        assert_eq!(view(10, 3, Some(12)).readout_row(), 3);
    }
}

#[cfg(test)]
mod pref_list_tests {
    use super::*;

    #[test]
    fn a_point_on_a_listed_save_names_its_row() {
        // Row n's text is drawn at y = 28 + 10n; its icon at x = 32, the name from 48.
        assert_eq!(Screen::pref_list_row(50, 30, 5), Some(0));
        assert_eq!(Screen::pref_list_row(33, 47, 5), Some(2));
        assert_eq!(Screen::pref_list_row(200, 128, 20), Some(10));
        // Below the last save, past the page, above the list or off its sides.
        assert_eq!(Screen::pref_list_row(50, 70, 3), None);
        assert_eq!(Screen::pref_list_row(50, 140, 20), None);
        assert_eq!(Screen::pref_list_row(50, 20, 5), None);
        assert_eq!(Screen::pref_list_row(10, 30, 5), None);
        assert_eq!(Screen::pref_list_row(310, 30, 5), None);
        assert_eq!(Screen::pref_list_row(50, 30, 0), None);
    }
}

#[cfg(test)]
mod speed_dust_tests {
    use super::*;

    #[test]
    fn the_shown_pace_never_falls_and_stays_calm() {
        let mut last = f64::MIN;
        for step in -20..400 {
            let shown = dust_pace(f64::from(step) * 0.1);
            assert!(shown >= last && shown <= 5.0, "{step}: {shown}");
            last = shown;
        }
    }

    #[test]
    fn no_streak_looks_longer_than_the_limit() {
        let looks =
            |a: [f64; 3], b: [f64; 3]| (a[0] / a[2] - b[0] / b[2]).hypot(a[1] / a[2] - b[1] / b[2]);
        let heads = [
            [0.0, 0.0, 1.0],
            [3.0, -2.0, 4.0],
            [0.4, 0.3, 0.05],
            [-20.0, 1.0, 2.0],
        ];
        let tails = [
            [0.0, 0.0, 1.0],
            [900.0, 0.0, 5.0],
            [1.0, 1.0, -50.0],
            [0.01, 0.0, 1.0],
        ];
        for head in heads {
            for tail in tails {
                let end = dust_tail(head, tail);
                assert!(end[2] > 0.0, "{head:?} {tail:?} {end:?}");
                assert!(
                    looks(head, end) <= DUST_LONGEST * 1.05,
                    "{head:?} {tail:?} {end:?}"
                );
            }
        }
        // A short streak is left as it is.
        assert_eq!(
            dust_tail([0.0, 0.0, 1.0], [0.01, 0.0, 1.0]),
            [0.01, 0.0, 1.0]
        );
    }
}

#[cfg(test)]
mod ship_anchor_tests {
    use super::*;

    fn cache() -> ffe_content::VerifiedCache {
        ffe_content::read(&std::fs::read(std::env::var_os("FFE_WORLD_CACHE").unwrap()).unwrap())
            .unwrap()
    }

    /// FFED3D's `tris.ini` places its mesh in the original's model units; the
    /// .X mesh itself is 10,000 of those a unit.
    fn art_bottom(art: &mut crate::ffed3d::Models, model: u32) -> Option<f64> {
        let [low, high] = art.bounds(model)?;
        let tris = art.tris(model);
        Some(
            f64::from(
                (if tris.scale[1] < 0.0 { high[1] } else { low[1] }) * tris.scale[1]
                    + tris.offset[1],
            ) * 10_000.0,
        )
    }

    #[test]
    #[ignore = "Local-only: needs FFE_WORLD_CACHE and FFED3D_DIR"]
    fn every_ship_with_ffed3d_art_rests_on_its_collision_sphere() {
        let cache = cache();
        let viewer = ModelViewer::new(&cache).unwrap();
        let mut screen = Screen::new(&cache).unwrap();
        screen.capture = true;
        let dir: std::path::PathBuf = std::env::var_os("FFED3D_DIR").unwrap().into();
        screen.set_ship_art(Some(crate::art_source::ArtSource::Folder(dir.clone())));
        let mut art = crate::ffed3d::Models::new(&dir);
        let mut checked = 0;
        let mut without_art = Vec::new();
        for model in crate::ships::FIRST_SHIP..=crate::ships::LAST_SHIP {
            let Some(bottom) = art_bottom(&mut art, model) else {
                without_art.push(model);
                continue;
            };
            let sphere = viewer.sphere_bottom(model).unwrap();
            let parked = screen
                .ship_art_anchor(&viewer, model, u16::MAX)
                .unwrap_or_else(|| panic!("model {model:#x}: no anchor"));
            assert!(
                (bottom + parked - sphere).abs() < 1.0,
                "model {model:#x}: art bottom {bottom} + anchor {parked} is not the sphere bottom {sphere}"
            );
            // In flight (gear up) the art may float above the sphere, never below it.
            let flying = screen.ship_art_anchor(&viewer, model, 0).unwrap();
            assert!(
                bottom + flying >= sphere - 1.0,
                "model {model:#x}: art bottom {bottom} + lift {flying} is inside the sphere bottom {sphere}"
            );
            checked += 1;
        }
        assert!(checked >= 30, "only {checked} ships with art");
        for model in without_art {
            assert_eq!(
                screen.ship_art_anchor(&viewer, model, u16::MAX),
                None,
                "model {model:#x} has no FFED3D art and must not move"
            );
        }
    }

    #[test]
    #[ignore = "Local-only: needs FFE_WORLD_CACHE and FFED3D_DIR"]
    fn the_starting_saker_sits_on_hope_pad() {
        let cache = cache();
        let viewer = ModelViewer::new(&cache).unwrap();
        let mut screen = Screen::new(&cache).unwrap();
        screen.capture = true;
        let dir: std::path::PathBuf = std::env::var_os("FFED3D_DIR").unwrap().into();
        screen.set_ship_art(Some(crate::art_source::ArtSource::Folder(dir.clone())));
        let mut art = crate::ffed3d::Models::new(&dir);
        let nav = crate::navigation::Navigator::new_game(&cache, 0).unwrap();
        let start = nav.new_game.unwrap();
        let (flight, _) = crate::boot::new_commander(&cache, &nav).unwrap();
        assert_eq!(
            flight.gear,
            u16::MAX,
            "the new game rests on its undercarriage"
        );
        let index = nav.docked.unwrap();
        let pad = nav.precise_pad_point(index, start.bay).unwrap();
        let up = nav.bodies[index].orientation[1];
        let along = |p: [i64; 3]| (0..3).map(|k| (p[k] - pad[k]) as f64 * up[k]).sum::<f64>();
        let radius = along(start.seat);
        let bottom = art_bottom(&mut art, start.ship).expect("the Saker's art");
        let anchor = screen
            .ship_art_anchor(&viewer, start.ship, u16::MAX)
            .unwrap();
        let gap = radius + anchor + bottom;
        eprintln!(
            "Saker {:#x}: pad radius {radius}, art bottom {bottom}, anchor {anchor}, gap {gap} mm",
            start.ship
        );
        assert!(
            gap.abs() < 5.0,
            "the Saker's art is {gap} mm off Hope's pad"
        );
    }
}
