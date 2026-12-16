//! The debug console (owner request, 2026-12-11): with `--debug`, the `` ` `` key
//! opens a command line for testing. This is the part that needs no game state:
//! the commands, the line being typed, the matching of names, and the two ways
//! of moving about (`noclip` and `gta`). `main` carries the commands out.

use crate::camera::Camera;
use crate::flight::Flight;
use crate::ships::ShipList;
use ffe_core::equipment::Loadout;
use minifb::Key;

/// The commands and what they do, for `help` and the launcher's Debug tab.
pub const COMMANDS: &[(&str, &str)] = &[
    ("noclip", "fly about: WSAD, mouse, Space/C, Shift fast"),
    (
        "portinspect",
        "noclip with wheel-controlled preview daylight",
    ),
    (
        "portscale METRES",
        "change concrete tile size in port inspection",
    ),
    (
        "porttexture NAME",
        "preview a Materials texture pair, or default",
    ),
    ("gta", "from above: arrows, PgUp/PgDn height, +/- zoom"),
    ("god", "nothing damages you"),
    ("rich", "214,748,364 credits, the most the game holds"),
    ("give NAME QTY", "equipment, or tonnes of cargo"),
    ("ship NAME", "change ship"),
    ("modelviewer", "browse models: PgUp/PgDn, drag to turn"),
    ("goto NAME", "a starport or station (NAME, SYSTEM)"),
    ("jollyroger", "three pirates attack you"),
    ("weather TYPE", "type weather alone to list the choices"),
    ("fps 1 or 0", "frame rate on or off"),
    ("help", "this list"),
];

/// The most credits the game's own sums can hold, in tenths.
pub const MOST_CREDITS: u32 = i32::MAX as u32;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    NoClip,
    PortInspect,
    PortScale(u32),
    PortTexture(String),
    Gta,
    God,
    Rich,
    Give(String),
    Ship(String),
    ModelViewer,
    Goto(String),
    JollyRoger,
    /// `weather TYPE`; `None` lists the types.
    Weather(Option<crate::modern3d::WeatherOverride>),
    Fps(bool),
    Help,
}

/// A typed line as a command.
pub fn parse(line: &str) -> Result<Command, String> {
    let line = line.trim();
    let (word, rest) = line.split_once(' ').unwrap_or((line, ""));
    let rest = rest.trim();
    let named = |make: fn(String) -> Command| {
        if rest.is_empty() {
            Err(format!("{word} needs a name."))
        } else {
            Ok(make(rest.to_owned()))
        }
    };
    match word.to_ascii_lowercase().as_str() {
        "noclip" => Ok(Command::NoClip),
        "portinspect" => Ok(Command::PortInspect),
        "portscale" => rest
            .parse::<f32>()
            .ok()
            .filter(|metres| (0.1..=200.0).contains(metres))
            .map(|metres| Command::PortScale((metres * 100.0).round() as u32))
            .ok_or_else(|| "Use portscale with a tile size from 0.1 to 200 metres.".to_owned()),
        "porttexture" => named(Command::PortTexture),
        "gta" => Ok(Command::Gta),
        "god" => Ok(Command::God),
        "rich" => Ok(Command::Rich),
        "give" => named(Command::Give),
        "ship" => named(Command::Ship),
        "modelviewer" | "shipview" | "shipviewer" => Ok(Command::ModelViewer),
        "goto" => named(Command::Goto),
        "jollyroger" => Ok(Command::JollyRoger),
        "weather" => {
            if rest.is_empty() {
                Ok(Command::Weather(None))
            } else {
                crate::modern3d::WeatherOverride::from_key(&rest.to_ascii_lowercase())
                    .map(|mode| Command::Weather(Some(mode)))
                    .ok_or_else(|| {
                        "weather clear, rain, storm, snow, fog, polluted, polluted-storm or auto."
                            .to_owned()
                    })
            }
        }
        "fps" => match rest {
            "1" => Ok(Command::Fps(true)),
            "0" => Ok(Command::Fps(false)),
            _ => Err("fps 1 or fps 0.".to_owned()),
        },
        "help" => Ok(Command::Help),
        _ => Err(format!("No command `{word}`. Try help.")),
    }
}

fn plain(text: &str) -> String {
    text.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// The place in `names` of what was typed: the whole name, else the only name
/// that starts with it, else the only one that holds it. Case, spaces and
/// punctuation do not count.
pub fn find(names: &[String], typed: &str) -> Result<usize, String> {
    let wanted = plain(typed);
    if wanted.is_empty() {
        return Err("Which one?".to_owned());
    }
    let keys: Vec<String> = names.iter().map(|name| plain(name)).collect();
    let tests: [&dyn Fn(&str) -> bool; 3] = [
        &|key| key == wanted,
        &|key| key.starts_with(&wanted),
        &|key| key.contains(&wanted),
    ];
    for test in tests {
        let found: Vec<usize> = (0..keys.len()).filter(|&at| test(&keys[at])).collect();
        match found[..] {
            [] => {}
            [only] => return Ok(only),
            _ => {
                let some: Vec<&str> = found.iter().take(4).map(|&at| names[at].as_str()).collect();
                return Err(format!("{} match: {}", found.len(), some.join("; ")));
            }
        }
    }
    Err(format!("Nothing is called `{typed}`."))
}

/// `give`'s argument: the name and how many, where `typed` ends in a number
/// and is not itself a name.
pub fn name_and_quantity(names: &[String], typed: &str) -> Result<(usize, u32), String> {
    let whole = find(names, typed);
    if whole.is_ok() {
        return whole.map(|at| (at, 1));
    }
    match typed.rsplit_once(' ') {
        Some((name, number)) => match number.parse::<u32>() {
            Ok(quantity) => find(names, name).map(|at| (at, quantity)),
            Err(_) => whole.map(|at| (at, 1)),
        },
        None => whole.map(|at| (at, 1)),
    }
}

/// Put `quantity` of equipment record `index` aboard, over any price or room.
/// Returns how many were fitted.
pub fn give_equipment(state: &mut Flight, index: u8, quantity: u32) -> u32 {
    let (new, lasers) = crate::debug_start::fit(&[index]);
    let mut given = 0;
    for _ in 0..quantity.min(50) {
        let loadout: &mut Loadout = &mut state.loadout;
        let fitted = if new.general != 0 {
            let had = loadout.general;
            loadout.general |= new.general;
            had != loadout.general
        } else if new.cabins != 0 {
            loadout.cabins += 1;
            true
        } else if lasers[0] != 0 {
            match state.combat.lasers.iter_mut().find(|mount| **mount == 0) {
                Some(mount) => {
                    *mount = lasers[0];
                    true
                }
                None => {
                    state.combat.lasers[0] = lasers[0];
                    true
                }
            }
        } else if new.drive != 0 {
            loadout.drive = new.drive;
            state.combat.drive = new.drive;
            true
        } else if new.shield_generators != 0 {
            let had = loadout.shield_generators;
            loadout.shield_generators = (had + 1).min(10);
            let full = loadout.shield_max();
            state.shields = [full, full];
            had != loadout.shield_generators
        } else if new.missiles[0] != 0 {
            let pylon = loadout.missiles.iter_mut().find(|pylon| **pylon == 0);
            match pylon {
                Some(pylon) => {
                    *pylon = new.missiles[0];
                    state.combat.missiles = loadout.missiles;
                    true
                }
                None => false,
            }
        } else if let Some(record) = crate::debug_start::items().find(|(at, _)| *at == index) {
            loadout.add_mining(record.1.code);
            true
        } else {
            false
        };
        if !fitted {
            break;
        }
        given += 1;
    }
    given
}

/// The line being typed and what the console has said.
#[derive(Debug, Default)]
pub struct Console {
    pub open: bool,
    pub line: String,
    pub log: Vec<String>,
    history: Vec<String>,
    /// Where Up and Down are in the history; its length is the new line.
    at: usize,
}

fn character(key: Key, shift: bool) -> Option<char> {
    if shift && matches!(key, Key::Apostrophe | Key::Key2) {
        return Some('"');
    }
    let name = format!("{key:?}");
    let digit = name
        .strip_prefix("Key")
        .or_else(|| name.strip_prefix("NumPad"));
    if let Some(digit) = digit.filter(|digit| digit.len() == 1) {
        return digit.chars().next();
    }
    if name.len() == 1 {
        return name.chars().next().map(|c| c.to_ascii_lowercase());
    }
    match key {
        Key::Space => Some(' '),
        Key::Minus | Key::NumPadMinus => Some('-'),
        Key::Period | Key::NumPadDot => Some('.'),
        Key::Comma => Some(','),
        Key::Apostrophe => Some('\''),
        Key::Slash => Some('/'),
        _ => None,
    }
}

impl Console {
    pub fn say(&mut self, text: impl Into<String>) {
        self.log.push(text.into());
        let spare = self.log.len().saturating_sub(40);
        self.log.drain(..spare);
    }

    pub fn toggle(&mut self) {
        self.open = !self.open;
        self.line.clear();
        self.at = self.history.len();
    }

    /// One key press while open. Enter returns the line typed.
    pub fn key(&mut self, key: Key, shift: bool) -> Option<String> {
        match key {
            Key::Enter | Key::NumPadEnter => {
                let line = std::mem::take(&mut self.line).trim().to_owned();
                if line.is_empty() {
                    return None;
                }
                self.say(format!("- {line}"));
                self.history.push(line.clone());
                self.at = self.history.len();
                return Some(line);
            }
            Key::Backspace => {
                self.line.pop();
            }
            Key::Escape => self.toggle(),
            Key::Up | Key::Down => {
                self.at = if key == Key::Up {
                    self.at.saturating_sub(1)
                } else {
                    (self.at + 1).min(self.history.len())
                };
                self.line = self.history.get(self.at).cloned().unwrap_or_default();
            }
            _ => {
                if let Some(c) = character(key, shift).filter(|_| self.line.len() < 60) {
                    self.line.push(c);
                }
            }
        }
        None
    }
}

type Vector = [f64; 3];

fn dot(a: Vector, b: Vector) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: Vector, b: Vector) -> Vector {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn along(a: Vector, b: Vector, by: f64) -> Vector {
    std::array::from_fn(|k| a[k] + b[k] * by)
}

fn unit(v: Vector) -> Vector {
    let length = dot(v, v).sqrt();
    if length < 1e-12 {
        [0.0, 0.0, 1.0]
    } else {
        v.map(|x| x / length)
    }
}

/// `v` turned by `angle` about the unit `axis` (Rodrigues).
fn turned(v: Vector, axis: Vector, angle: f64) -> Vector {
    let (s, c) = angle.sin_cos();
    let side = cross(axis, v);
    let lean = dot(axis, v) * (1.0 - c);
    std::array::from_fn(|k| v[k] * c + side[k] * s + axis[k] * lean)
}

/// A camera cut loose from the ship (`noclip`). It keeps its offset from the
/// ship, so it travels with whatever the ship rides.
#[derive(Debug, Clone, Copy)]
pub struct FreeCamera {
    /// From the ship, in metres along the flight axes.
    pub offset: Vector,
    pub forward: Vector,
    up: Vector,
}

impl FreeCamera {
    pub fn new(offset: Vector, forward: Vector, up: Vector) -> Self {
        Self {
            offset,
            forward: unit(forward),
            up: unit(up),
        }
    }

    fn right(&self) -> Vector {
        unit(cross(self.up, self.forward))
    }

    /// Turn by mouse movement: radians right and radians down. Over a world,
    /// `ground_up` keeps the horizon level.
    pub fn look(&mut self, right: f64, down: f64, ground_up: Option<Vector>) {
        let up = ground_up.map_or(self.up, unit);
        self.forward = unit(turned(self.forward, up, right));
        let side = {
            let side = cross(up, self.forward);
            if dot(side, side) < 1e-9 {
                self.right()
            } else {
                unit(side)
            }
        };
        let mut down = down;
        if ground_up.is_some() {
            // Stop short of straight up and straight down.
            let pitch = dot(self.forward, up).clamp(-1.0, 1.0).asin();
            down = pitch - (pitch - down).clamp(-1.55, 1.55);
        }
        self.forward = unit(turned(self.forward, side, down));
        self.up = unit(cross(self.forward, side));
    }

    /// Move `ahead`, `right` and `up` metres.
    pub fn fly(&mut self, ahead: f64, right: f64, up: f64, ground_up: Option<Vector>) {
        let side = self.right();
        let lift = ground_up.map_or(self.up, unit);
        self.offset = along(self.offset, self.forward, ahead);
        self.offset = along(self.offset, side, right);
        self.offset = along(self.offset, lift, up);
    }

    /// The camera, for a ship at `ship` in flight units of `metres` each.
    pub fn camera(&self, ship: Vector, metres: f64) -> Camera {
        Camera {
            position: along(ship, self.offset, 1.0 / metres),
            axes: [self.right(), self.up, self.forward],
        }
    }
}

/// The ship held in `gta` mode: where it is on its world, in the world's own
/// turning axes, and the camera's height over it.
#[derive(Debug, Clone, Copy)]
pub struct GtaPose {
    /// From the world's centre, in millimetres along its axes.
    pub local: Vector,
    pub heading: Vector,
    /// Which way is the top of the screen.
    north: Vector,
    /// The camera's height over the ship, in metres.
    pub height: f64,
}

fn into_body(rows: [[f64; 3]; 3], v: Vector) -> Vector {
    std::array::from_fn(|i| dot(rows[i], v))
}

fn out_of_body(rows: [[f64; 3]; 3], v: Vector) -> Vector {
    std::array::from_fn(|j| (0..3).map(|i| rows[i][j] * v[i]).sum())
}

fn level(v: Vector, up: Vector) -> Vector {
    unit(along(v, up, -dot(v, up)))
}

impl GtaPose {
    /// `from` is the ship from the world's centre (millimetres), `forward` its
    /// nose and `ship_up` its roof; `rows` are the world's axes.
    pub fn new(from: Vector, forward: Vector, ship_up: Vector, rows: [[f64; 3]; 3]) -> Self {
        let local = into_body(rows, from);
        let up = unit(local);
        let nose = into_body(rows, forward);
        let nose = if dot(nose, up).abs() > 0.99 {
            into_body(rows, ship_up)
        } else {
            nose
        };
        let heading = level(nose, up);
        Self {
            local,
            heading,
            north: heading,
            height: 150.0,
        }
    }

    /// Drive `ahead` metres, turn `right` radians and rise `lift` metres,
    /// following the world's curve.
    pub fn drive(&mut self, ahead: f64, right: f64, lift: f64) {
        let up = unit(self.local);
        let radius = dot(self.local, self.local).sqrt();
        self.heading = level(turned(self.heading, up, right), up);
        let moved = along(self.local, self.heading, ahead * 1000.0);
        let radius = (radius + lift * 1000.0).max(1000.0);
        self.local = unit(moved).map(|v| v * radius);
        let up = unit(self.local);
        self.heading = level(self.heading, up);
        self.north = level(self.north, up);
    }

    /// The ship's position from the world's centre (millimetres) and its right,
    /// up and nose, in the flight axes.
    pub fn ship(&self, rows: [[f64; 3]; 3]) -> (Vector, [Vector; 3]) {
        let up = unit(self.local);
        let right = unit(cross(up, self.heading));
        (
            out_of_body(rows, self.local),
            [right, up, self.heading].map(|axis| out_of_body(rows, axis)),
        )
    }

    /// The camera straight above a ship at `ship` (flight units of `metres`).
    pub fn camera(&self, ship: Vector, rows: [[f64; 3]; 3], metres: f64) -> Camera {
        let up = out_of_body(rows, unit(self.local));
        let top = out_of_body(rows, self.north);
        let down = up.map(|v| -v);
        Camera {
            position: along(ship, up, self.height / metres),
            axes: [unit(cross(top, down)), top, down],
        }
    }
}

/// What the `shipview` box lists: the game's named ships, or every model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Listing {
    #[default]
    Ships,
    Models,
}

/// The `shipview` box: the game's ships (or every model) one at a time, the
/// selected hull turned by dragging with the left button.
pub struct ShipView {
    ships: ShipList,
    listing: Listing,
    /// Every model the viewer draws, for [`Listing::Models`]; filled at the
    /// first draw, when the viewer is at hand.
    all: Vec<u32>,
    selected: usize,
    skin_slot: u32,
    /// Radians about the model's up axis, then its right axis.
    pub yaw: f64,
    pub pitch: f64,
    /// How much larger than its fitted size the hull is drawn (the wheel).
    zoom: f64,
    /// Where the left button last was, while it is held.
    drag: Option<(f32, f32)>,
    /// The art the game loads models and skins from, for the line naming them.
    art: Option<crate::art_source::ArtSource>,
    /// FFED3D's replacement meshes and skins through `art`, kept as read; `R`
    /// makes a fresh set so an edited file is read again.
    models: Option<crate::ffed3d::Models>,
}

impl ShipView {
    /// Radians turned per pixel dragged.
    const DRAG: f64 = 0.012;

    pub fn new(ships: ShipList, art: Option<crate::art_source::ArtSource>) -> Self {
        let models = art
            .as_ref()
            .map(|art| crate::ffed3d::Models::from_source(art.clone()));
        Self {
            ships,
            listing: Listing::Ships,
            all: Vec::new(),
            selected: 0,
            skin_slot: 0,
            yaw: 0.6,
            pitch: 0.35,
            zoom: 1.0,
            drag: None,
            art,
            models,
        }
    }

    /// Read the model and skin files again (`R`), after an edit on disk.
    pub fn refresh(&mut self) {
        self.skin_slot = 0;
        self.models = self
            .art
            .as_ref()
            .map(|art| crate::ffed3d::Models::from_source(art.clone()));
    }

    /// The replacement meshes and skins, for drawing the selected hull.
    pub fn models(&mut self) -> Option<&mut crate::ffed3d::Models> {
        self.models.as_mut()
    }

    /// How much larger than its fitted size the hull is drawn.
    pub fn zoom(&self) -> f64 {
        self.zoom
    }

    /// Zoom by `steps` notches: the wheel, a quarter larger each notch in,
    /// bounded so the hull cannot shrink away or fill the whole screen.
    pub fn zoom_by(&mut self, steps: f64) {
        self.zoom = (self.zoom * 1.25f64.powf(steps)).clamp(0.5, 8.0);
    }

    pub fn is_empty(&self) -> bool {
        self.count() == 0
    }

    pub fn len(&self) -> usize {
        self.count()
    }

    /// How many entries the listing in use has.
    fn count(&self) -> usize {
        match self.listing {
            Listing::Ships => self.ships.len(),
            Listing::Models => self.all.len(),
        }
    }

    pub fn listing(&self) -> Listing {
        self.listing
    }

    /// Switch between the game's ships and every model, keeping the model on
    /// show when the other listing has it.
    pub fn toggle_listing(&mut self) {
        let current = self.model();
        self.listing = match self.listing {
            Listing::Ships => Listing::Models,
            Listing::Models => Listing::Ships,
        };
        self.selected = match self.listing {
            Listing::Ships => (0..self.ships.len()).find(|at| {
                self.ships
                    .at(*at)
                    .is_some_and(|(model, _)| Some(model) == current)
            }),
            Listing::Models => current.and_then(|model| self.all.iter().position(|i| *i == model)),
        }
        .unwrap_or(0);
        if self.model() != current {
            self.skin_slot = 0;
        }
    }

    /// Fill the all-models listing from the viewer, once.
    pub fn ensure_models(&mut self, scene: &crate::model_viewer::ModelViewer) {
        if self.all.is_empty() {
            self.all = scene.indices().collect();
            if let Some(art) = &self.art {
                art.model_slots(&mut self.all);
            }
            self.all.sort_unstable();
            self.all.dedup();
            if self.listing == Listing::Models {
                if let Some((first_ship, _)) = self.ships.at(0) {
                    self.selected = self.all.binary_search(&first_ship).unwrap_or(0);
                }
            }
        }
    }

    /// The selected model slot.
    pub fn model(&self) -> Option<u32> {
        match self.listing {
            Listing::Ships => self.ships.at(self.selected).map(|(model, _)| model),
            Listing::Models => self.all.get(self.selected).copied(),
        }
    }

    /// The line over the box: the hull's name or the model number, and its
    /// place in the list.
    pub fn title(&self) -> String {
        match self.listing {
            Listing::Ships => match self.ships.at(self.selected) {
                Some((_, name)) => format!(
                    "{}  {}/{}",
                    name.to_uppercase(),
                    self.selected + 1,
                    self.ships.len()
                ),
                None => "NO SHIPS".to_owned(),
            },
            Listing::Models => match self.all.get(self.selected) {
                Some(model) => {
                    let name = self
                        .ships
                        .name(*model)
                        .map(|name| format!(" {}", name.to_uppercase()))
                        .unwrap_or_default();
                    format!(
                        "MODEL {model}{name}  {}/{}",
                        self.selected + 1,
                        self.all.len()
                    )
                }
                None => "NO MODELS".to_owned(),
            },
        }
    }

    /// The model and skin the art loads for the selected hull, and from which
    /// layer: `MODEL 31 model.x [assets]  SKIN skin.png [assets]`.
    pub fn art_line(&self) -> String {
        let Some(model) = self.model() else {
            return String::new();
        };
        let Some(art) = &self.art else {
            return format!("MODEL {model}  NO ART SOURCE");
        };
        let (mesh, skin) = crate::ffed3d::model_files_with_skin(art, model, self.skin_slot);
        format!(
            "MODEL {model} {}  SKIN {}",
            mesh.as_deref().unwrap_or("original"),
            skin.as_deref().unwrap_or("none")
        )
    }

    pub fn cycle_skin(&mut self) {
        if let (Some(art), Some(model)) = (&self.art, self.model()) {
            self.skin_slot = crate::ffed3d::next_preview_skin(art, model, self.skin_slot);
        }
    }

    pub(crate) fn skin_slot(&self) -> u32 {
        self.skin_slot
    }

    /// Page Down (`step` 1) or Page Up (-1), wrapping round the list.
    pub fn step(&mut self, step: i32) {
        let count = self.count() as i32;
        if step != 0 && count > 0 {
            let previous = self.selected;
            self.selected = (self.selected as i32 + step).rem_euclid(count) as usize;
            if self.selected != previous {
                self.skin_slot = 0;
            }
        }
    }

    /// Turn by the mouse: while `left` is held, each move since the last turns
    /// the hull. A release forgets where the drag was.
    pub fn drag(&mut self, at: Option<(f32, f32)>, left: bool) {
        if !left {
            self.drag = None;
            return;
        }
        let Some(at) = at else {
            return;
        };
        if let Some(last) = self.drag {
            self.yaw += f64::from(at.0 - last.0) * Self::DRAG;
            self.pitch = (self.pitch + f64::from(at.1 - last.1) * Self::DRAG).clamp(-1.55, 1.55);
        }
        self.drag = Some(at);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AXES: [[f64; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

    fn near(a: Vector, b: Vector) {
        assert!((0..3).all(|k| (a[k] - b[k]).abs() < 1e-6), "{a:?} {b:?}");
    }

    #[test]
    fn lines_are_commands() {
        assert_eq!(parse(" noclip "), Ok(Command::NoClip));
        assert_eq!(parse("portinspect"), Ok(Command::PortInspect));
        assert_eq!(parse("portscale 3.5"), Ok(Command::PortScale(350)));
        assert!(parse("portscale NaN").is_err());
        assert_eq!(
            parse("porttexture pad-concrete"),
            Ok(Command::PortTexture("pad-concrete".to_owned()))
        );
        assert_eq!(parse("FPS 1"), Ok(Command::Fps(true)));
        assert_eq!(parse("modelviewer"), Ok(Command::ModelViewer));
        assert_eq!(parse("shipview"), Ok(Command::ModelViewer));
        assert_eq!(parse("shipviewer"), Ok(Command::ModelViewer));
        assert_eq!(parse("weather"), Ok(Command::Weather(None)));
        assert_eq!(
            parse("weather STORM"),
            Ok(Command::Weather(Some(
                crate::modern3d::WeatherOverride::Storm
            )))
        );
        assert!(parse("weather hail").is_err());
        assert_eq!(
            parse("give 1MW Pulse Laser"),
            Ok(Command::Give("1MW Pulse Laser".to_owned()))
        );
        for bad in ["fps", "give", "ship", "goto", "fly"] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn names_are_found_without_case_spaces_or_the_whole_of_them() {
        let names: Vec<String> = ["Cobra Mk I", "Cobra Mk III", "Viper", "KL760 Homing"]
            .map(str::to_owned)
            .to_vec();
        assert_eq!(find(&names, "cobra mk i"), Ok(0));
        assert_eq!(find(&names, "cobramkiii"), Ok(1));
        assert_eq!(find(&names, "vip"), Ok(2));
        assert_eq!(find(&names, "homing"), Ok(3));
        assert!(find(&names, "cobra").unwrap_err().starts_with("2 match"));
        assert!(find(&names, "asp").is_err());
        assert_eq!(name_and_quantity(&names, "viper 4"), Ok((2, 4)));
        assert_eq!(name_and_quantity(&names, "kl760"), Ok((3, 1)));
    }

    #[test]
    fn the_help_fits_the_screen() {
        for (name, what) in COMMANDS {
            assert!(name.len() + what.len() + 2 <= 62, "{name}");
        }
    }

    #[test]
    fn the_console_takes_typed_keys_and_remembers_lines() {
        let mut console = Console::default();
        console.toggle();
        for key in [Key::F, Key::P, Key::S, Key::Space, Key::Key1, Key::X] {
            console.key(key, false);
        }
        console.key(Key::Backspace, false);
        assert_eq!(console.key(Key::Enter, false), Some("fps 1".to_owned()));
        console.key(Key::Up, false);
        assert_eq!(console.line, "fps 1");
        console.key(Key::Down, false);
        assert_eq!(console.line, "");
        console.key(Key::Apostrophe, false);
        console.key(Key::Apostrophe, true);
        console.key(Key::Key2, true);
        assert_eq!(console.line, "'\"\"");
        console.key(Key::Escape, false);
        assert!(!console.open);
    }

    #[test]
    fn every_listed_record_can_be_given() {
        for (index, item) in crate::debug_start::items() {
            let mut state = Flight::default();
            assert!(
                give_equipment(&mut state, index, 1) == 1 || state.loadout.general != 0,
                "{}",
                item.name
            );
        }
    }

    #[test]
    fn the_ship_view_pages_round_and_turns_only_while_dragged() {
        let ships = ShipList::from_ships(vec![
            (14, "Eagle".to_owned()),
            (20, "Falcon".to_owned()),
            (23, "Viper".to_owned()),
        ]);
        let mut view = ShipView::new(ships, None);
        assert_eq!(view.title(), "EAGLE  1/3");
        assert_eq!(view.art_line(), "MODEL 14  NO ART SOURCE");
        assert_eq!(view.model(), Some(14));
        view.step(1);
        assert_eq!(view.model(), Some(20));
        view.step(2);
        assert_eq!(view.model(), Some(14));
        view.step(-1);
        assert_eq!(view.model(), Some(23));

        let (yaw, pitch) = (view.yaw, view.pitch);
        view.drag(Some((10.0, 10.0)), true);
        view.drag(Some((20.0, 15.0)), true);
        assert!((view.yaw - yaw - 0.12).abs() < 1e-9);
        assert!((view.pitch - pitch - 0.06).abs() < 1e-9);
        // A release ends the drag: the next press starts from rest.
        view.drag(Some((30.0, 15.0)), false);
        view.drag(Some((40.0, 15.0)), true);
        assert!((view.yaw - yaw - 0.12).abs() < 1e-9);
        // The wheel zooms by quarters, bounded both ways.
        assert_eq!(view.zoom(), 1.0);
        view.zoom_by(1.0);
        assert!((view.zoom() - 1.25).abs() < 1e-9);
        view.zoom_by(100.0);
        assert_eq!(view.zoom(), 8.0);
        view.zoom_by(-100.0);
        assert_eq!(view.zoom(), 0.5);
        assert_eq!(ShipView::new(ShipList::default(), None).title(), "NO SHIPS");
    }

    #[test]
    fn the_ship_view_cycles_configured_skins_and_resets_on_model_change() {
        let dir = tempfile::tempdir().unwrap();
        let model = dir.path().join("MODELS/23");
        std::fs::create_dir_all(&model).unwrap();
        std::fs::write(
            model.join("skins.ini"),
            "[SKINS]\nskin=skin.png\nskin2=blue.png\nskinpirate=pirate.png\n",
        )
        .unwrap();
        for name in ["skin.png", "blue.png", "pirate.png"] {
            std::fs::write(model.join(name), []).unwrap();
        }
        let ships = ShipList::from_ships(vec![(23, "Eagle".into()), (24, "Eagle II".into())]);
        let art = crate::art_source::ArtSource::Folder(dir.path().to_owned());
        let mut view = ShipView::new(ships, Some(art));
        for skin in ["blue.png", "pirate.png", "skin.png"] {
            view.cycle_skin();
            assert!(view.art_line().contains(&format!("SKIN {skin}")));
        }
        view.cycle_skin();
        view.step(1);
        view.step(-1);
        assert_eq!(view.skin_slot(), 0);
    }

    #[test]
    fn the_free_camera_looks_and_flies() {
        let mut camera = FreeCamera::new([0.0; 3], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]);
        camera.look(std::f64::consts::FRAC_PI_2, 0.0, Some([0.0, 1.0, 0.0]));
        near(camera.forward, [1.0, 0.0, 0.0]);
        camera.fly(10.0, 0.0, 5.0, Some([0.0, 1.0, 0.0]));
        near(camera.offset, [10.0, 5.0, 0.0]);
        // Looking down never tips over.
        camera.look(0.0, 10.0, Some([0.0, 1.0, 0.0]));
        assert!(camera.forward[1] < -0.99 && camera.forward[0] > 0.0);
    }

    #[test]
    fn the_driven_ship_follows_the_worlds_curve() {
        let radius = 1.0e9;
        let mut pose = GtaPose::new([0.0, radius, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0], AXES);
        pose.drive(1000.0, 0.0, 0.0);
        let (at, [right, up, forward]) = pose.ship(AXES);
        assert!((dot(at, at).sqrt() - radius).abs() < 1.0);
        assert!(at[2] > 999_000.0 && dot(up, forward).abs() < 1e-9);
        near(cross(up, forward), right);
        pose.drive(0.0, 0.0, 100.0);
        let (at, _) = pose.ship(AXES);
        assert!((dot(at, at).sqrt() - radius - 100_000.0).abs() < 1.0);
        // The camera looks down at the ship, its first heading up the screen.
        let camera = pose.camera([0.0; 3], AXES, 10.0);
        assert!(camera.axes[2][1] < -0.99 && camera.axes[1][2] > 0.99);
        assert!((camera.position[1] - 15.0).abs() < 0.01);
    }
}
