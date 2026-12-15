mod debug_cheats;

use ffe_content::fe2_intro;
use ffe_core::laser;
use ffe_core::traffic::Reply;
use ffe_rs::camera::{key_amount, ship_axes, ExternalKeys, MissileCamera, ViewMode, ViewState};
use ffe_rs::combat::{self, Combat};
use ffe_rs::console::{
    acceleration_for_digit, Click, ConsoleState, ShipSystems, ACCELERATION_NAMES,
};
use ffe_rs::death::{self, Outcome};
use ffe_rs::display::{self, DisplaySettings, Presenter};
use ffe_rs::flight::{Flight, STEP};
use ffe_rs::front_end::{self, Intro, IntroAction, IntroTimeline};
use ffe_rs::galaxy_map::GalaxyMap;
use ffe_rs::gameover::GameOver;
use ffe_rs::glass_dash::bulletin;
use ffe_rs::hud::PlayerHud;
use ffe_rs::input;
use ffe_rs::map_keys::{self, MapAction};
use ffe_rs::messages::{Channel, Event as LogEvent, Post, Source};
use ffe_rs::model_lab::ModelLab;
use ffe_rs::model_viewer::ModelViewer;
use ffe_rs::navigation::{
    distance, range_label, refusal, Kind as NavKind, Navigator, Traffic, View as NavView,
};
use ffe_rs::original_flight::{Keys as OriginalKeys, OriginalFlight};
use ffe_rs::outfitting::{self, Limits};
use ffe_rs::prefs::{
    self, Activate, Key as PrefsKey, Prefs, GRAPHIC, MAIN, MAPS, OTHERS, PORT, SOUND,
};
use ffe_rs::saves;
use ffe_rs::screen::ViewButton;
use ffe_rs::screen::{EliteIi, Flyby, Screen, Showcase, HEIGHT, WIDTH};
use ffe_rs::session::Session;
use ffe_rs::settings;
use ffe_rs::ships::ShipList;
use ffe_rs::sound::{Cue, GameAudio};
use ffe_rs::station::{self, Action as StationAction, DockState, Screen as StationScreen};
use ffe_rs::trade;
use minifb::{Key, KeyRepeat};
use minifb::{MouseButton, MouseMode};

/// The window title, shared by every reopen.
const WINDOW_TITLE: &str = "FFE-RS 0.9 - Depth-order helpers, experimental flight";

/// How long a shot's beam stays drawn: one frame of the original at about 18
/// frames a second.
const BEAM_HOLD_SECONDS: f64 = 1.0 / 18.0;
/// How long F908's hyperspace sample (`HYPE.RAW`, 94,140 samples at 22.05 kHz) plays, a little
/// under, so a replay joins the end of the last one (`enhancement-12`).
const HYPERSPACE_SAMPLE_SECONDS: f64 = 4.0;
/// F1088's set speed for a ship leaving a station's slot (`player+0x1b8`).
const STATION_LAUNCH_SET_SPEED: i32 = 0xb5d;
const LAUNCH_LIFT_HINT: &str = "Launch permission granted: moving into the lift.";
/// What the open-air launch tells the player: F1013/F1031 need thrust to climb
/// out of the starport's effect region.
const TAKEOFF_HINT: &str =
    "Lifting off: raise the set speed (W or Enter) and pitch up (Up or A) to clear the starport.";
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

/// `enhancement-12`'s marked route: each leg's system code and position.
type RouteLegs = Vec<(u32, [i32; 3])>;
type JumpCharge = ffe_rs::enhancements::hyperspace::charge::Charge<RouteLegs>;

/// The frame's F271 writes, in order. `main` only puts source-faithful game
/// events here; port-only notices stay in `message` and are never shown.
#[derive(Default)]
struct PendingLog(std::collections::VecDeque<LogEvent>);

impl PendingLog {
    fn add(&mut self, source: Source, text: impl Into<String>) {
        self.0.push_back(LogEvent::new(source, text));
    }

    /// A discrete event: posted even when it repeats the newest entry (each missile launch).
    fn add_repeating(&mut self, source: Source, text: impl Into<String>) {
        self.0.push_back(LogEvent::repeating(source, text));
    }

    fn replace(&mut self, source: Source, text: impl Into<String>) {
        self.0.push_back(LogEvent::replace(source, text));
    }

    fn clear(&mut self, source: Source) {
        self.0.push_back(LogEvent::clear(source));
    }

    fn take(&mut self) -> Option<LogEvent> {
        self.0.pop_front()
    }
}

/// Which game the boot starts: the original's new game or the development sandbox.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Boot {
    /// The DOS default: Hope in Gateway with F998's type-0 Saker Mk III
    /// (model 0x1f), 10,000 CR and a 7 t hold (EXP-019). `--start 1` keeps
    /// Ross 154's Eagle.
    NewGame(u8),
    /// The existing Sol/Mars High sandbox (`--start sol`).
    Sandbox,
}

struct Options {
    /// The `` ` `` console: `--debug` without `--no-debug-console`.
    debug_console: bool,
    /// `--debug-start`, under `--debug` only: changes to a new game.
    debug_start: Option<ffe_rs::debug_start::DebugStart>,
    /// `--ffed3d DIR`: an installed FFED3D, whose models and textures the Modern
    /// engine draws with. Default: the `ffed3d` folder in the root, when present.
    ffed3d: Option<PathBuf>,
    root: PathBuf,
    /// The original game files the content is built from at startup
    /// (`--game`, else the launcher's `saves/launcher.cfg` choice, else
    /// `<root>/game`).
    game: PathBuf,
    smoke_frames: Option<usize>,
    /// Directory for a scripted undock capture (starts the launch sequence and
    /// saves every tenth frame, then exits).
    capture: Option<PathBuf>,
    /// Directory for a scripted planet approach: the ship is placed a few radii
    /// out from the nearest planet, the autopilot is engaged, and frames are
    /// saved through the approach.
    capture_planet: Option<PathBuf>,
    /// Directory for a scripted NPC traffic frame: the ship is put in flight
    /// beside a spawned pirate, labels and the target readout are on, and a
    /// shield hit and a kill are applied and saved.
    capture_traffic: Option<PathBuf>,
    /// Directory for the scripted default-start flow: Escape (pause), Escape
    /// (pages), Escape (back), P (resume), F4 (services), F1 (back) and L with
    /// the set speed held (takeoff to free flight), saving every tenth frame.
    capture_start: Option<PathBuf>,
    /// The boot: the original new game (default) or `--start sol`'s sandbox.
    boot: Boot,
    /// `--skip-intro`: the logo/intro screens are not shown. The front end is
    /// modelled in `ffe_rs::front_end`; its drawing is not wired into the boot
    /// yet, so the new game currently starts directly.
    skip_intro: bool,
    /// `--intro elite-ii`: the Frontier: Elite II intro in place of this game's.
    intro_elite_ii: bool,
    /// `--elite-ii DIR`: the player's Elite II, for that intro.
    elite_ii: PathBuf,
    /// `--accurate-earth on|off` (on by default): Sol's Earth with the real land
    /// masses and its starports in their real cities.
    accurate_earth: bool,
    /// `--videos DIR`: the folder of the CD videos. Without it the game folder's
    /// own `DATA` folder is used when it has any.
    videos: Option<PathBuf>,
    /// Directory for one frame of every preference page plus a flight frame
    /// showing the selected space colour; exits without opening a window.
    capture_prefs: Option<PathBuf>,
    /// Directory for the intro's sample frames at fixed `GameTics`; exits without
    /// opening a window.
    capture_intro: Option<PathBuf>,
    /// Directory for the presentation evidence: one game frame and the Display
    /// Options page scaled with the real presenter maths at 2x, 3x, square
    /// pixels and a simulated 1920x1080 full-screen fit. No window is opened.
    capture_display: Option<PathBuf>,
    /// Directory for the F917 tombstone screen: starts the game-over state with
    /// the new game's commander/date and saves frames through the spin.
    capture_gameover: Option<PathBuf>,
    /// `--dev` or `FFE_DEV=1`: enables the developer-only Ctrl-chord model
    /// viewer/lab, screenshot and the prototype-flight toggle. Never set by the
    /// player launch path.
    dev: bool,
    /// A native save to load instead of starting a new game.
    load: Option<PathBuf>,
    /// Directory for the save -> unload -> load -> resume evidence.
    capture_save: Option<PathBuf>,
    /// `--record FILE`: write every frame's input; `--replay FILE`: play such a file back.
    record: Option<PathBuf>,
    replay: Option<PathBuf>,
    /// `--replay-exit`: close the window when the recording ends.
    replay_exit: bool,
    /// `--prepare-music`: render `<root>/music.bin` from the game's music (when it is missing) and
    /// exit, without opening a window. A host launcher runs it once before the first start.
    prepare_music: bool,
    /// `--living-dump`: print the living galaxy's roster and recent events to
    /// stderr on every system entry (the debug inspector's file form).
    living_dump: bool,
}

fn options() -> Result<Options, String> {
    let mut root = None;
    let mut smoke_frames = None;
    let mut capture = None;
    let mut capture_planet = None;
    let mut capture_traffic = None;
    let mut capture_start = None;
    let mut boot = Boot::NewGame(ffe_rs::navigation::DEFAULT_START_TYPE);
    let mut boot_given = false;
    let mut skip_intro = false;
    let mut intro: Option<String> = None;
    let mut elite_ii: Option<PathBuf> = None;
    let mut accurate_earth = true;
    let mut videos: Option<PathBuf> = None;
    let mut ffed3d: Option<PathBuf> = None;
    let mut capture_prefs = None;
    let mut capture_intro = None;
    let mut capture_display = None;
    let mut capture_gameover = None;
    let mut dev = std::env::var_os("FFE_DEV").is_some_and(|value| value == "1");
    let mut load = None;
    let mut capture_save = None;
    let mut record = None;
    let mut replay = None;
    let mut replay_exit = false;
    let mut prepare_music = false;
    let mut living_dump = false;
    let mut debug_mode = false;
    let mut debug_console = true;
    let mut debug_start = None;
    let mut game: Option<PathBuf> = None;
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--game" && game.is_none() {
            game = Some(PathBuf::from(
                args.next().ok_or("--game requires a directory")?,
            ));
        } else if arg == "--ffed3d" && ffed3d.is_none() {
            ffed3d = Some(PathBuf::from(
                args.next().ok_or("--ffed3d requires a directory")?,
            ));
        } else if arg == "--root" && root.is_none() {
            root = Some(PathBuf::from(
                args.next().ok_or("--root requires a directory")?,
            ));
        } else if arg == "--start" && !boot_given {
            let value = args
                .next()
                .ok_or("--start requires 0..5 or sol")?
                .to_string_lossy()
                .to_ascii_lowercase();
            boot_given = true;
            boot = if value == "sol" {
                Boot::Sandbox
            } else {
                let start_type = value
                    .parse::<u8>()
                    .map_err(|_| "start type must be 0..5 or sol")?;
                if start_type > 5 {
                    return Err("start type must be 0..5 or sol".to_owned());
                }
                if (2..=3).contains(&start_type) {
                    eprintln!(
                        "Start type {start_type} is the JJFFE mapping (F998) and is not \
                         verified against the executed original."
                    );
                }
                Boot::NewGame(start_type)
            };
        } else if arg == "--videos" && videos.is_none() {
            videos = Some(PathBuf::from(
                args.next().ok_or("--videos requires a directory")?,
            ));
        } else if arg == "--skip-intro" && !skip_intro {
            skip_intro = true;
        } else if arg == "--intro" && intro.is_none() {
            let value = args.next().ok_or("--intro requires a choice")?;
            let value = value.to_string_lossy().to_ascii_lowercase();
            if !["first-encounters", "elite-ii", "none"].contains(&value.as_str()) {
                return Err("intro must be first-encounters, elite-ii or none".to_owned());
            }
            intro = Some(value);
        } else if arg == "--elite-ii" && elite_ii.is_none() {
            elite_ii = Some(PathBuf::from(
                args.next().ok_or("--elite-ii requires a directory")?,
            ));
        } else if arg == "--accurate-earth" {
            let value = args.next().ok_or("--accurate-earth requires on or off")?;
            accurate_earth = match value.to_string_lossy().to_ascii_lowercase().as_str() {
                "on" => true,
                "off" => false,
                _ => return Err("--accurate-earth must be on or off".to_owned()),
            };
        } else if arg == "--debug" {
            debug_mode = true;
        } else if arg == "--no-debug-console" {
            debug_console = false;
        } else if arg == "--debug-start" && debug_start.is_none() {
            let value = args.next().ok_or("--debug-start requires settings")?;
            debug_start = Some(ffe_rs::debug_start::DebugStart::parse(
                &value.to_string_lossy(),
            )?);
        } else if arg == "--dev" && !dev {
            dev = true;
        } else if arg == "--capture" && capture.is_none() {
            capture = Some(PathBuf::from(
                args.next().ok_or("--capture requires a directory")?,
            ));
        } else if arg == "--capture-planet" && capture_planet.is_none() {
            capture_planet = Some(PathBuf::from(
                args.next().ok_or("--capture-planet requires a directory")?,
            ));
        } else if arg == "--capture-traffic" && capture_traffic.is_none() {
            capture_traffic = Some(PathBuf::from(
                args.next()
                    .ok_or("--capture-traffic requires a directory")?,
            ));
        } else if arg == "--capture-start" && capture_start.is_none() {
            capture_start = Some(PathBuf::from(
                args.next().ok_or("--capture-start requires a directory")?,
            ));
        } else if arg == "--capture-prefs" && capture_prefs.is_none() {
            capture_prefs = Some(PathBuf::from(
                args.next().ok_or("--capture-prefs requires a directory")?,
            ));
        } else if arg == "--capture-intro" && capture_intro.is_none() {
            capture_intro = Some(PathBuf::from(
                args.next().ok_or("--capture-intro requires a directory")?,
            ));
        } else if arg == "--capture-display" && capture_display.is_none() {
            capture_display = Some(PathBuf::from(
                args.next()
                    .ok_or("--capture-display requires a directory")?,
            ));
        } else if arg == "--capture-gameover" && capture_gameover.is_none() {
            capture_gameover = Some(PathBuf::from(
                args.next()
                    .ok_or("--capture-gameover requires a directory")?,
            ));
        } else if arg == "--load" && load.is_none() {
            load = Some(PathBuf::from(
                args.next().ok_or("--load requires a save file")?,
            ));
        } else if arg == "--record" && record.is_none() {
            record = Some(PathBuf::from(
                args.next().ok_or("--record requires a file")?,
            ));
        } else if arg == "--replay" && replay.is_none() {
            replay = Some(PathBuf::from(
                args.next().ok_or("--replay requires a recorded file")?,
            ));
        } else if arg == "--replay-exit" {
            replay_exit = true;
        } else if arg == "--capture-save" && capture_save.is_none() {
            capture_save = Some(PathBuf::from(
                args.next().ok_or("--capture-save requires a directory")?,
            ));
        } else if arg == "--living-dump" && !living_dump {
            living_dump = true;
        } else if arg == "--prepare-music" && !prepare_music {
            prepare_music = true;
        } else if arg == "--smoke-frames" && smoke_frames.is_none() {
            let frames = args
                .next()
                .ok_or("--smoke-frames requires 1..300")?
                .to_string_lossy()
                .parse::<usize>()
                .map_err(|_| "invalid smoke frame count")?;
            if !(1..=300).contains(&frames) {
                return Err("smoke frames must be in 1..300".to_owned());
            }
            smoke_frames = Some(frames);
        } else {
            return Err(format!(
                "Unknown argument {}. {}",
                arg.to_string_lossy(),
                ffe_rs::cli::USAGE
            ));
        }
    }
    if matches!(boot, Boot::Sandbox) && !dev {
        return Err(
            "The Sol sandbox requires --dev; normal play starts a source commander.".to_owned(),
        );
    }
    let root = match root {
        Some(root) => root,
        // Beside the executable, else the nearest of up to four parent folders
        // with a `game` folder (so
        // target\release\ffers.exe finds the checkout).
        None => {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let beside = exe.parent().ok_or("executable has no parent")?.to_owned();
            beside
                .ancestors()
                .take(5)
                .find(|dir| {
                    dir.join(ffe_tools::BIN_FILE).is_file()
                        || ffe_tools::EXECUTABLE_NAMES
                            .iter()
                            .any(|name| dir.join("game").join(name).is_file())
                })
                .map_or(beside.clone(), Path::to_path_buf)
        }
    };
    // A `game.bin` beside the checkout is the packed game; a `game` folder wins.
    let game = game.unwrap_or_else(|| {
        let bin = root.join(ffe_tools::BIN_FILE);
        if bin.is_file() && !root.join("game").is_dir() {
            bin
        } else {
            root.join("game")
        }
    });
    let elite_ii = elite_ii.unwrap_or_else(|| root.join("elite2"));
    let intro = intro.unwrap_or_default();
    let ffed3d = ffed3d.or_else(|| Some(root.join("ffed3d")).filter(|dir| dir.is_dir()));
    Ok(Options {
        ffed3d,
        root: root
            .canonicalize()
            .map_err(|e| format!("Cannot resolve root: {e}"))?,
        game,
        smoke_frames,
        capture,
        capture_planet,
        capture_traffic,
        capture_start,
        boot,
        skip_intro: skip_intro || intro == "none",
        intro_elite_ii: intro == "elite-ii",
        elite_ii,
        accurate_earth,
        videos,
        capture_prefs,
        capture_intro,
        capture_display,
        capture_gameover,
        dev,
        load,
        capture_save,
        record,
        replay,
        replay_exit,
        prepare_music,
        living_dump,
        debug_console: debug_mode && debug_console,
        // Saved settings do nothing unless the game is in debug mode.
        debug_start: debug_start.filter(|_| debug_mode),
    })
}

/// Build the content from the original game files in memory (the same
/// fingerprint checks and conversion as `ffe-tools build-data`, about a
/// quarter of a second). There is no separate cache file to keep in step.
fn load_content(game: &Path) -> Result<ffe_content::VerifiedCache, String> {
    if game.is_dir()
        && !ffe_tools::EXECUTABLE_NAMES
            .iter()
            .any(|name| game.join(name).is_file())
    {
        return Err(format!(
            "The Frontier: First Encounters game files were not found in {}.\n\
             Put the game files in a `game` folder beside the checkout (play.bat), or start \
             the game with --game <folder containing FIRSTENC.EXE, or a game.bin>.",
            game.display()
        ));
    }
    let bytes = ffe_tools::cache::build_bytes(game).map_err(|error| {
        format!(
            "The game files in {} could not be read: {error}",
            game.display()
        )
    })?;
    ffe_content::read(&bytes)
}

/// Build one native save from the live state. `nav` is `None` in the prototype
/// loop. Validation happens in [`saves::save_atomic`]/[`saves::save_numbered`].
fn build_save(
    commander: &saves::Commander,
    state: &Flight,
    nav: Option<&Navigator>,
    original_flight: bool,
    acceleration: usize,
) -> saves::SaveGame {
    let mut save = saves::SaveGame::new(commander.clone(), state.clone(), None);
    save.navigation = nav.map(Navigator::save_state);
    save.original_flight = original_flight;
    save.acceleration = acceleration;
    save
}

/// A DOS commander file (F170's body, read by `saves::legacy_import`, which
/// never writes it) as a native game: a new game moved to the commander's
/// system (`+0x10a`, docked at its first place), with the name, cash
/// (`DATA_008888`, tenths), the 33 cargo words from `+0x134` (fuel and chaff
/// among them), the game clock, the shared pair, and the player object's
/// model, general equipment (`+0xc8`), drive (`+0xd0`), missile pylons
/// (`+0xd6`) and shield generators (`+0xe2`). Missions, the legal record and
/// the rest of the file are not decoded (recorded).
fn import_dos_save(
    cache: &ffe_content::VerifiedCache,
    bytes: &[u8],
) -> Result<saves::SaveGame, String> {
    let legacy = saves::legacy_import(bytes)?;
    let player = &legacy.player;
    let word = |at: usize| -> u32 {
        player
            .raw
            .get(at..at + 4)
            .and_then(|b| b.try_into().ok())
            .map_or(0, u32::from_le_bytes)
    };
    let mut nav = Navigator::new_game(cache, ffe_rs::navigation::DEFAULT_START_TYPE)?;
    if player.clock_days != 0 {
        nav.clock = f64::from(player.clock_days) * 86_400.0
            + f64::from(player.clock_tics) / 4_294_967_296.0 * 86_400.0;
    }
    nav.relocate_docked(cache, word(DOS_SYSTEM))?;
    nav.random = ffe_core::npc::Random::new(player.random_a, player.random_b);
    let (mut state, _) = ffe_rs::boot::new_commander(cache, &nav)?;
    state.credits = player.credits;
    for (index, slot) in state.hold.iter_mut().enumerate().take(DOS_CARGO_WORDS) {
        let at = DOS_CARGO + 2 * index;
        *slot = player
            .raw
            .get(at..at + 2)
            .map_or(0, |b| u16::from_le_bytes([b[0], b[1]]));
    }
    let object = usize::try_from(player.player_object)
        .ok()
        .and_then(|index| index.checked_mul(0x152))
        .map(|at| 0x74 + at)
        .and_then(|at| legacy.objects.get(at..at + 0x152));
    if let Some(object) = object {
        let model = player.ship_model;
        if model != state.ship && ffe_rs::boot::ship_stats(cache, model).is_ok() {
            state.ship = model;
            if let Some(start) = nav.new_game.as_mut() {
                start.bought = true;
            }
            state.hull = [0, 0];
            state.shields = [0, 0];
        }
        let drive = object[0xd0];
        state.loadout.general =
            u32::from_le_bytes([object[0xc8], object[0xc9], object[0xca], object[0xcb]]);
        state.loadout.drive = drive;
        state.install_hull_combat(drive);
        for (slot, code) in state.loadout.missiles.iter_mut().zip(&object[0xd6..]) {
            *slot = *code;
        }
        for (slot, code) in state.combat.missiles.iter_mut().zip(&object[0xd6..]) {
            *slot = *code;
        }
        state.loadout.shield_generators = object[0xe2];
    }
    let commander = saves::Commander {
        name: player.name.clone(),
        ..saves::Commander::default()
    };
    Ok(build_save(&commander, &state, Some(&nav), true, 0))
}

/// enhancement-21: the living galaxy's sidecar beside a save just written, when
/// the galaxy is running and its NPCs persist (`ffe_rs::enhancements::living_galaxy::sidecar`).
fn living_saved(
    living: Option<&ffe_rs::enhancements::living_galaxy::bridge::Living>,
    features: settings::Enhancements,
    path: &Path,
    nav: Option<&Navigator>,
) {
    let settings = ffe_rs::enhancements::living_galaxy::Settings::from_switches(features);
    if let (Some(living), Some(nav), true, true) =
        (living, nav, settings.enabled, settings.persistent)
    {
        if let Err(error) =
            ffe_rs::enhancements::living_galaxy::sidecar::write(path, &living.director, nav.clock)
        {
            eprintln!("living galaxy: {error}");
        }
    }
}

/// `DATA_008885` (`+0x10a`): the current system code in the DOS player block.
const DOS_SYSTEM: usize = 0x10a;
/// `DATA_008896` (`+0x134`): the cargo words, 33 of them up to the chaff.
const DOS_CARGO: usize = 0x134;
const DOS_CARGO_WORDS: usize = 33;

/// The persisted view of the live preference pages. The remap table is not
/// edited by this build, so it is carried through unchanged.
/// The Military Cameras' general-equipment bit (`ship+0xc8 & 4`, F1122's
/// camera test; equipment record "Military Cameras", code 0x12).
const MILITARY_CAMERAS: u32 = 1 << 2;
/// The general-equipment bits `(code ^ 0x10) & 0x1f` of the Cargo Bay Life
/// Support (F1034), the Radar Mapper (F1099/F942), the Hyperspace Cloud
/// Analyser (F1099) and the Energy Bomb (F937).
const LIFE_SUPPORT_BIT: u32 = 1 << 17;
const RADAR_MAPPER_BIT: u32 = 1 << 22;
const CLOUD_ANALYSER_BIT: u32 = 1 << 24;
const ENERGY_BOMB_BIT: u32 = 1 << 26;
/// How close the ship must be to a military base to photograph it.
const PHOTO_RANGE: f64 = 10.0e6;
/// F1014's altitude test (`player+0xdc <= 0x1312d00`, 20 km).
const ATMOSPHERE_ALTITUDE: i32 = 0x0131_2d00;
/// F1014's wind test on the parent's `+0xe0` word (`cmp ...,0x116; jnl`).
const WIND_TEMPERATURE: i16 = 0x116;

/// How close the ship must stand to a machine for F247 to load from it.
const MINING_REACH: f64 = 1.0e6;

/// F1122: `d` pressed while landed. Beside a machine of this system F247
/// loads its hopper (or takes the empty machine aboard); otherwise, with a
/// machine in the hold, F246 deploys it and reports the assessment.
fn mining_action(
    nav: &mut Navigator,
    cache: &ffe_content::VerifiedCache,
    state: &mut Flight,
    player: [i64; 3],
) -> Vec<String> {
    use ffe_core::mining;
    let hold = trade::hold_of(state, trade::capacity(nav, cache, state));
    let free = u16::try_from((hold.capacity - hold.used).max(0)).unwrap_or(u16::MAX);
    let near = state.mining.iter().position(|machine| {
        nav.machine_position(machine)
            .is_some_and(|at| distance(at, player) <= MINING_REACH)
    });
    if let Some(index) = near {
        let commodity_name = |commodity: usize| {
            nav.market_tables()
                .and_then(|tables| tables.name(commodity).map(str::to_owned))
                .unwrap_or_else(|| format!("goods {commodity}"))
        };
        let mut lines = Vec::new();
        let mut free = free;
        // F247's Vaccine branch: with the Thargoid machine (model 0x6f) and a
        // breached bunker (an object of model 0x69 whose `+0x118` type is
        // below 8, signed) anywhere in the system, up to five tonnes of
        // Hypermycoid Vaccine (cargo 0x23) go aboard (0xa20f), before the
        // hopper's own load.
        if state.mining[index].code == mining::VACCINE_CODE {
            let breached = nav.ships.iter().any(|ship| {
                ship.alive()
                    && ship.model == mining::BREACHED_BUNKER_MODEL
                    && (ship.ai_type as i8) < 8
            });
            if breached && free > 0 {
                let tonnes = free.min(mining::VACCINE_LOAD);
                let commodity = mining::VACCINE_CARGO;
                if state.hold.len() <= commodity {
                    state.hold.resize(commodity + 1, 0);
                }
                state.hold[commodity] = state.hold[commodity].saturating_add(tonnes);
                free -= tonnes;
                lines.push(format!(
                    "Loading {tonnes}t of {}",
                    commodity_name(commodity)
                ));
            }
        }
        lines.extend(match mining::load(&mut state.mining[index], free) {
            mining::Load::Cargo {
                commodity,
                tonnes,
                full,
            } => {
                if state.hold.len() <= commodity {
                    state.hold.resize(commodity + 1, 0);
                }
                state.hold[commodity] = state.hold[commodity].saturating_add(tonnes);
                let name = commodity_name(commodity);
                let mut line = format!("Loading {tonnes}t of {name}");
                if full {
                    line.push_str(". Hopper not empty - Cargo Bay Full.");
                }
                vec![line]
            }
            mining::Load::Machine => {
                let machine = state.mining.remove(index);
                state.loadout.add_mining(machine.code);
                vec![mining::string(0xa20d).to_owned()]
            }
            mining::Load::NoRoom if !lines.is_empty() => Vec::new(),
            mining::Load::NoRoom => vec!["Your cargo hold is full.".to_owned()],
        });
        return lines;
    }
    let Some(planet) = nav.landed_planet() else {
        return vec!["There is nowhere here to mine.".to_owned()];
    };
    if state.loadout.mining_count() == 0 {
        return vec!["No mining machine in the cargo bay.".to_owned()];
    }
    let Some(code) = state.loadout.remove_mining() else {
        return Vec::new();
    };
    let body = &nav.bodies[planet];
    let tech = u32::from(nav.tech_level(cache).unwrap_or(0));
    // F246's coin is one F1530 bit from the shared pair (PAR-17).
    let coin = nav.random.advance() & 1 != 0;
    let assessment = mining::assess(
        body.temperature,
        body.model,
        body.size_word,
        tech,
        coin,
        |limit| nav.random.bounded(limit),
    );
    let machine = mining::Machine {
        code,
        system: nav.current_system_code(),
        system_name: nav.system_name().to_owned(),
        planet: body.name.clone(),
        offset: nav.planet_offset(planet, player).unwrap_or([0; 3]),
        hopper: 0,
        reserve: assessment.reserve,
        find: assessment.find,
        day: nav.day(),
    };
    let celsius = i32::from(body.temperature) - 0x111;
    state.mining.push(machine);
    vec![
        mining::string(0xa20c).to_owned(),
        format!(
            "MB4 Mining Assessment: Surface (at {celsius}^C) is {}.",
            mining::string(assessment.message)
        ),
    ]
}

fn config_from_prefs(prefs: &Prefs, previous: &settings::Config) -> settings::Config {
    settings::Config {
        modern: prefs.modern,
        custom: prefs.custom,
        // The launcher's Custom bindings; the game never edits them.
        custom_controls: previous.custom_controls.clone(),
        display: prefs.display,
        // The launcher's start-in-full-screen choice; the in-game toggle is
        // session-only and never written back.
        fullscreen: previous.fullscreen,
        mouse_steer: prefs.mouse_steer,
        space_colour: prefs.space_colour,
        shape_detail: prefs.shape_detail,
        others: prefs.others,
        maps: prefs.maps,
        sound: prefs.sound,
        songs: prefs.songs,
        station_approach: prefs.station_approach,
        starport_approach: prefs.starport_approach,
        font: previous.font.clone(),
        remap: previous.remap.clone(),
    }
}

/// Apply a loaded save to the running game. The caller supplies the cache so the
/// navigator's bodies can be regenerated; the ship model and the original-flight
/// flag decide whether the original model resumes.
#[allow(clippy::too_many_arguments)]
fn apply_save(
    cache: &ffe_content::VerifiedCache,
    _scene: Option<&ModelViewer>,
    loaded: saves::SaveGame,
    state: &mut Flight,
    nav: &mut Option<Navigator>,
    original: &mut Option<OriginalFlight>,
    dock: &mut DockState,
    acceleration: &mut usize,
    commander: &mut saves::Commander,
    message: &mut String,
) -> Result<(), String> {
    ffe_rs::boot::validate_save(cache, &loaded)?;
    let new_nav = match &loaded.navigation {
        Some(navigation) => Some(Navigator::from_save(cache, navigation)?),
        None => None,
    };
    *state = loaded.state;
    *nav = new_nav;
    // A save from before the crew and registration words gets the start's seed and
    // registration and its hull's crew requirement.
    ffe_rs::ship_identity::ensure(
        state,
        cache,
        nav.as_ref()
            .and_then(|nav| nav.new_game.map(|game| game.start_type)),
    );
    *commander = loaded.commander;
    *acceleration = loaded.acceleration;
    *original = Some(ffe_rs::boot::resume_model(
        cache,
        state,
        nav.as_ref().ok_or("Source save has no navigator.")?,
        *acceleration,
    )?);
    *dock = DockState::default();
    if state.mode == ffe_rs::flight::Mode::Docked
        && nav.as_ref().is_some_and(|nav| nav.docked.is_some())
    {
        dock.open(StationScreen::Services);
    }
    *message = format!("Loaded commander {}.", commander.name);
    Ok(())
}

fn source_flight_model(
    cache: &ffe_content::VerifiedCache,
    scene: Option<&ModelViewer>,
    state: &Flight,
    acceleration: usize,
    developer: bool,
) -> Result<OriginalFlight, String> {
    let stats = if developer {
        scene.and_then(|scene| scene.ship_stats(state.ship))
    } else {
        Some(ffe_rs::boot::ship_stats(cache, state.ship)?)
    };
    Ok(OriginalFlight::from_flight(state, stats.as_ref()).with_time_acceleration(acceleration))
}

fn reset_transition_input(
    held_controls: &mut input::HeldControls,
    keys_down: &[Key],
    held_since: &mut HashMap<Key, Instant>,
    mouse_accumulator: &mut input::MouseAccumulator,
    mouse_point: &mut Option<(i32, i32)>,
    mouse_was_down: &mut bool,
    right_was_down: &mut bool,
) {
    held_controls.disarm(keys_down);
    held_since.clear();
    mouse_accumulator.reset();
    *mouse_point = None;
    *mouse_was_down = false;
    *right_was_down = false;
}

/// The RIP screen's restart edge (port extension, owner request): a fresh key
/// press or a fresh left-click ends F917's loop immediately. A button already
/// held when the screen appeared is not a click, and a held key is not a fresh
/// press, so the frame that opens the screen cannot trip the shortcut itself.
fn game_over_restart_edge(any_key_pressed: bool, mouse_down: bool, mouse_was_down: bool) -> bool {
    any_key_pressed || (mouse_down && !mouse_was_down)
}

/// Whether F917's end draws the intro or goes straight into the new-game reset.
/// `--skip-intro`, the scripted captures and the RIP restart shortcut all take
/// `IntroExit::Start` directly; everything else keeps the source's return to
/// the front end.
fn game_over_shows_intro(restart: bool, skip_intro: bool, scripts: bool) -> bool {
    !restart && !skip_intro && !scripts
}

fn write_shot(dir: &Path, name: &str, screen: &Screen) {
    let mut out = format!("P6\n{WIDTH} {HEIGHT}\n255\n").into_bytes();
    for pixel in &screen.pixels {
        out.extend([(pixel >> 16) as u8, (pixel >> 8) as u8, *pixel as u8]);
    }
    let _ = fs::write(dir.join(name), out);
}

/// Developer screenshot (`--dev` Ctrl+F11): the presented 640x480 frame as a
/// binary PPM under `shots/`. The player build has no screenshot key; the
/// scripted `--capture*` modes remain the reproducible capture path.
fn save_screenshot(root: &Path, screen: &Screen) -> Result<String, String> {
    let dir = root.join("shots");
    fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    let mut number = 1;
    while dir.join(format!("shot-{number:04}.ppm")).exists() {
        number += 1;
    }
    let name = format!("shot-{number:04}.ppm");
    let mut out = format!("P6\n{WIDTH} {HEIGHT}\n255\n").into_bytes();
    for pixel in &screen.pixels {
        out.extend([(pixel >> 16) as u8, (pixel >> 8) as u8, *pixel as u8]);
    }
    fs::write(dir.join(&name), out).map_err(|error| error.to_string())?;
    Ok(format!("shots/{name}"))
}

/// Write an RGB PNG from packed 0x00RRGGBB pixels.
fn write_png(path: &Path, pixels: &[u32], width: usize, height: usize) -> Result<(), String> {
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, width as u32, height as u32);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder
            .write_header()
            .map_err(|error| format!("{}: {error}", path.display()))?;
        let mut rgb = Vec::with_capacity(width * height * 3);
        for pixel in pixels.iter().take(width * height) {
            rgb.extend([(pixel >> 16) as u8, (pixel >> 8) as u8, *pixel as u8]);
        }
        writer
            .write_image_data(&rgb)
            .map_err(|error| format!("{}: {error}", path.display()))?;
    }
    fs::write(path, bytes).map_err(|error| format!("{}: {error}", path.display()))
}

/// The screen's last frame through Modern graphics at 1920x1200 (16:10, so the
/// window-filling picture keeps the logical frame's proportions): the upscaled frame and,
/// when the flight view set faces aside, the GPU 3-D view.
fn write_modern_png(
    path: &Path,
    screen: &Screen,
    gpu: &mut ffe_rs::modern3d::Gpu3d,
) -> Result<(), String> {
    let (width, height) = (1920, 1200);
    let settings = DisplaySettings {
        graphics: ffe_rs::modern::Graphics::Modern,
        ..DisplaySettings::default()
    };
    let rect = settings.rect((width, height));
    let mut target = vec![0; width * height];
    let mut modern = ffe_rs::modern::ModernRenderer::new();
    modern.render(screen.logical_pixels(), &mut target, width, rect);
    if let Some(world) = screen.world() {
        if std::env::var_os("FFE_DEBUG_BODIES").is_some() {
            eprintln!("BODYDEBUG primary star {:?}", world.star);
            for (_, shell) in &world.atmospheres {
                let distance = shell
                    .centre
                    .iter()
                    .map(|c| f64::from(*c).powi(2))
                    .sum::<f64>()
                    .sqrt();
                eprintln!(
                    "BODYDEBUG atmosphere model {} eye {:.0} radius {} outer {}",
                    shell.model, distance, shell.radius, shell.outer
                );
            }
            let mut children: Vec<_> = world
                .facility_parts
                .values()
                .flat_map(|parts| parts.children.iter().map(|child| child.model))
                .collect();
            children.sort_unstable();
            children.dedup();
            eprintln!("BODYDEBUG facility child models {children:?}");
            for (i, solids) in world.batches.iter().enumerate() {
                let shell = world
                    .atmospheres
                    .iter()
                    .find(|(o, _)| *o == i)
                    .map(|(_, s)| s.model);
                let rgb: Vec<_> = solids.iter().take(3).map(|s| s.rgb).collect();
                eprintln!(
                    "BODYDEBUG batch {i} faces {} body {} shell {:?} rgb {:?} sprite {}",
                    solids.len(),
                    world.bodies.contains(&i),
                    shell,
                    rgb,
                    solids.iter().filter(|s| s.sprite.is_some()).count()
                );
            }
        }
        gpu.render(screen.logical_pixels(), world, &mut target, width, rect)?;
    }
    modern.finish(&mut target, width, rect);
    write_png(path, &target, width, height)
}

/// The flight frame through Modern graphics' GPU 3-D view (`modern3d`) at 1920x1200, with the
/// models set aside; skipped with a note on a machine without a GPU.
fn write_modern_3d_capture(
    dir: &Path,
    screen: &mut Screen,
    state: &Flight,
    scene: Option<&ModelViewer>,
) -> Result<(), String> {
    let mut gpu = ffe_rs::modern3d::Gpu3d::new();
    if !gpu.available() {
        eprintln!("Modern 3-D capture skipped: {}", gpu.describe());
        return Ok(());
    }
    screen.capture = true;
    screen.draw(state, ViewState::default(), scene, true, "");
    screen.capture = false;
    let world = screen
        .world()
        .cloned()
        .ok_or("The flight view set nothing aside for the 3-D view")?;
    let (width, height) = (1920, 1200);
    let settings = DisplaySettings {
        graphics: ffe_rs::modern::Graphics::Modern,
        ..DisplaySettings::default()
    };
    let rect = settings.rect((width, height));
    let mut target = vec![0; width * height];
    ffe_rs::modern::ModernRenderer::new().render(screen.logical_pixels(), &mut target, width, rect);
    gpu.render(screen.logical_pixels(), &world, &mut target, width, rect)?;
    // The cost of a frame, after the first (which opens the pipelines and uploads textures).
    let start = std::time::Instant::now();
    for _ in 0..10 {
        gpu.render(screen.logical_pixels(), &world, &mut target, width, rect)?;
    }
    eprintln!(
        "Modern 3-D capture on {}: {} objects, {} faces, {:.1} ms a frame",
        gpu.describe(),
        world.batches.len(),
        world.batches.iter().map(Vec::len).sum::<usize>(),
        start.elapsed().as_secs_f64() * 100.0
    );
    write_png(&dir.join("display-modern-3d.png"), &target, width, height)
}

/// The presentation evidence: the same 320x200 frame through the real display
/// scaler at the supported sizes. `display.cfg` and the window's live size do
/// not affect these images, and no capture (`--capture*`) is touched.
fn write_display_capture(dir: &Path, cache: &ffe_content::VerifiedCache) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|error| format!("Cannot create {}: {error}", dir.display()))?;
    let mut screen = Screen::new(cache)?;
    let scene = ModelViewer::new(cache).ok();
    let state = Flight::free_flight();
    screen.sky = prefs::space_colour_rgb(4);
    screen.draw(
        &state,
        ViewState::default(),
        scene.as_ref(),
        true,
        "DISPLAY EVIDENCE: THE 320x200 FRAME IS UNCHANGED",
    );
    let logical = screen.logical_pixels().to_vec();
    write_modern_3d_capture(dir, &mut screen, &state, scene.as_ref())?;
    let default = DisplaySettings::default();
    let mut target = Vec::new();
    for (name, width, height, settings) in [
        ("display-default-4x.png", 1280, 960, default),
        (
            "display-2x.png",
            640,
            480,
            DisplaySettings {
                scale: 2,
                ..default
            },
        ),
        (
            "display-3x.png",
            960,
            720,
            DisplaySettings {
                scale: 3,
                ..default
            },
        ),
        ("display-fullscreen-1080p.png", 1920, 1080, default),
        (
            "display-square-3x.png",
            960,
            600,
            DisplaySettings {
                scale: 3,
                aspect: ffe_rs::display::PixelAspect::Wide,
                ..default
            },
        ),
        (
            "display-linear-fit.png",
            1000,
            600,
            DisplaySettings {
                fit: ffe_rs::display::FitMode::FillWindow,
                filter: ffe_rs::display::Filter::Linear,
                ..default
            },
        ),
    ] {
        display::compose(&logical, &settings, width, height, &mut target);
        write_png(&dir.join(name), &target, width, height)?;
    }
    // The GPU presenter's filters on the same frame, at a fractional fit (4.5x) where they
    // differ most. Skipped, with a note, on a machine that has no adapter.
    match ffe_rs::gpu::OffscreenGpu::new() {
        Ok(mut gpu) => {
            use ffe_rs::display::Filter;
            eprintln!("GPU capture on {}", gpu.adapter_name());
            for (name, filter, scanlines) in [
                ("display-gpu-nearest.png", Filter::Nearest, false),
                ("display-gpu-linear.png", Filter::Linear, false),
                ("display-gpu-sharp.png", Filter::Sharp, false),
                ("display-gpu-smooth.png", Filter::Bicubic, false),
                ("display-gpu-xbrz.png", Filter::XbrzX2, false),
                ("display-gpu-crt.png", Filter::Nearest, true),
                ("display-gpu-sharp-crt.png", Filter::Sharp, true),
            ] {
                let settings = DisplaySettings {
                    fit: ffe_rs::display::FitMode::FillWindow,
                    filter,
                    scanlines,
                    render: ffe_rs::display::RenderMode::Hardware,
                    ..default
                };
                let pixels = gpu.render(&logical, &settings, (1920, 1080))?;
                write_png(&dir.join(name), &pixels, 1920, 1080)?;
            }
        }
        Err(why) => eprintln!("GPU captures skipped: {why}"),
    }
    // The port-only page itself, at 2x.
    let shown = Prefs {
        open: true,
        page: ffe_rs::prefs::DISPLAY,
        ..Default::default()
    };
    screen.draw_prefs(&shown);
    display::compose(
        screen.logical_pixels(),
        &DisplaySettings {
            scale: 2,
            ..default
        },
        640,
        480,
        &mut target,
    );
    write_png(&dir.join("display-options-2x.png"), &target, 640, 480)
}

/// The intro's sample `GameTics`: boot, the bitmap boundary, the model switch,
/// the first credit's end, a mid-credit, the last two credits and the loop point.
fn write_intro_capture(
    screen: &mut Screen,
    scene: Option<&ModelViewer>,
    dir: &Path,
) -> Result<(), String> {
    for tics in [
        0x10000,
        180 << 10,
        248 << 10,
        328 << 10,
        front_end::BOOT_TICS,
        0x795cc,
        0x795cd,
        front_end::MODEL_SWITCH,
        0xfbd3a,
        0x181534,
        0x77a7d8,
        front_end::INTRO_END - 1,
    ] {
        screen.draw_intro(scene, tics, false)?;
        write_shot(dir, &format!("intro-{tics:08x}.ppm"), screen);
    }
    // The DOS version line latches on V from 0x719668.
    screen.draw_intro(scene, front_end::INTRO_INPUT_FROM, true)?;
    write_shot(dir, "intro-version.ppm", screen);
    Ok(())
}

fn intro_key(key: Key) -> Option<char> {
    match key {
        Key::Key1 => Some('1'),
        Key::Key2 => Some('2'),
        Key::Key3 => Some('3'),
        Key::Key4 => Some('4'),
        Key::Key5 => Some('5'),
        Key::V => Some('V'),
        // Modifiers alone are not GUI actions in the original.
        Key::LeftShift
        | Key::RightShift
        | Key::LeftCtrl
        | Key::RightCtrl
        | Key::LeftAlt
        | Key::RightAlt
        | Key::LeftSuper
        | Key::RightSuper => None,
        // DOS's "any other key" arm (F147(0)).
        _ => Some('\0'),
    }
}

/// How the front end left: a new-game start type, or the commander-load choice.
enum IntroExit {
    Quit,
    Start(u8),
    Load(PathBuf),
}

/// F961/F962 in the original's boot loop: `GameTics` starts at 0x400, advances
/// by the timer's tics, and the screen is redrawn every frame. A start key (1-5)
/// leaves with that type; any other key is DOS `F147(0)` and this port maps it to
/// the verified type 1. V latches the version line from 0x719668.
///
/// F919 runs around the same loop: song 0 (`QQFRONT`) starts with the intro,
/// replays when `F1904` reports done, and stops on the leaving key (`ffe.asm`
/// 68419-68428 and 68484).
#[allow(clippy::too_many_arguments)]
fn run_load_picker(
    window: &mut display::GameWindow,
    presenter: &mut Presenter,
    display: &ffe_rs::display::DisplaySettings,
    screen: &mut Screen,
    scene: Option<&ModelViewer>,
    save_dir: &Path,
    session: &mut Session,
    tics: u32,
) -> Result<Option<PathBuf>, String> {
    // Native saves, then any DOS commander files (imported on load, read only).
    let paths = saves::load_list(save_dir).unwrap_or_default();
    let mut selected = 0usize;
    // The first save on the page: kept apart from the selection so that pointing
    // at a row does not scroll the list under the pointer.
    let mut first = 0usize;
    let mut detail = "Click a save to load it (or Up/Down, Enter); Esc to go back".to_owned();
    let mut last = Instant::now();
    // A click counts on the button's down edge only, so the press that opened
    // the picker (or a held button) never loads a save by itself.
    let mut mouse_was_down = true;
    let mut last_pointer = None;
    let _ = (scene, tics);
    while window.is_open() && !session.should_exit() {
        let page = ffe_rs::screen::PREF_LIST_ROWS;
        first = first.min(selected).max((selected + 1).saturating_sub(page));
        let rows: Vec<_> = paths
            .iter()
            .enumerate()
            .skip(first)
            .take(page)
            .map(|(i, path)| {
                (
                    path.file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned(),
                    i == selected,
                )
            })
            .collect();
        screen.draw_pref_list(
            "Load Commander",
            if paths.is_empty() {
                "No commander saves."
            } else {
                "Saved commanders:"
            },
            &rows,
            if paths.is_empty() {
                "Esc to go back"
            } else {
                &detail
            },
        );
        present_screen(window, presenter, screen, display, false)?;
        let dt = last.elapsed().as_secs_f64().min(0.1);
        last = Instant::now();
        let inp = session.frame(window, dt);
        let last_save = paths.len().saturating_sub(1);
        // The pointer moves the selection to the save under it; the wheel scrolls.
        let pointer = inp
            .get_unscaled_mouse_pos(MouseMode::Pass)
            .and_then(|(x, y)| display::logical_point(display, x, y, inp.get_size()));
        let row = pointer.and_then(|(x, y)| {
            Screen::pref_list_row(x, y, paths.len().saturating_sub(first)).map(|row| first + row)
        });
        // Only a moved pointer takes the selection, so a resting pointer does
        // not undo the arrow keys.
        if pointer != last_pointer {
            if let Some(row) = row {
                selected = row;
            }
        }
        last_pointer = pointer;
        if let Some((_, wheel)) = inp.get_scroll_wheel() {
            if wheel > 0.0 {
                selected = selected.saturating_sub(1);
            } else if wheel < 0.0 {
                selected = (selected + 1).min(last_save);
            }
        }
        let mouse_down = inp.get_mouse_down(MouseButton::Left);
        let clicked = mouse_down && !mouse_was_down;
        mouse_was_down = mouse_down;
        // A click loads the save it is on, whatever the arrows had selected.
        if let (true, Some(row)) = (clicked, row) {
            selected = row;
        }
        let mut load = clicked && row.is_some();
        for key in inp.get_keys_pressed(KeyRepeat::No) {
            match key {
                Key::Escape => return Ok(None),
                Key::Up => selected = selected.saturating_sub(1),
                Key::Down => selected = (selected + 1).min(last_save),
                Key::Enter => load = true,
                _ => {}
            }
        }
        if let (true, Some(path)) = (load, paths.get(selected)) {
            match saves::load_game(path) {
                Ok(_) => return Ok(Some(path.clone())),
                Err(error) => detail = format!("Cannot load: {error}"),
            }
        }
    }
    Ok(None)
}

/// The save menu's name entry. The text box starts with `default_name` and the
/// player can delete it and type another; `.json` follows it and cannot be
/// edited. Enter saves under that name (a bad or taken name stays in the box with
/// the reason), Escape goes back to the preference pages.
#[allow(clippy::too_many_arguments)]
fn run_save_prompt(
    window: &mut display::GameWindow,
    presenter: &mut Presenter,
    display: &ffe_rs::display::DisplaySettings,
    screen: &mut Screen,
    save_dir: &Path,
    session: &mut Session,
    default_name: String,
) -> Result<Option<String>, String> {
    let mut name = default_name;
    let mut detail = "Type a name; Enter saves, Esc goes back".to_owned();
    let mut last = Instant::now();
    let mut blink = 0.0f64;
    while window.is_open() && !session.should_exit() {
        screen.draw_pref_textbox(
            "Save Commander",
            "Name for the new save:",
            &name,
            saves::SAVE_EXTENSION,
            blink % 1.0 < 0.5,
            &detail,
        );
        present_screen(window, presenter, screen, display, false)?;
        let dt = last.elapsed().as_secs_f64().min(0.1);
        last = Instant::now();
        blink += dt;
        let input = session.frame(window, dt);
        let shift = input.is_key_down(Key::LeftShift) || input.is_key_down(Key::RightShift);
        for key in input.get_keys_pressed(KeyRepeat::Yes) {
            match key {
                Key::Escape => return Ok(None),
                Key::Backspace => {
                    name.pop();
                    detail = "Type a name; Enter saves, Esc goes back".to_owned();
                }
                Key::Enter | Key::NumPadEnter => {
                    if let Some(reason) = saves::save_name_error(&name) {
                        detail = reason.to_owned();
                    } else if saves::named_path(save_dir, &name).is_ok_and(|path| path.exists()) {
                        detail = format!("A save named {name} already exists.");
                    } else {
                        return Ok(Some(name));
                    }
                }
                key => {
                    if let Some(character) = input::save_name_char(key, shift) {
                        if name.chars().count() < saves::MAX_SAVE_NAME {
                            name.push(character);
                            detail = "Type a name; Enter saves, Esc goes back".to_owned();
                        } else {
                            detail = "That name is too long.".to_owned();
                        }
                    }
                }
            }
        }
    }
    Ok(None)
}

/// Delete an existing quick or numbered commander save. Enter twice confirms;
/// Escape backs out of confirmation or returns to the preference pages.
#[allow(clippy::too_many_arguments)]
fn run_delete_picker(
    window: &mut display::GameWindow,
    presenter: &mut Presenter,
    display: &ffe_rs::display::DisplaySettings,
    screen: &mut Screen,
    scene: Option<&ModelViewer>,
    save_dir: &Path,
    session: &mut Session,
    tics: u32,
) -> Result<Option<PathBuf>, String> {
    let mut paths = saves::all_saves(save_dir).unwrap_or_default();
    let mut selected = 0usize;
    let mut confirming = false;
    let mut last = Instant::now();
    let _ = (scene, tics);
    while window.is_open() && !session.should_exit() {
        let rows: Vec<_> = paths
            .iter()
            .enumerate()
            .skip(selected.saturating_sub(10))
            .take(11)
            .map(|(index, path)| {
                (
                    path.file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned(),
                    index == selected,
                )
            })
            .collect();
        let detail = if paths.is_empty() {
            "Esc to go back"
        } else if confirming {
            "Delete the selected save? Enter confirms; Esc cancels"
        } else {
            "Up/Down, Enter to delete; Esc to go back"
        };
        screen.draw_pref_list(
            "Delete Commander",
            if paths.is_empty() {
                "No commander saves."
            } else {
                "Saved commanders:"
            },
            &rows,
            detail,
        );
        present_screen(window, presenter, screen, display, false)?;
        let dt = last.elapsed().as_secs_f64().min(0.1);
        last = Instant::now();
        let input = session.frame(window, dt);
        for key in input.get_keys_pressed(KeyRepeat::No) {
            match key {
                Key::Escape => {
                    if confirming {
                        confirming = false;
                    } else {
                        return Ok(None);
                    }
                }
                Key::Up => {
                    confirming = false;
                    selected = selected.saturating_sub(1);
                }
                Key::Down => {
                    confirming = false;
                    selected = (selected + 1).min(paths.len().saturating_sub(1));
                }
                Key::Enter if paths.get(selected).is_some() && confirming => {
                    let path = paths.remove(selected);
                    saves::delete_save(save_dir, &path)?;
                    return Ok(Some(path));
                }
                Key::Enter if paths.get(selected).is_some() => confirming = true,
                _ => {}
            }
        }
    }
    Ok(None)
}

/// Confirm a destructive new-commander reset from the live preference menu.
#[allow(clippy::too_many_arguments)]
fn confirm_new_game(
    window: &mut display::GameWindow,
    presenter: &mut Presenter,
    display: &ffe_rs::display::DisplaySettings,
    screen: &mut Screen,
    scene: Option<&ModelViewer>,
    session: &mut Session,
    tics: u32,
) -> Result<bool, String> {
    let mut last = Instant::now();
    let _ = (scene, tics);
    while window.is_open() && !session.should_exit() {
        screen.draw_pref_list(
            "New Game",
            "Start a new commander?",
            &[],
            "Enter confirms; Esc cancels",
        );
        present_screen(window, presenter, screen, display, false)?;
        let dt = last.elapsed().as_secs_f64().min(0.1);
        last = Instant::now();
        let input = session.frame(window, dt);
        for key in input.get_keys_pressed(KeyRepeat::No) {
            match key {
                Key::Enter => return Ok(true),
                Key::Escape => return Ok(false),
                _ => {}
            }
        }
    }
    Ok(false)
}

/// The key that leaves the intro (Enter, say) is "pressed" for as long as the window has not been
/// updated since it went down. The game's first frame reads the window again, so it saw the same
/// press and acted on it: Enter during the intro also pressed Launch on the station's screen
/// when the game started docked. One more update marks the key as already seen.
fn release_start_key(
    window: &mut display::GameWindow,
    presenter: &mut Presenter,
    display: &DisplaySettings,
    screen: &mut Screen,
) -> Result<(), String> {
    present_screen(window, presenter, screen, display, true).map(|_| ())
}

/// Present a screen through whichever engine is on: Modern gets the frame's text
/// for its font, and the 3-D world when the screen captured one.
fn present_screen(
    window: &mut display::GameWindow,
    presenter: &mut Presenter,
    screen: &mut Screen,
    settings: &DisplaySettings,
    with_world: bool,
) -> Result<bool, String> {
    presenter.modern_mut().set_text(screen.take_text());
    presenter.set_dashboard(screen.modern_dashboard());
    let world = with_world.then(|| screen.world()).flatten();
    presenter.present(window, screen.logical_pixels(), world, settings)
}

/// The longest the loading screen waits for the towns round the player to be built.
const STARTUP_SETTLE_LIMIT: std::time::Duration = std::time::Duration::from_secs(20);
/// The longest the first terrain cover may hold the loading screen: a stuck
/// worker or a tile that never arrives must not hang the game.
const STARTUP_COVER_LIMIT: std::time::Duration = std::time::Duration::from_secs(10);

/// Whether the loading screen still has something to wait for: a terrain cover
/// that has not spent its limit, or towns that have not spent theirs.
fn keep_loading(pending: bool, more: bool, cover_spent: bool, settle_spent: bool) -> bool {
    (pending && !cover_spent) || (more && !settle_spent)
}

fn draw_startup_view(
    window: &mut display::GameWindow,
    presenter: &mut Presenter,
    screen: &mut Screen,
    loading: bool,
    mut settle: impl FnMut(&mut Screen) -> bool,
    mut draw: impl FnMut(&mut Screen) -> Result<(), String>,
) -> Result<bool, String> {
    if !loading {
        draw(screen)?;
        return Ok(true);
    }
    presenter.present_startup_loading(window)?;
    let began = Instant::now();
    while window.is_open() {
        screen.terrain_view_width = window.get_size().0;
        screen.begin_startup_view();
        // The towns around the player are planned on their own threads: keep the loading
        // screen up until their buildings and traffic stand, so they do not appear in view.
        // `settle` takes what has been planned and says whether more is coming.
        let more = began.elapsed() < STARTUP_SETTLE_LIMIT && settle(screen);
        draw(screen)?;
        // Never hold the game on the loading screen for ever: a terrain cover that
        // does not arrive (a closed worker, a bad tile) is shown as it is after its
        // shorter limit, while the towns keep theirs.
        let pending = screen.startup_view_pending();
        let cover_spent = began.elapsed() >= STARTUP_COVER_LIMIT;
        let settle_spent = began.elapsed() >= STARTUP_SETTLE_LIMIT;
        if keep_loading(pending, more, cover_spent, settle_spent) {
            presenter.present_startup_loading(window)?;
            continue;
        }
        if pending {
            eprintln!(
                "Loading: the first terrain cover did not arrive within {STARTUP_COVER_LIMIT:?}; showing the view."
            );
        }
        presenter.prepare_startup_frame();
        return Ok(true);
    }
    Ok(false)
}

#[allow(clippy::too_many_arguments)]
fn run_intro(
    window: &mut display::GameWindow,
    presenter: &mut Presenter,
    display: &DisplaySettings,
    screen: &mut Screen,
    mut scene: Option<&mut ModelViewer>,
    mut elite_ii: Option<&mut Showcase>,
    sound: &mut GameAudio,
    save_dir: &Path,
    session: &mut Session,
    default_start: u8,
    fullscreen: &mut bool,
    mut startup_loading: bool,
) -> Result<IntroExit, String> {
    let intro = Intro::new();
    if let Some(viewer) = scene.as_deref_mut() {
        viewer.begin_intro();
    }
    let mut tics = front_end::BOOT_TICS;
    let mut version = false;
    let mut last = Instant::now();
    // The Elite II intro has its own clock and theme.
    let mut elite_ii_time = 0.0f64;
    if elite_ii.is_some() {
        sound.front_end_theme(ELITE_II_THEME);
    } else {
        sound.front_end_music();
    }
    loop {
        if !window.is_open() || session.should_exit() {
            sound.leave_front_end();
            return Ok(IntroExit::Quit);
        }
        // Modern graphics draw the intro's model on the GPU, as in flight.
        screen.capture =
            display.graphics == ffe_rs::modern::Graphics::Modern && presenter.gpu_available();
        let loading = std::mem::take(&mut startup_loading);
        let drawn = draw_startup_view(
            window,
            presenter,
            screen,
            loading,
            |_| false,
            |screen| {
                if let Some(player) = elite_ii.as_deref_mut() {
                    return screen.draw_showcase(player, scene.as_deref(), elite_ii_time as u32);
                }
                screen.draw_intro(scene.as_deref(), tics, version)
            },
        );
        screen.capture = false;
        if !drawn? {
            sound.leave_front_end();
            return Ok(IntroExit::Quit);
        }
        present_screen(window, presenter, screen, display, true)?;
        for line in presenter.take_art_problems() {
            eprintln!("{line}");
        }
        let real = if loading {
            0.0
        } else {
            last.elapsed().as_secs_f64().min(0.1)
        };
        last = Instant::now();
        let inp = session.frame(window, real);
        // Modern's streamed ground is cut to the window's width, as in flight.
        screen.terrain_view_width = inp.get_size().0;
        // Alt+Enter is the full-screen toggle here too, as in the game; Enter alone starts
        // it. The window is reopened at once and the rest of this frame's keys are dropped.
        if inp.is_key_pressed(Key::Enter, KeyRepeat::No)
            && (display::alt_held()
                || inp.is_key_down(Key::LeftAlt)
                || inp.is_key_down(Key::RightAlt)
                || inp.is_key_down(Key::Menu))
        {
            *fullscreen = !*fullscreen;
            let fresh =
                display::open_window(WINDOW_TITLE, display::window_request(display, *fullscreen))?;
            *window = fresh;
            presenter.reset();
            continue;
        }
        for key in inp.get_keys_pressed(KeyRepeat::No) {
            // The original's title has a Commander Load choice (F220/F222); the
            // port's front end is the intro, so L is its Load Commander key.
            if key == Key::L {
                if let Some(path) = run_load_picker(
                    window,
                    presenter,
                    display,
                    screen,
                    scene.as_deref(),
                    save_dir,
                    session,
                    tics,
                )? {
                    sound.leave_front_end();
                    return Ok(IntroExit::Load(path));
                }
                continue;
            }
            let Some(character) = intro_key(key) else {
                continue;
            };
            // Elite II's intro takes a key from its start; this game's has
            // its boot screens first.
            let heard = if elite_ii.is_some() {
                tics.max(front_end::INTRO_INPUT_FROM)
            } else {
                tics
            };
            let Some(action) = intro.key(heard, character) else {
                continue;
            };
            match action {
                IntroAction::Load => {
                    if let Some(path) = run_load_picker(
                        window,
                        presenter,
                        display,
                        screen,
                        scene.as_deref(),
                        save_dir,
                        session,
                        tics,
                    )? {
                        sound.leave_front_end();
                        return Ok(IntroExit::Load(path));
                    }
                }
                IntroAction::Version => version = true,
                IntroAction::Start {
                    requested,
                    chosen,
                    notice,
                } => {
                    if let Some(notice) = notice {
                        eprintln!("Intro start key {requested}: {notice}");
                    }
                    sound.leave_front_end();
                    release_start_key(window, presenter, display, screen)?;
                    return Ok(IntroExit::Start(chosen));
                }
                IntroAction::Skip { chosen, notice } => {
                    if let Some(notice) = notice {
                        eprintln!("{notice}");
                    }
                    sound.leave_front_end();
                    // Any other key is the DOS default start; the port lets
                    // `--start` (the launcher's starting location) replace it.
                    let chosen = if chosen == ffe_rs::navigation::DEFAULT_START_TYPE {
                        default_start
                    } else {
                        chosen
                    };
                    release_start_key(window, presenter, display, screen)?;
                    return Ok(IntroExit::Start(chosen));
                }
            }
        }
        let elapsed = (inp.dt * 1000.0) as u32;
        // F1904/F232 and F919's replay: the same tick the game loop uses.
        sound.tick(std::time::Duration::from_millis(u64::from(elapsed)));
        tics = IntroTimeline::advance(tics, elapsed);
        let length = elite_ii.as_deref().map_or(1.0, Showcase::length);
        elite_ii_time =
            (elite_ii_time + f64::from(elapsed) / 1000.0 * fe2_intro::UNITS_PER_SECOND) % length;
    }
}

/// Dave Lowe's "Frontier Main Theme" in the song table.
const ELITE_II_THEME: i16 = 10;

/// The "Frontier" intro, if it is the one asked for: Elite II's, from the player's folder or the
/// copy beside the game (`fe2_intro::PACK`), or else the built-in flight.
fn load_elite_ii(
    cache: &std::sync::Arc<ffe_content::VerifiedCache>,
    options: &Options,
    modern: bool,
) -> Option<Showcase> {
    if !options.intro_elite_ii || options.skip_intro {
        return None;
    }
    // The built-in flight needs nothing of Elite II's, so a missing intro is not an error.
    let own = options.elite_ii.exists() || options.root.join(fe2_intro::PACK).exists();
    match fe2_intro::find(&options.elite_ii, &options.root)
        .and_then(|intro| EliteIi::new(cache, intro, modern))
    {
        Ok(player) => Some(Showcase::EliteIi(Box::new(player))),
        Err(error) => {
            if own {
                eprintln!("Elite II intro not available ({error}); showing the built-in intro");
            }
            Flyby::new(cache.clone())
                .map(|flyby| Showcase::Flyby(Box::new(flyby)))
                .map_err(|error| eprintln!("Built-in intro not shown: {error}"))
                .ok()
        }
    }
}

/// The scripted save evidence: make a complete commander, quick-save it, drop
/// every live object (the "quit"), load the bytes back, rebuild the navigator and
/// compare the resumed state with the original. The two frames and a text log
/// land in `dir`.
fn write_save_capture(cache: &ffe_content::VerifiedCache, dir: &Path) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|error| format!("Cannot create {}: {error}", dir.display()))?;
    let mut nav = Navigator::new_game(cache, 1)?;
    let mut hold = vec![0u16; ffe_core::market::NAMES];
    hold[0] = 7;
    hold[ffe_core::hyperspace::HYDROGEN] = 3;
    let state = Flight {
        mode: ffe_rs::flight::Mode::Flight,
        system_flight: true,
        position: [0.0, 0.0, -500.0],
        velocity: [0.0, 0.0, 5.0],
        yaw: 0.25,
        pitch: -0.1,
        credits: 12_345,
        hold,
        combat: Combat::new_game(),
        loadout: ffe_core::equipment::Loadout::new_game(),
        shields: [0x40, 0x40],
        hull: [4608, 4608],
        ..Flight::default()
    };
    nav.legal.wanted = true;
    nav.legal.set_chase(1);
    nav.legal.offences = 2;
    nav.legal.fines[1] = 6000;
    nav.clock += 4_000.0;
    nav.altitude = 0x00b7_1b00;
    let commander = saves::Commander {
        name: "Jameson".to_owned(),
        ranks: [4, 7],
        missions: vec![saves::Mission {
            id: 3,
            system: Some(nav.system_code(nav.current).unwrap_or(0)),
            completed: false,
        }],
    };
    let mut save = saves::SaveGame::new(commander, state.clone(), Some(nav.save_state()));
    save.acceleration = 2;
    let path = dir.join("roundtrip.json");
    let _ = fs::remove_file(&path);
    saves::save_atomic(&path, &save)?;
    let mut screen = Screen::new(cache)?;
    let scene = ModelViewer::new(cache).ok();
    screen.draw(
        &state,
        ViewState::default(),
        scene.as_ref(),
        false,
        "SAVE EVIDENCE: BEFORE QUICK-SAVE",
    );
    write_shot(dir, "save-before.ppm", &screen);

    // Quit: drop the live navigator and state completely, then load the file.
    let expected_navigation = save.navigation.clone().unwrap();
    let expected_state = save.state.clone();
    drop(nav);
    drop(save);
    drop(state);
    let loaded = saves::load_game(&path)?;
    let resumed_nav = Navigator::from_save(cache, loaded.navigation.as_ref().unwrap())?;
    if resumed_nav.save_state() != expected_navigation {
        return Err("Save capture: navigator did not resume byte-for-byte.".to_owned());
    }
    if loaded.state != expected_state {
        return Err("Save capture: flight state did not resume byte-for-byte.".to_owned());
    }
    screen.draw(
        &loaded.state,
        ViewState::default(),
        scene.as_ref(),
        false,
        "SAVE EVIDENCE: RESUMED FROM DISK",
    );
    write_shot(dir, "save-after.ppm", &screen);
    let text = format!(
        "native save format: {} version {}\n\
         file: {}\n\
         bytes: {}\n\
         commander: {}\n\
         system: {} ({:#x})\n\
         flight state: round-trip equal\n\
         navigator state: round-trip equal\n\
         original-flight flag: {}\n\
         time acceleration: {}\n\
         legal: wanted={} alert={} offences={} fines={:?}\n\
         ranks: {:?}\n\
         missions: {:?}\n",
        saves::FORMAT,
        saves::VERSION,
        path.display(),
        fs::metadata(&path).map(|meta| meta.len()).unwrap_or(0),
        loaded.commander.name,
        resumed_nav.system_name(),
        expected_navigation.system_code,
        loaded.original_flight,
        loaded.acceleration,
        loaded.navigation.as_ref().unwrap().legal.wanted,
        loaded.navigation.as_ref().unwrap().legal.alert,
        loaded.navigation.as_ref().unwrap().legal.offences,
        loaded.navigation.as_ref().unwrap().legal.fines,
        loaded.commander.ranks,
        loaded.commander.missions,
    );
    fs::write(dir.join("save-roundtrip.txt"), text)
        .map_err(|error| format!("Cannot write save evidence: {error}"))
}

/// F1094's exit speed (`+0x94` = 0x71b7, about 2.8 km/s). The original puts it on
/// the system's z axis; the port puts it along the ship's nose (EXP-065).
const HYPERSPACE_EXIT_SPEED: i32 = 0x71b7;

/// `--prepare-music`: render the music pack the game plays, once.
fn prepare_music(game: &Path, root: &Path) -> Result<(), String> {
    let music_bin = root.join("music.bin");
    let library = ffe_audio::MusicLibrary::from_game_dir(game);
    match ffe_audio::RenderedMusic::ensure_music_bin(&library, &music_bin) {
        Ok(true) => println!("Rendered {} (all music tracks)", music_bin.display()),
        Ok(false) => println!("Using the existing {}", music_bin.display()),
        Err(error) => return Err(format!("Music pack generation failed: {error}")),
    }
    Ok(())
}

fn run() -> Result<(), String> {
    let options = options()?;
    // A world setting: it must be chosen before any system is made.
    ffe_core::earth::set_enabled(options.accurate_earth);
    if options.prepare_music {
        return prepare_music(&options.game, &options.root);
    }
    let cache = std::sync::Arc::new(load_content(&options.game)?);
    // The CD's videos, read where they are: the folder the launcher chose
    // (`--videos`), else the game folder's own `DATA` folder; the station
    // screens show them as JJFFE's F120 does (`ffe_rs::fmv`).
    let fmv_library = match ffe_rs::fmv::locate(
        &options.root,
        &options.game,
        options.videos.as_deref(),
        &cache.manifest().source_profile,
    ) {
        Ok(Some(library)) => {
            eprintln!(
                "CD videos: {} clips in {}.",
                library.len(),
                library.dir().display()
            );
            Some(library)
        }
        Ok(None) => None,
        Err(error) => {
            eprintln!("CD videos not used: {error}");
            None
        }
    };
    let mut screen = Screen::new(&cache)?;
    screen.enable_streamed_terrain(cache.clone());
    // Diagnostic frames of the preference pages and of the space colour, for
    // the port's screenshot comparisons. No window is opened.
    if let Some(dir) = &options.capture_prefs {
        fs::create_dir_all(dir).map_err(|e| format!("Cannot create {}: {e}", dir.display()))?;
        let mut shown = Prefs {
            open: true,
            ..Default::default()
        };
        for (page, name) in [
            (MAIN, "prefs-main.ppm"),
            (GRAPHIC, "prefs-graphic.ppm"),
            (SOUND, "prefs-sound.ppm"),
            (OTHERS, "prefs-others.ppm"),
            (MAPS, "prefs-maps.ppm"),
            (PORT, "prefs-port.ppm"),
            (ffe_rs::prefs::DISPLAY, "prefs-display.ppm"),
        ] {
            shown.page = page;
            shown.selected = 0;
            screen.draw_prefs(&shown);
            write_shot(dir, name, &screen);
        }
        let scene = ModelViewer::new(&cache).ok();
        let state = Flight::free_flight();
        for (index, name) in [(4, "space-light-blue.ppm"), (0, "space-black.ppm")] {
            screen.sky = prefs::space_colour_rgb(index);
            screen.draw(
                &state,
                ViewState::default(),
                scene.as_ref(),
                true,
                &format!("SPACE COLOUR: {}", prefs::SPACE_COLOURS[index]),
            );
            write_shot(dir, name, &screen);
        }
        return Ok(());
    }
    if let Some(dir) = &options.capture_intro {
        fs::create_dir_all(dir).map_err(|e| format!("Cannot create {}: {e}", dir.display()))?;
        let scene = ModelViewer::new(&cache).ok();
        write_intro_capture(&mut screen, scene.as_ref(), dir)?;
        return Ok(());
    }
    if let Some(dir) = &options.capture_display {
        write_display_capture(dir, &cache)?;
        return Ok(());
    }
    if let Some(dir) = &options.capture_save {
        write_save_capture(&cache, dir)?;
        return Ok(());
    }
    let save_dir = options.root.join("saves");
    if save_dir.exists() {
        let meta = fs::symlink_metadata(&save_dir).map_err(|e| e.to_string())?;
        if !meta.is_dir() || meta.file_type().is_symlink() {
            return Err("saves must be a real directory, not a link.".to_owned());
        }
    } else {
        fs::create_dir(&save_dir).map_err(|e| format!("Cannot create saves directory: {e}"))?;
    }
    let mut state = Flight::default();
    // The Escape pages, including the Modern/Classic control preset that F3 and
    // the `Port Options` rows toggle, and the port-only display choices. Both
    // sidecars live in `saves` and are loaded before the window so the display
    // options apply from the first frame.
    let mut prefs = Prefs::default();
    // `config.cfg` is the version-2 form; the old `controls.cfg`/`display.cfg`
    // sidecars are read once as a migration when it is absent.
    let config = settings::load_config(&save_dir).unwrap_or_default();
    // `--record FILE` writes every frame's input; `--replay FILE` plays one back.
    let mut session = Session::new(
        options.record.as_deref(),
        options.replay.as_deref(),
        &std::env::args().skip(1).collect::<Vec<_>>().join(" "),
        &config.to_config(),
        options.replay_exit,
    )?;
    // A replay runs with the preferences it was recorded with: the display
    // mapping decides where each recorded click lands and the preset what
    // each key does.
    let config = session
        .recorded_config()
        .and_then(settings::Config::from_config)
        .unwrap_or(config);
    prefs.modern = config.modern;
    prefs.custom = config.custom;
    prefs.display = config.display;
    // A replay never starts full screen: it must open like the recording did.
    prefs.fullscreen = config.fullscreen && !session.replaying();
    prefs.space_colour = config.space_colour;
    prefs.shape_detail = config.shape_detail;
    prefs.others = config.others;
    prefs.maps = config.maps;
    prefs.sound = config.sound;
    prefs.songs = config.songs;
    prefs.station_approach = config.station_approach;
    prefs.starport_approach = config.starport_approach;
    // The `bind.*` entries of config.cfg (the file is the remapping screen).
    let bindings = ffe_rs::session::bindings(&config.remap);
    let mut gamepads = ffe_rs::gamepad::Gamepads::new();
    let mut stored_config = config;
    // enhancement-21's running state (`ffe_rs::enhancements::living_galaxy`), made on first use.
    let mut living: Option<ffe_rs::enhancements::living_galaxy::bridge::Living> = None;
    let mut living_illegal: u32 = 0;
    let mut living_dumped: Option<u32> = None;
    // The save the next living galaxy is read from (its sidecar), after a load.
    let mut living_source: Option<PathBuf> = None;
    let headless = options.capture.is_some()
        || options.capture_planet.is_some()
        || options.capture_traffic.is_some()
        || options.capture_prefs.is_some()
        || options.capture_intro.is_some()
        || options.capture_start.is_some()
        || options.capture_gameover.is_some()
        || options.smoke_frames.is_some();
    let mut request = display::window_request(&prefs.display, prefs.fullscreen);
    let mut window = display::open_window(WINDOW_TITLE, request)?;
    let mut presenter = Presenter::new();
    let mut startup_loading = !headless
        && !session.replaying()
        && prefs.display.graphics == ffe_rs::modern::Graphics::Modern;
    if startup_loading {
        presenter.present_startup_loading(&mut window)?;
    }
    // The engine in use; a switch that fails goes back to it.
    let mut active_graphics = prefs.display.graphics;
    let mut graphics_shortcut_held = false;
    let mut last_thunder = None;
    // The project's art and sounds (`assets`, `asset.bin`). Modern
    // graphics read it at FFED3D's paths, before FFED3D's and then the original's.
    let (art, line) = ffe_rs::art_source::ArtSource::open(&options.root);
    // The art the game draws with, file by file: the owner's `assets` first (and
    // its FFED3D reference copies), then the shipped pack, then the FFED3D
    // install as the fallback.
    let model_art = match (&art, &options.ffed3d) {
        (Some(owner), Some(ffed3d)) => Some(ffe_rs::art_source::ArtSource::overlay([
            owner.clone(),
            ffe_rs::art_source::ArtSource::Folder(ffed3d.clone()),
        ])),
        (Some(owner), None) => Some(owner.clone()),
        (None, Some(ffed3d)) => Some(ffe_rs::art_source::ArtSource::Folder(ffed3d.clone())),
        (None, None) => None,
    };
    let city_models = art
        .as_ref()
        .and_then(|art| {
            ffe_rs::modern_city::CityModels::load_with(art, prefs.display.quality.occlusion)
        })
        .map(std::sync::Arc::new);
    eprintln!("Modern graphics: {line}");
    screen.set_local_art(model_art.as_ref());
    screen.set_ship_art(model_art.clone());
    screen.load_npc_icons(art.as_ref());
    screen.set_system_map_art(model_art.as_ref());
    if let Some(line) = art.as_ref().and_then(ffe_rs::modern_props::install) {
        eprintln!("Modern graphics: {line}");
    }
    let ffed3d_art = options
        .ffed3d
        .clone()
        .map(ffe_rs::art_source::ArtSource::Folder);
    let cabin_sources: Vec<&ffe_rs::art_source::ArtSource> =
        art.iter().chain(ffed3d_art.iter()).collect();
    for line in presenter
        .modern_mut()
        .load_cabins(&cabin_sources, screen.cabin_pixels())
    {
        eprintln!("{line}");
    }
    if let Some(art) = &art {
        presenter.set_art_source(art.clone());
        // The console panel (primary bitmap 43), when a larger one is given.
        if let Some(line) = presenter
            .modern_mut()
            .load_panel(art, screen.panel_pixels())
        {
            eprintln!("{line}");
        }
        if let Some(line) = presenter.modern_mut().load_font(art) {
            eprintln!("{line}");
        }
    }
    // FFED3D's `texNNN` textures on the models' textured faces.
    if let Some(ffed3d) = &options.ffed3d {
        if !presenter.set_ffed3d_dir(ffed3d) {
            eprintln!(
                "FFED3D: no texture folder in {}; Modern graphics use the original textures",
                ffed3d.display()
            );
        }
        if presenter.has_panel() {
            eprintln!(
                "FFED3D: 3-D console from {}'s MODELS/panel.X and Textures/panelicons/panel.png",
                ffed3d.display()
            );
        }
    }
    let advances = screen.font_advances();
    eprintln!(
        "{}",
        presenter.modern_mut().load_true_font(
            &options.root.join("assets"),
            &advances,
            stored_config.font.as_deref(),
        )
    );
    // `FFE_CAPTURE_MODERN=1` with `--capture-planet` or `--capture-start` also saves
    // each shot through the Modern engine.
    let mut capture_modern = ((options.capture_planet.is_some()
        || options.capture_start.is_some())
        && std::env::var_os("FFE_CAPTURE_MODERN").is_some())
    .then(|| {
        let mut gpu = ffe_rs::modern3d::Gpu3d::new();
        if let Some(art) = &art {
            gpu.set_art_source(art.clone());
        }
        if let Some(ffed3d) = &options.ffed3d {
            gpu.set_ffed3d_dir(ffed3d);
        }
        gpu
    });
    // `FFE_TRACE=1`: print the flight state ten times a second and every click's
    // logical point to stderr (for diagnosing a replayed recording).
    let trace_flight = std::env::var_os("FFE_TRACE").is_some();
    let mut trace_clock = 0.0_f64;
    // Sound effects and music. The original's cues (`F1906`/`F1907`) and songs
    // (`F1902`..`F1904`) are posted from the events below; captures and the
    // smoke test never open a device.
    let mut sound = if headless {
        GameAudio::silent(&options.root)
    } else {
        GameAudio::from_cache(&options.root, &cache, art.as_ref())
    };
    sound.apply_prefs(&prefs);
    let mut model_lab = None;
    // The galaxy map's state and the tables it reads (cache v21 to v25).
    let mut galaxy: Option<GalaxyMap> = None;
    let mut map_drag: Option<(i32, i32)> = None;
    // The enhanced (flat) galaxy map (`enhancement-12`) and its right-drag pan.
    let mut enhanced_map: Option<ffe_rs::enhancements::galaxy_map::EnhancedMap> = None;
    let mut enhanced_drag: Option<(i32, i32)> = None;
    // The map's `DATA_005100` page selection (F834/F840). Reset when the map opens.
    let mut map_console = ffe_rs::console::MapConsole::default();
    // The page the map's F7-F10 icons show over the map (F842/F843): the body
    // diagram and the system's texts, built when the key is pressed.
    let mut map_page: Option<ffe_rs::map_pages::Page> = None;
    // The enhanced map's pages (F7, F9, F10 and a body's facts) show the
    // current system; `I` over a star shows that star's instead until the
    // pages are left (`enhancement-12`).
    let mut page_star: Option<ffe_rs::galaxy_map::Selected> = None;
    // Picture mode's zoom in sectors to a pixel (`DATA_008966`, 1 to 255).
    let mut sky_zoom = 1i32;
    // The original's 3D system map (module 5, `docs/notes/system-map.md`): the
    // page, the star it shows when that is not this system (with the clock it
    // was made at), and whether a right-button turn is in progress.
    let mut system_map: Option<ffe_rs::system_map::SystemMap> = None;
    let mut system_map_source: Option<(ffe_rs::navigation::Entry, [u32; 2])> = None;
    let mut system_map_drag: Option<(i32, i32)> = None;
    // What the page keeps between visits (F963's distance, DATA_008983's focus).
    let mut system_map_view: Option<ffe_rs::system_map::View> = None;
    let sector_tables = cache
        .asset("base:world/galaxy-tables")
        .and_then(|bytes| ffe_core::sector::Tables::new(bytes).ok());
    let system_details = cache
        .asset("base:world/system-tables")
        .and_then(|bytes| ffe_core::galaxy::Tables::new(bytes).ok());
    let mut views = ViewState::default();
    // `F1054`'s auto-targetter arming (`DATA_007246`/`DATA_007247`) and the
    // skip targets (`DATA_007248`/`DATA_007249`); only the fitted Auto targetter
    // lets `T`/`Shift+T` touch them.
    let mut targeter = ffe_rs::targeter::Arming::default();
    // The original flight model; None runs the synthetic prototype flight. Only
    // `--dev`'s O chord toggles it; a player build always flies the original
    // model once the ship is in free flight.
    let mut original: Option<OriginalFlight> = None;
    // `--dev`'s O chord chose the synthetic prototype flight. Without it, free
    // flight always runs the original model: a frame that reaches the flight
    // step with no model builds one from the state rather than silently
    // flying the prototype physics (PAR-23).
    let mut prototype_selected = false;
    // The station whose rotating frame the ship was in last frame, and its rows
    // then (F572's co-rotation, see `OriginalFlight::co_rotate`).
    let mut station_turn: Option<(usize, [[f64; 3]; 3])> = None;
    // When each external-view or turret key went down, for the original's
    // held-key ramp.
    let mut held_since: HashMap<Key, Instant> = HashMap::new();
    let mut mouse_was_down = false;
    // The Classic preset's right-button steering. The point is the logical
    // 320x200 pointer, kept even while the button is up so the press itself
    // cannot produce a jump; the accumulator is `DATA_009188`.
    let mut mouse_point: Option<(i32, i32)> = None;
    let mut right_was_down = false;
    // Middle mouse toggles Modern mouse steering in flight.
    let mut middle_was_down = false;
    // Whether the OS cursor is hidden for Classic relative-mouse steering.
    let mut cursor_hidden = false;
    let mut mouse_accumulator = input::MouseAccumulator::default();
    // The console's time acceleration step (0 = 1x .. 4 = 10000x).
    let mut acceleration = 0usize;
    // enhancement-18: the ship docked or landed at a starport this frame; the
    // automatic save is written once the frame's simulation is done.
    let mut autosave_due = false;
    // The jump under way (F908's mode 4), for F1094's arrival.
    let mut in_transit: Option<ffe_rs::navigation::Jumped> = None;
    // The multi-step route (`enhancement-12`) `H` is about to fly as one jump, and
    // the seconds until the hyperspace sound is played again (a long transit
    // outlasts the one sample).
    let mut route_legs: Vec<(u32, [i32; 3])> = Vec::new();
    let mut hyperspace_sound_left = 0.0f64;
    // enhancement-15: whether last frame drew a streaking jump, and when the last one
    // arrived (the new view streaks in for `ARRIVAL_SECONDS` after it).
    let mut streak_transit = false;
    let mut streak_arrived: Option<std::time::Instant> = None;
    let mut streak_whole = 0.0f64;
    // enhancement-15: H charges the drive for `CHARGE_SECONDS` before the jump: when it
    // began, and the marked route's legs to fly then.
    let mut jump_charge: Option<JumpCharge> = None;
    // enhancement-15: a marked route is flown one star at a time. The legs after the one
    // being charged for wait here; on arriving, the ship lines up on the next and jumps again.
    let mut staged_route: RouteLegs = Vec::new();
    // enhancement-15: the heading the ship turns to (flown for the player) while the drive
    // charges, in the system frame; `None` when there is nothing to line up on.
    let mut jump_aim: Option<[f64; 3]> = None;
    // enhancement-15: the owner's ramp-up, drone and ramp-down clips; should they be
    // missing or fail to decode, the original sample plays.
    let mut streak_sound = None;
    // F2's status/equipment page (`F1120`, `DATA_008871 & 8`).
    let mut status_page = false;
    // F343's in-flight comms list (F4 or the phone icon away from a dock or pad).
    let mut comms_menu: Option<ffe_rs::comms::Menu> = None;
    // `DATA_008887`: the last ship that answered (F372), for F380.
    let mut last_sender: Option<u32> = None;
    // `+0xe9 & 0x40`: F1056's `/` shows the Hyperspace Cloud Analyser's reading.
    let mut analyser_display = false;
    // F5's console icon (action 0xf5): the parked ship's engines/equipment page. Off by
    // default; the engine and wing clicks work while it is up.
    let mut engines_page = false;
    // The glass dashboard's wireframes, built once per model.
    let mut glass_wires = ffe_rs::glass_wire::Wires::default();
    // F2's sub-page: 0 is `F1120`'s ship/equipment page, 1 is F312's profile.
    let mut status_section = 0u8;
    // F283's equipment list scroll (`DATA_008686`).
    let mut equipment_scroll = 0usize;
    // F308's next page (`+0x4a39`): F285 reopens the screen on it.
    let mut status_next = 0u8;
    // F293 turns the status model only while the screen is up (DATA_009068/9).
    let mut status_spin = 0.0f64;
    // How long F439's View page has been up (its model turns by it).
    let mut ship_view_spin = 0.0f64;
    // The single route into the original's ten-entry log. Port-only notices
    // (`message` below) never enter it.
    let mut log_channel = Channel::default();
    let mut pending_log = PendingLog::default();
    // The mission scripts and journals (cache v33; older caches have none).
    let script_assets = ffe_rs::scripts::Assets::load(&cache);
    let script_messages = cache
        .asset("base:text/messages")
        .and_then(|bytes| ffe_core::message_strings::Messages::new(bytes).ok());
    let mut last_dock_screen: Option<StationScreen> = None;
    let mut reopen_board = false;
    // The navigator ships present last frame (F924's removals are the rest).
    let mut script_ships: std::collections::BTreeSet<i32> = Default::default();
    // The system those ships belong to (enhancement-7 fix 1): a jump replaces
    // them all, which is not a kill.
    let mut script_system = 0u32;
    // F1125's camera change queued by this frame's input for the scripts
    // (enhancement-7 fix 2).
    let mut script_view_changed = false;
    // The world clock at the scripts' last F60 time tick, and the player
    // values the game raises event 1 for (`scripts::WATCHED`) as they were.
    let mut script_clock: Option<f64> = None;
    let mut script_watched: Option<[i32; 5]> = None;
    // The journal issue being read (its slot and F78's wrapped text),
    // expanded once when it is opened: its macros draw from the shared pair.
    let mut journal_issue: Option<(usize, Vec<u8>)> = None;
    // F81's scroll of the open issue, its pending action and its 20 ms
    // cadence (real time).
    let mut issue_scroll = ffe_rs::journal_page::Scroll::open();
    let mut issue_action: Option<u8> = None;
    let mut issue_clock = 0.0f64;
    // The scripts' menu rows and title as last expanded (key, rows, title).
    let mut script_text_cache: (String, Vec<String>, String) = Default::default();
    let mut script_bulletin_transmission = String::new();

    let mut last_prompt = String::new();
    // `player+0xc6` bit 1: F1008's micrometeorite warning has been given.
    let mut gear_warned = false;
    // How much longer the last shot's beam is drawn.
    let mut beam_time = 0.0f64;
    // A landed ship's pose in its body's axes, and that body.
    let mut landed_pose: Option<(usize, ffe_rs::original_flight::LandedPose)> = None;
    // F152's whole-second events of the last frame: F1007 runs the autopilot's AI
    // states (F741-F746) from the event, after the flight step, so the command it
    // sets first acts on the next frame and holds until the next event.
    let mut autopilot_events = 0u32;
    // The sine table F1675 builds the dust's orientation with.
    let dust_sine = cache
        .asset("base:math/sine")
        .and_then(|bytes| ffe_core::model_math::SineTable::from_bytes(bytes).ok());
    // F1's view inside a station while docked (F1092's bay), not the board.
    let mut station_eye = false;
    // The galaxy map while it is closed, with the system it was opened in.
    let mut parked_galaxy = None;
    // The enhanced (flat) map while it is closed, with the system it was opened in.
    let mut parked_enhanced = None;
    let mut model_viewer: Option<ModelViewer> = None;
    // F1104/F917: the game-over screen. The death stream starts it from its own
    // destruction event; the current F953 path below uses the same API.
    let mut gameover: Option<GameOver> = None;
    let mut gameover_viewer: Option<ModelViewer> = None;
    // The flight view's station is the original model 74 when the cache has it;
    // otherwise the placeholder wireframe stays.
    // The original models and ship statistics are essential: without them the
    // ships fly with stand-in limits and the stations are wireframes. Only
    // `--dev` may continue on the placeholder (PAR-23).
    let mut scene = match ModelViewer::new(&cache) {
        Ok(scene) => Some(scene),
        Err(error) if options.dev => {
            eprintln!("Station model unavailable, using the placeholder: {error}");
            None
        }
        Err(error) => {
            return Err(format!(
                "The game's models could not be read from the game files ({error}). \
                 Check the game files in the launcher."
            ));
        }
    };
    if let Some(dir) = &options.capture_gameover {
        fs::create_dir_all(dir).map_err(|e| format!("Cannot create {}: {e}", dir.display()))?;
        gameover = Some(GameOver::tombstone(
            "JAMESON",
            ffe_rs::galaxy_map::date_short_text(0.0),
        ));
        gameover_viewer = ModelViewer::new(&cache).ok();
    }
    // The original's boot shows the intro until a start key. Scripted captures and
    // the smoke frame count skip it; --start sol is the development sandbox.
    let scripts = options.smoke_frames.is_some()
        || options.capture.is_some()
        || options.capture_planet.is_some()
        || options.capture_traffic.is_some()
        || options.capture_start.is_some()
        || options.capture_gameover.is_some()
        || options.capture_save.is_some();
    let mut boot = options.boot;
    // The start `--start` (the launcher's starting location) chose: the intro's
    // "any other key" arm and a restart with the intro skipped begin there.
    let chosen_start = match options.boot {
        Boot::NewGame(start_type) => start_type,
        Boot::Sandbox => ffe_rs::navigation::DEFAULT_START_TYPE,
    };
    let mut load_path = options.load.clone();
    let mut elite_ii = load_elite_ii(
        &cache,
        &options,
        prefs.display.graphics == ffe_rs::modern::Graphics::Modern,
    );
    if !options.skip_intro
        && !scripts
        && load_path.is_none()
        && matches!(options.boot, Boot::NewGame(_))
    {
        match run_intro(
            &mut window,
            &mut presenter,
            &prefs.display,
            &mut screen,
            scene.as_mut(),
            elite_ii.as_mut(),
            &mut sound,
            &save_dir,
            &mut session,
            chosen_start,
            &mut prefs.fullscreen,
            startup_loading,
        )? {
            IntroExit::Quit => return Ok(()),
            IntroExit::Start(start_type) => boot = Boot::NewGame(start_type),
            IntroExit::Load(path) => load_path = Some(path),
        }
        // The intro's Alt+Enter may have changed the window: it is already the one wanted.
        request = display::window_request(&prefs.display, prefs.fullscreen);
        if startup_loading {
            presenter.present_startup_loading(&mut window)?;
        }
    }
    let mut loaded = match &load_path {
        Some(path) => Some(
            saves::load_game(path)
                .map_err(|error| format!("Cannot load {}: {error}", path.display()))?,
        ),
        None => None,
    };
    if !options.dev {
        ffe_rs::boot::validate_assets(&cache)?;
        if let Some(save) = &loaded {
            ffe_rs::boot::validate_save(&cache, save)?;
        }
    }
    // F569's scan needs the model collision streams and the terrain tables. They
    // are borrowed from the cache for the whole run.
    let landing_library = ffe_rs::navigation::Library(&cache);
    let landing_tools = cache
        .asset("base:terrain/tables")
        .zip(cache.asset("base:terrain/maps"))
        .map(
            |(terrain_table, terrain_maps)| ffe_core::surface::SurfaceTools {
                shapes: &landing_library,
                terrain_table,
                terrain_maps,
                detail: ffe_core::surface::DEFAULT_DETAIL,
            },
        );
    let model_records = cache.asset("base:model/records").unwrap_or(&[]);
    let model_stats = cache.asset("base:ship/stats").unwrap_or(&[]);
    // The original's named craft (cache v11 names + v12 statistics); Page Up/Down
    // changes the player's ship.
    let ships = scene
        .as_ref()
        .map(|scene| ShipList::from_cache(&cache, scene))
        .unwrap_or_default();
    // The systems, their bodies and the autopilot (G, N, Backspace). The default
    // boot is F998's type 0 at Hope in Gateway; `--start 1` keeps Ross 154 and
    // `--start sol` the development sandbox for the existing screenshots.
    let mut nav = Some(
        if let Some(navigation) = loaded.as_ref().and_then(|save| save.navigation.as_ref()) {
            Navigator::from_save(&cache, navigation)?
        } else {
            match boot {
                Boot::NewGame(start_type) => ffe_rs::debug_start::navigator(
                    &cache,
                    start_type,
                    options.debug_start.as_ref(),
                )?,
                Boot::Sandbox => Navigator::new(&cache)?,
            }
        },
    );
    if loaded.is_none() {
        if let Some(nav) = nav.as_ref().filter(|nav| nav.new_game.is_some()) {
            let start = match boot {
                Boot::NewGame(start_type) => start_type,
                Boot::Sandbox => ffe_rs::navigation::DEFAULT_START_TYPE,
            };
            let (new_state, model) = ffe_rs::debug_start::new_commander(
                &cache,
                nav,
                start,
                options.debug_start.as_ref(),
            )?;
            state = new_state;
            original = Some(model);
        }
    }
    if loaded.is_some() && !options.dev {
        original = Some(ffe_rs::boot::resume_model(
            &cache,
            &state,
            nav.as_ref().ok_or("Source save has no navigator.")?,
            acceleration,
        )?);
    }
    if options.skip_intro {
        eprintln!("--skip-intro: the logo sequence and the credits are not shown.");
    }
    // F1910: the initial new game is on a starport pad, so the station bed is
    // requested once. (The original keeps re-sending its volume/pitch.)
    sound.set_ambient_sounds(settings::Enhancements::for_graphics(active_graphics).ambient_sounds);
    if nav.as_ref().is_some_and(|nav| nav.docked.is_some()) {
        sound.play_station_ambience(location_ambience(nav.as_ref()).unwrap_or_default());
    }
    // F998's new-game armament (the same four combat words in the type-0 and
    // type-1 arms): one 1MW pulse laser in the front mount, a class-2 drive and
    // 1 t of energy, plus the general equipment bits and two 0x82 missiles (the
    // equipment page's icons). The port has no outfitting yet, so the same
    // original loadout arms the sandbox too. A loaded commander keeps its save's
    // fitted equipment and damage words.
    if loaded.is_none() && matches!(boot, Boot::Sandbox) {
        state.combat = Combat::new_game();
        state.loadout = ffe_core::equipment::Loadout::new_game();
    }
    let mut was_docked = nav.as_ref().is_some_and(|nav| nav.docked.is_some());
    // A scripted undock for screenshots: start the launch sequence immediately.
    if let Some(dir) = &options.capture {
        fs::create_dir_all(dir).map_err(|e| format!("Cannot create {}: {e}", dir.display()))?;
        if let Some(nav) = nav.as_mut() {
            let _ = nav.begin_launch();
        }
    }
    // The default-start flow: the pad stays the landed view first, then the
    // script presses Escape/Escape/Escape/P/F4/F1/L and holds the set speed.
    let capture_start = options.capture_start.is_some();
    if let Some(dir) = &options.capture_start {
        fs::create_dir_all(dir).map_err(|e| format!("Cannot create {}: {e}", dir.display()))?;
    }
    // A scripted approach to the nearest planet for screenshots: put the ship a
    // few radii out on the same side as the starting station, flying the same
    // autopilot and original flight model the playable uses.
    let mut captured_planet: Option<String> = None;
    let mut capture_port = false;
    if let Some(dir) = &options.capture_planet {
        fs::create_dir_all(dir).map_err(|e| format!("Cannot create {}: {e}", dir.display()))?;
        if let Some(nav) = nav.as_mut() {
            let unit = ffe_rs::original_flight::UNITS_PER_FLIGHT_UNIT;
            let from = nav
                .docked
                .and_then(|index| nav.bodies.get(index))
                .map_or([0; 3], |station| station.position);
            let capture_target = std::env::var("FFE_CAPTURE_PLANET_BODY").ok();
            let nearest = nav
                .bodies
                .iter()
                .enumerate()
                .filter(|(_, body)| {
                    (body.kind == NavKind::Planet
                        || (capture_target.is_some() && body.kind == NavKind::Moon))
                        && capture_target
                            .as_ref()
                            .is_none_or(|name| body.name.eq_ignore_ascii_case(name))
                })
                .min_by(|a, b| {
                    distance(from, a.1.position).total_cmp(&distance(from, b.1.position))
                })
                .map(|(index, _)| index);
            if let Some(index) = nearest {
                let body = nav.bodies[index].clone();
                // Three radii out, on the station's side of the planet (the face the
                // launch shows), so the local star lights the same hemisphere.
                let out: [f64; 3] = std::array::from_fn(|k| (from[k] - body.position[k]) as f64);
                let length = out.iter().map(|v| v * v).sum::<f64>().sqrt().max(1.0);
                let reach =
                    (3.0 * body.radius as f64).max(ffe_rs::navigation::standoff(&body) * 1.5);
                let start: [f64; 3] = std::array::from_fn(|k| {
                    body.position[k] as f64 / unit + out[k] / length * reach / unit
                });
                state.mode = ffe_rs::flight::Mode::Flight;
                state.system_flight = true;
                state.position = start;
                state.axes = None;
                state.yaw = 0.0;
                state.pitch = 0.0;
                let mut model =
                    source_flight_model(&cache, scene.as_ref(), &state, acceleration, options.dev)?;
                model.teleport(start.map(|v| (v * unit) as i64));
                model.face(body.position);
                model.apply(&mut state);
                original = Some(model);
                nav.lock(index);
                nav.engage_locked();
                captured_planet = Some(body.name);
            }
        }
    }
    // A scripted NPC traffic frame: put the ship beside the spawned pirate,
    // labels on, and fire a shield hit and a kill through F953/F942.
    let mut captured_traffic = false;
    let mut capture_placed = false;
    if let Some(dir) = &options.capture_traffic {
        fs::create_dir_all(dir).map_err(|e| format!("Cannot create {}: {e}", dir.display()))?;
        // The camera and the frozen target are placed on the first flight frame
        // (the launch's F688 traffic spawn replaces the ships this block would
        // otherwise select); labels start on.
        captured_traffic = true;
    }
    // The station models' docking faces (their +z ends) and sizes, from the vertices.
    if let (Some(nav), Some(scene)) = (nav.as_mut(), scene.as_ref()) {
        for model in STATION_MODELS {
            let found = scene.find(model);
            nav.set_port_geometry(
                model,
                found.and_then(|m| m.front()),
                found.and_then(|m| m.radius()),
            );
        }
    }
    let mut paused = false;
    // The original's text-label flag: player struct +0xe9 bit 2 (DATA_008871 in
    // cplayer.txt's older naming), toggled by `l` or the console's labels icon.
    let mut labels = false;
    // enhancement-10: the port-only NPC targeting list. It is separate from
    // the original labels flag so closing it can drop the ship selected
    // through it without disturbing the `l` toggle used elsewhere.
    let mut combat_labels_open = false;
    // The flight view the list was opened in; a view change closes it.
    let mut combat_labels_view: Option<ViewMode> = None;
    // The ship the player picked from the list, so closing only drops that lock.
    let mut combat_labels_selection: Option<u32> = None;
    if captured_traffic {
        labels = true;
    }
    // The station the ship has just left: its hull is not a wall to the ship
    // until it is clear of the slot (F1088 leaves the player at the station).
    let mut launch_grace: Option<usize> = None;
    // enhancement-27: the station whose way out the ship is still in, and where the
    // last docking took hold of the ship.
    let mut left_station: Option<usize> = None;
    let mut docking_touch = None;
    // The station screen the commander is on (the services root by default).
    let mut dock = DockState::default();
    // The services board opened from a starport pad's landed view (`0x30`):
    // F4/F343 shows it over the view, and F1 (the console screen button) or the
    // port's Backspace returns to `0x30` without launching.
    let mut pad_board = false;
    // The port's transient note (docked screens draw it under the menu). It is
    // deliberately not the F271 log: port-only hints must not get a date stamp.
    let mut message = match nav.as_ref().and_then(|nav| {
        nav.docked
            .map(|index| (nav.bodies[index].name.as_str(), nav.bodies[index].kind))
    }) {
        Some((_, NavKind::Starport)) => String::new(),
        Some(_) => station::SERVICES_HINT.to_owned(),
        None => String::new(),
    };
    let mut commander = saves::Commander::default();
    if let Some(save) = loaded.take() {
        apply_save(
            &cache,
            scene.as_ref(),
            save,
            &mut state,
            &mut nav,
            &mut original,
            &mut dock,
            &mut acceleration,
            &mut commander,
            &mut message,
        )?;
        living_source = load_path.clone();
    }
    let mut last_mode = state.mode;
    // The scripted capture of the new game starts on the pad: the launch block
    // below sees a docked-to-flight change and places the model there.
    if options.capture.is_some() && nav.as_ref().is_some_and(|nav| nav.takeoff.is_some()) {
        state.mode = ffe_rs::flight::Mode::Flight;
        state.system_flight = true;
        last_mode = ffe_rs::flight::Mode::Docked;
    }
    // F994's start state posts no log message: the console shows only the
    // date and time and F1099's altitude/body text.
    if let Some(name) = &captured_planet {
        message = format!("Capture: autopilot to {name} from three radii.");
    }
    let mut last = Instant::now();
    let mut audio_last = last;
    let mut accumulator = 0.0;
    let mut frame_timer = ffe_core::FrameTimer::default();
    let mut frames = 0;
    // A scripted new-game capture stops a moment after F1031 clears the pad.
    let capture_takeoff =
        options.capture.is_some() && nav.as_ref().is_some_and(|nav| nav.takeoff.is_some());
    let mut takeoff_done_at: Option<usize> = None;
    // The default-start capture stops a moment after F1031 clears the pad.
    let mut start_clear_at: Option<usize> = None;
    let mut held_controls = input::HeldControls::default();
    // How lit the boosters are, eased up and down instead of switching.
    let mut boost_level = 0.0f32;
    // The CD video being shown, and what decides the next one: F320/F1031's
    // arrival flag (`DATA_005315`, initially set), whether the ship was at a
    // port last frame, and the station screen showing last frame.
    let mut fmv_player: Option<ffe_rs::fmv::Player> = None;
    let mut fmv_arrival = true;
    let mut fmv_was_docked = false;
    let mut fmv_screen: Option<StationScreen> = None;
    // Consume the intro/start key until it has been released.
    let trace_replay_state =
        session.replaying() && std::env::var_os("FFE_TRACE_REPLAY_STATE").is_some();
    let replay_start_port = nav
        .as_ref()
        .and_then(|nav| Some((nav.current_system_code(), nav.docked?, nav.new_game?.bay)));
    held_controls.disarm(&window.get_keys());
    let mut enter_was_down = false;
    let mut debug = debug_cheats::Debug::new(options.debug_console, &options.root, &cache);
    while window.is_open() && !session.should_exit() {
        let enhancements = settings::Enhancements::for_graphics(active_graphics);
        let new_hyperspace_sound = enhancements.hyperspace_streaks
            && streak_sound
                .get_or_insert_with(|| {
                    use ffe_rs::enhancements::hyperspace::sound::{Clips, HyperspaceSound};
                    HyperspaceSound::new(art.as_ref().map(Clips::load).and_then(|clips| {
                        clips
                            .map_err(|error| eprintln!("hyperspace sounds: {error}"))
                            .ok()
                    }))
                })
                .ready();
        presenter.set_glass(enhancements.glass_dashboard);
        sound.set_weapon_sounds(enhancements.weapon_sounds);
        sound.set_ambient_sounds(enhancements.ambient_sounds);
        let real_now = Instant::now();
        let real_dt = real_now.duration_since(last).as_secs_f64().min(0.1);
        last = real_now;
        // Music and effects follow the wall clock. `last` is reset by the pause
        // and preference-page paths (so the game does not catch up), which would
        // leave the song with a near-zero step per frame and freeze it.
        let audio_dt = real_now.duration_since(audio_last).as_secs_f64().min(0.5);
        audio_last = real_now;
        // This frame's input and time: live, or the next recorded frame.
        // A game controller's keys join the live frame before it is recorded.
        let preset = input::Preset::from_modern(prefs.modern);
        // The Custom scheme (the launcher's Settings > Controls): its bindings, from the
        // keyboard, the controller and the joystick, deliver the game keys before the frame is
        // recorded. While flying with nothing open, the default keys of every action are taken
        // away so a rebound action no longer answers to its old keys.
        let custom_flying = prefs.custom
            && !debug.holds_keys()
            && state.mode == ffe_rs::flight::Mode::Flight
            && !prefs.open
            && !paused
            && !pad_board
            && !status_page
            && state.death.is_none()
            && model_lab.is_none()
            && model_viewer.is_none()
            && galaxy.is_none()
            && enhanced_map.is_none()
            && system_map.is_none()
            && nav.as_ref().is_none_or(|nav| nav.view == NavView::Closed);
        let custom_controls = prefs.custom.then_some(&stored_config.custom_controls);
        let mut inp = session.frame_with(&mut window, real_dt, |frame| match custom_controls {
            Some(custom) => gamepads.apply_custom(
                custom,
                custom_flying,
                &mut frame.down,
                &mut frame.pressed,
                &mut frame.repeated,
            ),
            None => gamepads.apply(preset, &mut frame.down, &mut frame.pressed),
        });
        // Home or Ctrl+G switches the graphics engine. The enhanced galaxy map and
        // the system map use Home themselves, so only Ctrl+G switches there.
        let graphics_shortcut =
            inp.take_graphics_shortcut(enhanced_map.is_none() && system_map.is_none());
        let toggle_graphics = graphics_shortcut && !graphics_shortcut_held;
        graphics_shortcut_held = graphics_shortcut;
        // The debug console takes its keys before the game sees them.
        if let Some(line) = debug.input(&mut inp) {
            let moved = nav.as_mut().map(|nav| {
                debug.run(
                    &line,
                    &mut debug_cheats::World {
                        cache: &cache,
                        state: &mut state,
                        nav,
                        original: &mut original,
                        acceleration,
                        ships: &ships,
                        art: model_art.as_ref(),
                    },
                )
            });
            if let Some(mode) = debug.take_weather() {
                screen.weather_override = mode;
            }
            if moved == Some(debug_cheats::Effect::Moved) {
                // Nothing of the last place goes with the ship.
                views = ViewState::default();
                dock = DockState::default();
                acceleration = 0;
                if let Some(model) = original.as_mut() {
                    model.set_time_acceleration(0);
                }
                status_page = false;
                station_eye = false;
                pad_board = false;
                engines_page = false;
                in_transit = None;
                jump_charge = None;
                jump_aim = None;
                route_legs.clear();
                staged_route.clear();
                landed_pose = None;
                launch_grace = None;
                galaxy = None;
                parked_galaxy = None;
                paused = false;
                fmv_player = None;
                last_mode = state.mode;
                was_docked = nav.as_ref().is_some_and(|nav| nav.docked.is_some());
                accumulator = 0.0;
            }
        }
        if let Some(nav) = nav.as_mut() {
            debug.before_step(&mut debug_cheats::World {
                cache: &cache,
                state: &mut state,
                nav,
                original: &mut original,
                acceleration,
                ships: &ships,
                art: model_art.as_ref(),
            });
        }
        if !prefs.custom {
            inp.remap(&bindings);
        }
        let measured = inp.dt;
        // The planet capture is scripted: a fixed 0.1 s (the original model's
        // largest frame) per presented frame, so the approach takes minutes of
        // world time in a minute of wall time.
        let elapsed = if options.capture_planet.is_some() {
            0.1
        } else if options.capture_gameover.is_some() || options.capture_start.is_some() {
            1.0 / 50.0
        } else {
            measured
        };
        // enhancement-7 (fix 6): the Thargoid station's YES/NO rows starve
        // while time is accelerated, so a docked mission dialogue holds the
        // frame at 1x and the acceleration keys are ignored below. Off, the
        // selected step applies unchanged.
        let mission_dialogue = enhancements.mission_fixes
            && nav.as_ref().is_some_and(|nav| nav.docked.is_some())
            && state
                .scripts
                .as_ref()
                .is_some_and(|scripts| scripts.engine.menu.active);
        if mission_dialogue && acceleration != 0 {
            acceleration = 0;
            if let Some(model) = original.as_mut() {
                model.set_time_acceleration(0);
            }
        }
        let modern_dogfights = active_graphics == ffe_rs::modern::Graphics::Modern;
        let dogfight_at_1x = modern_dogfights
            && nav.as_ref().is_some_and(|nav| {
                nav.docked.is_none()
                    && !nav.landed_view()
                    && nav
                        .dogfight_threat(ship_position(&original, &state))
                        .is_some()
            });
        if dogfight_at_1x && acceleration != 0 {
            acceleration = 0;
            if let Some(model) = original.as_mut() {
                model.set_time_acceleration(0);
            }
        }
        let frame_acceleration = if mission_dialogue { 0 } else { acceleration };
        if let Some(model) = original.as_mut() {
            if model.acceleration_step() < frame_acceleration {
                model.set_time_acceleration(frame_acceleration);
            }
        }
        // F1418: this frame's whole milliseconds become the system and
        // accelerated tic deltas once, and every gameplay system below reads
        // that one value (PAR-12).
        let frame = frame_timer.advance(
            elapsed,
            ffe_rs::console::TIME_ACCELERATION
                [frame_acceleration.min(ffe_rs::console::TIME_ACCELERATION.len() - 1)],
        );
        // F917's game-over screen owns the frame until its loop ends. The death
        // stream starts it; the F953 path below is the current trigger. Input,
        // flight and traffic stay frozen, as in the original's state 0x2c.
        if let Some(mut game) = gameover.take() {
            let tics = (elapsed * ffe_rs::original_flight::TICS_PER_SECOND) as i64;
            game.tick(tics);
            // Port extension (owner request): the RIP screen is skippable. A
            // fresh click or any new key press ends F917's loop at once and
            // restarts the default new game at Hope as a new commander, with
            // the intro skipped. A button already held when the screen
            // appeared is not a click, and the scripted captures and replays
            // keep the original timing (their evidence must not change).
            let mouse_down_now = inp.get_mouse_down(MouseButton::Left);
            let restart = !game.is_finished()
                && options.capture_gameover.is_none()
                && !session.replaying()
                && inp.is_active()
                && game_over_restart_edge(
                    !inp.get_keys_pressed(KeyRepeat::No).is_empty(),
                    mouse_down_now,
                    mouse_was_down,
                );
            mouse_was_down = mouse_down_now;
            if restart {
                game.abort();
            }
            if game.is_finished() {
                if options.capture_gameover.is_some() {
                    break;
                }
                // F918(1)/F917 longjmps to the front end, which is the intro.
                // The restart shortcut skips that screen and takes the same
                // `IntroExit::Start` new-commander reset the intro's start
                // choice does, so there is only one reset path.
                let exit = if game_over_shows_intro(restart, options.skip_intro, scripts) {
                    run_intro(
                        &mut window,
                        &mut presenter,
                        &prefs.display,
                        &mut screen,
                        scene.as_mut(),
                        elite_ii.as_mut(),
                        &mut sound,
                        &save_dir,
                        &mut session,
                        chosen_start,
                        &mut prefs.fullscreen,
                        false,
                    )?
                } else {
                    IntroExit::Start(chosen_start)
                };
                request = display::window_request(&prefs.display, prefs.fullscreen);
                match exit {
                    IntroExit::Quit => return Ok(()),
                    IntroExit::Start(start_type) => {
                        boot = Boot::NewGame(start_type);
                        let debug = options.debug_start.as_ref();
                        nav = Some(match boot {
                            Boot::NewGame(start_type) => {
                                ffe_rs::debug_start::navigator(&cache, start_type, debug)?
                            }
                            Boot::Sandbox => Navigator::new(&cache)?,
                        });
                        let new_nav = nav.as_ref().ok_or("New-game navigation is unavailable.")?;
                        let (new_state, model) =
                            ffe_rs::debug_start::new_commander(&cache, new_nav, start_type, debug)?;
                        state = new_state;
                        original = Some(model);
                        // A new commander after GAME OVER starts as the first
                        // boot does (PAR-24): no ranks or slots carry over.
                        commander = saves::Commander::default();
                        living = None;
                        living_source = None;
                        views = ViewState::default();
                        dock = DockState::default();
                        acceleration = 0;
                        message = "New game.".to_owned();
                    }
                    IntroExit::Load(path) => {
                        let loaded = saves::load_game(&path)?;
                        living = None;
                        living_source = Some(path.clone());
                        apply_save(
                            &cache,
                            scene.as_ref(),
                            loaded,
                            &mut state,
                            &mut nav,
                            &mut original,
                            &mut dock,
                            &mut acceleration,
                            &mut commander,
                            &mut message,
                        )?;
                        views = ViewState::default();
                    }
                }
                gameover_viewer = None;
                status_page = false;
                // The rest of the first boot's per-game state (PAR-24).
                // A prior commander's scripts, messages and station/video UI
                // must not leak into the newly initialized source world.
                // Recreate presentation state too: palette/jitter, cached
                // target marks and the old commander's F271 ring all reset.
                screen = Screen::new(&cache)?;
                screen.set_local_art(model_art.as_ref());
                screen.load_npc_icons(art.as_ref());
                screen.set_system_map_art(model_art.as_ref());
                screen.enable_streamed_terrain(cache.clone());
                log_channel = Channel::default();
                pending_log = PendingLog::default();
                last_prompt.clear();
                last_dock_screen = None;
                reopen_board = false;
                script_ships.clear();
                script_system = 0;
                script_view_changed = false;
                script_clock = None;
                script_watched = None;
                journal_issue = None;
                issue_scroll = ffe_rs::journal_page::Scroll::open();
                issue_action = None;
                issue_clock = 0.0;
                script_text_cache = Default::default();
                status_spin = 0.0;
                station_eye = false;
                pad_board = false;
                fmv_player = None;
                fmv_arrival = true;
                fmv_was_docked = false;
                fmv_screen = None;
                was_docked = nav.as_ref().is_some_and(|nav| nav.docked.is_some());
                accumulator = 0.0;
                frame_timer = ffe_core::FrameTimer::default();
                engines_page = false;
                status_section = 0;
                status_next = 0;
                equipment_scroll = 0;
                in_transit = None;
                // A charge or route set up before the load belongs to the old game.
                jump_charge = None;
                jump_aim = None;
                route_legs.clear();
                staged_route.clear();
                landed_pose = None;
                gear_warned = false;
                beam_time = 0.0;
                targeter = ffe_rs::targeter::Arming::default();
                launch_grace = None;
                galaxy = None;
                parked_galaxy = None;
                paused = false;
                labels = false;
                combat_labels_open = false;
                combat_labels_view = None;
                combat_labels_selection = None;
                reset_transition_input(
                    &mut held_controls,
                    &inp.get_keys(),
                    &mut held_since,
                    &mut mouse_accumulator,
                    &mut mouse_point,
                    &mut mouse_was_down,
                    &mut right_was_down,
                );
                last_mode = state.mode;
                if nav.as_ref().is_some_and(|nav| nav.docked.is_some()) {
                    sound
                        .play_station_ambience(location_ambience(nav.as_ref()).unwrap_or_default());
                }
            } else {
                if let Some(viewer) = gameover_viewer.as_mut() {
                    // Modern graphics draw the tombstone on the GPU; the scripted
                    // capture keeps the original's frame.
                    screen.capture = prefs.display.graphics == ffe_rs::modern::Graphics::Modern
                        && options.capture_gameover.is_none()
                        && presenter.gpu_available();
                    let drawn = game.draw(&mut screen, viewer);
                    screen.capture = false;
                    drawn?;
                }
                if let Some(dir) = &options.capture_gameover {
                    if frames % 20 == 0 {
                        write_shot(dir, &format!("gameover-{frames:04}.ppm"), &screen);
                    }
                }
                gameover = Some(game);
            }
            present_screen(
                &mut window,
                &mut presenter,
                &mut screen,
                &prefs.display,
                true,
            )?;
            frames += 1;
            if options.smoke_frames.is_some_and(|limit| frames >= limit)
                || (options.capture_gameover.is_some() && frames >= 700)
            {
                break;
            }
            continue;
        }
        // F1904/F232/F919: advance the song and restart the front-end theme or
        // the continuous-music selection when the current song is done.
        let scripted = options.capture_planet.is_some()
            || options.capture_gameover.is_some()
            || options.capture_start.is_some()
            || session.replaying();
        // Missile beeps: the closest threat to us and our closest missile to
        // its target. They quicken as either closes.
        let (incoming, outgoing) = nav
            .as_ref()
            .filter(|_| state.mode == ffe_rs::flight::Mode::Flight && !prefs.open && !paused)
            .map_or((None, None), missile_ranges);
        sound.missile_ranges(incoming, outgoing);
        sound.tick(std::time::Duration::from_secs_f64(if scripted {
            elapsed
        } else {
            audio_dt
        }));
        // Port extension: a display change (a page row, a saved value or
        // Alt+Enter) reopens the window because minifb 0.28 has no live resize
        // or full-screen call. The old window is dropped only after the new one
        // opens, so a failure leaves the game running.
        // The engines share the game's frame, state and clock: the switch is
        // presentation only.
        if inp.is_active() && toggle_graphics {
            prefs.display.graphics = prefs.display.graphics.flipped();
        }
        let wanted = display::window_request(&prefs.display, prefs.fullscreen);
        if wanted != request {
            let fresh = display::open_window(WINDOW_TITLE, wanted)?;
            drop(window);
            window = fresh;
            request = wanted;
            presenter.reset();
            held_controls.disarm(&inp.get_keys());
            mouse_point = None;
            mouse_was_down = false;
            right_was_down = false;
            middle_was_down = false;
        }
        let active = inp.is_active();
        let keys_down = inp.get_keys();
        let controls_enabled = active
            && !prefs.open
            && !paused
            && !pad_board
            && state.death.is_none()
            && model_lab.is_none()
            && model_viewer.is_none()
            && nav.as_ref().is_none_or(|nav| nav.view == NavView::Closed);
        held_controls.update(
            &keys_down,
            &inp.get_keys_pressed(KeyRepeat::No),
            controls_enabled,
        );
        // Classic supports right-button steering. Either preset can toggle
        // "Mouse always steers" with the middle button.
        //
        // The movement is counted in real client pixels, the port's stand-in for the
        // mouse counts ("mickeys") the original reads: JJFFE adds the device's raw
        // relative counts (`InputMouseReadMickeys`, sensitivity 100) to the steering
        // accumulator whatever the window size. Counting the 320x200 picture's
        // logical pixels instead made the ship steer about four times slower (a
        // logical pixel is four real ones in the default window) and lost every move
        // under one logical pixel.
        let raw_point = if active {
            inp.get_unscaled_mouse_pos(MouseMode::Pass)
                .map(|(x, y)| (x.round() as i32, y.round() as i32))
        } else {
            None
        };
        // The mouse's own counts where the window gives them (Windows raw input, the
        // original's mickeys); otherwise the pointer's movement.
        let raw_mouse_counts = inp.raw_mouse_counts();
        let (mouse_dx, mouse_dy) = match (raw_mouse_counts, raw_point, mouse_point) {
            (Some(counts), _, _) => counts,
            (None, Some(now), Some(before)) => (now.0 - before.0, now.1 - before.1),
            _ => (0, 0),
        };
        // An inactive window restarts the delta so re-entering cannot snap the ship.
        mouse_point = raw_point;
        let right_down = controls_enabled && inp.get_mouse_down(MouseButton::Right);
        let mouse_pressed = right_down && !right_was_down;
        if mouse_pressed {
            // The press frame's delta is discarded: a fresh hold starts at zero.
            mouse_accumulator.reset();
        }
        right_was_down = right_down;
        let middle_down = controls_enabled && inp.get_mouse_down(MouseButton::Middle);
        // The middle button always toggles mouse steering in flight, under any
        // input preset: on, a left click fires the laser.
        let mouse_toggled =
            middle_down && !middle_was_down && state.mode == ffe_rs::flight::Mode::Flight;
        if mouse_toggled {
            prefs.mouse_steer = !prefs.mouse_steer;
            mouse_accumulator.reset();
            message = format!(
                "Mouse steering {}.",
                if prefs.mouse_steer { "on" } else { "off" }
            );
        }
        middle_was_down = middle_down;
        let toggle_steer = input::modern_mouse_steer(
            prefs.mouse_steer,
            controls_enabled,
            state.mode == ffe_rs::flight::Mode::Flight,
        );
        let classic_steer = !prefs.modern && right_down;
        let mouse_steer = input::MouseSteer {
            held: toggle_steer || classic_steer,
            dx: if mouse_pressed || mouse_toggled {
                0
            } else {
                mouse_dx
            },
            dy: if mouse_pressed || mouse_toggled {
                0
            } else {
                mouse_dy
            },
        };
        let mouse_flight = mouse_steer.held && state.mode == ffe_rs::flight::Mode::Flight;
        mouse_accumulator.update(mouse_steer);
        let recenter_mouse = (debug.looking() && active)
            || (classic_steer && state.mode == ffe_rs::flight::Mode::Flight)
            || (toggle_steer && raw_mouse_counts.is_none());
        window.confine_cursor(toggle_steer && !session.replaying());
        let hide_pointer = recenter_mouse || toggle_steer;
        if hide_pointer {
            if !cursor_hidden {
                window.set_cursor_visibility(false);
                cursor_hidden = true;
            }
            // The next frame measures from where the cursor really landed, not
            // the pre-warp point, so the re-centre must not read as a mouse
            // jump. It is the client centre, not an assumed point: any other
            // point makes every frame read the same offset as movement, and the
            // ship turns by itself ("RMB rotates ship constantly"). A replay
            // keeps the recorded positions.
            if recenter_mouse && !session.replaying() {
                if let Some((x, y)) = window.warp_cursor_to_center() {
                    mouse_point = Some((x.round() as i32, y.round() as i32));
                }
            }
        } else if cursor_hidden {
            window.set_cursor_visibility(true);
            cursor_hidden = false;
        }
        // Persist every applied preference page in one atomic versioned file.
        // Full-screen stays session-only and is deliberately not written.
        let mut next_config = config_from_prefs(&prefs, &stored_config);
        // Only an engine that has shown a frame is remembered.
        next_config.display.graphics = active_graphics;
        if next_config != stored_config {
            if next_config.modern != stored_config.modern {
                mouse_accumulator.reset();
                held_controls.disarm(&keys_down);
            }
            stored_config = next_config;
            // A replay runs with the recording's preferences; never write them
            // over the player's own.
            if !session.replaying() {
                if let Err(error) = settings::save_config(&save_dir, &stored_config) {
                    eprintln!("SETTINGS: {error}");
                }
            }
        }
        let pressed = |key| inp.is_key_pressed(key, KeyRepeat::No);
        // F1104's death sequence: the external-view hold, then F917's spinning
        // tombstone. Flight controls and traffic stay held throughout; F1107's
        // timeout starts the screen. There are no game-over options here: the
        // tombstone ends by returning to the front end (the intro's choices).
        if let Some(value) = state.death.as_mut() {
            if value.phase == death::DeathPhase::Exploding {
                // Modern over a planet: the orbit swings the eye under the ground
                // (the surface curves up with distance), so look down from above
                // and pull slowly back instead. Classic and space keep F1107's
                // orbit.
                let at = value
                    .reference
                    .map_or(state.position, |reference| reference.position);
                let altitude = nav.as_ref().and_then(|nav| {
                    nav.bodies
                        .iter()
                        .filter(|body| {
                            matches!(
                                body.kind,
                                ffe_rs::navigation::Kind::Planet | ffe_rs::navigation::Kind::Moon
                            )
                        })
                        .map(|body| {
                            let unit = ffe_rs::original_flight::UNITS_PER_FLIGHT_UNIT;
                            let centre: [f64; 3] = body.position.map(|v| v as f64 / unit);
                            let radius = body.inner_radius as f64 / unit;
                            let away = (0..3)
                                .map(|k| (at[k] - centre[k]).powi(2))
                                .sum::<f64>()
                                .sqrt();
                            away - radius
                        })
                        .min_by(f64::total_cmp)
                });
                // About 10 km: close enough that the orbit can cut the surface.
                let near_ground = altitude.is_some_and(|altitude| altitude < 1_030.0);
                if active_graphics == ffe_rs::modern::Graphics::Modern && near_ground {
                    views.lock_external = true;
                    views.external.pitch = 0x3000;
                    // Slow zoom out: the distance grows by e in six seconds.
                    let grow = (f64::from(views.external.distance).abs() * elapsed / 6.0) as i32;
                    views.external.distance = views.external.distance.saturating_sub(grow);
                } else {
                    views.external.yaw = death::orbit_yaw(views.external.yaw, elapsed);
                }
            }
            value.tick(elapsed);
        }
        let death_control = state.death.is_some();
        if trace_flight
            && (session.total * 2.0).floor() != ((session.total - elapsed) * 2.0).floor()
        {
            eprintln!(
                "trace state t={:.1} mode={:?} dead={} ship={} drive={}/{} hull={:?} docked={:?} landed={:?} sequence={} dust={} alt={} locked={:?} log={:?}",
                session.total,
                state.mode,
                death_control,
                state.ship,
                state.loadout.drive,
                state.combat.drive,
                state.hull,
                nav.as_ref()
                    .and_then(|nav| nav.docked)
                    .and_then(|i| nav.as_ref().map(|n| n.bodies[i].name.clone())),
                nav.as_ref().and_then(|nav| nav.landed_state()),
                nav.as_ref().is_some_and(|nav| nav.sequence.is_some()),
                nav.as_ref().map_or(0, |nav| nav.dust.particles().len()),
                nav.as_ref().map_or(-1, |nav| nav.altitude),
                nav.as_ref()
                    .map(|nav| (nav.locked, nav.locked_ship().map(|ship| ship.id))),
                message,
            );
        }
        // F152/F224: the game clock runs every frame the simulation is live, in
        // every module (flight, the pad, the landed view, stations and the
        // services board). It used to be advanced only inside the original
        // flight model's branch, so the green date froze whenever there was no
        // model to tick. Time acceleration scales it; pause, the preference
        // pages, focus loss and the death/game-over hold stop it.
        let mut transit_over = false;
        // F152's whole-second events this frame (event 6: F1007/F938). The day
        // fraction advances by the frame's accelerated tics, or in hyperspace by
        // the transit's clock step; the marker follows it in every module, and
        // the flight step below applies the events.
        let mut event_seconds = 0;
        // Pause takes effect for the whole simulation at once. Escape, P and the
        // meter flip `paused` later in the frame, after this clock step has moved
        // every body; the flight step (which re-seats the ship on its body and
        // refreshes the camera's position) then skipped itself on the new value,
        // so the first paused frame drew the planet one frame ahead of the ship:
        // on a moving planet the eye ended up under the ground. Every simulation
        // gate from here to the draw reads this frame-start value instead.
        // A station's screens (the board, market, yard, map) never pause: a pause
        // left on there froze the board's buttons, and Escape, P and the meter's
        // pause key are ignored while docked or on a pad board.
        if state.mode == ffe_rs::flight::Mode::Docked || pad_board {
            paused = false;
        }
        let at_station = state.mode == ffe_rs::flight::Mode::Docked || pad_board;
        let sim_paused = paused;
        // F120 holds the game clock while a CD video plays (`DATA_007706 = 0`).
        if clock_runs(
            active,
            sim_paused || fmv_player.is_some(),
            prefs.open,
            death_control,
            model_lab.is_some(),
            model_viewer.is_some(),
        ) {
            // enhancement-15: the drive charges in game-clock frames only.
            if let Some(charge) = jump_charge.as_mut() {
                charge.advance(elapsed);
            }
            let clock_before = nav.as_ref().map(|nav| nav.clock);
            if let Some(nav) = nav.as_mut() {
                // enhancement-7: the mission fixes are read at the frame
                // boundary; off, every path below is the original one.
                nav.mission_fixes = enhancements.mission_fixes;
                // enhancement-21: living ships give way to the player at
                // traffic control.
                nav.living_gives_way = enhancements.living_galaxy;
                // enhancement-30: a refused clearance request stays queued and
                // is asked again as time runs.
                nav.docking_queue = enhancements.docking_queue;
                // Modern-only pirate outposts in lawless systems with no port.
                nav.pirate_outposts = prefs.display.graphics == ffe_rs::modern::Graphics::Modern;
                // Docking Options: the approach distances, for both autopilot
                // paths (index 0 keeps F741's own offset words).
                nav.station_approach_km = (prefs.station_approach > 0)
                    .then(|| ffe_rs::prefs::STATION_APPROACH_KM[prefs.station_approach]);
                nav.starport_approach_km = (prefs.starport_approach > 0)
                    .then(|| ffe_rs::prefs::STARPORT_APPROACH_KM[prefs.starport_approach]);
                if nav.transit.is_some() {
                    // F908's mode 4: the clock runs at the hyperspace rate until
                    // the arrival time, which ends the transit (F1066/F1094).
                    transit_over = nav.transit_step(&cache, elapsed);
                    // enhancement-12: the original plays its one sample at the start of
                    // a jump; a longer transit (a route, a far star) plays it again
                    // until the last second, so the sound lasts as long as the tunnel.
                    if (enhancements.enhanced_galaxy_map || enhancements.hyperspace_streaks)
                        && !new_hyperspace_sound
                    {
                        hyperspace_sound_left -= elapsed;
                        let real_left = nav.transit.map_or(0.0, |t| t.real_seconds_left());
                        if hyperspace_sound_left <= 0.0 && real_left > 1.0 {
                            sound.play(Cue::Hyperspace);
                            hyperspace_sound_left = HYPERSPACE_SAMPLE_SECONDS;
                        }
                    }
                    let step = clock_before.map_or(0.0, |before| nav.clock - before);
                    event_seconds = state
                        .combat
                        .second_events(ffe_rs::navigation::clock_fraction_units(step));
                } else {
                    event_seconds = state.combat.second_events(frame.tics);
                    nav.advance(&cache, frame.seconds());
                    // F688: a system's traffic exists from the moment the
                    // player is in it (the reference's new game already has
                    // ships at the start pad). The jump arrival and station
                    // launch also ask; `spawn_traffic` runs once per system.
                    let at = ship_position(&original, &state);
                    let forward = ship_axes(&state)[2];
                    nav.spawn_system_traffic(&cache, at, forward, thargoid_limit(&state));
                }
                // The mission scripts and journals: F59/F90 on every new day,
                // F90's docking message when the ship has just docked.
                if let Some(assets) = script_assets.as_ref() {
                    let crossed = nav.take_crossed_days();
                    let docked = nav.docked.is_some();
                    let arrived = docked && !was_docked;
                    was_docked = docked;
                    // F60's time ticks: the game tics since the last frame.
                    let clock = nav.clock();
                    let tics = script_clock
                        .map_or(0.0, |last| (clock - last).clamp(0.0, 86_400.0) * 49_710.0)
                        as u32;
                    script_clock = Some(clock);
                    let places = ffe_rs::scripts::places(nav);
                    let ((), posts) = ffe_rs::scripts::with_all(
                        &mut state,
                        nav,
                        &cache,
                        |scripts, hooks, today| {
                            // A new game, a new commander after GAME OVER, or a
                            // save from before the scripts: F57's new game first.
                            if scripts.is_none() {
                                match ffe_rs::scripts::new_game(assets, hooks, docked) {
                                    Ok(made) => *scripts = Some(made),
                                    Err(error) => eprintln!("mission scripts: {error}"),
                                }
                            }
                            let Some(scripts) = scripts.as_mut() else {
                                return;
                            };
                            // F339: leaving the station closes the scripts' screen.
                            if !docked {
                                scripts.engine.menu.active = false;
                            }
                            // F1125: a view change pulses global 0 with 4 so the
                            // missions that check `G0 == 4` update (enhancement-7
                            // fix 2). The input that changed the view queued it.
                            if script_view_changed {
                                script_view_changed = false;
                                if let Err(error) =
                                    scripts.engine.camera_changed(&assets.image, hooks)
                                {
                                    eprintln!("mission scripts: {error}");
                                }
                            }
                            if let Err(error) = scripts.time(&assets.image, hooks, today, tics) {
                                eprintln!("mission scripts: {error}");
                            }
                            // F909, F994/F1007 and the mode changes: event 1
                            // for each watched player value that changed.
                            let watched = hooks.watched();
                            if let Some(last) = script_watched.replace(watched) {
                                for ((case, now), was) in
                                    ffe_rs::scripts::WATCHED.into_iter().zip(watched).zip(last)
                                {
                                    if now == was {
                                        continue;
                                    }
                                    if let Err(error) =
                                        scripts.player_changed(&assets.image, hooks, today, case)
                                    {
                                        eprintln!("mission scripts: {error}");
                                    }
                                }
                            }
                            if let Err(error) = ffe_rs::scripts::days(
                                scripts, assets, hooks, &crossed, docked, &places,
                            ) {
                                eprintln!("mission scripts: {error}");
                            }
                            if arrived {
                                scripts.docked();
                            }
                        },
                    );
                    for post in posts {
                        pending_log.add(Source::Journal, post);
                    }
                    // What the scripts asked for: their ships, canisters,
                    // placements, damage, names and contracts.
                    let at = ship_position(&original, &state);
                    let made = ffe_rs::scripts::apply(&mut state, nav, &cache, at);
                    // F669 raises event 0x17 for each attacker it makes.
                    for id in made {
                        if let Some((Err(error), _)) = ffe_rs::scripts::with_hooks(
                            &mut state,
                            nav,
                            &cache,
                            |scripts, hooks, today| {
                                scripts.raise(&assets.image, hooks, today, 0x17, 0, id)
                            },
                        ) {
                            eprintln!("mission scripts: {error}");
                        }
                    }
                    // F770: a script's attacker that has closed on its target
                    // attacks (event 0x17) and hails the player (0x98d0).
                    for (id, seed, hails) in ffe_rs::scripts::approaches(nav, at) {
                        if let Some((Err(error), _)) = ffe_rs::scripts::with_hooks(
                            &mut state,
                            nav,
                            &cache,
                            |scripts, hooks, today| {
                                scripts.raise(&assets.image, hooks, today, 0x17, 0, id)
                            },
                        ) {
                            eprintln!("mission scripts: {error}");
                        }
                        if hails {
                            // F1903 stops the song; JJFFE's combat velocity.
                            sound.stop_song();
                            let sheltered = sheltered_frame(nav);
                            if let Some(model) = original.as_mut() {
                                model.setup_combat_velocity(sheltered);
                            }
                        }
                        if let (true, Some(messages)) = (hails, script_messages.as_ref()) {
                            let mut entry = ffe_core::script::menu::Entry {
                                code: 0x98d0,
                                ..Default::default()
                            };
                            entry.words = [seed; 3];
                            let station = nav.docked.unwrap_or(0);
                            for line in ffe_rs::scripts::expand_all(
                                &mut state,
                                nav,
                                &cache,
                                station,
                                assets,
                                messages,
                                &commander.name,
                                &[entry],
                            ) {
                                pending_log.add(Source::Script, line);
                            }
                        }
                    }
                    // F924/F61: every object that has left the game since the
                    // last frame (destroyed, jumped out, scooped or cleared).
                    // enhancement-7 (fix 1): a hyperspace jump cleared the old
                    // system's objects (F909) rather than destroying them, so
                    // the jump itself does not report a kill; the mission target
                    // is credited when it is actually destroyed in the new
                    // system.
                    let system = nav.current_code();
                    // A mis-jump removes the old system's objects in place
                    // (F909 returns to deep space without building another
                    // system), so it counts as a system change too.
                    let system_changed = system != script_system || nav.deep_space;
                    script_system = system;
                    let present = ffe_rs::scripts::present(nav);
                    let gone = ffe_rs::enhancements::mission_fixes::removed(
                        &script_ships,
                        &present,
                        enhancements.mission_fixes && system_changed,
                    );
                    script_ships = present;
                    for id in gone {
                        if let Some((Err(error), _)) = ffe_rs::scripts::with_hooks(
                            &mut state,
                            nav,
                            &cache,
                            |scripts, hooks, today| {
                                scripts.object_removed(&assets.image, hooks, today, id)
                            },
                        ) {
                            eprintln!("mission scripts: {error}");
                        }
                    }
                }
            }
        }
        // enhancement-15: the ramp-up, drone and ramp-down clips follow the transit's clock.
        if let Some(streak_sound) = streak_sound.as_mut() {
            streak_sound.update(
                sound.audio_mut(),
                jump_charge.is_some() && enhancements.hyperspace_streaks,
                nav.as_ref()
                    .and_then(|nav| nav.transit)
                    .filter(|_| enhancements.hyperspace_streaks)
                    .map(|transit| transit.real_seconds()),
            );
        }
        // F1094: the jump time has run out. Mode 0 again at 1x (F217), the ship
        // moving at 0x71b7 (along its nose, EXP-065); the system's traffic
        // arrives with it, and F1094 leaves the exit cloud (model 0x9a, AI
        // state 0x1e) at the arrival point.
        if transit_over {
            if let Some(nav) = nav.as_mut() {
                nav.transit = None;
                acceleration = 0;
                if let Some(model) = original.as_mut() {
                    model.set_time_acceleration(0);
                    // EXP-065: F1094 writes 0x71b7 to the system's z word
                    // whatever the heading, so a ship that jumped facing away
                    // from +z slid out of the cloud tail first. The same speed
                    // goes along the ship's nose (its Q31 forward row).
                    let forward = model.player().motion.orientation[2];
                    model.leave_hyperspace(forward.map(|component| {
                        ((i64::from(component) * i64::from(HYPERSPACE_EXIT_SPEED)) >> 31) as i32
                    }));
                    model.apply(&mut state);
                }
                let at = ship_position(&original, &state);
                let forward = ship_axes(&state)[2];
                nav.spawn_system_traffic(&cache, at, forward, thargoid_limit(&state));
                // F1094: the exit cloud at the arrival point. It copies the player's
                // game time into the cloud and adds 0xff9e8e tics (about 337 game
                // seconds): F763 deletes it only then, so it stays behind the ship.
                nav.effects.push(ffe_core::effects::exit_cloud(
                    at,
                    ffe_core::effects::PLAYER_EXIT_CLOUD_TICS,
                ));
                // F1094's song when the "Music after hyperspace" switch is on.
                sound.hyperspace_music();
                let misjumped = in_transit.take().is_some_and(|jumped| {
                    pending_log.add(
                        Source::Navigation,
                        format!(
                            "Hyperspace: {} in {:.1} days, {} t of fuel. Arrived in the {} system.",
                            ffe_rs::navigation::range_text(jumped.distance),
                            jumped.days,
                            jumped.fuel,
                            nav.system_name()
                        ),
                    );
                    jumped.misjump.is_some()
                });
                // enhancement-15: a route marked through several stars stops at each one: the
                // ship lines up on the next and charges the drive again (a mis-jump or a leg
                // the fuel can no longer pay for ends the route here).
                if !staged_route.is_empty() {
                    let next = staged_route.remove(0);
                    match nav.check_route(&[next]) {
                        Ok(_) if enhancements.hyperspace_streaks && !misjumped => {
                            let legs = vec![next];
                            jump_aim = original
                                .as_ref()
                                .and_then(|model| jump_heading_for(nav, model, &legs));
                            jump_charge = Some(JumpCharge::new(legs));
                            let name = nav
                                .system_name_for(next.0)
                                .map_or_else(|| "the next star".to_owned(), str::to_owned);
                            pending_log.add(
                                Source::Navigation,
                                format!("Aligning for the jump to {name}."),
                            );
                        }
                        Ok(_) => staged_route.clear(),
                        Err(problem) => {
                            staged_route.clear();
                            pending_log
                                .add(Source::Navigation, format!("Route ended here: {problem}"));
                        }
                    }
                }
            }
        }
        // The pad world is planet-relative: keep its planet/starport in step with
        // the navigator even while the services board is open (the flight step is
        // paused there), so F1 returns to the same pad instead of snapping the
        // ship across the body's orbital motion.
        if let (Some(model), Some(nav)) = (
            original.as_mut().filter(|model| model.on_pad()),
            nav.as_ref(),
        ) {
            if let Some(pad) = pad_bodies(nav) {
                model.move_pad_bodies(pad.planet, pad.planet_rows, pad.station, pad.station_rows);
                if let Some(index) = nav.docked.filter(|_| nav.on_pad()) {
                    if let Some(seat) = nav.parked_pad_seat(index, model.collision_radius()) {
                        let reverse = nav
                            .new_game
                            .is_some_and(|start| !matches!(start.start_type, 1..=3));
                        model.pin_pad_seat(seat, nav.bodies[index].rows, reverse);
                    }
                }
            }
        }
        if state
            .death
            .as_ref()
            .is_some_and(|death| death.is_game_over())
            && gameover.is_none()
        {
            let date = nav.as_ref().map_or_else(
                || ffe_rs::galaxy_map::date_short_text(0.0),
                |nav| ffe_rs::galaxy_map::date_short_text(nav.elapsed()),
            );
            gameover = Some(GameOver::tombstone(
                commander.name.to_ascii_uppercase(),
                date,
            ));
            gameover_viewer = ModelViewer::new(&cache).ok();
        }
        // Port extension: Alt+Enter toggles the borderless full-screen window.
        // The reopen happens at the top of the next frame; this frame's input is
        // skipped so Enter does not also activate a page row, thrust or launch.
        // Enter is also asked of Windows itself (its own edge), in case the window
        // library misses an Enter that comes with Alt held.
        let enter_now = display::enter_held();
        let enter_edge = enter_now && !enter_was_down;
        enter_was_down = enter_now;
        if active
            && (pressed(Key::Enter) || enter_edge)
            && (display::alt_held()
                || inp.is_key_down(Key::LeftAlt)
                || inp.is_key_down(Key::RightAlt)
                || inp.is_key_down(Key::Menu))
        {
            prefs.fullscreen = !prefs.fullscreen;
            sound.play(Cue::UiBeep);
            message = if prefs.fullscreen {
                "Fullscreen (Alt+Enter returns).".to_owned()
            } else {
                "Windowed (Alt+Enter is fullscreen).".to_owned()
            };
            continue;
        }
        // A console click on the mouse-down edge, in flight (client pixels against
        // the client size: get_mouse_pos divides by the creation scale only, which
        // breaks after a resize).
        let mouse_down = inp.get_mouse_down(MouseButton::Left);
        let edge_point = if active && mouse_down && !mouse_was_down {
            inp.get_unscaled_mouse_pos(MouseMode::Pass)
                .and_then(|(x, y)| display::logical_point(&prefs.display, x, y, inp.get_size()))
        } else {
            None
        };
        // F224: the first Escape stops time, the next opens the original's
        // preference pages, and Escape in the pages returns to the game with
        // the clock still stopped. This is the DOS order (the port used to open
        // the pages on the first press).
        // F213: while the commander's name is being typed the keys are the
        // entry's; Escape cancels it rather than closing the pages.
        let was_naming = prefs.naming.is_some();
        if prefs.open && was_naming && active {
            let shift = inp.is_key_down(Key::LeftShift) || inp.is_key_down(Key::RightShift);
            for key in inp.get_keys_pressed(KeyRepeat::Yes) {
                let entry = match key {
                    Key::Escape => Some(ffe_rs::prefs::NameKey::Cancel),
                    Key::Backspace => Some(ffe_rs::prefs::NameKey::Backspace),
                    Key::Enter | Key::NumPadEnter => Some(ffe_rs::prefs::NameKey::Enter),
                    key => input::save_name_char(key, shift).map(ffe_rs::prefs::NameKey::Char),
                };
                if let Some(entry) = entry {
                    if let Some(name) = prefs.name_key(entry) {
                        // F211 keeps the name; the next save carries it.
                        commander.name = name;
                        message = format!("Commander {}.", commander.name);
                        sound.play(Cue::UiBeep);
                    }
                }
            }
        } else if prefs.open {
            prefs.commander.clone_from(&commander.name);
        }
        if active
            && !death_control
            && prefs.naming.is_none()
            && (pressed(Key::Escape) || (capture_start && matches!(frames, 10 | 20 | 30)))
        {
            match ffe_rs::prefs::escape_action(prefs.open, paused || at_station) {
                ffe_rs::prefs::Escape::Pause => {
                    paused = true;
                    message = "Paused. Escape again for the preference pages.".to_owned();
                }
                ffe_rs::prefs::Escape::Open => {
                    prefs.escape();
                }
                ffe_rs::prefs::Escape::Close => {
                    prefs.escape();
                    message = if paused {
                        "Returned to the game (paused). P or the meter resumes.".to_owned()
                    } else {
                        "Returned to the game.".to_owned()
                    };
                }
            }
            sound.play(Cue::UiBeep);
            held_controls.disarm(&keys_down);
            last = Instant::now();
        }
        // While the pages are open the game is frozen: only the page state and
        // the page picture change. The original stops the clock in FUNC_000220.
        if prefs.open {
            let before = prefs.clone();
            let mut menu_action = Activate::None;
            if active && !was_naming {
                let key = [
                    (Key::Up, PrefsKey::Up),
                    (Key::Down, PrefsKey::Down),
                    (Key::Left, PrefsKey::Left),
                    (Key::Right, PrefsKey::Right),
                    (Key::Enter, PrefsKey::Enter),
                    (Key::Backspace, PrefsKey::Backspace),
                ]
                .into_iter()
                .find(|(key, _)| pressed(*key))
                .map(|(_, action)| action);
                if let Some(key) = key {
                    menu_action = prefs.key(key);
                }
            }
            if let Some((x, y)) = edge_point {
                if prefs.display.graphics == ffe_rs::modern::Graphics::Modern {
                    use ffe_rs::glass_dash::menu::{Hit, Menu};
                    match Menu::of(&prefs).click(x, y) {
                        Some(Hit::Row { index, action }) => {
                            prefs.selected = index;
                            prefs.keyboard = false;
                            menu_action = prefs.apply(action);
                        }
                        Some(Hit::Song(index)) => {
                            if let Some(song) = prefs.songs.get_mut(index) {
                                *song = !*song;
                            }
                        }
                        Some(Hit::Rename) => prefs.naming = Some(String::new()),
                        None => {}
                    }
                } else {
                    menu_action = prefs.click(x, y);
                }
            }
            match menu_action {
                Activate::Quit => return Ok(()),
                Activate::Close => {
                    held_controls.disarm(&keys_down);
                    message = "Returned to the game.".to_owned();
                }
                Activate::Save => {
                    let default_name = saves::default_save_name(&save_dir);
                    if let Some(name) = run_save_prompt(
                        &mut window,
                        &mut presenter,
                        &prefs.display,
                        &mut screen,
                        &save_dir,
                        &mut session,
                        default_name,
                    )? {
                        let save = build_save(
                            &commander,
                            &state,
                            nav.as_ref(),
                            original.is_some(),
                            acceleration,
                        );
                        match saves::save_named(&save_dir, &name, &save) {
                            Ok(path) => {
                                living_saved(living.as_ref(), enhancements, &path, nav.as_ref());
                                message = format!(
                                    "Saved {}.",
                                    path.file_name().unwrap_or_default().to_string_lossy()
                                );
                                prefs.open = false;
                            }
                            Err(error) => message = format!("SAVE ERROR: {error}"),
                        }
                    }
                }
                Activate::Load => {
                    if let Some(path) = run_load_picker(
                        &mut window,
                        &mut presenter,
                        &prefs.display,
                        &mut screen,
                        scene.as_ref(),
                        &save_dir,
                        &mut session,
                        frame.tics,
                    )? {
                        // A DOS commander file is imported (read-only) into a
                        // native game; anything else loads as a native save.
                        let loaded = saves::load_game(&path).or_else(|error| {
                            fs::read(&path)
                                .ok()
                                .filter(|bytes| saves::legacy_import(bytes).is_ok())
                                .map_or(Err(error), |bytes| import_dos_save(&cache, &bytes))
                        });
                        match loaded.and_then(|loaded| {
                            apply_save(
                                &cache,
                                scene.as_ref(),
                                loaded,
                                &mut state,
                                &mut nav,
                                &mut original,
                                &mut dock,
                                &mut acceleration,
                                &mut commander,
                                &mut message,
                            )
                        }) {
                            Ok(()) => {
                                living = None;
                                living_source = Some(path.clone());
                                // A charge or route set up before the load belongs to the old game.
                                jump_charge = None;
                                jump_aim = None;
                                route_legs.clear();
                                staged_route.clear();
                                prefs.open = false;
                                views = ViewState::default();
                                gameover = None;
                                gameover_viewer = None;
                                last_mode = state.mode;
                                launch_grace = None;
                                reset_transition_input(
                                    &mut held_controls,
                                    &inp.get_keys(),
                                    &mut held_since,
                                    &mut mouse_accumulator,
                                    &mut mouse_point,
                                    &mut mouse_was_down,
                                    &mut right_was_down,
                                );
                            }
                            Err(error) => message = format!("LOAD ERROR: {error}"),
                        }
                    }
                }
                Activate::Delete => {
                    if let Some(path) = run_delete_picker(
                        &mut window,
                        &mut presenter,
                        &prefs.display,
                        &mut screen,
                        scene.as_ref(),
                        &save_dir,
                        &mut session,
                        frame.tics,
                    )? {
                        message = format!(
                            "Deleted {}.",
                            path.file_name().unwrap_or_default().to_string_lossy()
                        );
                        prefs.open = false;
                    }
                }
                Activate::NewGame => {
                    if confirm_new_game(
                        &mut window,
                        &mut presenter,
                        &prefs.display,
                        &mut screen,
                        scene.as_ref(),
                        &mut session,
                        frame.tics,
                    )? {
                        let start = ffe_rs::navigation::DEFAULT_START_TYPE;
                        let debug = options.debug_start.as_ref();
                        let new_nav = ffe_rs::debug_start::navigator(&cache, start, debug)?;
                        let (new_state, model) =
                            ffe_rs::debug_start::new_commander(&cache, &new_nav, start, debug)?;
                        state = new_state;
                        nav = Some(new_nav);
                        original = Some(model);
                        commander = saves::Commander::default();
                        living = None;
                        living_source = None;
                        views = ViewState::default();
                        dock = DockState::default();
                        acceleration = 0;
                        gameover = None;
                        gameover_viewer = None;
                        status_page = false;
                        screen = Screen::new(&cache)?;
                        screen.set_local_art(model_art.as_ref());
                        screen.load_npc_icons(art.as_ref());
                        screen.set_system_map_art(model_art.as_ref());
                        screen.enable_streamed_terrain(cache.clone());
                        log_channel = Channel::default();
                        pending_log = PendingLog::default();
                        last_prompt.clear();
                        last_dock_screen = None;
                        reopen_board = false;
                        script_ships.clear();
                        script_system = 0;
                        script_view_changed = false;
                        script_clock = None;
                        script_watched = None;
                        journal_issue = None;
                        issue_scroll = ffe_rs::journal_page::Scroll::open();
                        issue_action = None;
                        issue_clock = 0.0;
                        script_text_cache = Default::default();
                        status_spin = 0.0;
                        station_eye = false;
                        pad_board = false;
                        fmv_player = None;
                        fmv_arrival = true;
                        fmv_was_docked = false;
                        fmv_screen = None;
                        was_docked = nav.as_ref().is_some_and(|nav| nav.docked.is_some());
                        accumulator = 0.0;
                        frame_timer = ffe_core::FrameTimer::default();
                        engines_page = false;
                        status_section = 0;
                        status_next = 0;
                        equipment_scroll = 0;
                        in_transit = None;
                        // A charge or route set up before the load belongs to the old game.
                        jump_charge = None;
                        jump_aim = None;
                        route_legs.clear();
                        staged_route.clear();
                        landed_pose = None;
                        gear_warned = false;
                        beam_time = 0.0;
                        targeter = ffe_rs::targeter::Arming::default();
                        launch_grace = None;
                        galaxy = None;
                        parked_galaxy = None;
                        paused = false;
                        labels = false;
                        combat_labels_open = false;
                        combat_labels_view = None;
                        combat_labels_selection = None;
                        prefs.open = false;
                        message = "New game.".to_owned();
                        reset_transition_input(
                            &mut held_controls,
                            &inp.get_keys(),
                            &mut held_since,
                            &mut mouse_accumulator,
                            &mut mouse_point,
                            &mut mouse_was_down,
                            &mut right_was_down,
                        );
                        last_mode = state.mode;
                        // The new commander is a fresh start: show the loading card
                        // while its first view and towns settle, as at boot.
                        startup_loading =
                            prefs.display.graphics == ffe_rs::modern::Graphics::Modern;
                    }
                }
                Activate::None => {}
            }
            // F150/F216: a page action beeps and any Sound Effects change is
            // applied to the player immediately.
            if prefs != before {
                sound.apply_prefs(&prefs);
                sound.play(Cue::UiBeep);
            }
            // Consume the mouse-down edge while the pages are open; the page
            // loop returns before the flight loop's edge bookkeeping.
            mouse_was_down = mouse_down;
            presenter.set_pointer(
                inp.get_unscaled_mouse_pos(MouseMode::Pass)
                    .and_then(|(x, y)| {
                        display::logical_point(&prefs.display, x, y, inp.get_size())
                    }),
            );
            screen.draw_prefs(&prefs);
            if let Some(dir) = &options.capture_start {
                if frames % 10 == 0 {
                    write_shot(dir, &format!("start-{frames:04}.ppm"), &screen);
                }
            }
            if let Some(notice) = presenter.graphics_notice() {
                screen.draw_graphics_notice(notice);
            }
            presenter.modern_mut().set_text(screen.take_text());
            presenter.set_dashboard(screen.modern_dashboard());
            if let Some(error) =
                presenter.prepare_engine_change(&mut prefs.display, active_graphics)
            {
                message = error;
            }
            if let Some(error) = presenter.present_engine_change(
                &mut window,
                screen.logical_pixels(),
                None,
                &mut prefs.display,
                &mut active_graphics,
            )? {
                message = error;
            }

            frames += 1;
            last = Instant::now();
            continue;
        }
        // Docked, the galaxy map is a viewer for planning a route; its clicks count.
        let docked_map_open = state.mode == ffe_rs::flight::Mode::Docked
            && nav.as_ref().is_some_and(|nav| nav.view != NavView::Closed);
        // With the mouse steering, the left button is the trigger: it must not
        // also pick a console button or list row.
        let click_point = if active
            && !death_control
            && !mouse_flight
            && mouse_down
            && !mouse_was_down
            && (state.mode == ffe_rs::flight::Mode::Flight || docked_map_open)
            && model_lab.is_none()
            && model_viewer.is_none()
        {
            inp.get_unscaled_mouse_pos(MouseMode::Pass)
                .and_then(|(x, y)| display::logical_point(&prefs.display, x, y, inp.get_size()))
                .and_then(|(x, y)| presenter.dashboard_point(&prefs.display, x, y))
        } else {
            None
        };
        let console_click = if active
            && !death_control
            && !mouse_flight
            && mouse_down
            && !mouse_was_down
            && model_lab.is_none()
            && model_viewer.is_none()
        {
            inp.get_unscaled_mouse_pos(MouseMode::Pass)
                .and_then(|(x, y)| display::logical_point(&prefs.display, x, y, inp.get_size()))
                .and_then(|(x, y)| presenter.dashboard_point(&prefs.display, x, y))
                .and_then(|(x, y)| Screen::console_click(x, y))
        } else {
            None
        };
        // F991 draws the navigation computer's icon only with equipment bit 5 and F1054's `n`
        // (action 0x6e) tests the same bit first: without it the icon and the key do nothing
        // (the cheap Ross start ship has none).
        let has_navigation_computer = state.loadout.general & (1 << 5) != 0;
        let console_click =
            console_click.filter(|click| *click != Click::Navigation || has_navigation_computer);
        // The Combat Targeting Computer's button takes the escape capsule icon's
        // slot (the system map's zoom-out button), so a click there is the
        // button's, not the capsule's, while the enhancement is on in flight; F12
        // and X still launch the escape craft.
        let npc_capsule_click = enhancements.npc_labels
            && state.mode == ffe_rs::flight::Mode::Flight
            && galaxy.is_none()
            && enhanced_map.is_none()
            && system_map.is_none()
            && click_point.is_some_and(|(x, y)| {
                ffe_rs::enhancements::targeting_computer::npc_button_hit(x, y)
            });
        let console_click = console_click.filter(|_| !npc_capsule_click);
        if trace_flight && mouse_down && !mouse_was_down {
            let logical = inp
                .get_unscaled_mouse_pos(MouseMode::Pass)
                .and_then(|(x, y)| display::logical_point(&prefs.display, x, y, inp.get_size()));
            eprintln!("trace click logical={logical:?} console={console_click:?}");
        }
        // A click on a docked screen's button (F328 hot areas) on the mouse-down edge.
        let dock_click = if active
            && !death_control
            && mouse_down
            && !mouse_was_down
            && (state.mode == ffe_rs::flight::Mode::Docked || pad_board)
            && model_lab.is_none()
            && model_viewer.is_none()
        {
            inp.get_unscaled_mouse_pos(MouseMode::Pass)
                .and_then(|(x, y)| display::logical_point(&prefs.display, x, y, inp.get_size()))
                .and_then(|(x, y)| presenter.dashboard_point(&prefs.display, x, y))
        } else {
            None
        };
        // F120 ends a video on any key or click (and hands it on).
        let fmv_input =
            !inp.get_keys_pressed(KeyRepeat::No).is_empty() || (mouse_down && !mouse_was_down);
        // The mouse-down edge, kept for the map pages below: `mouse_was_down` is
        // already this frame's state by then.
        let mouse_edge = mouse_down && !mouse_was_down;
        mouse_was_down = mouse_down;
        // The glass dashboard's thrust lever, held with the left button: it presses the
        // speed-up or slow-down key for as long as it is pushed.
        let glass_lever = presenter.glass_lever(
            inp.get_unscaled_mouse_pos(MouseMode::Pass)
                .and_then(|(_, y)| display::logical_row(&prefs.display, y, inp.get_size())),
            active && !death_control && mouse_down,
        );
        let mut glass_thrust = glass_lever;
        // The acceleration meter and the screen buttons: the 6 7 8 9 0 keys give the
        // meter's steps as the original's FUNC_000208 maps them.
        let digit_step = [
            (Key::Key6, '6'),
            (Key::Key7, '7'),
            (Key::Key8, '8'),
            (Key::Key9, '9'),
            (Key::Key0, '0'),
        ]
        .into_iter()
        .find(|(key, digit)| {
            let station_row = pad_board
                && matches!(*digit, '6'..='8')
                && enhancements.glass_dashboard
                && prefs.display.graphics == ffe_rs::modern::Graphics::Modern
                && (*digit as usize - '0' as usize) <= bulletin::visible(dock.screen);
            pressed(*key) && !station_row
        })
        .and_then(|(_, digit)| acceleration_for_digit(digit))
        .filter(|_| {
            active
                && !death_control
                && !mission_dialogue
                && state.mode == ffe_rs::flight::Mode::Flight
        });
        let chosen_step = if mission_dialogue {
            None
        } else {
            match console_click {
                Some(Click::Acceleration(step)) => Some(step),
                _ => digit_step,
            }
        };
        if let Some(requested) = chosen_step {
            // A time step resumes a paused game, as the pause button and P do.
            if paused {
                paused = false;
                held_controls.disarm(&keys_down);
            }
            let step = if dogfight_at_1x { 0 } else { requested };
            acceleration = step;
            // F208: a 10x..10000x selection pulls F152's marker back one event.
            state.combat.select_acceleration(step);
            if let Some(model) = original.as_mut() {
                // Slowing applies at once. A faster step waits for the next frame, when
                // the world clock takes it too: the ship flown ahead of the planets by
                // one 10000x frame met them minutes out of place.
                if step < model.acceleration_step() {
                    model.set_time_acceleration(step);
                }
                message = format!("Time acceleration {}.", ACCELERATION_NAMES[step]);
            } else {
                message = format!(
                    "Time acceleration {} (applies to the original flight model).",
                    ACCELERATION_NAMES[step]
                );
            }
        }
        if console_click == Some(Click::Pause) && !at_station {
            paused = !paused;
            held_controls.disarm(&keys_down);
            message = if paused { "Paused." } else { "Resumed." }.to_owned();
        }
        // The console's screen buttons replace the open map screen: F1, F2, F4
        // (and F5-F12 off the galaxy page) close it and show their own screen,
        // and the map buttons close whichever screen is over the flight view.
        // `map_left` keeps the F1 (or views button) that closes a map from also
        // cycling the view this frame, as `status_left` does for the status screen:
        // F1 returns to the view that was showing.
        let mut map_left = false;
        if active
            && matches!(
                state.mode,
                ffe_rs::flight::Mode::Flight | ffe_rs::flight::Mode::Docked
            )
            && model_lab.is_none()
            && model_viewer.is_none()
        {
            let map_open = nav.as_ref().is_some_and(|nav| nav.view != NavView::Closed);
            let map_owned = nav.as_ref().is_some_and(|nav| {
                map_keys::owns_keys(nav.view, galaxy.is_some() || enhanced_map.is_some())
            });
            let other_screen = pressed(Key::F1)
                || pressed(Key::F2)
                || pressed(Key::F4)
                || console_click.is_some_and(|click| map_keys::click_leaves_map(click, map_owned));
            if map_open && other_screen {
                map_left = pressed(Key::F1) || console_click == Some(Click::CycleView);
                if let Some(nav) = nav.as_mut() {
                    nav.view = NavView::Closed;
                    // Parked under the system each was made for (its own `home`), not the
                    // ship's position now: after a jump they differ, and a map parked under
                    // the new position would come back with the old "You" and route.
                    if let Some(map) = galaxy.take() {
                        parked_galaxy = Some((map.home, map));
                    }
                    if let Some(map) = enhanced_map.take() {
                        parked_enhanced = Some((map.home, map));
                    }
                }
            }
            // A map button over the services board or the status screen shows
            // the map instead (the nav block below needs both closed).
            let map_button = pressed(Key::F3)
                || console_click == Some(Click::Navigation)
                || console_click == Some(Click::Screen(3));
            if map_button && (pad_board || status_page) {
                pad_board = false;
                status_page = false;
            }
        }
        // F2 is the original's status screen: F1120's ship diagram and equipment
        // page on the console. The key and its console button both toggle it.
        // F2's status screen (module 0x0e): F285 opens it, F292 owns F1 and
        // F6..F12 while it is up. `status_left` keeps the F1 that closes it
        // from also cycling the view this frame.
        let mut status_left = false;
        // The status screen is also reachable docked in a station (the executed
        // original shows the Ship Equipment Status page for F2 in state 0x2a, as
        // it does on a pad), except while a docking or launch sequence runs.
        let status_mode = match state.mode {
            ffe_rs::flight::Mode::Flight => true,
            ffe_rs::flight::Mode::Docked => nav.as_ref().is_none_or(|nav| nav.sequence.is_none()),
        };
        if active
            && status_mode
            && model_lab.is_none()
            && model_viewer.is_none()
            && (pressed(Key::F2) || console_click == Some(Click::Screen(2)))
        {
            pad_board = false;
            // F285 opens the screen on F308's next page (`+0x4a39`, the
            // equipment page in a new game); while it is up each press shows
            // the next page that has something to show. F1 leaves it.
            let sections = status_sections(&cache, &state, nav.as_ref());
            if status_page {
                status_section = ffe_rs::screen::next_status_section(status_section, &sections);
            } else {
                status_page = true;
                status_section = if sections[usize::from(status_next)] {
                    status_next
                } else {
                    0
                };
            }
            status_next = ffe_rs::screen::next_status_section(status_section, &sections);
            message = ffe_rs::screen::STATUS_TITLES[usize::from(status_section)].to_owned();
            held_controls.disarm(&keys_down);
        }
        if active
            && state.mode == ffe_rs::flight::Mode::Flight
            && !pad_board
            && model_lab.is_none()
            && model_viewer.is_none()
            && console_click == Some(Click::Screen(5))
            && !status_page
            // F840 owns F5 (the map page's own icon) while the galaxy map or its
            // system map is showing: it must not also swap the console's page.
            && !nav
                .as_ref()
                .is_some_and(|nav| map_keys::owns_keys(nav.view, galaxy.is_some() || enhanced_map.is_some()))
        {
            // F1056's action 0xf5 swaps F1117's normal page and F1120's engines-off page.
            engines_page = !engines_page;
            message = if engines_page {
                "Combat console: missiles and ship systems.".to_owned()
            } else {
                "Flight console.".to_owned()
            };
            held_controls.disarm(&keys_down);
        }
        if active && status_page && status_mode && model_lab.is_none() && model_viewer.is_none() {
            // F292: F6..F12 (and their console buttons) pick a page that has
            // something to show; F1 (or the views button) leaves the screen.
            let sections = status_sections(&cache, &state, nav.as_ref());
            let keyed = [
                (Key::F6, Click::Front),
                (Key::F7, Click::Rear),
                (Key::F8, Click::Turret),
                (Key::F9, Click::External),
                (Key::F10, Click::Missile),
                (Key::F11, Click::Combat),
                (Key::F12, Click::Capsule),
            ]
            .into_iter()
            .position(|(key, click)| pressed(key) || console_click == Some(click));
            if let Some(key) = keyed {
                let section = ffe_rs::screen::STATUS_KEY_SECTIONS[key];
                if sections[usize::from(section)] {
                    status_section = section;
                    status_next = ffe_rs::screen::next_status_section(section, &sections);
                    message = ffe_rs::screen::STATUS_TITLES[usize::from(section)].to_owned();
                }
            } else if pressed(Key::F1) || console_click == Some(Click::CycleView) {
                status_page = false;
                status_section = 0;
                status_left = true;
                message = "Flight console.".to_owned();
            }
            // F292's page-0 actions 5 and 6 move F283's list a row.
            if let Some(step) = click_point
                .filter(|_| status_page && status_section == 0)
                .and_then(|(x, y)| ffe_rs::screen::equipment_scroll_click(x, y))
            {
                let count = equipment_status(&cache, &state, nav.as_ref(), scene.as_ref())
                    .equipment
                    .len();
                let (_, _, last) = ffe_rs::screen::equipment_rows(count);
                equipment_scroll = (equipment_scroll as i32 + step).clamp(0, last as i32) as usize;
            }
            // F313's actions 0x80 + i: dismiss a crew member, only docked (0x2a) or
            // on a starport pad (0x30); otherwise 0x9c1d.
            let crew_count = state.crew.as_ref().map_or(0, |crew| crew.members.len());
            if let Some(index) = click_point
                .filter(|_| status_page && status_section == 2)
                .and_then(|(x, y)| ffe_rs::screen::crew_click(x, y, crew_count))
            {
                let docked = nav
                    .as_ref()
                    .is_some_and(|nav| nav.docked.is_some() || nav.on_pad());
                let world = ffe_core::bulletin::World {
                    code: 0,
                    name: "",
                    population: 0,
                    danger: 0,
                    allegiance: 0,
                    station_name: "",
                    destinations: &[],
                    names: None,
                };
                if !docked {
                    pending_log.add(
                        Source::Ship,
                        ffe_core::crew::page(ffe_core::crew::NOT_DOCKED, 0, 0, &world),
                    );
                } else if let Some(crew) = state.crew.as_mut() {
                    if crew.dismiss(index).is_some() {
                        pending_log.add(
                            Source::Ship,
                            ffe_core::crew::page(ffe_core::crew::DISMISSED, 0, 0, &world),
                        );
                        sound.play(Cue::Message);
                        // F313 redraws; with nobody left F286 drops the page.
                        if crew.members.is_empty() {
                            status_section = 0;
                        }
                    }
                }
            }
            // F292: 'r' (action 0x72) refuels from any page; F294's buttons
            // refuel and jettison on the cargo page.
            let items = cargo_inventory(&cache, &state);
            let cargo_click = click_point
                .filter(|_| status_page && status_section == 3)
                .and_then(|(x, y)| ffe_rs::screen::cargo_click(x, y, items.len()));
            if status_page
                && (pressed(Key::R) || cargo_click == Some(ffe_rs::screen::CargoClick::Refuel))
            {
                match state.refuel_from_hold() {
                    ffe_rs::flight::Refuel::TankFull
                    | ffe_rs::flight::Refuel::Refuelled { full: true } => {
                        pending_log.add(Source::Trade, "Internal fuel tank full");
                    }
                    _ => {}
                }
            }
            if let Some(ffe_rs::screen::CargoClick::Jettison(index)) = cargo_click {
                let commodity = state
                    .hold
                    .iter()
                    .enumerate()
                    .filter(|(_, tonnes)| **tonnes != 0)
                    .nth(index)
                    .map(|(commodity, _)| commodity);
                let free_flight = nav.as_ref().is_some_and(|nav| {
                    nav.docked.is_none() && nav.landed_body().is_none() && !nav.on_pad()
                });
                if let Some(commodity) = commodity {
                    if !free_flight {
                        pending_log.add(
                            Source::Trade,
                            "Cargo can only be jettisoned when in free flight.",
                        );
                    } else if nav.as_mut().is_none_or(|nav| {
                        // F291: the scripts may keep the cargo (global 5).
                        ffe_rs::scripts::permits(
                            &mut state,
                            nav,
                            &cache,
                            script_assets.as_ref(),
                            ffe_rs::scripts::veto::SHOT_OR_JETTISON,
                            0x3e8 + commodity as i32,
                        )
                    }) && state.jettison(commodity)
                    {
                        let name = items[index].0.clone();
                        pending_log
                            .add(Source::Trade, format!("Jettisoning {name} from cargo bay."));
                        if let Some(nav) = nav.as_mut() {
                            jettison_canister(nav, &original, &state, scene.as_ref(), commodity);
                        }
                        // A living pirate's demand is met by what the player drops.
                        if let Some(bridge) = living.as_mut() {
                            bridge.director.player_jettison += 1;
                        }
                        sound.play(Cue::Launch);
                    }
                }
            }
        }
        // Every console click beeps (F1056). A click whose screen is not ported
        // gets only the port's transient note: the source writes no F271 entry
        // for F4/F5, the missile or combat-computer views.
        if console_click.is_some() {
            sound.play(Cue::UiBeep);
        }
        // The original galaxy map page owns F5-F12 (F840). While it is
        // showing, those keys and the overlapping console hot areas are
        // map-local and the port's global save, view, screenshot and viewer
        // keys are not run; everywhere else they are unchanged. See `map_keys`
        // and docs/notes/galaxy-map.md.
        let map_page_open = nav.as_ref().is_some_and(|nav| {
            map_keys::owns_keys(nav.view, galaxy.is_some() || enhanced_map.is_some())
        }) && model_lab.is_none()
            && model_viewer.is_none();
        if let Some(click) = console_click {
            if let Some(note) = click.unported() {
                // The map row's hot areas are the original's function-key
                // actions (F5-F12), not the flight screens; the map block
                // handles them.
                if !map_page_open || map_keys::click(click).is_none() {
                    message = note.to_owned();
                }
            }
        }
        // F4 is the original's station/comms action (F1056's action 0xf4,
        // F343): from state 0x2a (docked) or 0x30 (an open-air starport pad, the
        // new game's start or a landing after flight) it opens the services
        // board. It is drawn over the landed view, not as a docked state:
        // F1003's return (F1) only closes it, so the flight model, HUD and
        // console are never torn down.
        // F1 (the eye) while docked in a station: F1092's view of the bay
        // behind the cabin instead of the services board; F4 brings the
        // board back.
        if state.mode != ffe_rs::flight::Mode::Docked
            || nav.as_ref().is_some_and(|nav| nav.sequence.is_some())
        {
            station_eye = false;
        } else if active
            && model_lab.is_none()
            && model_viewer.is_none()
            && !status_page
            && !status_left
            && (pressed(Key::F1) || console_click == Some(Click::CycleView))
        {
            station_eye = true;
        }
        if active
            && !death_control
            && model_lab.is_none()
            && model_viewer.is_none()
            && (pressed(Key::F4)
                || console_click == Some(Click::Screen(4))
                || (capture_start && frames == 50))
        {
            let pad_services = nav.as_ref().is_some_and(|nav| {
                nav.on_pad()
                    || nav.landed_body().is_some_and(|index| {
                        nav.bodies
                            .get(index)
                            .is_some_and(|body| body.kind == NavKind::Starport)
                    })
            });
            match state.mode {
                ffe_rs::flight::Mode::Flight if pad_services => {
                    // A landed starport after flight is also source state 0x30,
                    // but keeps a landed record; select its station for the
                    // board. The new game's pad already has it.
                    if let Some(nav) = nav.as_mut() {
                        if let Some(index) = nav.landed_body() {
                            nav.docked = Some(index);
                        }
                    }
                    // F343 re-displays the root over whatever is up, the ship
                    // status screen included (it used to stay open on top of
                    // the board).
                    status_page = false;
                    dock.open(StationScreen::Services);
                    pad_board = true;
                    message = station::SERVICES_HINT.to_owned();
                }
                ffe_rs::flight::Mode::Docked => {
                    // F343 re-displays the root from any station screen.
                    station_eye = false;
                    status_page = false;
                    dock.open(StationScreen::Services);
                    message = station::SERVICES_HINT.to_owned();
                }
                ffe_rs::flight::Mode::Flight => {
                    // F343 away from a dock or pad: the comms list (F340's layout 9).
                    // A second press shows the root again, as F343 always rebuilds it.
                    if let Some(nav) = nav.as_ref() {
                        let ship = ship_position(&original, &state);
                        comms_menu = Some(ffe_rs::comms::root(&comms_context(
                            nav,
                            ship,
                            last_sender.is_some(),
                        )));
                        status_page = false;
                        message = "Communications.".to_owned();
                    }
                }
            }
        }
        // The list goes when the player docks, lands or opens another page.
        if state.mode != ffe_rs::flight::Mode::Flight || pad_board || status_page {
            comms_menu = None;
        }
        // `DATA_008887` is cleared when its ship is removed (`ffe.asm:81403`).
        if let Some(id) = last_sender {
            if !nav.as_ref().is_some_and(|nav| {
                nav.ships
                    .iter()
                    .any(|other| other.id == id && other.alive())
            }) {
                last_sender = None;
            }
        }
        if comms_menu.is_some() && (pressed(Key::F1) || console_click == Some(Click::CycleView)) {
            comms_menu = None;
        }
        // F354/F328: a digit or the row's button picks a row of the list.
        let comms_pick = comms_menu.as_ref().and_then(|menu| {
            let rows: Vec<(String, bool)> = menu
                .rows
                .iter()
                .map(|(row, text)| (text.clone(), row.selectable()))
                .collect();
            let tops = ffe_rs::comms::row_tops(&screen.comms_line_counts(&rows));
            let keyed = [
                Key::Key1,
                Key::Key2,
                Key::Key3,
                Key::Key4,
                Key::Key5,
                Key::Key6,
                Key::Key7,
                Key::Key8,
                Key::Key9,
            ]
            .iter()
            .position(|key| pressed(*key));
            let clicked = click_point.and_then(|(x, y)| ffe_rs::comms::click(x, y, &tops));
            keyed
                .filter(|index| *index < tops.len())
                .or(clicked)
                .filter(|index| rows.get(*index).is_some_and(|(_, button)| *button))
        });
        if let Some(index) = comms_pick {
            let row = comms_menu
                .as_ref()
                .and_then(|menu| menu.rows.get(index))
                .map(|(row, _)| row.clone());
            if let (Some(row), Some(current), Some(nav)) = (row, comms_menu.take(), nav.as_mut()) {
                comms_menu = comms_action(
                    row,
                    current,
                    nav,
                    &cache,
                    &mut state,
                    &mut last_sender,
                    &mut pending_log,
                    &mut sound,
                    living.as_mut(),
                );
            }
        }
        // A click that picked a row is the list's, not a target pick in the view.
        let click_point = click_point.filter(|_| comms_pick.is_none());
        // F1056 through `DATA_007258`: a click on the F5 page's ship diagram is
        // the action of the area under it (E.C.M., bomb, analyser display,
        // camera/mining, target, chaff or a missile pylon).
        // The glass dashboard shows the F5 page's missiles and systems all the time and has
        // no F5 key, so it sends those actions itself and the page is never swapped.
        let glass_on = enhancements.glass_dashboard
            && prefs.display.graphics == ffe_rs::modern::Graphics::Modern;
        if glass_on {
            engines_page = false;
        }
        let glass_action = presenter.take_glass_action();
        let f5_click = click_point
            .filter(|_| engines_page)
            .and_then(|(x, y)| ffe_rs::combat::f5_action(x, y))
            .or(glass_action.filter(|_| active && !death_control));
        if active && !death_control {
            let shift_down = inp.is_key_down(Key::LeftShift) || inp.is_key_down(Key::RightShift);
            let ctrl_down = inp.is_key_down(Key::LeftCtrl) || inp.is_key_down(Key::RightCtrl);
            // enhancement-21's debug inspector (`--dev`, Ctrl+I): the locked
            // ship's identity, journey, cargo, morale, record and why it is here.
            if options.dev && ctrl_down && pressed(Key::I) {
                if let (Some(bridge), Some(nav)) = (living.as_mut(), nav.as_ref()) {
                    let lines = match nav.ship_lock {
                        Some(id) => bridge.inspect(nav, &cache, id),
                        None => vec!["Living galaxy: lock a ship first.".to_owned()],
                    };
                    for line in &lines {
                        eprintln!("living: {line}");
                    }
                    message = lines.join(" | ");
                }
            }
            // Developer-only commands. A player build binds none of these:
            // `--dev` (or `FFE_DEV=1`) enables Ctrl+F11 screenshot,
            // Ctrl+F12 model viewer, Ctrl+Shift+F12 model lab and O prototype
            // flight. Plain F11/F12 stay free for the source combat computer
            // and escape capsule.
            let debug_key = [Key::F11, Key::F12, Key::O]
                .into_iter()
                .find(|key| pressed(*key));
            if let Some(command) = debug_key
                .and_then(|key| input::dev_command(options.dev, key, ctrl_down, shift_down))
                .filter(|_| !map_page_open)
            {
                match command {
                    input::DevCommand::Screenshot => {
                        message = match save_screenshot(&options.root, &screen) {
                            Ok(name) => format!("Saved {name}"),
                            Err(error) => format!("Screenshot failed: {error}"),
                        };
                    }
                    input::DevCommand::ModelViewer => {
                        held_controls.disarm(&keys_down);
                        if model_viewer.is_some() {
                            model_viewer = None;
                        } else {
                            model_lab = None;
                            match ModelViewer::new(&cache) {
                                Ok(viewer) => model_viewer = Some(viewer),
                                Err(error) => {
                                    eprintln!("MODEL VIEWER ERROR: {error}");
                                    message = format!("MODEL VIEWER ERROR: {error}");
                                }
                            }
                        }
                    }
                    input::DevCommand::ModelLab => {
                        held_controls.disarm(&keys_down);
                        if model_lab.is_some() {
                            model_lab = None;
                        } else {
                            model_viewer = None;
                            match ModelLab::new(&cache) {
                                Ok(lab) => model_lab = Some(lab),
                                Err(error) => {
                                    eprintln!("MODEL LAB ERROR: {error}");
                                    message = format!("MODEL LAB ERROR: {error}");
                                }
                            }
                        }
                    }
                    input::DevCommand::PrototypeFlight
                        if state.mode == ffe_rs::flight::Mode::Flight =>
                    {
                        if original.take().is_some() {
                            state.axes = None;
                            prototype_selected = true;
                            message = "Prototype flight model (developer).".to_owned();
                        } else {
                            prototype_selected = false;
                            original = Some(source_flight_model(
                                &cache,
                                scene.as_ref(),
                                &state,
                                acceleration,
                                options.dev,
                            )?);
                            message = "Original flight model.".to_owned();
                        }
                    }
                    input::DevCommand::PrototypeFlight => {}
                }
            }
            // F3 is the source galaxy map (the console's map icon): handled with
            // G and the icon below. It no longer toggles the control preset; that
            // choice lives on `Escape` -> `Port Options` only.
            // The hyperdrive's view of the ship and its fuel (the galaxy list and the jump).
            if let Some(nav) = nav.as_mut() {
                nav.drive = drive_state(scene.as_ref(), &state);
                // enhancement-12: a marked route that can be flown from here is a course the
                // jump icon and H offer, even when the star the map points at is out of range.
                nav.course_ready = enhancements.enhanced_galaxy_map
                    && marked_route(&enhanced_map, &parked_enhanced, nav.current_position())
                        .is_some_and(|route| nav.check_route(&route).is_ok());
            }
            // Navigation: G the galaxy, N the places list, Up/Down choose, Enter
            // flies to the body (or jumps to the system), Backspace stops the autopilot.
            // Docked the block serves only the galaxy map, to plan a route (see
            // `docked_nav` below); the lift sequences and the status page keep their own input.
            let docked_nav_ok = state.mode == ffe_rs::flight::Mode::Docked
                && !status_page
                && nav.as_ref().is_some_and(|nav| nav.sequence.is_none());
            if let Some(nav) = nav.as_mut().filter(|_| {
                ((state.mode == ffe_rs::flight::Mode::Flight && !pad_board) || docked_nav_ok)
                    && model_lab.is_none()
                    && model_viewer.is_none()
            }) {
                let docked_nav = state.mode == ffe_rs::flight::Mode::Docked;
                // The console icons: the map button (F3) lists the systems, the
                // navigation computer lists this system, the H icon hyperspaces.
                let toggle = |nav: &mut ffe_rs::navigation::Navigator, view| {
                    if nav.view == view {
                        nav.view = NavView::Closed;
                    } else {
                        nav.open(view);
                    }
                };
                // The console's navigation-computer icon (`n`): the original's
                // list of the system's stations and starports. The key is `n`
                // (action 0x6e, ffe.asm 78415/78537).
                if !docked_nav
                    && ((pressed(Key::N)
                        && has_navigation_computer
                        && !(nav.view == NavView::Galaxy && galaxy.is_some()))
                        || console_click == Some(Click::Navigation))
                {
                    toggle(nav, NavView::Places);
                    held_controls.disarm(&keys_down);
                }
                if [Key::F3, Key::G]
                    .into_iter()
                    .any(|key| input::galaxy_map_key(key) && pressed(key))
                    || console_click == Some(Click::Screen(3))
                {
                    toggle(nav, NavView::Galaxy);
                    held_controls.disarm(&keys_down);
                }
                // The galaxy map (the original's F3 screen) stands in for the system list.
                if nav.view == NavView::Galaxy {
                    if sector_tables.is_some() {
                        if let Some(home) = nav.current_position() {
                            // A map that opens now starts on a fresh page; one already open
                            // keeps the page F7-F10 chose.
                            let mut fresh = false;
                            if enhancements.enhanced_galaxy_map {
                                // The enhanced (flat) map reopens where it was left.
                                if enhanced_map.is_none() {
                                    fresh = true;
                                    enhanced_map = match parked_enhanced.take() {
                                        Some((at, map)) if reusable_at(at, home) => Some(map),
                                        _ => Some(
                                            ffe_rs::enhancements::galaxy_map::EnhancedMap::new(
                                                home,
                                                nav.reach().unwrap_or(0),
                                            ),
                                        ),
                                    };
                                }
                            } else if galaxy.is_none() {
                                fresh = true;
                                // The original 3D map reopens where it was left (its
                                // centre, zoom and selection persist), unless the ship
                                // has jumped since. Its rotation is levelled: the owner
                                // found a persisted turn disorienting ("the map rotates
                                // around when I come back").
                                galaxy = match parked_galaxy.take() {
                                    Some((at, mut map)) if reusable_at(at, home) => {
                                        map.spin = [0, 0];
                                        Some(map)
                                    }
                                    _ => Some(GalaxyMap::new(home, nav.reach().unwrap_or(0))),
                                };
                                // F216's Map Options are `DATA_008949`'s bits.
                                if let Some(map) = galaxy.as_mut() {
                                    map.flags = ffe_rs::galaxy_map::flags_from_options(prefs.maps);
                                }
                            }
                            // F834: a fresh map page with the map icon lit.
                            if fresh {
                                map_console = ffe_rs::console::MapConsole::default();
                                map_page = None;
                            }
                        }
                    }
                } else {
                    // A closed map is parked under the system it was made for (its own `home`),
                    // not the ship's position now: a jump closes it, and one parked under the
                    // new position came back showing the old system as "You" with the old
                    // route. Parked under the old one, it is not reused after the jump and
                    // the map reopens fresh at the new system.
                    if let Some(map) = galaxy.take() {
                        map_page = None;
                        parked_galaxy = Some((map.home, map));
                    }
                    if let Some(map) = enhanced_map.take() {
                        parked_enhanced = Some((map.home, map));
                    }
                }
                if (galaxy.is_none() && enhanced_map.is_none()) || nav.view != NavView::Galaxy {
                    system_map = None;
                    system_map_source = None;
                }
                // F840's F6 (this system, F966) and `n`/`r` (the selected star's
                // system, F974) open the original's 3D system map. The selected
                // star comes from whichever map is showing (3D or enhanced).
                if active && system_map.is_none() && nav.view == NavView::Galaxy {
                    let map_selected = galaxy
                        .as_ref()
                        .and_then(|map| map.selected.clone())
                        .or_else(|| enhanced_map.as_ref().and_then(|map| map.selected.clone()));
                    let home = pressed(Key::F6)
                        || console_click.and_then(map_keys::click) == Some(MapAction::Select);
                    let remote = (pressed(Key::N) || pressed(Key::R)) && map_page.is_none();
                    if home || (remote && map_selected.is_some()) {
                        let selected = map_selected.filter(|_| !home);
                        let built = match &selected {
                            Some(star) if star.code != nav.current_system_code() => {
                                ffe_rs::navigation::map_entry(
                                    &cache,
                                    star.code,
                                    star.position,
                                    star.kind,
                                )
                                .and_then(|entry| {
                                    let created = ffe_rs::navigation::clock_words(nav.clock);
                                    let bodies = ffe_rs::navigation::bodies_since(
                                        &cache, &entry, created, created,
                                    )?;
                                    Ok((bodies, entry.name.clone(), false, Some((entry, created))))
                                })
                            }
                            _ => Ok((nav.bodies.clone(), nav.system_name().to_owned(), true, None)),
                        };
                        match built {
                            Ok((bodies, name, is_home, source)) => {
                                let view = system_map_view.unwrap_or_else(|| {
                                    ffe_rs::system_map::View::new_game(
                                        nav.new_game.as_ref().map_or(1, |game| game.start_type),
                                    )
                                });
                                let mut opened = ffe_rs::system_map::SystemMap::open(
                                    bodies, name, is_home, nav.clock, &view,
                                );
                                // F984: the camera comes no closer than the focus's model.
                                opened.floor = opened
                                    .bodies
                                    .get(opened.focus)
                                    .and_then(|body| {
                                        scene.as_ref()?.model_distance_exponent(body.model)
                                    })
                                    .map_or(0, |floor| floor as i16);
                                // Map Options "Names text" and "Orbits".
                                opened.names = prefs.maps[3];
                                opened.orbits = prefs.maps[4];
                                system_map = Some(opened);
                                system_map_source = source;
                                // The pages (description, economy, sky) are left.
                                map_page = None;
                                // F966/F974 light the 0x23 icon (the system map).
                                if let Some(page) = map_keys::page(MapAction::Select) {
                                    map_console = page;
                                }
                            }
                            Err(error) => message = format!("System map error: {error}"),
                        }
                    }
                }
                // The page's own input (F982).
                let mut close_system_map = false;
                let mut reopened = false;
                if let Some(sm) = system_map.as_mut() {
                    let held = |key| inp.is_key_down(key);
                    let slow = held(Key::LeftShift) || held(Key::RightShift);
                    let point = inp
                        .get_unscaled_mouse_pos(MouseMode::Pass)
                        .and_then(|(x, y)| {
                            display::logical_point(&prefs.display, x, y, inp.get_size())
                        });
                    let click_action = console_click.and_then(map_keys::click);
                    // F5 and F7-F10 are the galaxy map's own pages: the page
                    // closes and the galaxy map takes the key this frame.
                    if [Key::F5, Key::F7, Key::F9, Key::F10]
                        .into_iter()
                        .any(&pressed)
                        || (prefs.display.graphics != ffe_rs::modern::Graphics::Modern
                            && (pressed(Key::F8) || click_action == Some(MapAction::Picture)))
                        || matches!(
                            click_action,
                            Some(
                                MapAction::Page
                                    | MapAction::Details
                                    | MapAction::Next
                                    | MapAction::Previous
                            )
                        )
                    {
                        close_system_map = true;
                    }
                    let mut time_to = None;
                    let mut zoom = 1.0f64;
                    // F11 and F12 step the camera's distance by F982's factors, once for
                    // every frame they are held (the port's own: a press is five steps).
                    let steps = |key| if pressed(key) { 5 } else { 1 };
                    if held(Key::F11)
                        || click_action == Some(MapAction::ZoomIn)
                        || pressed(Key::NumPadPlus)
                    {
                        for _ in 0..steps(Key::F11) {
                            sm.zoom_in();
                        }
                    }
                    if held(Key::F12)
                        || click_action == Some(MapAction::ZoomOut)
                        || pressed(Key::NumPadMinus)
                    {
                        for _ in 0..steps(Key::F12) {
                            sm.zoom_out();
                        }
                    }
                    let smooth = (1.8f64 * elapsed).exp();
                    if held(Key::PageUp) || held(Key::Equal) {
                        zoom *= smooth;
                    }
                    if held(Key::PageDown) || held(Key::Minus) {
                        zoom /= smooth;
                    }
                    if zoom != 1.0 {
                        sm.zoom(zoom);
                    }
                    // F982's keys 3 and 4 step the time point (about 2.3 hours
                    // of game time to a second held).
                    let rate = if slow { 0.25 } else { 1.0 } * 0.0948 * 86_400.0 * elapsed;
                    if held(Key::Right) {
                        time_to = Some(sm.clock + rate);
                    }
                    if held(Key::Left) {
                        time_to = Some(sm.clock - rate);
                    }
                    // F6 again, or Delete: back to now and to the star.
                    if pressed(Key::F6)
                        || click_action == Some(MapAction::Select)
                        || pressed(Key::Delete)
                    {
                        if sm.clock != sm.now {
                            time_to = Some(sm.now);
                        }
                        sm.reset_focus();
                        reopened = true;
                    }
                    if pressed(Key::T) {
                        sm.navcomp = !sm.navcomp;
                        if sm.navcomp {
                            pending_log.add(
                                Source::Target,
                                "Click on a target or destination for autopilot",
                            );
                        }
                    }
                    if pressed(Key::C) {
                        if let Some(index) = sm.selected {
                            sm.focus_on(index);
                        }
                    }
                    if pressed(Key::Home) {
                        sm.reset_focus();
                    }
                    // The slider (action 0x80) moves the time point; a click on
                    // a body picks it (F983: the target, or with `t` the autopilot).
                    if let Some((x, y)) = point.filter(|_| mouse_edge) {
                        if ffe_rs::system_map::on_slider(x, y)
                            && !matches!(
                                console_click,
                                Some(Click::Navigation | Click::Labels | Click::Hyperspace)
                            )
                        {
                            time_to = Some(sm.clock + ffe_rs::system_map::slider_step(x, sm.home));
                        } else if console_click.is_none() && y < ffe_rs::system_map::VIEW_HEIGHT {
                            if let Some(index) = sm.pick(x, y) {
                                let again = sm.selected == Some(index);
                                sm.selected = Some(index);
                                if sm.home {
                                    nav.lock(index);
                                    if sm.navcomp {
                                        if nav.engage_body(index).is_some() {
                                            message = format!(
                                                "Autopilot engaged to {}.",
                                                sm.bodies[index].name
                                            );
                                        } else if nav.landed_view() {
                                            // The same refusal as the `K` key's.
                                            message =
                                                "Launch before engaging the autopilot.".to_owned();
                                        }
                                        sm.navcomp = false;
                                    }
                                }
                                if again {
                                    sm.focus_on(index);
                                }
                            }
                        }
                    }
                    // Right-button drag turns the view (F982's mouse accumulators), by
                    // the real mouse counts as the original adds them.
                    if active && inp.get_mouse_down(MouseButton::Right) {
                        if system_map_drag.is_some() && point.is_some() {
                            sm.rotate(f64::from(mouse_dx), f64::from(mouse_dy));
                        }
                        system_map_drag = point;
                    } else {
                        system_map_drag = None;
                    }
                    if let Some(clock) = time_to.filter(|clock| *clock != sm.clock) {
                        let bodies = match &system_map_source {
                            Some((entry, created)) => ffe_rs::navigation::bodies_since(
                                &cache,
                                entry,
                                *created,
                                ffe_rs::navigation::clock_words(clock),
                            ),
                            None => nav.bodies_at(&cache, clock),
                        };
                        match bodies {
                            Ok(bodies) => sm.set_time(bodies, clock),
                            Err(error) => message = format!("System map error: {error}"),
                        }
                    }
                    held_controls.disarm(&keys_down);
                }
                let _ = reopened;
                if close_system_map {
                    system_map = None;
                    system_map_source = None;
                    system_map_drag = None;
                }
                let sysmap_open = system_map.is_some();
                let mut hyperspace = false;
                // `I` over a star on the enhanced map: its details page (F7's).
                let mut star_details = false;
                if let Some(map) = galaxy.as_mut().filter(|_| !sysmap_open) {
                    let held = |key| inp.is_key_down(key);
                    let slow = held(Key::LeftShift) || held(Key::RightShift);
                    let rate = if slow { 0.25 } else { 1.0 };
                    // Arrows move the centre (three quarters of a sector a second), Page Up/Down
                    // or +/- zoom (the original's 0x1f40 a frame), dragging turns the view.
                    let step =
                        (f64::from(ffe_rs::galaxy_map::SECTOR) * 0.75 * rate * elapsed) as i32;
                    let (mut dx, mut dy) = (0, 0);
                    if held(Key::Left) {
                        dx -= step;
                    }
                    if held(Key::Right) {
                        dx += step;
                    }
                    if held(Key::Up) {
                        dy += step;
                    }
                    if held(Key::Down) {
                        dy -= step;
                    }
                    if dx != 0 || dy != 0 {
                        map.scroll(dx, dy);
                    }
                    let zoom = (f64::from(0x1f40) * rate * elapsed / 0.02) as i32;
                    if held(Key::PageUp) || held(Key::Equal) || held(Key::NumPadPlus) {
                        map.zoom_by(-zoom);
                    }
                    if held(Key::PageDown) || held(Key::Minus) || held(Key::NumPadMinus) {
                        map.zoom_by(zoom);
                    }
                    map.zoom = map.zoom.max(0x2000);
                    if pressed(Key::C) {
                        map.recentre();
                    }
                    let point = inp
                        .get_unscaled_mouse_pos(MouseMode::Pass)
                        .and_then(|(x, y)| {
                            display::logical_point(&prefs.display, x, y, inp.get_size())
                        });
                    // F843's `0x80..0xbc`: a click on a body of the diagram (F851's
                    // hot squares) shows that body's facts.
                    if let (Some(page), Some(selected), Some(viewer), Some((x, y))) = (
                        map_page.as_ref(),
                        map.selected.as_ref(),
                        scene.as_ref(),
                        point,
                    ) {
                        if active && mouse_edge && console_click.is_none() {
                            if let Some(index) = ffe_rs::map_pages::body_at(page, x, y) {
                                match ffe_rs::map_pages::body_info(&cache, viewer, selected, index)
                                {
                                    Ok(Some(info)) => map_page = Some(info),
                                    Ok(None) => {}
                                    Err(error) => message = format!("Map page error: {error}"),
                                }
                            }
                        }
                    }
                    // The original turns the map with the right button (F840 reads the
                    // mouse accumulators, which only move while it is held), by the real
                    // mouse counts; the port also lets the left button drag it.
                    let turning = mouse_down || inp.get_mouse_down(MouseButton::Right);
                    if active && turning && map_page.is_none() {
                        if map_drag.is_some() && point.is_some() {
                            map.rotate(mouse_dx as i16, mouse_dy as i16);
                        }
                        map_drag = point;
                    } else {
                        map_drag = None;
                    }
                }
                // The enhanced (flat) map's own controls (`enhancement-12`):
                // right-drag pans, the wheel zooms, X adds a route waypoint and
                // Home/C recentre on the current system.
                if let Some(map) = enhanced_map.as_mut().filter(|_| !sysmap_open) {
                    // The drive can change (a new one bought): plot with what it reaches now.
                    map.reach = nav.reach().unwrap_or(map.reach);
                    map.home_code = nav.current_system_code();
                    let point = inp
                        .get_unscaled_mouse_pos(MouseMode::Pass)
                        .and_then(|(x, y)| {
                            display::logical_point(&prefs.display, x, y, inp.get_size())
                        });
                    // Right-drag pans the map (drag right: view moves right).
                    if active && inp.get_mouse_down(MouseButton::Right) {
                        if let (Some(before), Some(now)) = (enhanced_drag, point) {
                            let units_per_pixel = 1.0 / map.zoom;
                            let dx = (now.0 - before.0) as f64 * units_per_pixel;
                            let dy = (now.1 - before.1) as f64 * units_per_pixel;
                            map.pan((-dx).round() as i32, dy.round() as i32);
                        }
                        enhanced_drag = point;
                    } else {
                        enhanced_drag = None;
                    }
                    // The wheel zooms (scroll up zooms in).
                    if let Some((_, y)) = inp.get_scroll_wheel() {
                        if y != 0.0 {
                            map.zoom_by(if y > 0.0 { 1.25 } else { 0.8 });
                        }
                    }
                    // The arrow keys pan the view the way they do on the 3D map (Right looks
                    // further right; Shift slows them), and Page Up/Down or +/- zoom it.
                    {
                        let held = |key| inp.is_key_down(key);
                        let slow = held(Key::LeftShift) || held(Key::RightShift);
                        let rate = if slow { 0.25 } else { 1.0 };
                        let step = 110.0 * rate * elapsed;
                        let (mut right, mut up) = (0.0, 0.0);
                        if held(Key::Left) {
                            right -= step;
                        }
                        if held(Key::Right) {
                            right += step;
                        }
                        if held(Key::Up) {
                            up += step;
                        }
                        if held(Key::Down) {
                            up -= step;
                        }
                        if right != 0.0 || up != 0.0 {
                            map.pan_pixels(right, up);
                        }
                        if held(Key::PageUp) || held(Key::Equal) || held(Key::NumPadPlus) {
                            map.zoom_by(1.0 + 1.5 * rate * elapsed);
                        }
                        if held(Key::PageDown) || held(Key::Minus) || held(Key::NumPadMinus) {
                            map.zoom_by(1.0 / (1.0 + 1.5 * rate * elapsed));
                        }
                    }
                    if pressed(Key::Home) || pressed(Key::C) {
                        map.recentre();
                    }
                    // Only the mouse selects: the keys and a drag just move the view. A click
                    // on a star selects it and adds it to the route (plotting a course
                    // through other stars when it is beyond one jump); a click on a star
                    // already on the route takes it off again. X does the same for the star
                    // under the pointer, or the one last clicked.
                    let mut clicked: Option<(u32, [i32; 3], u16)> = None;
                    let mut under_pointer: Option<(u32, [i32; 3], u16)> = None;
                    // A page covers the stars: they cannot be pointed at or clicked.
                    if let (Some(tables), Some((x, y))) = (
                        sector_tables.as_ref(),
                        point.filter(|_| active && console_click.is_none() && map_page.is_none()),
                    ) {
                        if y < ffe_rs::enhancements::galaxy_map::VIEW_H {
                            let plots = map.plots(tables);
                            under_pointer = ffe_rs::enhancements::galaxy_map::hit(&plots, x, y)
                                .map(|plot| (plot.code, plot.position, plot.kind));
                        }
                    }
                    if mouse_edge && !inp.get_mouse_down(MouseButton::Right) {
                        clicked = under_pointer;
                    }
                    if pressed(Key::I) {
                        match under_pointer {
                            Some((code, position, kind)) => {
                                page_star = Some(ffe_rs::galaxy_map::Selected {
                                    position,
                                    code,
                                    kind,
                                });
                                star_details = true;
                            }
                            None if map_page.is_none() => {
                                message = "Point at a star to see its system map.".to_owned();
                            }
                            None => {}
                        }
                    }
                    if pressed(Key::X) && map_page.is_none() {
                        match under_pointer.or_else(|| {
                            map.selected
                                .as_ref()
                                .map(|selected| (selected.code, selected.position, selected.kind))
                        }) {
                            Some(star) => clicked = Some(star),
                            None => {
                                message =
                                    "No star is selected: point at one, or click it.".to_owned();
                            }
                        }
                    }
                    if let (Some((code, position, kind)), Some(tables)) =
                        (clicked, sector_tables.as_ref())
                    {
                        let name_of = |code: u32| -> Option<String> {
                            scene
                                .as_ref()
                                .and_then(|viewer| viewer.system_name(code))
                                .map(|name| name.iter().map(|b| char::from(*b)).collect())
                        };
                        map.pick(code, position, kind);
                        let leg_fuel = |distance| nav.leg_fuel(distance);
                        let plan = ffe_rs::enhancements::galaxy_map::PlanContext {
                            sectors: tables,
                            systems: system_details.as_ref(),
                            fuel: &leg_fuel,
                        };
                        let result = map.click_star(
                            ffe_rs::enhancements::galaxy_map::course::Stop { code, position },
                            &plan,
                        );
                        message = result.message(
                            &name_of(code).unwrap_or_default(),
                            map.route.len(),
                            &name_of,
                        );
                        let route: Vec<(u32, [i32; 3])> =
                            map.route.iter().map(|w| (w.code, w.position)).collect();
                        // A star the hold cannot pay the fuel to reach is not added: it comes
                        // straight off again, with the stops plotted to it, and is not selected.
                        let added = matches!(
                            result,
                            ffe_rs::enhancements::galaxy_map::Clicked::Added
                                | ffe_rs::enhancements::galaxy_map::Clicked::Plotted(_)
                        );
                        if added
                            && matches!(
                                nav.check_route(&route),
                                Err(ffe_rs::navigation::RouteProblem::Fuel { .. })
                            )
                        {
                            map.remove_star(code);
                            map.selected = None;
                            message = ffe_rs::enhancements::galaxy_map::fuel_block_message(
                                &name_of(code).unwrap_or_default(),
                                nav.route_fuel_needed(&route).unwrap_or(0),
                                nav.drive.map_or(0, |drive| drive.fuel),
                            );
                        }
                        // Say at once when the route as it now stands cannot be flown, and why.
                        let route: Vec<(u32, [i32; 3])> =
                            map.route.iter().map(|w| (w.code, w.position)).collect();
                        if !route.is_empty() && !added {
                            if let Err(problem) = nav.check_route(&route) {
                                message.push(' ');
                                message.push_str(
                                    &ffe_rs::enhancements::galaxy_map::course_problem(
                                        &problem,
                                        nav.route_fuel_needed(&route).unwrap_or(0),
                                        nav.drive.map_or(0, |drive| drive.fuel),
                                    ),
                                );
                                message.push('.');
                            }
                        }
                    }
                    if pressed(Key::Backspace) && !map.route.is_empty() {
                        map.clear_route();
                        message = "Route cleared.".to_owned();
                    }
                    if trace_flight {
                        eprintln!(
                            "trace map centre={:?} zoom={:.6} route={:?} auto={:?} selected={:?} course={:?}",
                            map.centre,
                            map.zoom,
                            map.route.iter().map(|w| w.code).collect::<Vec<_>>(),
                            map.route.iter().map(|w| w.auto).collect::<Vec<_>>(),
                            map.selected.as_ref().map(|s| s.code),
                            (
                                nav.course_ready,
                                nav.check_route(
                                    &map.route
                                        .iter()
                                        .map(|w| (w.code, w.position))
                                        .collect::<Vec<_>>()
                                )
                                .map(|c| (c.legs.len(), c.fuel, c.have))
                                .map_err(|e| e.to_string())
                            ),
                        );
                    }
                }
                // The map page's function keys and console icons (F5-F12) work on
                // either map: the original 3D one and the enhanced flat one share the
                // centre and selected star they read, and the zoom is applied to
                // whichever is open.
                let map_state = galaxy
                    .as_ref()
                    .map(|map| (map.centre, map.selected.clone()))
                    .or_else(|| {
                        enhanced_map
                            .as_ref()
                            .map(|map| (map.centre, map.selected.clone()))
                    });
                if let Some((centre, selected_star)) = map_state.filter(|_| !sysmap_open) {
                    let mut zoom_steps = 0i32;
                    // F840 owns F5-F12 while this page is showing (map_keys):
                    // F5 the controls page, F6 select, F7 details, F8 picture,
                    // F9/F10 details with next/previous, F11/F12 zoom. The
                    // details and picture screens are later slices; their keys
                    // light the original button and report that state. F969's
                    // console hot areas send the same function-key actions, so
                    // a click on the map row is routed the same way.
                    let mut actions = Vec::new();
                    if let Some(action) = console_click.and_then(map_keys::click) {
                        actions.push(action);
                    }
                    if star_details {
                        actions.push(MapAction::Details);
                    }
                    // The 3D map's pages are of the star at its centre (F843). The
                    // enhanced map has no such star: its pages are of the current
                    // system, or of the one `I` was pressed over.
                    let enhanced = galaxy.is_none() && enhanced_map.is_some();
                    let current_star = enhanced_map
                        .as_ref()
                        .zip(sector_tables.as_ref())
                        .and_then(|(map, tables)| map.star(tables, nav.current_system_code()));
                    let mut map_key = false;
                    for (offset, key) in [
                        Key::F5,
                        Key::F6,
                        Key::F7,
                        Key::F8,
                        Key::F9,
                        Key::F10,
                        Key::F11,
                        Key::F12,
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        if pressed(key) {
                            map_key = true;
                            if let Some(action) = map_keys::action(5 + offset as u8) {
                                actions.push(action);
                            }
                        }
                    }
                    for action in actions {
                        if action == MapAction::Picture
                            && prefs.display.graphics == ffe_rs::modern::Graphics::Modern
                        {
                            continue;
                        }
                        // Any other screen than the star's own pages puts them back
                        // on the current system.
                        if enhanced
                            && matches!(
                                action,
                                MapAction::Page | MapAction::Select | MapAction::Picture
                            )
                        {
                            page_star = None;
                        }
                        let selected_star = if enhanced {
                            page_star.clone().or_else(|| current_star.clone())
                        } else {
                            selected_star.clone()
                        };
                        match action {
                            // In picture mode F11/F12 step its zoom (F845's `0xfb` and
                            // `0xfc`) and redraw the sky; otherwise they zoom the map.
                            MapAction::ZoomIn | MapAction::ZoomOut
                                if map_page.as_ref().is_some_and(|p| p.background.is_some()) =>
                            {
                                let next = if action == MapAction::ZoomIn {
                                    sky_zoom - 1
                                } else {
                                    sky_zoom + 1
                                };
                                if (1..=255).contains(&next) {
                                    if let Some(viewer) = scene.as_ref() {
                                        match ffe_rs::map_pages::picture(
                                            &cache, viewer, centre, next,
                                        ) {
                                            Ok(page) => {
                                                sky_zoom = next;
                                                map_page = Some(page);
                                            }
                                            Err(error) => {
                                                message = format!("Map page error: {error}");
                                            }
                                        }
                                    }
                                }
                            }
                            MapAction::ZoomIn => zoom_steps -= 1,
                            MapAction::ZoomOut => zoom_steps += 1,
                            MapAction::Page => {
                                map_console = ffe_rs::console::MapConsole::default();
                                map_page = None;
                                message = if prefs.display.graphics == ffe_rs::modern::Graphics::Modern {
                                    "Map controls: F7 details, F9 trade, F10 government, F11/F12 zoom."
                                } else { "Map controls: F6 select, F7 details, F8 picture, F9/F10 next/previous, F11/F12 zoom." }
                                .to_owned();
                            }
                            action => {
                                // F6 returns from a page to the map; F7 is the
                                // system description (F842), which needs a
                                // selected star as F843's `0xf7` does.
                                if action == MapAction::Select {
                                    map_page = None;
                                }
                                // F7, F9 and F10 are F843's `0xf7`, `0xf9` and
                                // `0xfa`: each needs a selected star, and F9/F10
                                // draw nothing for a system with no information.
                                let mut shown = false;
                                // F8: the sky as seen from the map's centre (F844).
                                if action == MapAction::Picture {
                                    if let Some(viewer) = scene.as_ref() {
                                        match ffe_rs::map_pages::picture(
                                            &cache, viewer, centre, sky_zoom,
                                        ) {
                                            Ok(page) => {
                                                map_page = Some(page);
                                                shown = true;
                                            }
                                            Err(error) => {
                                                message = format!("Map page error: {error}");
                                                shown = true;
                                            }
                                        }
                                    }
                                }
                                if matches!(
                                    action,
                                    MapAction::Details | MapAction::Next | MapAction::Previous
                                ) {
                                    if let (Some(viewer), Some(selected)) =
                                        (scene.as_ref(), selected_star.as_ref())
                                    {
                                        let built = match action {
                                            MapAction::Details => ffe_rs::map_pages::description(
                                                &cache,
                                                viewer,
                                                Some(selected),
                                            )
                                            .map(Some),
                                            MapAction::Next => ffe_rs::map_pages::economy(
                                                &cache,
                                                viewer,
                                                selected,
                                                &|index| {
                                                    nav.market_tables()?
                                                        .name(index)
                                                        .map(str::to_owned)
                                                },
                                            ),
                                            _ => {
                                                ffe_rs::map_pages::people(&cache, viewer, selected)
                                            }
                                        };
                                        match built {
                                            Ok(Some(page)) => {
                                                map_page = Some(page);
                                                shown = true;
                                            }
                                            Ok(None) => shown = true,
                                            Err(error) => {
                                                message = format!("Map page error: {error}");
                                                shown = true;
                                            }
                                        }
                                    }
                                }
                                if let Some(page) = map_keys::page(action) {
                                    map_console = page;
                                }
                                if shown {
                                    continue;
                                }
                                message = match action {
                                    MapAction::Select => "Map controls selected.".to_owned(),
                                    MapAction::Picture => {
                                        "The map's sky needs the model data.".to_owned()
                                    }
                                    _ if enhanced_map.is_some() => {
                                        "No star is selected: click one on the map.".to_owned()
                                    }
                                    _ => "No star is selected: centre the map on one.".to_owned(),
                                };
                            }
                        }
                    }
                    if map_key {
                        held_controls.disarm(&keys_down);
                    }
                    if zoom_steps != 0 {
                        if let Some(map) = galaxy.as_mut() {
                            let slow =
                                inp.is_key_down(Key::LeftShift) || inp.is_key_down(Key::RightShift);
                            let rate = if slow { 0.25 } else { 1.0 };
                            let zoom = (f64::from(0x1f40) * rate * elapsed / 0.02) as i32;
                            map.zoom_by(zoom * zoom_steps);
                            map.zoom = map.zoom.max(0x2000);
                        } else if let Some(map) = enhanced_map.as_mut() {
                            map.zoom_by(1.25f64.powi(-zoom_steps));
                        }
                    }
                    // F843's `0x80..0xbc` on the enhanced map's pages: a click on a
                    // body of the diagram shows its facts, as the 3D map's block does.
                    let point = inp
                        .get_unscaled_mouse_pos(MouseMode::Pass)
                        .and_then(|(x, y)| {
                            display::logical_point(&prefs.display, x, y, inp.get_size())
                        });
                    let star = page_star.clone().or_else(|| current_star.clone());
                    if let (true, Some(page), Some(star), Some(viewer), Some((x, y))) =
                        (enhanced, map_page.as_ref(), star, scene.as_ref(), point)
                    {
                        if active && mouse_edge && console_click.is_none() {
                            if let Some(index) = ffe_rs::map_pages::body_at(page, x, y) {
                                match ffe_rs::map_pages::body_info(&cache, viewer, &star, index) {
                                    Ok(Some(info)) => map_page = Some(info),
                                    Ok(None) => {}
                                    Err(error) => message = format!("Map page error: {error}"),
                                }
                            }
                        }
                    }
                }
                if map_page.is_none() || enhanced_map.is_none() {
                    page_star = None;
                }
                // F840/F832: the star nearest the map's centre is the jump
                // destination. It is stored in the navigator (the original's
                // `+0x25c..0x264`/`+0x27c`), not as a body lock, so `H` still jumps
                // after the map closes. A centre with no star clears it (F837).
                if let (Some(map), Some(tables)) = (galaxy.as_mut(), sector_tables.as_ref()) {
                    map.update_selection(tables);
                    match map.selected.as_ref() {
                        Some(selected) => nav.set_destination(selected.code, selected.position),
                        None => nav.clear_destination(),
                    }
                } else if let Some(map) = enhanced_map.as_mut() {
                    match map.selected.as_ref() {
                        Some(selected) => nav.set_destination(selected.code, selected.position),
                        None => nav.clear_destination(),
                    }
                } else if nav.view == NavView::Galaxy {
                    // No 3D map (a cache without the sector tables): the systems
                    // list's selected row is the destination.
                    match (
                        nav.system_code(nav.selected),
                        nav.system_position(nav.selected),
                    ) {
                        (Some(code), Some(position)) => nav.set_destination(code, position),
                        _ => nav.clear_destination(),
                    }
                }
                // F908's request: `h` (action 0x68), the ship diagram's jump
                // icon (record 0x45 at (17,174), whose DATA_007259 area is the
                // same action) or the right-hand hot area 0x0f, with or without
                // the map open.
                // F1056's action 0xd0 under the autopilot lamp: F1018 while
                // the autopilot flies (mode 2), else F1020. Port change (owner
                // requested): the whole lamp (0x49) toggles the autopilot; the
                // original's upper half (24,158..166) is the `t` target button.
                let lamp_click = !engines_page
                    && !docked_nav
                    && !status_page
                    && (click_point.and_then(|(x, y)| ffe_rs::console::systems_click(x, y))
                        == Some(ffe_rs::console::SystemsClick::Autopilot)
                        || console_click == Some(Click::Target));
                let autopilot_off_click = lamp_click && nav.autopilot_engaged();
                let autopilot_on_click = lamp_click && !nav.autopilot_engaged();
                let jump_icon = !engines_page
                    && !docked_nav
                    && !status_page
                    && click_point.and_then(|(x, y)| ffe_rs::console::systems_click(x, y))
                        == Some(ffe_rs::console::SystemsClick::Hyperspace);
                if !docked_nav
                    && (pressed(Key::H) || jump_icon || console_click == Some(Click::Hyperspace))
                {
                    if let Some(route) = enhancements
                        .enhanced_galaxy_map
                        .then(|| {
                            marked_route(&enhanced_map, &parked_enhanced, nav.current_position())
                        })
                        .flatten()
                    {
                        // The marked route is flown as one jump: its legs run together as a
                        // single, longer transit (the jump below). It stays marked: a refused
                        // jump leaves it to edit, and a made one reopens the map at the new
                        // system without it.
                        route_legs = route;
                        hyperspace = true;
                    } else if nav.destination.is_some() {
                        hyperspace = true;
                    } else {
                        message =
                            "No hyperspace destination: open the map (G) and choose a system."
                                .to_owned();
                    }
                }
                let mut engage = false;
                if nav.view != NavView::Closed {
                    // The ffe-rs system map and galaxy list take the arrow keys; the
                    // original navigation computer is a mouse list (its rows are hot
                    // areas 0xd1..0xe2), so it has no selection keys.
                    if nav.view != NavView::Places {
                        if pressed(Key::Up) && galaxy.is_none() && enhanced_map.is_none() {
                            nav.step_selection(-1);
                        }
                        if pressed(Key::Down) && galaxy.is_none() && enhanced_map.is_none() {
                            nav.step_selection(1);
                        }
                    }
                    if matches!(nav.view, NavView::System | NavView::Places) {
                        if pressed(Key::Right) || pressed(Key::PageDown) {
                            nav.turn_page(1);
                        }
                        if pressed(Key::Left) || pressed(Key::PageUp) {
                            nav.turn_page(-1);
                        }
                    }
                    let mut enter = pressed(Key::Enter) && nav.view != NavView::Places;
                    if let Some((x, y)) =
                        click_point.filter(|_| galaxy.is_none() && enhanced_map.is_none())
                    {
                        let count = nav.lines(ship_position(&original, &state)).len();
                        let row = match nav.view {
                            NavView::System => Screen::nav_row(x, y).filter(|row| *row < count),
                            NavView::Places => {
                                if glass_on {
                                    // The glass projection draws its own rows
                                    // (`places_projection`); pick with its layout.
                                    let panel = places_projection(
                                        nav.system_name(),
                                        &nav.lines(ship_position(&original, &state)),
                                        nav.selected,
                                    );
                                    ffe_rs::glass_dash::projection::click(
                                        prefs.display.rect(inp.get_size()),
                                        &panel,
                                        x,
                                        y,
                                    )
                                } else if prefs.display.graphics == ffe_rs::modern::Graphics::Modern
                                {
                                    Screen::modern_place_row(x, y)
                                } else {
                                    Screen::place_row(x, y)
                                }
                                .filter(|row| *row < count)
                            }
                            _ => Screen::map_row(nav.selected, count, x, y),
                        };
                        if let Some(row) = row {
                            nav.selected = row;
                            // A click on a body of this system engages the autopilot; a
                            // click on a system selects it (H hyperspaces).
                            if matches!(nav.view, NavView::System | NavView::Places) {
                                enter = true;
                            } else {
                                message = "H hyperspaces to the selected system.".to_owned();
                            }
                        }
                    }
                    if nav.view == NavView::Galaxy
                        && enter
                        && click_point.is_none()
                        && system_map.is_none()
                    {
                        hyperspace = true;
                    }
                    engage = enter && matches!(nav.view, NavView::System | NavView::Places);
                }
                // enhancement-15: H charges the drive first (Elite Dangerous's frame shift
                // charge). The jump itself starts when the charge is done; H again cancels.
                if enhancements.hyperspace_streaks {
                    if nav.transit.is_some() {
                        jump_charge = None;
                    } else if state.mode != ffe_rs::flight::Mode::Flight {
                        jump_charge = None;
                        staged_route.clear();
                    } else if hyperspace {
                        hyperspace = false;
                        held_controls.disarm(&keys_down);
                        if jump_charge.take().is_some() {
                            route_legs.clear();
                            staged_route.clear();
                            jump_aim = None;
                            message = "Jump cancelled.".to_owned();
                        } else {
                            // A marked route is flown a star at a time: this jump takes the
                            // first leg and the rest wait for the ship to arrive and line up.
                            let mut legs = std::mem::take(&mut route_legs);
                            staged_route = if legs.len() > 1 {
                                legs.split_off(1)
                            } else {
                                Vec::new()
                            };
                            // The ship turns to the star itself while the drive charges; the
                            // autopilot's guidance would fight the turn, so it is let go.
                            if nav.autopilot_engaged() {
                                nav.cancel();
                                if let Some(model) = original.as_mut() {
                                    model.clear_guidance();
                                }
                            }
                            jump_aim = original
                                .as_ref()
                                .and_then(|model| jump_heading_for(nav, model, &legs));
                            jump_charge = Some(JumpCharge::new(legs));
                            message =
                                "Hyperdrive charging: aligning with the destination.".to_owned();
                        }
                    } else if jump_charge.as_ref().is_some_and(|charge| {
                        charge.ready(jump_aim.is_none_or(|aim| {
                            original.as_ref().is_none_or(|model| {
                                ffe_rs::enhancements::hyperspace::heading::aligned(
                                    nose_of(model),
                                    aim,
                                )
                            })
                        }))
                    }) {
                        if let Some(JumpCharge { legs, .. }) = jump_charge.take() {
                            route_legs = legs;
                            jump_aim = None;
                            hyperspace = true;
                        }
                    }
                }
                if docked_nav && (hyperspace || engage) {
                    // A route is planned docked, never flown from the berth.
                    hyperspace = false;
                    engage = false;
                    message =
                        "Launch first: the hyperdrive and autopilot work in flight.".to_owned();
                }
                if hyperspace || engage {
                    held_controls.disarm(&keys_down);
                    if original.is_none() {
                        // Navigation moves the original flight model's ship: start it,
                        // as O does.
                        original = Some(source_flight_model(
                            &cache,
                            scene.as_ref(),
                            &state,
                            acceleration,
                            options.dev,
                        )?);
                    }
                    if hyperspace {
                        // F909 reads Left Alt's key state as the jump starts:
                        // held, the jump is a forced mis-jump.
                        let forced = inp.is_key_down(Key::LeftAlt);
                        let mut legs_flown = 1;
                        // F908: the scripts may hold the jump (global 0xf).
                        let jump = if ffe_rs::scripts::permits(
                            &mut state,
                            nav,
                            &cache,
                            script_assets.as_ref(),
                            ffe_rs::scripts::veto::JUMP,
                            1,
                        ) {
                            if route_legs.is_empty() {
                                nav.hyperspace_to_destination_with(&cache, forced)
                            } else {
                                // enhancement-12: every marked leg as one transit.
                                let legs = std::mem::take(&mut route_legs);
                                legs_flown = legs.len();
                                nav.hyperspace_route(&cache, &legs, forced)
                            }
                        } else {
                            route_legs.clear();
                            staged_route.clear();
                            Err(String::new())
                        };
                        match jump {
                            Ok(jumped) => {
                                // enhancement-12: a long jump or a whole route plays a
                                // longer tunnel and sound, by the distance flown.
                                // enhancement-15: the streaks need time to gather speed
                                // and slow again, so they get at least six seconds.
                                // enhancement-15 plays by the distance flown too, with
                                // room for the streaks' and sounds' ramps.
                                if enhancements.hyperspace_streaks {
                                    nav.stretch_transit_to(
                                        ffe_rs::enhancements::hyperspace::streaks::transit_seconds(
                                            jumped.distance,
                                            legs_flown,
                                        ),
                                    );
                                } else if enhancements.enhanced_galaxy_map {
                                    nav.stretch_transit_to(
                                        ffe_rs::navigation::enhanced_transit_seconds(
                                            jumped.distance,
                                            legs_flown,
                                        ),
                                    );
                                }
                                // F912: at the arrival point with no velocity
                                // and no set speed; F1030 holds it there. The
                                // jump ends any autopilot (F909 cleared the
                                // system), so its guidance goes first or its
                                // release would copy the exit speed into Set.
                                if let Some(model) = original.as_mut() {
                                    model.clear_guidance();
                                    model.teleport(jumped.arrival);
                                }
                                ffe_rs::navigation::burn_fuel(
                                    &mut state.hold,
                                    nav.drive,
                                    jumped.fuel,
                                );
                                // F908's sample `0x21` (enhancement-15's clips replace it).
                                if !new_hyperspace_sound {
                                    sound.play(Cue::Hyperspace);
                                }
                                hyperspace_sound_left = HYPERSPACE_SAMPLE_SECONDS;
                                let lost = apply_misjump(
                                    &jumped,
                                    &mut state,
                                    &mut pending_log,
                                    &mut views,
                                );
                                if !lost {
                                    in_transit = Some(jumped);
                                }
                                nav.view = NavView::Closed;
                            }
                            Err(error) => {
                                staged_route.clear();
                                message = format!("Jump refused: {error}");
                                // The status line is not drawn, so a refusal after the
                                // drive had charged looked like a jump that never came.
                                // A script's veto has no text of its own.
                                if !error.is_empty() {
                                    pending_log.add(Source::Navigation, message.clone());
                                    eprintln!(
                                        "{message} (altitude {}, takeoff {:?})",
                                        nav.altitude, nav.takeoff
                                    );
                                }
                            }
                        }
                    } else if let Some(body) = nav.engage() {
                        pending_log
                            .replace(Source::Autopilot, format!("Autopilot to {}.", body.name));
                        nav.view = NavView::Closed;
                    }
                }
                if !docked_nav
                    && (pressed(Key::Backspace)
                        || console_click == Some(Click::AutopilotOff)
                        || autopilot_off_click)
                {
                    // F1018: leave the autopilot and drop the set speed to
                    // DATA_008866 (0), so the ship brakes instead of coasting on
                    // at the speed the autopilot had set. The source also leaves
                    // any clearance to time out (F867), so it is not released here.
                    if nav.cancel() {
                        if let Some(model) = original.as_mut() {
                            model.halt();
                        }
                        message = "Autopilot off.".to_owned();
                        sound.play(Cue::UiBeep);
                        // F864 clears the current replace-mode message when the
                        // autopilot ends instead of printing another line.
                        pending_log.clear(Source::Autopilot);
                    }
                }
                // Targets: a click on a body in the view, T (Shift+T the previous) or the
                // target buttons lock on to it; K or the AUTOPILOT button flies there, and
                // at a station asks for clearance and docks.
                if npc_capsule_click && nav.view == NavView::Places {
                    nav.view = NavView::Closed;
                }
                if nav.view == NavView::Closed && !docked_nav {
                    let ship = ship_position(&original, &state);
                    // enhancement-10: the port-only NPC targeting button opens
                    // the nearest-first list of ships in F1109's range band.
                    // Clicking a row selects it exactly as a view click does
                    // (`ship_lock` + `missile_lock`); the button closes the list.
                    let npc_targeting = enhancements.npc_labels
                        && state.mode == ffe_rs::flight::Mode::Flight
                        && !status_page
                        && !prefs.open
                        && galaxy.is_none()
                        && enhanced_map.is_none()
                        && system_map.is_none();
                    let mut npc_click_consumed = false;
                    if npc_targeting {
                        let unit = ffe_rs::original_flight::UNITS_PER_FLIGHT_UNIT;
                        let names = cache
                            .asset("base:text/names")
                            .and_then(|bytes| ffe_core::names::Names::new(bytes).ok());
                        // Any other console icon or screen action closes the
                        // list, dropping only the lock made through it.
                        if combat_labels_open && console_click.is_some() {
                            ffe_rs::enhancements::targeting_computer::clear_list_selection(
                                combat_labels_selection,
                                &mut nav.ship_lock,
                                &mut nav.missile_lock,
                            );
                            combat_labels_open = false;
                            combat_labels_view = None;
                            combat_labels_selection = None;
                        }
                        if let Some((x, y)) = click_point.filter(|_| console_click.is_none()) {
                            if npc_capsule_click {
                                combat_labels_open = !combat_labels_open;
                                npc_click_consumed = true;
                                if combat_labels_open {
                                    combat_labels_view = Some(views.mode);
                                    message =
                                        "Combat targeting: click a ship to select it.".to_owned();
                                } else {
                                    message = "Combat targeting off.".to_owned();
                                    ffe_rs::enhancements::targeting_computer::clear_list_selection(
                                        combat_labels_selection,
                                        &mut nav.ship_lock,
                                        &mut nav.missile_lock,
                                    );
                                    combat_labels_view = None;
                                    combat_labels_selection = None;
                                }
                            } else if combat_labels_open
                                && ffe_rs::enhancements::targeting_computer::npc_list_hit(x, y)
                            {
                                npc_click_consumed = true;
                                let rows = ffe_rs::enhancements::targeting_computer::npc_labels(
                                    &nav.ships,
                                    ship_position(&original, &state),
                                    unit,
                                    names.as_ref(),
                                );
                                // The glass projection lays its rows out itself;
                                // the classic list keeps F1099's grid.
                                let picked = if glass_on {
                                    let panel = ships_projection(&rows, combat_labels_selection);
                                    ffe_rs::glass_dash::projection::click(
                                        prefs.display.rect(inp.get_size()),
                                        &panel,
                                        x,
                                        y,
                                    )
                                } else {
                                    ffe_rs::enhancements::targeting_computer::npc_row(
                                        x,
                                        y,
                                        rows.len(),
                                    )
                                };
                                if let Some(label) = picked.and_then(|index| rows.get(index)) {
                                    let (id, name) = (label.ship, label.name.clone());
                                    nav.locked = None;
                                    if nav.lock_ship(id).is_some() {
                                        nav.missile_lock = Some(id);
                                        combat_labels_selection = Some(id);
                                        sound.play(Cue::UiBeep2);
                                        message = format!("Target: {name}.");
                                        // Selecting a row returns to the flight
                                        // view so the target square is visible;
                                        // the lock itself stays set.
                                        ffe_rs::enhancements::targeting_computer::close_after_row_selection(
                                            &mut combat_labels_open,
                                            &mut combat_labels_view,
                                        );
                                    }
                                }
                            }
                        }
                    }
                    if pressed(Key::T)
                        || f5_click == Some(0x74)
                        || (console_click == Some(Click::Target) && (engines_page || status_page))
                    {
                        let back =
                            inp.is_key_down(Key::LeftShift) || inp.is_key_down(Key::RightShift);
                        let threat = (modern_dogfights && !back)
                            .then(|| nav.dogfight_threat(ship).map(|npc| npc.id))
                            .flatten()
                            .filter(|id| Some(*id) != nav.ship_lock);
                        if let Some(id) = threat {
                            if let Some(attacker) = nav.lock_ship(id) {
                                message = format!("Target: {}.", attacker.name);
                                sound.play(Cue::UiBeep2);
                            }
                        } else if state.loadout.auto_targetter() {
                            // F1054's 't' (action 0x74): with the Auto targetter
                            // (`ship+0xc8 & 0x80`) T toggles `DATA_007246` and
                            // Shift+T `DATA_007247`; arming stores the current
                            // target as the one to skip (`DATA_007248/7249`).
                            if back {
                                let armed = targeter.toggle_combat(nav.ship_lock);
                                message = if armed {
                                    "Combat targetter armed: put a ship under the crosshair."
                                        .to_owned()
                                } else {
                                    "Combat targetter off.".to_owned()
                                };
                            } else {
                                let armed = targeter
                                    .toggle_navigation(nav.locked.map(|index| index as u32));
                                message = if armed {
                                    "Navigation targetter armed: put an object under the crosshair."
                                        .to_owned()
                                } else {
                                    "Navigation targetter off.".to_owned()
                                };
                            }
                        } else if let Some(id) = if back { nav.ship_lock } else { None } {
                            // The port's older gesture (no Auto targetter): Shift+T
                            // locks the currently locked ship as the missile
                            // target. Kept as a documented deviation so the
                            // new-game Eagle can still fire its missiles.
                            let name = nav
                                .ships
                                .iter()
                                .find(|ship| ship.id == id)
                                .map_or_else(String::new, |ship| ship.name.clone());
                            nav.missile_lock = if nav.missile_lock == Some(id) {
                                None
                            } else {
                                Some(id)
                            };
                            if nav.missile_lock.is_some() {
                                pending_log.replace(
                                    Source::Target,
                                    format!("Missile target locked: {name}. M launches."),
                                );
                            } else {
                                pending_log.replace(Source::Target, "Missile target lock off.");
                            }
                        } else if nav.ship_lock.is_some() {
                            nav.cycle_ship_lock(if back { -1 } else { 1 });
                        } else {
                            nav.cycle_lock(ship, if back { -1 } else { 1 });
                        }
                    }
                    // F1054's 'e' (0x65), ';' (0x3b) and Insert (0x2): F935
                    // lights the ECM bits; F718's missile update then destroys
                    // the models in `DATA_000029`. There is no energy or ammo
                    // cost in the source.
                    // In Custom `E` is only the roll key: the E.C.M. answers to its own binding.
                    if (pressed(Key::E) && !prefs.custom)
                        || pressed(Key::Semicolon)
                        || pressed(Key::Insert)
                        || f5_click == Some(0x65)
                    {
                        match state.loadout.ecm() {
                            Some(ecm) => {
                                let naval = ecm == ffe_core::equipment::Ecm::Naval;
                                let losses = nav.ecm_with(naval, enhancements.ecm_nn500);
                                sound.play(if naval { Cue::NavalEcm } else { Cue::Ecm });
                                message = if losses.is_empty() {
                                    "ECM: no missiles in range.".to_owned()
                                } else {
                                    format!(
                                        "ECM destroys {} missile{}.",
                                        losses.len(),
                                        if losses.len() == 1 { "" } else { "s" }
                                    )
                                };
                            }
                            None => message = "No E.C.M. system fitted.".to_owned(),
                        }
                    }
                    // F1056's '/' (0x2f): `+0xe9 ^= 0x40`, the Cloud Analyser's display.
                    if pressed(Key::Slash) || f5_click == Some(0x2f) {
                        analyser_display = !analyser_display;
                        sound.play(Cue::Chaff);
                    }
                    // F1056's 'b' (0x62): F937 sets off the Energy Bomb (general bit
                    // 26): F936 hits every ship within distance class 0x11 with 0x105,
                    // and the bit is cleared (its 4 t are freed). The port's Classic
                    // keys keep B (it is the brake otherwise); Ctrl+B works in any scheme.
                    let ctrl = inp.is_key_down(Key::LeftCtrl) || inp.is_key_down(Key::RightCtrl);
                    if ((pressed(Key::B) && (ctrl || !prefs.modern)) || f5_click == Some(0x62))
                        && state.loadout.general & ENERGY_BOMB_BIT != 0
                        && nav.sequence.is_none()
                    {
                        state.loadout.general &= !ENERGY_BOMB_BIT;
                        let at = ship_position(&original, &state);
                        let hits = nav.energy_bomb(at);
                        // F937 plays sample 0x1b, the ship explosion.
                        sound.play(Cue::ShipExplosion);
                        let destroyed = hits
                            .iter()
                            .filter(|(_, attack)| {
                                attack.damage == ffe_core::laser::Damage::Destroyed
                            })
                            .count();
                        for (name, attack) in &hits {
                            if attack.damage == ffe_core::laser::Damage::Destroyed {
                                let bounty = if state.loadout.general & RADAR_MAPPER_BIT != 0 {
                                    attack.bounty
                                } else {
                                    0
                                };
                                state.credits =
                                    state.credits.saturating_add(bounty.saturating_mul(10));
                                pending_log.add(
                                    Source::Combat,
                                    if bounty > 0 {
                                        format!("{name} destroyed. Message from Elite Federation: Well done Commander! A bounty of ${bounty}.0 has been paid.")
                                    } else if attack.crime {
                                        format!("{name} destroyed. You are wanted for murder.")
                                    } else {
                                        format!("{name} destroyed.")
                                    },
                                );
                                // F942's 0x98cf when the Elite score's high word moves.
                                if attack.rating_changed {
                                    pending_log
                                        .add(Source::Combat, ffe_core::status::ELITE_MESSAGE);
                                }
                            }
                        }
                        message = format!(
                            "Energy bomb: {} ship{} hit, {destroyed} destroyed.",
                            hits.len(),
                            if hits.len() == 1 { "" } else { "s" }
                        );
                    }
                    // F1054's 'c' (0x63): F1054 tests the Chaff Dispenser
                    // (general bit 11) and the chaff cargo word (`player+0x174`,
                    // the cargo array's commodity 32), spawns the model-0xa4
                    // object (`DATA_007253`) and calls F1057 once for every
                    // missile. The source never decrements the cargo word, so
                    // the port keeps the same free-launch behaviour (reported).
                    if pressed(Key::C) || f5_click == Some(0x63) {
                        let fitted = state.loadout.chaff_dispenser();
                        let chaff = state
                            .hold
                            .get(ffe_core::market::CHAFF)
                            .copied()
                            .unwrap_or(0);
                        if !fitted {
                            message = "No chaff dispenser fitted.".to_owned();
                        } else if chaff == 0 {
                            message = "No chaff in the hold.".to_owned();
                        } else if nav.sequence.is_some() {
                            message = "Chaff is only for flight.".to_owned();
                        } else {
                            let position = ship_position(&original, &state);
                            let radius = ffe_core::objects::ModelInfo::read(
                                model_records,
                                model_stats,
                                ffe_core::missile::DECOY_MODEL,
                            )
                            .map_or(0, |info| info.radii().1);
                            let decoy = nav.deploy_chaff(position, radius);
                            // F1054's pull rolls are F1530 words (PAR-17).
                            let mut rng = nav.random.state();
                            let pulled = nav.retarget_missiles(
                                ffe_core::missile::PLAYER_TARGET,
                                decoy,
                                |_| rng.next_u16() & 0x1000 != 0,
                            );
                            nav.random.take(rng);
                            sound.play(Cue::Chaff);
                            message = if pulled == 0 {
                                "Chaff deployed.".to_owned()
                            } else {
                                format!(
                                    "Chaff deployed: {pulled} missile{} decoyed.",
                                    if pulled == 1 { "" } else { "s" }
                                )
                            };
                        }
                    }
                    // Port change (owner requested): clicking anything in the
                    // view while the autopilot flies ends it, as the lamp does
                    // (F1018).
                    let view_click = !npc_click_consumed
                        && click_point.is_some_and(|(_, y)| {
                            console_click.is_none() && (12..118).contains(&y)
                        });
                    if view_click && nav.autopilot_engaged() && nav.cancel() {
                        if let Some(model) = original.as_mut() {
                            model.halt();
                        }
                        message = "Autopilot off.".to_owned();
                        pending_log.clear(Source::Autopilot);
                    }
                    if !npc_click_consumed {
                        if let Some(point) = click_point
                            .filter(|(_, y)| console_click.is_none() && (12..118).contains(y))
                        {
                            let unit = ffe_rs::original_flight::UNITS_PER_FLIGHT_UNIT;
                            {
                                let body_count = nav.bodies.len();
                                let mut candidates: Vec<(usize, [f64; 3], f64)> = nav
                                    .bodies
                                    .iter()
                                    .enumerate()
                                    .map(|(index, body)| {
                                        (
                                            index,
                                            body.position.map(|v| v as f64 / unit),
                                            body.radius as f64 / unit,
                                        )
                                    })
                                    .collect();
                                candidates.extend(nav.ships.iter().enumerate().filter_map(
                                    |(index, ship)| {
                                        ship.visible().then_some((
                                            body_count + index,
                                            ship.position.map(|v| v as f64 / unit),
                                            ship.radius as f64 / unit,
                                        ))
                                    },
                                ));
                                let hit = Screen::pick(
                                    &state,
                                    &views,
                                    scene.as_ref(),
                                    &candidates,
                                    point,
                                );
                                if let Some(index) = hit {
                                    if index < body_count {
                                        nav.ship_lock = None;
                                        if nav.lock(index).is_some() {
                                            sound.play(Cue::UiBeep);
                                        }
                                    } else {
                                        nav.locked = None;
                                        let id = nav.ships[index - body_count].id;
                                        if nav.lock_ship(id).is_some() {
                                            // A clicked ship is F1099's combat target
                                            // (`player+0xed`), the same word F1096 launches
                                            // a missile at.
                                            nav.missile_lock = Some(id);
                                            sound.play(Cue::UiBeep2);
                                        }
                                    }
                                }
                            }
                        }
                    }
                    // F1010/F1062/F1064: while an auto-targetter cursor is
                    // armed, F989's first live object within six pixels of the
                    // view centre becomes the target. An acquisition disarms
                    // the cursor; an empty crosshair only clears the target.
                    if targeter.navigation || targeter.combat {
                        let unit = ffe_rs::original_flight::UNITS_PER_FLIGHT_UNIT;
                        let project = |position: [i64; 3]| {
                            Screen::body_projection(
                                &state,
                                &views,
                                scene.as_ref(),
                                position.map(|v| v as f64 / unit),
                            )
                        };
                        let ship_entries: Vec<(u32, i32, i32)> = nav
                            .ships
                            .iter()
                            .filter(|ship| ship.visible())
                            .filter_map(|ship| project(ship.position).map(|(x, y)| (ship.id, x, y)))
                            .collect();
                        let body_entries: Vec<(u32, i32, i32)> = nav
                            .bodies
                            .iter()
                            .enumerate()
                            .filter_map(|(index, body)| {
                                project(body.position).map(|(x, y)| (index as u32, x, y))
                            })
                            .collect();
                        if targeter.navigation {
                            match ffe_rs::targeter::acquire(
                                &body_entries,
                                nav.locked.map(|index| index as u32),
                                targeter.previous_navigation,
                            ) {
                                Some(id) => {
                                    nav.locked = Some(id as usize);
                                    targeter.acquired_navigation();
                                    sound.play(Cue::UiBeep2);
                                    if let Some(body) = nav.bodies.get(id as usize) {
                                        message = format!("Navigation target: {}.", body.name);
                                    }
                                }
                                None => nav.locked = None,
                            }
                        }
                        if targeter.combat {
                            match ffe_rs::targeter::acquire(
                                &ship_entries,
                                nav.ship_lock,
                                targeter.previous_combat,
                            ) {
                                Some(id) => {
                                    nav.missile_lock = Some(id);
                                    let name = nav.lock_ship(id).map(|ship| ship.name.clone());
                                    targeter.acquired_combat();
                                    sound.play(Cue::UiBeep2);
                                    if let Some(name) = name {
                                        message = format!("Combat target: {name}. M launches.");
                                    }
                                }
                                None => {
                                    nav.ship_lock = None;
                                    nav.missile_lock = None;
                                }
                            }
                        }
                    }
                    // F1056's actions 0x10-0x19: a click on a pylon of the F5
                    // page's diagram picks that pylon (`+0xc4`); an empty pylon
                    // does nothing.
                    let pylon_click = f5_click.and_then(ffe_rs::combat::f5_pylon);
                    if pressed(Key::M) || pylon_click.is_some() {
                        // F1054's 'm': the first non-zero pylon in
                        // ship+0xd6..+0xdf; F1096 requires DATA_008875 (the
                        // combat target) and calls F941.
                        let pick = match pylon_click {
                            Some(pylon) => state.combat.missile_at(pylon),
                            None => state.combat.first_missile(),
                        };
                        match (pick, nav.missile_lock) {
                            (None, _) if pylon_click.is_some() => {}
                            (None, _) => {
                                pending_log.add(Source::Combat, "No missiles left.");
                            }
                            (Some(_), None) => {
                                message =
                                    "No missile target: lock a ship and press Shift+T.".to_owned()
                            }
                            (Some((pylon, code)), Some(id)) => {
                                let target = nav
                                    .ships
                                    .iter()
                                    .find(|ship| ship.id == id && ship.alive())
                                    .map(|ship| ship.name.clone());
                                match target {
                                    None => {
                                        pending_log
                                            .add(Source::Combat, "The missile target is gone.");
                                    }
                                    Some(name) => {
                                        let model = ffe_core::missile::model(code).unwrap_or(0);
                                        let stats = scene
                                            .as_ref()
                                            .and_then(|scene| scene.ship_stats(model));
                                        let missile_radius = ffe_core::objects::ModelInfo::read(
                                            model_records,
                                            model_stats,
                                            model,
                                        )
                                        .map_or(0, |info| info.radii().1);
                                        let launcher_radius = ffe_core::objects::ModelInfo::read(
                                            model_records,
                                            model_stats,
                                            state.ship,
                                        )
                                        .map_or(0, |info| info.radii().1);
                                        if let Some(spec) = ffe_rs::missile::MissileField::spec(
                                            code,
                                            stats,
                                            missile_radius,
                                        ) {
                                            let axes = ship_axes(&state);
                                            let position = ship_position(&original, &state);
                                            if state.combat.take_missile(pylon).is_some() {
                                                nav.launch_missile(
                                                    spec,
                                                    code,
                                                    0,
                                                    id,
                                                    position,
                                                    axes,
                                                    pylon,
                                                    launcher_radius,
                                                );
                                                sound.play(Cue::MissileLaunch);
                                                // F941 repeats F931's F237(ship, 3)
                                                // for the player's missile.
                                                match nav.player_fired(position) {
                                                    Some(report) => {
                                                        let mut text = report.offence.message;
                                                        if report.police {
                                                            text.push_str(
                                                                " Police are responding.",
                                                            );
                                                        }
                                                        pending_log.add(Source::Legal, text);
                                                    }
                                                    None => pending_log.add(
                                                        Source::Combat,
                                                        format!("Missile away at {name}."),
                                                    ),
                                                }
                                            }
                                        } else {
                                            message = "Missile model unavailable.".to_owned();
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if pressed(Key::K)
                        || console_click == Some(Click::Autopilot)
                        || autopilot_on_click
                    {
                        if state.loadout.general & (1 << 21) == 0 {
                            message = "No autopilot fitted.".to_owned();
                        } else if nav.landed_view() || nav.sequence.is_some() {
                            message = "Launch before engaging the autopilot.".to_owned();
                        } else if nav.locked.is_none() && nav.ship_lock.is_none() {
                            message =
                                "Lock a target first: click it in the view, or press T.".to_owned();
                        } else {
                            held_controls.disarm(&keys_down);
                            if original.is_none() {
                                // The autopilot flies the original flight model: start it, as
                                // O does.
                                original = Some(source_flight_model(
                                    &cache,
                                    scene.as_ref(),
                                    &state,
                                    acceleration,
                                    options.dev,
                                )?);
                            }
                            // Port addition (Improved combat): a selected ship
                            // is flown to, as a body is.
                            let ship = nav
                                .ship_lock
                                .filter(|_| nav.locked.is_none())
                                .and_then(|id| nav.engage_ship(id))
                                .map(|ship| ship.name.clone());
                            if let Some(name) = ship {
                                pending_log
                                    .replace(Source::Autopilot, format!("Autopilot to {name}."));
                            } else if let Some(body) = nav.engage_locked() {
                                if matches!(body.kind, NavKind::Station) {
                                    pending_log.replace(
                                        Source::Autopilot,
                                        format!("Autopilot: docking at {}.", body.name),
                                    );
                                } else {
                                    pending_log.replace(
                                        Source::Autopilot,
                                        format!("Autopilot to {}.", body.name),
                                    );
                                }
                            }
                        }
                    }
                }
            }
            if (pressed(Key::P) || (capture_start && frames == 40))
                && !at_station
                && model_lab.is_none()
                && model_viewer.is_none()
            {
                paused = !paused;
                held_controls.disarm(&keys_down);
            }
            // enhancement-1: the original's input block is skipped while time is
            // paused, so the turret could not turn. With the toggle on, run its
            // aim step alone; the ship and everything else stay frozen.
            if ffe_rs::camera::turret_aims_when_paused(enhancements.turrets_paused, paused) {
                let gun_mounts = scene
                    .as_ref()
                    .and_then(|scene| scene.ship_stats(state.ship))
                    .map_or(0, |stats| stats.gun_mounts);
                if state.mode == ffe_rs::flight::Mode::Flight
                    && !pad_board
                    && model_lab.is_none()
                    && model_viewer.is_none()
                    && views.mode.is_turret()
                {
                    let preset = input::Preset::from_modern(prefs.modern);
                    let [up, down, left, right] = input::turret_keys(preset);
                    let elapsed_ms = (elapsed * 1000.0) as u32;
                    let now = session.now();
                    let mut held = |keys: &[Key]| {
                        let down = keys.iter().find(|key| inp.is_key_down(**key)).copied();
                        for key in keys {
                            if Some(*key) != down {
                                held_since.remove(key);
                            }
                        }
                        down.map(|key| {
                            let since = *held_since.entry(key).or_insert(now);
                            (now.duration_since(since).as_secs_f64() * 50.0) as u32
                        })
                    };
                    let amount = |held| key_amount(elapsed_ms, held) as i16;
                    let (mouse_pitch, mouse_yaw) = input::turret_mouse(preset, mouse_steer);
                    let pitch = amount(held(&[up]))
                        .wrapping_sub(amount(held(&[down])))
                        .wrapping_add(mouse_pitch as i16);
                    let yaw = amount(held(&[left]))
                        .wrapping_sub(amount(held(&[right])))
                        .wrapping_add(mouse_yaw as i16);
                    views.mode = views.turret.step(views.mode, pitch, yaw, gun_mounts);
                }
            }
            if let Some(viewer) = model_viewer.as_mut() {
                let repeated = |key| i32::from(inp.is_key_pressed(key, KeyRepeat::Yes));
                viewer.step(repeated(Key::PageDown) - repeated(Key::PageUp));
                if pressed(Key::V) {
                    screen.cycle_model_viewer_skin(viewer.model().index);
                }
                viewer.turn(
                    repeated(Key::Right) - repeated(Key::Left),
                    repeated(Key::Up) - repeated(Key::Down),
                );
                viewer.zoom(
                    repeated(Key::Equal) + repeated(Key::NumPadPlus)
                        - repeated(Key::Minus)
                        - repeated(Key::NumPadMinus),
                );
                if pressed(Key::Key0) {
                    viewer.set_animation(0);
                }
                if pressed(Key::Key5) {
                    viewer.set_animation(32768);
                }
                if pressed(Key::Key9) {
                    viewer.set_animation(65535);
                }
                // Animation: original inputs over the viewer's clock.
                if pressed(Key::C) {
                    viewer.use_clock();
                }
                if pressed(Key::G) {
                    viewer.toggle_door();
                }
                if pressed(Key::T) {
                    viewer.cycle_rate();
                }
                // Engines: off / half / full thrust (global 15) for the glows.
                if pressed(Key::E) {
                    viewer.cycle_thrust();
                }
                viewer.advance((elapsed * 1000.0).round() as u32);
            } else if let Some(lab) = model_lab.as_mut() {
                if pressed(Key::Tab) {
                    lab.cycle_view();
                }
                lab.step_face(i32::from(pressed(Key::Period)) - i32::from(pressed(Key::Comma)))?;
                if pressed(Key::Key1) {
                    lab.select(0)?;
                }
                if pressed(Key::Key2) {
                    lab.select(1)?;
                }
                if pressed(Key::Key0) {
                    lab.set_animation(0);
                }
                if pressed(Key::Key5) {
                    lab.set_animation(32768);
                }
                if pressed(Key::Key9) {
                    lab.set_animation(65535);
                }
                let repeated = |key| i32::from(inp.is_key_pressed(key, KeyRepeat::Yes));
                lab.turn(
                    repeated(Key::Right) - repeated(Key::Left),
                    repeated(Key::Up) - repeated(Key::Down),
                )?;
            } else if !paused {
                // The original's view keys (FUNC_001001/FUNC_001056): F1 cycles,
                // F6 front, F7 rear, F9 external; the console icons do the same.
                // The ship's gun mounts (cache v12): more than two offer the turrets.
                let gun_mounts = scene
                    .as_ref()
                    .and_then(|scene| scene.ship_stats(state.ship))
                    .map_or(0, |stats| stats.gun_mounts);
                if state.mode == ffe_rs::flight::Mode::Flight && !pad_board {
                    // F1056's launch action (its action 9, Tab: scancode 0x0f
                    // maps to action 0x09) from a landed state: `0x34` goes
                    // straight to F1013's climb. The new game's `0x30` open-air
                    // pad is the same view; the action asks F654 and starts the
                    // climb through the docked-to-flight setup below. L is the
                    // port's long-standing convenience for the same action; in
                    // flight `L` is the original's text-label toggle instead.
                    let landed = nav.as_ref().and_then(|nav| nav.landed_state());
                    let pad_landed = nav.as_ref().is_some_and(|nav| nav.on_pad());
                    // Modern free flight: Tab is the boost (on a pad it still
                    // launches, below). Classic keeps the original action.
                    if modern_dogfights && landed.is_none() && !pad_landed {
                        let held = inp.is_key_down(Key::Tab);
                        if original.as_mut().is_some_and(|model| model.set_boost(held)) {
                            message = "Boost!".to_owned();
                            sound.boost();
                        }
                    }
                    // Action 9 (engines on) is also a click on either engine nozzle of
                    // the ship diagram, and 0x75 (undercarriage) on either wing:
                    // F1005 installs those areas (`DATA_007259`) with F1117's normal
                    // page; F1120's equipment page (F5) swaps them for its own.
                    let systems_click = if !engines_page && !status_page {
                        click_point.and_then(|(x, y)| ffe_rs::console::systems_click(x, y))
                    } else {
                        None
                    };
                    let mut launch = pressed(Key::L)
                        || ((landed.is_some() || pad_landed) && pressed(Key::Tab))
                        || systems_click == Some(ffe_rs::console::SystemsClick::EnginesOn)
                        || (capture_start && frames == 70);
                    // F1056's launch at a starport pad (state 0x30) refuses with 0x9938
                    // unless the crew count equals the requirement; a rough landing has
                    // no crew test (`ffe.asm:78637-78656`).
                    let at_starport_pad = pad_landed
                        || (landed.is_some()
                            && nav.as_ref().is_some_and(|nav| {
                                nav.landed_body()
                                    .and_then(|index| nav.bodies.get(index))
                                    .is_some_and(|body| body.kind == NavKind::Starport)
                            }));
                    if launch && at_starport_pad {
                        if let Some(why) =
                            ffe_rs::ship_identity::launch_refusal(&state, enhancements.no_crew)
                        {
                            message = why.to_owned();
                            pending_log.add(Source::Launch, why.to_owned());
                            launch = false;
                        }
                    }
                    if launch {
                        eprintln!(
                            "LAUNCH t={frames} landed={} pad_landed={} mode={:?} on_pad={} takeoff={} seq={}",
                            landed.is_some(),
                            pad_landed,
                            state.mode,
                            original.as_ref().is_some_and(|m| m.on_pad()),
                            nav.as_ref().is_some_and(|n| n.takeoff.is_some()),
                            nav.as_ref().is_some_and(|n| n.sequence.is_some()),
                        );
                    }
                    // `u` (action 0x75), or a click on a wing of the page: the undercarriage.
                    // F1056 ignores it while the takeoff's climb (0x24) is running.
                    if pressed(Key::U)
                        || systems_click == Some(ffe_rs::console::SystemsClick::Undercarriage)
                    {
                        let climbing =
                            nav.as_ref().and_then(|nav| nav.takeoff_state()) == Some(0x24);
                        if let Some(model) = original.as_mut().filter(|_| !climbing) {
                            // F1056 toggles `player+0xe9` bit 1, clears the
                            // warning bit and plays 0x0c then 0x14.
                            model.set_gear(!model.gear_down());
                            gear_warned = false;
                            sound.play_gear(model.gear_down());
                        }
                    }
                    // F1119: the climb puts the normal flight page back.
                    if nav.as_ref().is_some_and(|nav| nav.takeoff.is_some()) {
                        engines_page = false;
                    }
                    if launch
                        && (landed.is_some() || pad_landed)
                        && nav
                            .as_ref()
                            .is_some_and(|nav| nav.launch_needs_permission())
                    {
                        // F1056 action 9 at 0x30 without F654's clearance still
                        // launches; F237 records the offence (and the unpaid-fine
                        // one when this port's ledger is already over 5000).
                        if let Some(nav) = nav.as_mut() {
                            for text in nav.unauthorised_launch() {
                                pending_log.add(Source::Legal, text);
                            }
                            nav.launch_cleared = true;
                        }
                    }
                    if launch && (landed.is_some() || pad_landed) {
                        if let Some(nav) = nav.as_mut() {
                            if landed.is_some() {
                                let starport = nav
                                    .landed_body()
                                    .and_then(|index| nav.bodies.get(index))
                                    .is_some_and(|body| body.kind == NavKind::Starport);
                                match nav.begin_surface_launch() {
                                    Ok(()) if starport => {
                                        // An open-air starport's pad: the same F994
                                        // seat and planet-relative pad world as the
                                        // new game's, built by the docked-to-flight
                                        // block below.
                                        acceleration = 0;
                                        last_mode = ffe_rs::flight::Mode::Docked;
                                        // The system-world model takes no step on
                                        // this frame: the hand-off replaces it.
                                        if let Some(mut model) = original.take() {
                                            model.apply(&mut state);
                                        }
                                    }
                                    Ok(()) => {
                                        acceleration = 0;
                                        if let Some(model) = original.as_mut() {
                                            model.set_time_acceleration(0);
                                            // F1042's zero motion, then F1013's climb:
                                            // the up thrust is F1041's `0x24` request.
                                            model.begin_takeoff();
                                        }
                                        message = TAKEOFF_HINT.to_owned();
                                    }
                                    Err(why) => message = why,
                                }
                            } else {
                                match if ffe_rs::scripts::permits(
                                    &mut state,
                                    nav,
                                    &cache,
                                    script_assets.as_ref(),
                                    ffe_rs::scripts::veto::LAUNCH,
                                    1,
                                ) {
                                    nav.begin_launch()
                                } else {
                                    // F381: a script holds the ship (global 4).
                                    Err(String::new())
                                } {
                                    Ok(()) => {
                                        acceleration = 0;
                                        eprintln!(
                                            "LAUNCH begin_launch OK on_pad={}",
                                            original.as_ref().is_some_and(|m| m.on_pad())
                                        );
                                        match original.as_mut().filter(|model| model.on_pad()) {
                                            // F1056 action 9 at 0x30 sets 0x24 and
                                            // F1013 climbs from where the ship
                                            // stands: no new seat.
                                            Some(model) => {
                                                model.set_time_acceleration(0);
                                                model.begin_takeoff();
                                                message = TAKEOFF_HINT.to_owned();
                                            }
                                            // No pad world yet: the docked-to-flight
                                            // block below builds F994's pad model.
                                            None => last_mode = ffe_rs::flight::Mode::Docked,
                                        }
                                    }
                                    Err(why) => {
                                        eprintln!("LAUNCH begin_launch ERR: {why:?}");
                                        message = why;
                                    }
                                }
                            }
                        }
                    } else if systems_click == Some(ffe_rs::console::SystemsClick::EnginesOn)
                        && original.is_some()
                    {
                        // F1056's action 9 in flight (`JUMP_004420`), from the
                        // engine nozzles (the port has not wired plain Tab in
                        // flight to it, docs/CONTROLS.md): the 0x24
                        // climb becomes 0x26, the autopilot is cancelled (F1018),
                        // else `player+0xe9` bit 0 toggles the engines; switching
                        // them on runs F1020, which engages the autopilot on a
                        // locked target when one is fitted.
                        let climbing = nav.as_ref().is_some_and(|nav| {
                            nav.takeoff_state() == Some(ffe_core::traffic::state::TAKEOFF)
                        });
                        let autopilot = nav.as_ref().is_some_and(|nav| nav.autopilot_engaged());
                        if let (Some(model), Some(nav)) = (original.as_mut(), nav.as_mut()) {
                            if climbing {
                                if let Some(takeoff) = nav.takeoff.as_mut() {
                                    takeoff.state = ffe_core::traffic::state::AFTER_TAKEOFF;
                                }
                                model.set_mode(ffe_core::traffic::state::AFTER_TAKEOFF);
                                sound.play(Cue::Engine);
                            } else if autopilot {
                                if nav.cancel() {
                                    model.halt();
                                    message = "Autopilot off.".to_owned();
                                    pending_log.clear(Source::Autopilot);
                                }
                            } else if model.engines_on() {
                                model.set_engines_on(false);
                                message =
                                    "Engines off: the thrusters alone move the ship.".to_owned();
                            } else {
                                model.set_engines_on(true);
                                sound.play(Cue::Engine);
                                message = "Engines on.".to_owned();
                                if state.loadout.general & (1 << 21) != 0
                                    && nav.locked.is_some()
                                    && !nav.landed_view()
                                {
                                    if let Some(body) = nav.engage_locked() {
                                        pending_log.replace(
                                            Source::Autopilot,
                                            format!("Autopilot to {}.", body.name),
                                        );
                                    }
                                }
                            }
                        }
                    } else if pressed(Key::L) || console_click == Some(Click::Labels) {
                        // `l` / the console labels icon: toggle the object name
                        // labels (`DATA_008804+0xe9` bit 2, ffe.asm 78447-78465).
                        // enhancement-10's NPC list has its own button, so this
                        // stays the original text-label toggle.
                        labels = !labels;
                        message = if labels {
                            "Text labels on.".to_owned()
                        } else {
                            "Text labels off.".to_owned()
                        };
                    }
                    // F12's console icon is F1056's F1098 call (`78528`): the
                    // escape capsule or Stowmaster launches when fitted, and
                    // nothing happens (F1098 returns 0) when it is not. The key
                    // is the source's F12 (action 0xfc), as the console icon is;
                    // Ctrl+F12 is the developer model viewer instead, and F840
                    // owns F12 as zoom-out while the map page is open.
                    let ctrl_down =
                        inp.is_key_down(Key::LeftCtrl) || inp.is_key_down(Key::RightCtrl);
                    let status_keys = status_page || status_left;
                    if !status_keys
                        && (((pressed(Key::F12) && !ctrl_down) || pressed(Key::X))
                            && !map_page_open
                            || (console_click == Some(Click::Capsule) && !map_page_open))
                    {
                        match death::escape_craft(&state.loadout) {
                            Some(craft) => {
                                let stats = scene
                                    .as_ref()
                                    .and_then(|scene| scene.ship_stats(craft.model()));
                                if let Some(nav) = nav.as_mut() {
                                    let unit = ffe_rs::original_flight::UNITS_PER_FLIGHT_UNIT;
                                    leave_derelict(
                                        nav,
                                        state.ship,
                                        ship_position(&original, &state),
                                        state.velocity.map(|value| value * unit),
                                        ship_axes(&state),
                                    );
                                }
                                death::board(&mut state, craft, stats.as_ref());
                                // F1098 selects the front view (`+0xea = 0`).
                                views.mode = ViewMode::Front;
                                if original.is_some() {
                                    original = Some(source_flight_model(
                                        &cache,
                                        scene.as_ref(),
                                        &state,
                                        acceleration,
                                        options.dev,
                                    )?);
                                }
                                death::play_escape_audio(&mut sound);
                                pending_log
                                    .add(Source::Death, format!("{} launched.", craft.name()));
                            }
                            None => {
                                // F1098 returns 0 without a message when no
                                // escape craft is fitted (ffe.asm:78528).
                                message = "No escape capsule fitted.".to_owned();
                            }
                        }
                    }
                    let clicked = console_click.and_then(|click| match click {
                        Click::CycleView => Some(ViewButton::Cycle),
                        Click::Front => Some(ViewButton::Select(ViewMode::Front)),
                        Click::Rear => Some(ViewButton::Select(ViewMode::Rear)),
                        Click::External => Some(ViewButton::Select(ViewMode::External)),
                        Click::Turret => Some(ViewButton::Turret),
                        Click::Combat => Some(ViewButton::Select(ViewMode::Combat)),
                        _ => None,
                    });
                    let turret = ViewMode::turret(gun_mounts, views.turret.pitch);
                    let clicked = if map_page_open || status_keys || map_left {
                        None
                    } else {
                        clicked
                    };
                    // F1054's F10 (action 0xfb): the missile view needs the
                    // Missile Viewer (general bit 9) and a missile in flight
                    // (`player+0xef`); otherwise the key does nothing.
                    let mut view_note: Option<String> = None;
                    let view_command = [
                        Key::F1,
                        Key::F6,
                        Key::F7,
                        Key::F8,
                        Key::F9,
                        Key::F10,
                        Key::F11,
                    ]
                    .into_iter()
                    .find(|key| pressed(*key))
                    // F1 and F6..F12 belong to the status screen while it
                    // is up (F292), and F6..F12 to an open map page (F840);
                    // the F1 that closes a map only closes it.
                    .filter(|_| !status_keys && !map_page_open && !map_left)
                    .and_then(input::view_command)
                    // The console's missile-view button is F10's action 0xfb.
                    .or_else(|| {
                        (console_click == Some(Click::Missile) && !map_page_open && !status_keys)
                            .then_some(input::ViewCommand::Missile)
                    });
                    let chosen = if let Some(command) = view_command {
                        match command {
                            input::ViewCommand::Cycle => {
                                Some(views.mode.next(gun_mounts, views.turret.pitch))
                            }
                            input::ViewCommand::Front => Some(ViewMode::Front),
                            input::ViewCommand::Rear => Some(ViewMode::Rear),
                            input::ViewCommand::Turret => turret,
                            input::ViewCommand::External => Some(ViewMode::External),
                            input::ViewCommand::Combat => Some(ViewMode::Combat),
                            input::ViewCommand::Missile => {
                                if views.mode == ViewMode::Missile {
                                    Some(ViewMode::Missile)
                                } else if !state.loadout.missile_viewer() {
                                    view_note = Some(
                                        "F10: fit the Missile Viewer at a starport.".to_owned(),
                                    );
                                    None
                                } else if nav.as_ref().is_some_and(|nav| nav.missile_view.is_some())
                                {
                                    Some(ViewMode::Missile)
                                } else {
                                    view_note =
                                        Some("F10: no missile of yours is in flight.".to_owned());
                                    None
                                }
                            }
                        }
                    } else {
                        match clicked {
                            Some(ViewButton::Cycle) => {
                                Some(views.mode.next(gun_mounts, views.turret.pitch))
                            }
                            Some(ViewButton::Turret) => turret,
                            Some(ViewButton::Select(mode)) => Some(mode),
                            None => None,
                        }
                    };
                    // F1056's 0xfb: view 6 needs the Combat Computer
                    // (`ship+0xc8 & 0x40`); without it the key does nothing.
                    let chosen = match chosen {
                        Some(ViewMode::Combat) if !state.loadout.has_general(17) => {
                            view_note =
                                Some("F11: fit the Combat Computer at a starport.".to_owned());
                            None
                        }
                        other => other,
                    };
                    if let Some(next) = chosen {
                        if next == ViewMode::Combat && views.mode != ViewMode::Combat {
                            views.combat = ffe_rs::combat_computer::CombatCamera::enter();
                        }
                        let changed = next != views.mode;
                        views.mode = next;
                        if changed {
                            // F1125: `0x27` camera on a view change. The source
                            // changes the view silently; the port must not write
                            // a "Front View." entry into F271.
                            sound.play(Cue::Camera);
                            // enhancement-7 (fix 2): F1125 also sets global 0 to
                            // 4; the scripts act on it at the next boundary.
                            if enhancements.mission_fixes {
                                script_view_changed = true;
                            }
                        }
                    }
                    if let Some(note) = view_note {
                        message = note;
                    }
                }
                let now = session.now();
                let mut held = |keys: &[Key]| {
                    let down = keys.iter().find(|key| inp.is_key_down(**key)).copied();
                    for key in keys {
                        if Some(*key) != down {
                            held_since.remove(key);
                        }
                    }
                    down.map(|key| {
                        let since = *held_since.entry(key).or_insert(now);
                        // 50 Hz ticks held (DATA_KeyAccumTable).
                        (now.duration_since(since).as_secs_f64() * 50.0) as u32
                    })
                };
                let elapsed_ms = (elapsed * 1000.0) as u32;
                if views.mode.is_turret() && original.is_none() && !pad_board {
                    // FUNC_001038: the preset's steering keys aim the turret;
                    // Classic also aims with the right-button mouse. The ship
                    // holds its course.
                    let preset = input::Preset::from_modern(prefs.modern);
                    let [up, down, left, right] = input::turret_keys(preset);
                    let amount = |held| key_amount(elapsed_ms, held) as i16;
                    let (mouse_pitch, mouse_yaw) = input::turret_mouse(preset, mouse_steer);
                    let pitch = amount(held(&[up]))
                        .wrapping_sub(amount(held(&[down])))
                        .wrapping_add(mouse_pitch as i16);
                    let yaw = amount(held(&[left]))
                        .wrapping_sub(amount(held(&[right])))
                        .wrapping_add(mouse_yaw as i16);
                    views.mode = views.turret.step(views.mode, pitch, yaw, gun_mounts);
                }
                if views.mode == ViewMode::External && !pad_board {
                    // Modern sits further back than the original's camera so the
                    // third-person view is flyable; Classic keeps F1054's own
                    // distance. A distance the player zoomed to is kept.
                    if prefs.display.graphics == ffe_rs::modern::Graphics::Modern {
                        if views.external.distance == ffe_rs::camera::DEFAULT_DISTANCE {
                            views.external.distance = ffe_rs::camera::MODERN_DISTANCE;
                        }
                    } else if views.external.distance == ffe_rs::camera::MODERN_DISTANCE {
                        views.external.distance = ffe_rs::camera::DEFAULT_DISTANCE;
                    }
                    let keys = ExternalKeys {
                        left: held(&[Key::Left]),
                        right: held(&[Key::Right]),
                        up: held(&[Key::Up]),
                        down: held(&[Key::Down]),
                        zoom_out: held(&[Key::NumPadPlus, Key::Equal]),
                        zoom_in: held(&[Key::NumPadMinus, Key::Minus]),
                    };
                    let minimum = scene
                        .as_ref()
                        .and_then(|scene| scene.camera_minimum(state.ship))
                        .unwrap_or(0);
                    if let (Some(nav), Some(tools)) = (nav.as_ref(), landing_tools.as_ref()) {
                        let template = views;
                        let stats = scene
                            .as_ref()
                            .and_then(|scene| scene.ship_stats(state.ship));
                        let scale = scene
                            .as_ref()
                            .and_then(ffe_rs::screen::model_scale)
                            .unwrap_or(ffe_rs::original_flight::UNITS_PER_FLIGHT_UNIT);
                        views
                            .external
                            .step_checked(keys, elapsed_ms, minimum, |external| {
                                let candidate = ViewState {
                                    external: *external,
                                    lock_external: prefs.others[2],
                                    ..template
                                };
                                let camera = ffe_rs::camera::Camera::new(
                                    &state,
                                    &candidate,
                                    stats.as_ref(),
                                    scale,
                                );
                                ffe_rs::navigation::external_camera_is_clear(
                                    camera,
                                    state.position,
                                    nav,
                                    tools,
                                )
                            });
                    } else {
                        views.external.step(keys, elapsed_ms, minimum);
                    }
                }
                let mut dock_action: Option<StationAction> = None;
                let dock_before = dock.clone();
                // The landed view's way out of the services board: F1 is the
                // console's screen button (action 0xf1, module 3's F1003 which
                // returns to the flight view); Backspace is the port's
                // convenience and only leaves from the root, so sub-screens
                // still go back one level. The flight mode never changed, so
                // closing the board simply reveals the landed view again.
                if pad_board
                    && (pressed(Key::F1)
                        || console_click == Some(Click::CycleView)
                        || (pressed(Key::Backspace) && dock.screen == StationScreen::Services)
                        || (capture_start && frames == 60))
                {
                    pad_board = false;
                    if let Some(nav) = nav.as_ref() {
                        let name = nav
                            .docked
                            .and_then(|index| nav.bodies.get(index))
                            .map_or("the starport", |body| body.name.as_str());
                        message = format!("Landed at {name}. F4 for services, L to launch.");
                    }
                    held_controls.disarm(&keys_down);
                }
                if (state.mode == ffe_rs::flight::Mode::Docked || pad_board)
                    && !station_eye
                    && !status_page
                    && !docked_map_open
                    && nav.as_ref().is_none_or(|nav| nav.sequence.is_none())
                    && model_lab.is_none()
                    && model_viewer.is_none()
                {
                    let market_rows = if dock.screen == StationScreen::Market {
                        match nav
                            .as_mut()
                            .and_then(|nav| nav.docked.map(|station| (nav, station)))
                        {
                            Some((nav, station)) => {
                                trade::listing_with(nav, &cache, station, &state, dock.black_market)
                                    .map_or(0, |rows| rows.len())
                            }
                            None => 0,
                        }
                    } else {
                        0
                    };
                    // F383's list for this starport: F869/F622's tech level
                    // (DATA_008995) and the current fitted loadout. It is rebuilt
                    // every frame, so a Fit/Remove updates the fitted flags.
                    let tech_level = nav
                        .as_ref()
                        .and_then(|nav| nav.tech_level(&cache))
                        .unwrap_or(0);
                    // F383 sets global 0xa to the tech multiplier and signals
                    // 0xb, once as the screen is built: the scripts may change
                    // the second-hand records' prices.
                    if dock.screen == StationScreen::Upgrades && dock.price_multiplier.is_none() {
                        if let Some(nav) = nav.as_mut() {
                            dock.price_multiplier = Some(ffe_rs::scripts::upgrade_multiplier(
                                &mut state,
                                nav,
                                &cache,
                                script_assets.as_ref(),
                                tech_level,
                            ));
                        }
                    }
                    let upgrade_rows = if dock.screen == StationScreen::Upgrades {
                        station::upgrades_with(
                            tech_level,
                            &state.loadout,
                            &state.combat.lasers,
                            dock.price_multiplier,
                        )
                    } else {
                        Vec::new()
                    };
                    // F428's menu replaces the list: one plain row per mounting.
                    let mount_slots: Vec<usize> = dock
                        .mounting
                        .filter(|_| dock.screen == StationScreen::Upgrades)
                        .map(|choice| choice.slots())
                        .unwrap_or_default();
                    let choosing_mount = !mount_slots.is_empty();
                    let upgrade_fitted: Vec<bool> = if choosing_mount {
                        vec![false; mount_slots.len()]
                    } else {
                        upgrade_rows.iter().map(|row| row.fitted).collect()
                    };
                    let repair_rows = if dock.screen == StationScreen::Repairs {
                        station_repairs(&state, scene.as_ref())
                    } else {
                        Vec::new()
                    };
                    // The mission scripts' station menu: F327's screen number
                    // tells the scripts which page is up (F326 dispatches on
                    // it: F453's board, F538's market, F493's military office,
                    // ...), their console lines go to the log, and a screen
                    // they open (F331) is shown as the conversation page.
                    let docked_at = nav.as_ref().and_then(|nav| nav.docked);
                    if let (Some(nav), Some(station)) = (nav.as_mut(), docked_at) {
                        if let Some(assets) = script_assets.as_ref() {
                            if let Some(screen) = dock.screen.script_screen() {
                                let entered = last_dock_screen != Some(dock.screen)
                                    || (dock.screen == StationScreen::Bulletin && reopen_board);
                                if entered {
                                    if dock.screen == StationScreen::Bulletin {
                                        reopen_board = false;
                                    }
                                    // F326: on the board the station's adverts
                                    // are its own entries; the scripts add
                                    // theirs. F493's military office likewise
                                    // starts with the station's offers and its
                                    // signal 3 lets the scripts insert theirs.
                                    let native: Vec<_> = match dock.screen {
                                        StationScreen::Bulletin => nav
                                            .station_offers(&cache, station)
                                            .map(|offers| {
                                                offers
                                                    .posts
                                                    .iter()
                                                    .enumerate()
                                                    .map(|(index, post)| {
                                                        ffe_rs::scripts::native_entry(
                                                            index, post.code,
                                                        )
                                                    })
                                                    .collect()
                                            })
                                            .unwrap_or_default(),
                                        StationScreen::Military => {
                                            let day = nav.day();
                                            nav.military_offers(
                                                &cache,
                                                station,
                                                state.missions.military_points,
                                            )
                                            .map(|offers| {
                                                offers
                                                    .iter()
                                                    .filter(|offer| {
                                                        !state.missions.is_offer_known(offer, day)
                                                    })
                                                    .enumerate()
                                                    .map(|(index, offer)| {
                                                        ffe_rs::scripts::native_entry(
                                                            index, offer.code,
                                                        )
                                                    })
                                                    .collect()
                                            })
                                            .unwrap_or_default()
                                        }
                                        // The other screens' rows are the
                                        // port's (the scripts only hear the
                                        // clear).
                                        _ => Vec::new(),
                                    };
                                    if let Some((Err(error), _)) = ffe_rs::scripts::with_hooks(
                                        &mut state,
                                        nav,
                                        &cache,
                                        |scripts, hooks, today| {
                                            hooks.native = native;
                                            scripts.open_screen(&assets.image, hooks, today, screen)
                                        },
                                    ) {
                                        eprintln!("mission scripts: {error}");
                                    }
                                }
                            }
                            if let Some(messages) = script_messages.as_ref() {
                                // F349/F352's lines and the scripts' own
                                // selections of station codes.
                                let (lines, native) = match state.scripts.as_mut() {
                                    Some(scripts) => (
                                        std::mem::take(&mut scripts.engine.menu.lines),
                                        std::mem::take(&mut scripts.engine.menu.selected),
                                    ),
                                    None => (Vec::new(), Vec::new()),
                                };
                                let entries: Vec<_> = lines.iter().map(|line| line.entry).collect();
                                let mut transmission = String::new();
                                for line in ffe_rs::scripts::expand_all(
                                    &mut state,
                                    nav,
                                    &cache,
                                    station,
                                    assets,
                                    messages,
                                    &commander.name,
                                    &entries,
                                ) {
                                    if glass_on && !line.trim().is_empty() {
                                        if !transmission.is_empty() {
                                            transmission.push('\n');
                                        }
                                        transmission.push_str(&line);
                                    }
                                    pending_log.add(Source::Script, line);
                                }
                                // The menu's rows and title, expanded once per
                                // change as F327 draws them on a rebuild.
                                let wanted = state.scripts.as_ref().map(|scripts| {
                                    let menu = &scripts.engine.menu;
                                    let key = format!(
                                        "{:?}{:?}{}{}",
                                        menu.entries, menu.words, menu.title, menu.screen
                                    );
                                    // The station's adverts keep their own
                                    // text; only the scripts' are expanded.
                                    let mut wanted: Vec<_> = menu
                                        .entries
                                        .iter()
                                        .filter(|entry| {
                                            ffe_rs::scripts::native_index(entry).is_none()
                                        })
                                        .copied()
                                        .collect();
                                    wanted.push(ffe_core::script::menu::Entry {
                                        code: menu.title,
                                        words: menu.words,
                                        ..Default::default()
                                    });
                                    (key, wanted)
                                });
                                if let Some((key, wanted)) = wanted {
                                    if key != script_text_cache.0 {
                                        let mut texts = ffe_rs::scripts::expand_all(
                                            &mut state,
                                            nav,
                                            &cache,
                                            station,
                                            assets,
                                            messages,
                                            &commander.name,
                                            &wanted,
                                        );
                                        let title = texts.pop().unwrap_or_default();
                                        script_text_cache = (key, texts, title);
                                    }
                                }
                                if let Some(scripts) = state.scripts.as_mut() {
                                    for entry in native {
                                        // 0x983f "Hang up.": back to the board.
                                        if entry.code == 0x983f {
                                            scripts.engine.menu.active = false;
                                            dock.open(StationScreen::Bulletin);
                                            reopen_board = true;
                                        }
                                    }
                                    let menu = &scripts.engine.menu;
                                    if menu.active && !(2..=8).contains(&menu.screen) {
                                        if dock.screen != StationScreen::Script {
                                            dock.open(StationScreen::Script);
                                            script_bulletin_transmission.clear();
                                        }
                                        if !transmission.is_empty() {
                                            script_bulletin_transmission = transmission;
                                        }
                                    } else if dock.screen == StationScreen::Script {
                                        dock.open(StationScreen::Bulletin);
                                        reopen_board = true;
                                    }
                                }
                            }
                        }
                    }
                    last_dock_screen = Some(dock.screen);
                    let script_entries = state
                        .scripts
                        .as_ref()
                        .map_or(0, |scripts| scripts.engine.menu.entries.len());
                    // Once F326 has built the board, its rows are the menu's
                    // entries: the station's adverts with the scripts' among
                    // them.
                    let board_built = state
                        .scripts
                        .as_ref()
                        .is_some_and(|scripts| scripts.engine.menu.screen == 2);
                    // F622/F633's BBS and hull stock. Both are generated once
                    // per station and brought up to the day; the buy updates
                    // the same list.
                    let (bulletin_rows, ship_rows) = match nav
                        .as_mut()
                        .and_then(|nav| nav.docked.map(|station| (nav, station)))
                    {
                        Some((nav, station)) => match nav.station_offers(&cache, station) {
                            Ok(offers) => (offers.posts.len(), offers.rows(state.ship, None).len()),
                            Err(error) => {
                                if dock.screen == StationScreen::Bulletin
                                    || dock.screen == StationScreen::Ships
                                {
                                    message = format!("Station offers unavailable: {error}");
                                }
                                (0, 0)
                            }
                        },
                        None => (0, 0),
                    };
                    // The scripts' entries follow the station's adverts; on
                    // the conversation page they are the whole list.
                    let bulletin_rows = match dock.screen {
                        StationScreen::Bulletin if board_built => script_entries,
                        StationScreen::Bulletin => bulletin_rows,
                        StationScreen::Script => script_entries,
                        // F521's page: the suggested responses the conversation
                        // still offers (F522).
                        StationScreen::Reply => dock.reply_rows(),
                        _ => bulletin_rows,
                    };
                    let library = state
                        .scripts
                        .as_ref()
                        .map(ffe_rs::scripts::journals)
                        .unwrap_or_default();
                    // An open issue is F79's page, not a list.
                    let journal_rows = match dock.journal {
                        Some(_) => 0,
                        None => library.len() + state.missions.journal.len(),
                    };
                    let reading = dock.screen == StationScreen::Journal && dock.journal.is_some();
                    let comms_rows = state.missions.pages.len();
                    let military_rows = if dock.screen == StationScreen::Military {
                        // F493's list: the station's offers with the scripts'
                        // rows (signal 3's F346 inserts) in menu order.
                        match state
                            .scripts
                            .as_ref()
                            .map(|scripts| &scripts.engine.menu)
                            .filter(|menu| menu.screen == 7)
                        {
                            Some(menu) => menu.entries.len(),
                            None => match nav
                                .as_ref()
                                .and_then(|nav| nav.docked.map(|station| (nav, station)))
                            {
                                Some((nav, station)) => {
                                    let day = nav.day();
                                    nav.military_offers(
                                        &cache,
                                        station,
                                        state.missions.military_points,
                                    )
                                    .map_or(0, |offers| {
                                        offers
                                            .iter()
                                            .filter(|offer| {
                                                !state.missions.is_offer_known(offer, day)
                                            })
                                            .count()
                                    })
                                }
                                None => 0,
                            },
                        }
                    } else if dock.screen == StationScreen::Briefing {
                        // F508/F495/F496/F506: the response rows.
                        dock.briefing
                            .as_ref()
                            .map_or(0, |briefing| briefing.codes().len())
                    } else {
                        0
                    };
                    // F439's View page is the one row of the ship list.
                    let ship_rows =
                        if dock.screen == StationScreen::Ships && dock.view_ship.is_some() {
                            1
                        } else {
                            ship_rows
                        };
                    let rows = station::row_count(
                        dock.screen,
                        bulletin_rows,
                        market_rows,
                        if choosing_mount {
                            mount_slots.len()
                        } else {
                            upgrade_rows.len()
                        },
                        repair_rows.len(),
                        ship_rows,
                        journal_rows,
                        comms_rows,
                        military_rows,
                    );
                    // F552's conversation rows.
                    let rows = match dock.screen {
                        StationScreen::Police => {
                            dock.police.as_ref().map_or(1, |desk| desk.codes().len())
                        }
                        StationScreen::Services if glass_on => station::MODERN_SERVICES.len(),
                        _ => rows,
                    };
                    let menu_entry = |page, index| {
                        if glass_on && page == StationScreen::Services {
                            station::MODERN_SERVICES.get(index)
                        } else {
                            station::menu_entry(page, index, 0)
                        }
                    };
                    // F327/F329: a ten-pixel response row whose text wraps is
                    // `10 * lines` tall and moves every row below it, so the
                    // scroll window and the button hit areas must use the same
                    // heights the drawing does. Only the conversation pages
                    // (F521/F460/F331) can hold rows long enough to wrap; the
                    // station lists keep the source pitch.
                    let dock_row_texts: Option<Vec<String>> = match dock.screen {
                        StationScreen::Reply => {
                            let (code, system) = nav.as_ref().map_or((0, String::new()), |nav| {
                                (nav.current_system_code(), nav.system_name().to_owned())
                            });
                            dock.reply_texts(code, &system)
                        }
                        StationScreen::Briefing => dock.briefing.as_ref().map(|briefing| {
                            briefing.rows().into_iter().map(|row| row.text).collect()
                        }),
                        StationScreen::Script => Some(script_text_cache.1.clone()),
                        _ => None,
                    };
                    let projected_board = glass_on;
                    let dock_heights =
                        dock_row_texts
                            .as_ref()
                            .filter(|_| !projected_board)
                            .map(|texts| {
                                station::row_heights(
                                    dock.screen,
                                    texts.iter().map(String::as_str),
                                    |text| screen.text_width(text),
                                )
                            });
                    let dock_visible = projected_board
                        .then(|| bulletin::visible(dock.screen))
                        .or_else(|| {
                            dock_heights.as_ref().map(|heights| {
                                let from = dock.scroll.min(heights.len());
                                station::visible_rows(
                                    station::layout(dock.screen).pitch,
                                    &heights[from..],
                                )
                            })
                        });
                    // The port's journal/comms pages. The original journal is
                    // the ship library's viewer (F76/F78/F81); F4's comms list
                    // is the source of the messages. J/C are the port's keys
                    // while the station board has focus.
                    if pressed(Key::J) {
                        dock.open(StationScreen::Journal);
                        message = station::hint(StationScreen::Journal, 0, 0).to_owned();
                    }
                    if pressed(Key::C) {
                        dock.open(StationScreen::Comms);
                        message = station::hint(StationScreen::Comms, 0, 0).to_owned();
                    }
                    let projected_click = dock_click.and_then(|(x, y)| {
                        projected_board
                            .then(|| {
                                presenter.projected_station_click(
                                    prefs.display.rect(inp.get_size()),
                                    dock.screen,
                                    x,
                                    y,
                                )
                            })
                            .flatten()
                    });
                    let step = i32::from(pressed(Key::Down)) - i32::from(pressed(Key::Up));
                    if reading {
                        // F81's actions: the arrows (5 and 6) and the page
                        // steps (0xe and 0xf); the keys are the port's.
                        use ffe_rs::journal_page as page;
                        for (key, action) in [
                            (Key::Up, page::ACTION_LINE_UP),
                            (Key::Down, page::ACTION_LINE_DOWN),
                            (Key::PageUp, page::ACTION_PAGE_UP),
                            (Key::PageDown, page::ACTION_PAGE_DOWN),
                        ] {
                            if pressed(key) {
                                issue_action = Some(action);
                            }
                        }
                        if projected_board {
                            match projected_click {
                                Some(station::Hot::Up) => issue_action = Some(page::ACTION_PAGE_UP),
                                Some(station::Hot::More) => {
                                    issue_action = Some(page::ACTION_PAGE_DOWN)
                                }
                                _ => {}
                            }
                            if let Some((_, wheel)) = inp.get_scroll_wheel() {
                                if wheel >= 0.5 {
                                    issue_action = Some(page::ACTION_LINE_UP);
                                }
                                if wheel <= -0.5 {
                                    issue_action = Some(page::ACTION_LINE_DOWN);
                                }
                            }
                        } else if let Some((x, y)) = dock_click {
                            if let Some(action) = page::arrow_action(x, y, (10, 10)) {
                                issue_action = Some(action);
                            }
                        }
                        // F81 runs once per 20 ms frame of the original's.
                        issue_clock += real_dt;
                        while issue_clock >= 0.02 {
                            issue_clock -= 0.02;
                            let more = journal_issue.as_ref().is_some_and(|(_, text)| {
                                ffe_rs::journal_page::layout(text, issue_scroll.y, |code| {
                                    screen.glyph_advance(code)
                                })
                                .more_below
                            });
                            issue_scroll.tick(issue_action.take(), more);
                        }
                    } else if step != 0 {
                        dock.step_visible(
                            step,
                            rows,
                            dock_visible.unwrap_or_else(|| station::layout(dock.screen).visible()),
                        );
                    }
                    // The mouse wheel scrolls the list a row a notch (wheel up shows earlier
                    // entries, as the up arrow does). Always on, for every control scheme
                    // (it began as `enhancement-14`, a toggle, and was made permanent).
                    if !reading {
                        if let Some((_, wheel)) = inp.get_scroll_wheel() {
                            let notches = wheel.round() as i32;
                            if notches != 0 {
                                let visible = dock_visible
                                    .unwrap_or_else(|| station::layout(dock.screen).visible());
                                dock.wheel(-notches.clamp(-3, 3), rows, visible);
                            }
                        }
                    }
                    if trace_flight {
                        eprintln!(
                            "trace dock screen={:?} scroll={} selected={} rows={}",
                            dock.screen, dock.scroll, dock.selected, rows
                        );
                    }
                    // Classic's F354 dispatches 1–4. Modern numbers the rest of the visible rows too.
                    let digits = [
                        Key::Key1,
                        Key::Key2,
                        Key::Key3,
                        Key::Key4,
                        Key::Key5,
                        Key::Key6,
                        Key::Key7,
                        Key::Key8,
                    ];
                    let digit_count = if projected_board { digits.len() } else { 4 };
                    let mut open_selected_journal = false;
                    for (rank, &key) in digits[..digit_count].iter().enumerate() {
                        if pressed(key) {
                            let index = dock.scroll + rank;
                            // F354's digit picks one of the *drawn* rows; a
                            // wrapped ten-pixel row can leave fewer than four.
                            let visible = dock_visible
                                .unwrap_or_else(|| station::layout(dock.screen).visible());
                            if index < rows && rank < visible {
                                dock.selected = index;
                                if dock.screen == StationScreen::Market {
                                    // A number selects the market line; B/N trade it.
                                } else if dock.screen == StationScreen::Upgrades {
                                    // F354's digit action is the left (Fit) button.
                                    dock_action = Some(StationAction::Fit { row: index });
                                } else if dock.screen == StationScreen::Repairs {
                                    // F354's digit action is the row button.
                                    dock_action = Some(StationAction::Repair { row: index });
                                } else if dock.screen == StationScreen::Ships {
                                    // F354's digit action is the left (Buy) button.
                                    dock_action = Some(StationAction::BuyShip { row: index });
                                } else if dock.screen == StationScreen::Police {
                                    dock_action = Some(StationAction::Reply { row: index });
                                } else if matches!(
                                    dock.screen,
                                    StationScreen::Bulletin
                                        | StationScreen::Script
                                        | StationScreen::Reply
                                ) {
                                    dock_action = Some(if dock.screen == StationScreen::Reply {
                                        StationAction::Reply { row: index }
                                    } else {
                                        StationAction::Post { row: index }
                                    });
                                } else if dock.screen == StationScreen::Comms {
                                    dock_action = Some(StationAction::ReadPage { row: index });
                                } else if projected_board && dock.screen == StationScreen::Journal {
                                    open_selected_journal = true;
                                } else if dock.screen == StationScreen::Military {
                                    dock_action = Some(StationAction::MilitaryPost { row: index });
                                } else if dock.screen == StationScreen::Briefing {
                                    dock_action = Some(StationAction::MilitaryReply { row: index });
                                } else if let Some(entry) = menu_entry(dock.screen, index) {
                                    dock_action = Some(entry.action);
                                }
                            }
                        }
                    }
                    if (pressed(Key::Enter) || open_selected_journal)
                        && dock.screen != StationScreen::Market
                        && dock.selected < rows
                    {
                        if dock.screen == StationScreen::Upgrades {
                            dock_action = Some(StationAction::Fit { row: dock.selected });
                        } else if dock.screen == StationScreen::Repairs {
                            dock_action = Some(StationAction::Repair { row: dock.selected });
                        } else if dock.screen == StationScreen::Ships {
                            dock_action = Some(StationAction::BuyShip { row: dock.selected });
                        } else if matches!(
                            dock.screen,
                            StationScreen::Bulletin | StationScreen::Script | StationScreen::Reply
                        ) {
                            dock_action = Some(if dock.screen == StationScreen::Reply {
                                StationAction::Reply { row: dock.selected }
                            } else {
                                StationAction::Post { row: dock.selected }
                            });
                        } else if dock.screen == StationScreen::Journal {
                            // F81: a journal of the list opens its issue.
                            if let (None, Some((slot, _))) =
                                (dock.journal, library.get(dock.selected))
                            {
                                dock.journal = Some(*slot);
                                dock.selected = 0;
                                dock.scroll = 0;
                                journal_issue = None;
                                issue_scroll = ffe_rs::journal_page::Scroll::open();
                                issue_action = None;
                            }
                        } else if dock.screen == StationScreen::Comms {
                            dock_action = Some(StationAction::ReadPage { row: dock.selected });
                        } else if dock.screen == StationScreen::Military {
                            dock_action = Some(StationAction::MilitaryPost { row: dock.selected });
                        } else if dock.screen == StationScreen::Briefing {
                            dock_action = Some(StationAction::MilitaryReply { row: dock.selected });
                        } else if dock.screen == StationScreen::Police {
                            dock_action = Some(StationAction::Reply { row: dock.selected });
                        } else if let Some(entry) = menu_entry(dock.screen, dock.selected) {
                            dock_action = Some(entry.action);
                        }
                    }
                    if pressed(Key::Backspace) {
                        dock_action = Some(StationAction::Back);
                    }
                    if let Some((x, y)) = dock_click {
                        let hot = if projected_board {
                            projected_click.filter(|hot| !reading || *hot == station::Hot::Back)
                        } else {
                            station::click_with_heights(
                                dock.screen,
                                dock.scroll,
                                rows,
                                Some(&upgrade_fitted),
                                dock_heights.as_deref(),
                                x,
                                y,
                            )
                        };
                        let hot = if !projected_board
                            && prefs.display.graphics == ffe_rs::modern::Graphics::Modern
                        {
                            hot.or_else(|| {
                                station::launch_label_hit(dock.screen, dock.scroll, x, y)
                            })
                        } else {
                            hot
                        };
                        if let Some(hot) = hot {
                            match hot {
                                station::Hot::Row(index) => {
                                    if projected_board && dock.screen == StationScreen::Market {
                                        dock.selected = index;
                                    } else if projected_board
                                        && dock.screen == StationScreen::Upgrades
                                    {
                                        dock.selected = index;
                                        if choosing_mount {
                                            dock_action = Some(StationAction::Fit { row: index });
                                        }
                                    } else if projected_board && dock.screen == StationScreen::Ships
                                    {
                                        dock.selected = index;
                                    } else if projected_board && dock.screen == StationScreen::Comms
                                    {
                                        dock.selected = index;
                                        dock_action = Some(StationAction::ReadPage { row: index });
                                    } else if dock.screen == StationScreen::Repairs {
                                        dock_action = Some(StationAction::Repair { row: index });
                                    } else if dock.screen == StationScreen::Police {
                                        dock_action = Some(StationAction::Reply { row: index });
                                    } else if matches!(
                                        dock.screen,
                                        StationScreen::Bulletin
                                            | StationScreen::Script
                                            | StationScreen::Reply
                                    ) {
                                        dock.selected = index;
                                        dock_action =
                                            Some(if dock.screen == StationScreen::Reply {
                                                StationAction::Reply { row: index }
                                            } else {
                                                StationAction::Post { row: index }
                                            });
                                    } else if dock.screen == StationScreen::Military {
                                        dock.selected = index;
                                        dock_action =
                                            Some(StationAction::MilitaryPost { row: index });
                                    } else if dock.screen == StationScreen::Briefing {
                                        dock.selected = index;
                                        dock_action =
                                            Some(StationAction::MilitaryReply { row: index });
                                    } else if dock.screen == StationScreen::Journal {
                                        if let (None, Some((slot, _))) =
                                            (dock.journal, library.get(index))
                                        {
                                            dock.journal = Some(*slot);
                                            dock.selected = 0;
                                            dock.scroll = 0;
                                            journal_issue = None;
                                            issue_scroll = ffe_rs::journal_page::Scroll::open();
                                            issue_action = None;
                                        }
                                    } else if let Some(entry) = menu_entry(dock.screen, index) {
                                        dock_action = Some(entry.action);
                                    }
                                }
                                station::Hot::Market { buy, row } => {
                                    dock.selected = row;
                                    dock_action = Some(StationAction::Trade { buy, row });
                                }
                                station::Hot::Outfit { remove, row } => {
                                    dock.selected = row;
                                    dock_action = Some(if remove {
                                        StationAction::Remove { row }
                                    } else {
                                        StationAction::Fit { row }
                                    });
                                }
                                station::Hot::Ship { view, row } => {
                                    dock.selected = row;
                                    dock_action = Some(if view {
                                        StationAction::ViewShip { row }
                                    } else {
                                        StationAction::BuyShip { row }
                                    });
                                }
                                // Both arrows are F355(±1): one entry, the original's. (The
                                // down arrow used to page a whole window and ran to the end.)
                                station::Hot::More | station::Hot::Down => {
                                    let visible = dock_visible
                                        .unwrap_or_else(|| station::layout(dock.screen).visible());
                                    dock.arrow(
                                        if projected_board { visible as i32 } else { 1 },
                                        rows,
                                        visible,
                                    );
                                }
                                station::Hot::Up => {
                                    let visible = dock_visible
                                        .unwrap_or_else(|| station::layout(dock.screen).visible());
                                    dock.arrow(
                                        if projected_board {
                                            -(visible as i32)
                                        } else {
                                            -1
                                        },
                                        rows,
                                        visible,
                                    );
                                }
                                station::Hot::Back => {
                                    dock_action = Some(StationAction::Back);
                                }
                            }
                        }
                    }
                    // On the View page the list is the viewed hull's one row:
                    // its Buy and View buttons act on that stock row.
                    if let (StationScreen::Ships, Some(viewed)) = (dock.screen, dock.view_ship) {
                        dock_action = match dock_action {
                            Some(StationAction::BuyShip { .. }) => {
                                Some(StationAction::BuyShip { row: viewed })
                            }
                            Some(StationAction::ViewShip { .. }) => {
                                Some(StationAction::ViewShip { row: viewed })
                            }
                            other => other,
                        };
                    }
                }
                let ship_step = i32::from(pressed(Key::PageDown)) - i32::from(pressed(Key::PageUp));
                if ship_step != 0 {
                    message = match ships.step(state.ship, ship_step) {
                        Some(ship) => {
                            state.ship = ship;
                            // The object's six thruster words come from the new
                            // hull's statistics, not the previous hull's.
                            state.damage.thrusters = None;
                            // The port has no outfitting: the new-game front laser
                            // stays fitted while the hull has a gun mount, and is
                            // removed from a hull with none.
                            let mounts = scene
                                .as_ref()
                                .and_then(|scene| scene.ship_stats(ship))
                                .map_or(0, |stats| stats.gun_mounts);
                            if mounts <= 0 {
                                state.combat.lasers = [0; 4];
                            }
                            // FUNC_001110 re-applies the closest-camera limit.
                            let minimum = scene
                                .as_ref()
                                .and_then(|scene| scene.camera_minimum(ship))
                                .unwrap_or(0);
                            views.external.distance =
                                views.external.distance.min(minimum.saturating_neg());
                            // ffe-rs: a ship without turrets leaves a turret view.
                            if views.mode.is_turret() && mounts <= 2 {
                                views.mode = ViewMode::Front;
                            }
                            if original.is_some() {
                                original = Some(source_flight_model(
                                    &cache,
                                    scene.as_ref(),
                                    &state,
                                    acceleration,
                                    options.dev,
                                )?);
                            }
                            format!(
                                "Ship: {} (model {ship}).",
                                ships.name(ship).unwrap_or("unnamed")
                            )
                        }
                        None => "No ship list in the game content.".to_owned(),
                    };
                }
                // F428's entries: the Fit button, a digit (F354) or Enter on a listed
                // mounting fits (or removes) the laser there; Go Back or Backspace
                // leaves the menu for the Upgrades list.
                if let Some(choice) = dock.mounting {
                    match dock_action {
                        Some(StationAction::Fit { row } | StationAction::Remove { row }) => {
                            dock_action = None;
                            if let Some(slot) = choice.slots().get(row).copied() {
                                dock.mounting = None;
                                if let Some(nav) = nav.as_ref() {
                                    message = fit_or_remove(
                                        nav,
                                        &cache,
                                        &mut state,
                                        scene.as_ref(),
                                        choice.row,
                                        choice.remove,
                                        Some(slot),
                                        &mut dock,
                                    );
                                    // F389 prints the outcome through F352, the
                                    // same console line as a prompt.
                                    pending_log.add(Source::Station, message.clone());
                                }
                            }
                        }
                        Some(StationAction::Back) => {
                            dock_action = None;
                            dock.mounting = None;
                            dock.selected = choice.row;
                            message = station::hint(dock.screen, 0, 0).to_owned();
                        }
                        _ => {}
                    }
                }
                if let Some(station_action) = dock_action {
                    match station_action {
                        StationAction::Launch => {
                            // F381 at an open-air starport only asks F654: the ship stays
                            // on its pad and the engines (action 9) start the climb.
                            let pad_request = nav.as_ref().is_some_and(|nav| {
                                (nav.on_pad() || nav.landed_body().is_some())
                                    && nav
                                        .landed_body()
                                        .or(nav.docked)
                                        .and_then(|index| nav.bodies.get(index))
                                        .is_some_and(|b| b.kind == NavKind::Starport)
                            });
                            if pad_request {
                                if let Some(nav) = nav.as_mut() {
                                    match nav.request_launch() {
                                        Ok(text) => {
                                            let sent = nav.docked.is_some_and(|index| {
                                                log_surface_player_atc(
                                                    nav,
                                                    &cache,
                                                    &state,
                                                    index,
                                                    false,
                                                    Ok(None),
                                                    &mut pending_log,
                                                )
                                            });
                                            if !sent {
                                                pending_log.add(Source::Launch, text);
                                            }
                                            pad_board = false;
                                            sound.play(Cue::UiBeep);
                                        }
                                        Err(error) => {
                                            // Said on the console's message line too: the
                                            // board's own hint replaces `message` on the
                                            // next frame, and a refusal must not pass
                                            // unseen.
                                            let sent = nav
                                                .landed_body()
                                                .or(nav.docked)
                                                .is_some_and(|index| {
                                                    log_surface_player_atc(
                                                        nav,
                                                        &cache,
                                                        &state,
                                                        index,
                                                        false,
                                                        Err(&error),
                                                        &mut pending_log,
                                                    )
                                                });
                                            if !sent {
                                                pending_log.add(Source::Launch, error.clone());
                                            }
                                            message = error;
                                        }
                                    }
                                }
                            } else if let Some(nav) = nav.as_mut() {
                                // F233's event-5 customs scan runs before the
                                // launch request (the original triggers it from
                                // the special-slot write that enters flight).
                                if let Some(report) = nav.smuggling_scan(&cache, &state.hold) {
                                    if !report.message.is_empty() {
                                        pending_log.add(Source::Legal, report.message);
                                    }
                                }
                                let surface = nav.landed_body();
                                // F381's Launch Request refuses with 0x9938 unless the crew
                                // count equals the requirement (`ffe.asm:28353`).
                                let crew_refusal = ffe_rs::ship_identity::launch_refusal(
                                    &state,
                                    enhancements.no_crew,
                                );
                                let launch = if let Some(why) = crew_refusal {
                                    Err(why.to_owned())
                                } else if surface.is_some() {
                                    if ffe_rs::scripts::permits(
                                        &mut state,
                                        nav,
                                        &cache,
                                        script_assets.as_ref(),
                                        ffe_rs::scripts::veto::LAUNCH,
                                        1,
                                    ) {
                                        nav.begin_surface_launch()
                                    } else {
                                        Err(String::new())
                                    }
                                } else {
                                    if ffe_rs::scripts::permits(
                                        &mut state,
                                        nav,
                                        &cache,
                                        script_assets.as_ref(),
                                        ffe_rs::scripts::veto::LAUNCH,
                                        1,
                                    ) {
                                        nav.begin_launch()
                                    } else {
                                        // F381: a script holds the ship (global 4).
                                        Err(String::new())
                                    }
                                };
                                match launch {
                                    Ok(()) if nav.takeoff.is_some() => {
                                        // F381 leaves the open-air starport's
                                        // ship on its pad; the launch button
                                        // takes it to 0x24, so flight starts here
                                        // and this frame's docked-to-flight block
                                        // below places the model on the pad.
                                        acceleration = 0;
                                        if surface.is_some() {
                                            // F1013 from a landed starport: the
                                            // model already exists and keeps its
                                            // own landed/contact state.
                                            if let Some(model) = original.as_mut() {
                                                model.set_time_acceleration(0);
                                                model.begin_takeoff();
                                            } else {
                                                last_mode = ffe_rs::flight::Mode::Docked;
                                            }
                                        } else {
                                            // F994's pad hand-off: the docked-to-
                                            // flight block below builds the
                                            // original model and F1013's climb.
                                            last_mode = ffe_rs::flight::Mode::Docked;
                                        }
                                        state.mode = ffe_rs::flight::Mode::Flight;
                                        state.system_flight = true;
                                        pad_board = false;
                                        // F1018's launch-transition beep.
                                        sound.stop_for_sequence();
                                        sound.play(Cue::UiBeep);
                                        message = TAKEOFF_HINT.to_owned();
                                    }
                                    Ok(()) => {
                                        acceleration = 0;
                                        // F1048 stops the song; F1098's launch
                                        // sample comes at the end of the lift
                                        // sequence (`Traffic::LaunchDone`).
                                        sound.stop_for_sequence();
                                        message = LAUNCH_LIFT_HINT.to_owned();
                                        pending_log.add(Source::Launch, LAUNCH_LIFT_HINT);
                                    }
                                    Err(error) => message = error,
                                }
                            }
                        }
                        StationAction::Open(screen) => {
                            dock.open(screen);
                            let (bbs, hulls) =
                                station_offer_counts(nav.as_mut(), &cache, state.ship);
                            message = if screen == StationScreen::Police {
                                // F552: the sergeant's greeting, or 0x9953 with nothing owed.
                                dock.police = nav.as_ref().and_then(Navigator::police_desk);
                                police_page(nav.as_ref(), &cache, dock.police.as_ref(), None)
                            } else {
                                station::hint(screen, bbs, hulls).to_owned()
                            };
                            if screen == StationScreen::Police {
                                pending_log.add(Source::Legal, message.clone());
                            }
                        }
                        StationAction::Back
                            if dock.screen == StationScreen::Journal && dock.journal.is_some() =>
                        {
                            // F81: back from an issue to the list of journals.
                            dock.journal = None;
                            dock.selected = 0;
                            dock.scroll = 0;
                        }
                        StationAction::Back => {
                            dock.back();
                            let (bbs, hulls) =
                                station_offer_counts(nav.as_mut(), &cache, state.ship);
                            message = station::hint(dock.screen, bbs, hulls).to_owned();
                        }
                        StationAction::Fit { row } => {
                            if let Some(nav) = nav.as_ref() {
                                message = fit_or_remove(
                                    nav,
                                    &cache,
                                    &mut state,
                                    scene.as_ref(),
                                    row,
                                    false,
                                    None,
                                    &mut dock,
                                );
                                // F387-F389: the outcome (or the refusal) is a console
                                // line through F352, as a prompt is.
                                pending_log.add(Source::Station, message.clone());
                            }
                        }
                        StationAction::Remove { row } => {
                            if let Some(nav) = nav.as_ref() {
                                message = fit_or_remove(
                                    nav,
                                    &cache,
                                    &mut state,
                                    scene.as_ref(),
                                    row,
                                    true,
                                    None,
                                    &mut dock,
                                );
                                // F387-F389: the outcome (or the refusal) is a console
                                // line through F352, as a prompt is.
                                pending_log.add(Source::Station, message.clone());
                            }
                        }
                        StationAction::BuyShip { row } => {
                            if let Some(nav) = nav.as_mut() {
                                let before = state.ship;
                                message = buy_ship(nav, &cache, &mut state, row);
                                // A bought hull leaves the stock: the View page
                                // closes with it.
                                if state.ship != before && dock.view_ship.is_some() {
                                    dock.back();
                                }
                                // F442 after the purchase: its clip list.
                                if state.ship != before {
                                    let list = ffe_core::fmv_select::ship_bought();
                                    if let Some(library) = fmv_library.as_ref() {
                                        let name = list.pick(&mut nav.random);
                                        if let Some(video) =
                                            library.load(name).ok().filter(|_| prefs.others[9])
                                        {
                                            let player = ffe_rs::fmv::Player::new(name, video);
                                            if let Some(pcm) = player.sound() {
                                                sound.audio_mut().play_stream(pcm, 63);
                                            }
                                            fmv_player = Some(player);
                                        }
                                    }
                                }
                            }
                        }
                        StationAction::ViewShip { row } => {
                            // F438/F439: the View page of the stock row. Its
                            // two buttons act on that row, not row 0.
                            let stock = nav
                                .as_mut()
                                .and_then(|nav| {
                                    let station = nav.docked?;
                                    nav.station_offers(&cache, station)
                                        .ok()
                                        .map(|offers| offers.rows(state.ship, None).len())
                                })
                                .unwrap_or(0);
                            if row < stock {
                                dock.open_ship_view(row);
                                ship_view_spin = 0.0;
                                message = String::new();
                            } else {
                                message = "No such ship.".to_owned();
                            }
                        }
                        StationAction::Repair { row } => {
                            let rows = station_repairs(&state, scene.as_ref());
                            match rows.get(row) {
                                Some(repair) => {
                                    let repair = repair.clone();
                                    let day = nav.as_ref().map_or(0, |nav| nav.day());
                                    let stats = scene
                                        .as_ref()
                                        .and_then(|scene| scene.ship_stats(state.ship));
                                    message = match station::apply_repair(
                                        &mut state,
                                        stats.as_ref(),
                                        &repair,
                                        day,
                                    ) {
                                        Ok(text) => text.to_owned(),
                                        Err(text) => text,
                                    };
                                }
                                None => message = "No such repair.".to_owned(),
                            }
                        }
                        StationAction::PayFine => {
                            if let Some(nav) = nav.as_mut() {
                                let payment = nav.pay_fine(state.credits);
                                if payment.ok() {
                                    state.credits = state.credits.saturating_sub(payment.paid);
                                    message = ffe_core::status::fine_paid_message(payment.amount);
                                } else {
                                    message =
                                        ffe_core::status::fine_refused_message(payment.amount);
                                }
                            }
                        }
                        StationAction::Reply { row } if dock.screen == StationScreen::Police => {
                            // F544-F551: the desk's answers; "Hang up." goes back.
                            if let (Some(mut desk), Some(nav)) = (dock.police.take(), nav.as_mut())
                            {
                                let code = desk.codes().get(row).copied().unwrap_or(0);
                                let mut cash = state.credits;
                                match desk.respond(code, &mut nav.legal, &mut cash) {
                                    ffe_core::police_desk::Step::Say {
                                        code,
                                        money,
                                        offence,
                                    } => {
                                        state.credits = cash;
                                        message = police_page(
                                            Some(&*nav),
                                            &cache,
                                            Some(&desk),
                                            Some((code, money)),
                                        );
                                        pending_log.add(Source::Legal, message.clone());
                                        if let Some(text) =
                                            offence.and_then(|offence| nav.offence_here(offence))
                                        {
                                            pending_log.add(Source::Legal, text);
                                        }
                                        dock.police = Some(desk);
                                        let rows =
                                            dock.police.as_ref().map_or(1, |d| d.codes().len());
                                        dock.selected = dock.selected.min(rows.saturating_sub(1));
                                        dock.scroll = 0;
                                    }
                                    ffe_core::police_desk::Step::HangUp => {
                                        dock.back();
                                        message = station::hint(dock.screen, 0, 0).to_owned();
                                    }
                                }
                            }
                        }
                        StationAction::Post { row } => {
                            // F453/F523/F534/F535: a contract offer is accepted,
                            // the advertisement is cleared and F290/F349's page
                            // is written; any other advertisement is shown.
                            let station = nav.as_ref().and_then(|nav| nav.docked);
                            // The scripts' entries follow the station's adverts
                            // (and fill the conversation page): F361/F360.
                            let posts = match (nav.as_mut(), station) {
                                (Some(nav), Some(station)) => nav
                                    .station_offers(&cache, station)
                                    .map_or(0, |offers| offers.posts.len()),
                                _ => 0,
                            };
                            // F326's board lists the station's adverts with the
                            // scripts' among them; a station advert is the
                            // station's to handle, the rest F361/F360's.
                            let menu_entry = state
                                .scripts
                                .as_ref()
                                .filter(|scripts| {
                                    dock.screen == StationScreen::Script
                                        || scripts.engine.menu.screen == 2
                                })
                                .and_then(|scripts| scripts.engine.menu.entries.get(row).copied());
                            let (script_entry, row) = match menu_entry {
                                Some(entry) => match ffe_rs::scripts::native_index(&entry) {
                                    Some(index) => (None, index),
                                    None => (Some(entry), row),
                                },
                                None => (None, row),
                            };
                            let row = if row < posts { row } else { usize::MAX };
                            if let (Some(entry), Some(assets), Some(nav)) =
                                (script_entry, script_assets.as_ref(), nav.as_mut())
                            {
                                sound.play(Cue::Message);
                                if let Some((Err(error), _)) = ffe_rs::scripts::with_hooks(
                                    &mut state,
                                    nav,
                                    &cache,
                                    |scripts, hooks, today| {
                                        scripts.select(&assets.image, hooks, today, entry)
                                    },
                                ) {
                                    eprintln!("mission scripts: {error}");
                                }
                            } else if let (Some(nav), Some(station)) = (nav.as_mut(), station) {
                                let day = nav.day();
                                let code = nav.current_system_code();
                                let system = nav.system_name().to_owned();
                                match nav.mission_offer(&cache, station, row) {
                                    Ok(Some(offer)) => {
                                        // F521/F523: a passenger or parcel
                                        // advertisement opens the reply page;
                                        // the player negotiates F534's terms
                                        // from the suggested responses. Selecting
                                        // the ad first draws F922(9) and refuses
                                        // a negative-reputation commander with
                                        // F520's 0x991e page (only "Hang up.").
                                        let reply_advert = matches!(offer.code, 0x981a | 0x981b);
                                        let refusal = reply_advert
                                            && ffe_core::missions::f521_refuses(
                                                state.missions.reputation,
                                                nav.offer_reply_draw(),
                                            );
                                        if reply_advert {
                                            dock.open_reply(&offer, row, refusal);
                                            let text = match dock
                                                .reply
                                                .as_ref()
                                                .map(|reply| (reply, refusal))
                                            {
                                                Some((reply, true)) => reply.refusal(code, &system),
                                                Some((reply, false)) => reply.intro(code, &system),
                                                None => String::new(),
                                            };
                                            pending_log.add(Source::Mission, text.clone());
                                            if refusal {
                                                // F520 prints 0x991e; the page
                                                // keeps only "Hang up.".
                                                sound.play(Cue::Message);
                                            }
                                            message = text;
                                        } else if matches!(offer.code, 0x981f..=0x9822) {
                                            // F460/F331/F523: a removal
                                            // advertisement opens its
                                            // conversation (0x99c4 and the
                                            // 0x9861..0x9864 rows), refusing
                                            // with F459's 0x99c5 page when the
                                            // Elite score or the destination
                                            // place does not qualify.
                                            let advert_date = nav
                                                .station_offers(&cache, station)
                                                .ok()
                                                .and_then(|offers| {
                                                    offers.posts.get(row).map(|post| post.date)
                                                })
                                                .unwrap_or(day);
                                            match nav.removal_briefing(
                                                &cache,
                                                station,
                                                &offer,
                                                day,
                                                advert_date,
                                                row,
                                            ) {
                                                Ok(briefing) => {
                                                    let page = briefing.page.clone();
                                                    dock.open_briefing(briefing);
                                                    message = page.clone();
                                                    pending_log.add(Source::Mission, page);
                                                    sound.play(Cue::UiBeep);
                                                }
                                                Err(error) => message = error,
                                            }
                                        } else {
                                            let cabins = u32::from(state.loadout.cabin_capacity());
                                            let accepted = match state
                                                .missions
                                                .cabin_refusal(&offer, cabins)
                                            {
                                                Some(refusal) => Err(refusal),
                                                None => state
                                                    .missions
                                                    .accept(&offer, day, code, &system),
                                            };
                                            match accepted {
                                                Ok(accepted) => {
                                                    let _ = nav.clear_post(&cache, station, row);
                                                    // F535: the board is built again.
                                                    reopen_board = true;
                                                    message = accepted.text.clone();
                                                    pending_log.add(Source::Mission, accepted.text);
                                                    // F349/F351's message bell.
                                                    sound.play(Cue::Message);
                                                }
                                                Err(error) => message = error,
                                            }
                                        }
                                    }
                                    Ok(None) => {
                                        let post = nav
                                            .station_offers(&cache, station)
                                            .ok()
                                            .and_then(|offers| offers.posts.get(row).cloned());
                                        if let Some(post) = post {
                                            if matches!(post.code, 0x9827 | 0x9828) {
                                                // F490/F491/F493: the military
                                                // recruitment notice opens the
                                                // mercenary mission list.
                                                let rows = nav
                                                    .military_offers(
                                                        &cache,
                                                        station,
                                                        state.missions.military_points,
                                                    )
                                                    .map_or(0, |offers| {
                                                        offers
                                                            .iter()
                                                            .filter(|offer| {
                                                                !state
                                                                    .missions
                                                                    .is_offer_known(offer, day)
                                                            })
                                                            .count()
                                                    });
                                                dock.open(StationScreen::Military);
                                                message =
                                                    station::hint(StationScreen::Military, rows, 0)
                                                        .to_owned();
                                            } else if let Some((talk, text)) = open_board_talk(
                                                &post, row, nav, &cache, station, &state,
                                            ) {
                                                // F471-F474 (crew), F483 (missing person),
                                                // F457 (donations) and F518 (a wanted
                                                // commodity) open their conversations.
                                                dock.open_talk(talk);
                                                pending_log.add(Source::Mission, text.clone());
                                                sound.play(Cue::Message);
                                                message = text;
                                            } else if let Some(text) = open_bulletin_post(
                                                nav, &cache, station, row, &mut dock,
                                            ) {
                                                message = text;
                                            }
                                        }
                                    }
                                    Err(error) => message = error,
                                }
                            }
                        }
                        StationAction::Reply { row } => {
                            // F361/F360 dispatch on the response's code:
                            // F533/F524-F532 answer, F527 hangs up (back to
                            // F453's board) and F534 accepts.
                            let mut keep = true;
                            let station_here = nav.as_ref().and_then(|nav| nav.docked);
                            if let (Some(talk), Some(nav_ref), Some(station_here)) =
                                (dock.talk.take(), nav.as_mut(), station_here)
                            {
                                let (kept, said) = talk_reply(
                                    talk,
                                    row,
                                    nav_ref,
                                    &cache,
                                    station_here,
                                    &mut state,
                                );
                                if let Some(text) = said {
                                    message = text.clone();
                                    pending_log.add(Source::Mission, text);
                                    sound.play(Cue::Message);
                                }
                                match kept {
                                    Some(talk) => {
                                        dock.talk = Some(talk);
                                        let rows = dock.reply_rows();
                                        dock.selected = dock.selected.min(rows.saturating_sub(1));
                                        dock.scroll = 0;
                                    }
                                    None => {
                                        dock.open(StationScreen::Bulletin);
                                        reopen_board = true;
                                        let (bbs, hulls) =
                                            station_offer_counts(nav.as_mut(), &cache, state.ship);
                                        message =
                                            station::hint(StationScreen::Bulletin, bbs, hulls)
                                                .to_owned();
                                    }
                                }
                            } else if let Some(mut reply) = dock.reply.take() {
                                let (day, system_code, system) = match nav.as_ref() {
                                    Some(nav) => (
                                        nav.day(),
                                        nav.current_system_code(),
                                        nav.system_name().to_owned(),
                                    ),
                                    None => (0, 0, String::new()),
                                };
                                let code = reply.codes().get(row).copied().unwrap_or(0);
                                match reply.respond(
                                    code,
                                    state.missions.reputation,
                                    system_code,
                                    &system,
                                ) {
                                    ffe_core::missions::ReplyStep::Answer(text)
                                    | ffe_core::missions::ReplyStep::Repeat(text) => {
                                        // F352/F353 print the answer on the
                                        // console; the page stays.
                                        message = text.clone();
                                        pending_log.add(Source::Mission, text);
                                    }
                                    ffe_core::missions::ReplyStep::HangUp => {
                                        // F527: F453 shows the board again.
                                        keep = false;
                                        dock.open(StationScreen::Bulletin);
                                        reopen_board = true;
                                        let (bbs, hulls) =
                                            station_offer_counts(nav.as_mut(), &cache, state.ship);
                                        message =
                                            station::hint(StationScreen::Bulletin, bbs, hulls)
                                                .to_owned();
                                    }
                                    ffe_core::missions::ReplyStep::Accept => {
                                        let (offer, advance, permit) = reply.acceptance();
                                        let page = reply.acceptance_text(system_code, &system);
                                        let cabins = u32::from(state.loadout.cabin_capacity());
                                        // F534 checks the roster cap before the
                                        // cabins (0x9929, then 0x9928).
                                        let accepted =
                                            match state.missions.roster_refusal().or_else(|| {
                                                state.missions.cabin_refusal(&offer, cabins)
                                            }) {
                                                Some(refusal) => Err(refusal),
                                                None => state.missions.accept_page(
                                                    &offer,
                                                    day,
                                                    system_code,
                                                    &system,
                                                    page.clone(),
                                                ),
                                            };
                                        match accepted {
                                            Ok(_) => {
                                                let docked =
                                                    nav.as_ref().and_then(|nav| nav.docked);
                                                if let (Some(nav), Some(station)) =
                                                    (nav.as_mut(), docked)
                                                {
                                                    // F535: clear the advert.
                                                    let _ =
                                                        nav.clear_post(&cache, station, reply.row);
                                                }
                                                // F534's advance: the half-now
                                                // and all-now terms pay into
                                                // `DATA_008888` (tenths). The
                                                // permit bit is `DATA_009091`'s
                                                // 13..15 (F529/F534).
                                                state.credits = state
                                                    .credits
                                                    .saturating_add(advance.saturating_mul(10));
                                                if let (Some(bit), Some(nav)) =
                                                    (permit, nav.as_mut())
                                                {
                                                    nav.career.award_medal(usize::from(bit));
                                                }
                                                // F534 then shows only "Hang up.".
                                                reply.closed = true;
                                                message =
                                                    reply.acceptance_line(system_code, &system);
                                                pending_log.add(Source::Mission, message.clone());
                                                // F349/F351's message bell.
                                                sound.play(Cue::Message);
                                            }
                                            Err(error) => message = error,
                                        }
                                    }
                                }
                                if keep {
                                    dock.reply = Some(reply);
                                    let rows = dock.reply.as_ref().map_or(0, |r| r.codes().len());
                                    dock.selected = dock.selected.min(rows.saturating_sub(1));
                                    dock.scroll = 0;
                                }
                            }
                        }
                        StationAction::Trade { buy, row } => {
                            let station = nav.as_ref().and_then(|nav| nav.docked);
                            let shift =
                                inp.is_key_down(Key::LeftShift) || inp.is_key_down(Key::RightShift);
                            if let (Some(nav), Some(station)) = (nav.as_mut(), station) {
                                if dock.fake_market {
                                    // F554: on F640's fake advertisement a row
                                    // action is F542/F543, not F555/F556.
                                    let report = trade::police_sting(nav, station);
                                    pending_log.add(Source::Legal, report.message);
                                    // F542 then opens F543's desk conversation with the
                                    // fine (the police video and the sergeant's greeting).
                                    let desk = nav.police_desk();
                                    dock.open(StationScreen::Police);
                                    dock.police = desk;
                                    message = police_page(
                                        Some(&*nav),
                                        &cache,
                                        dock.police.as_ref(),
                                        None,
                                    );
                                    pending_log.add(Source::Legal, message.clone());
                                } else if let Some(good) = trade::listing_with(
                                    nav,
                                    &cache,
                                    station,
                                    &state,
                                    dock.black_market,
                                )
                                .ok()
                                .and_then(|rows| rows.get(row).map(|line| line.good))
                                {
                                    match trade::trade(
                                        nav,
                                        &cache,
                                        &mut state,
                                        station,
                                        good,
                                        buy,
                                        if shift { 10 } else { 1 },
                                    ) {
                                        Ok(text) => {
                                            if glass_on {
                                                message = text.clone();
                                            }
                                            pending_log.add(Source::Trade, text);
                                        }
                                        Err(error) => message = format!("Trade failed: {error}"),
                                    }
                                }
                            }
                        }
                        StationAction::MilitaryPost { row } => {
                            // F361/F360: F493's list holds the station's offers
                            // with the scripts' rows (signal 3's F346 inserts)
                            // in menu order. A script row is the scripts' to
                            // handle; a station offer opens F495/F496/F508/
                            // F506's briefing (F352's description on the
                            // console, then F523's suggested responses).
                            let menu_entry = state
                                .scripts
                                .as_ref()
                                .filter(|scripts| scripts.engine.menu.screen == 7)
                                .and_then(|scripts| scripts.engine.menu.entries.get(row).copied());
                            let script_entry = menu_entry
                                .filter(|entry| ffe_rs::scripts::native_index(entry).is_none());
                            let row = match menu_entry {
                                Some(entry) => ffe_rs::scripts::native_index(&entry),
                                None => Some(row),
                            };
                            if let (Some(entry), Some(assets), Some(nav)) =
                                (script_entry, script_assets.as_ref(), nav.as_mut())
                            {
                                sound.play(Cue::Message);
                                if let Some((Err(error), _)) = ffe_rs::scripts::with_hooks(
                                    &mut state,
                                    nav,
                                    &cache,
                                    |scripts, hooks, today| {
                                        scripts.select(&assets.image, hooks, today, entry)
                                    },
                                ) {
                                    eprintln!("mission scripts: {error}");
                                }
                            } else {
                                let station = nav.as_ref().and_then(|nav| nav.docked);
                                if let (Some(row), Some(nav), Some(station)) =
                                    (row, nav.as_mut(), station)
                                {
                                    let day = nav.day();
                                    let offers = nav
                                        .military_offers(
                                            &cache,
                                            station,
                                            state.missions.military_points,
                                        )
                                        .unwrap_or_default();
                                    let offer = offers
                                        .into_iter()
                                        .filter(|offer| !state.missions.is_offer_known(offer, day))
                                        .nth(row);
                                    if let Some(offer) = offer {
                                        match nav.military_briefing(&cache, station, &offer, day) {
                                            Ok(briefing) => {
                                                let page = briefing.page.clone();
                                                dock.open_briefing(briefing);
                                                message = page.clone();
                                                pending_log.add(Source::Mission, page);
                                                sound.play(Cue::UiBeep);
                                            }
                                            Err(error) => message = error,
                                        }
                                    }
                                }
                            }
                        }
                        StationAction::MilitaryReply { row } => {
                            // F361/F360 dispatch on the response's code:
                            // F510-F515 answer (or return to F493's list) and
                            // F509/F498/F467 accept.
                            let mut keep = true;
                            if let Some(mut briefing) = dock.briefing.take() {
                                let code = briefing.codes().get(row).copied().unwrap_or(0);
                                match briefing.respond(code) {
                                    ffe_core::missions::BriefingStep::Answer
                                    | ffe_core::missions::BriefingStep::Description => {
                                        message = briefing.page.clone();
                                        pending_log.add(Source::Mission, briefing.page.clone());
                                    }
                                    ffe_core::missions::BriefingStep::List => {
                                        // F497/F515: F493 rebuilds the list.
                                        keep = false;
                                        dock.open(StationScreen::Military);
                                        let rows = nav
                                            .as_ref()
                                            .and_then(|nav| {
                                                nav.docked.map(|station| (nav, station))
                                            })
                                            .map_or(0, |(nav, station)| {
                                                let day = nav.day();
                                                nav.military_offers(
                                                    &cache,
                                                    station,
                                                    state.missions.military_points,
                                                )
                                                .map_or(0, |offers| {
                                                    offers
                                                        .iter()
                                                        .filter(|offer| {
                                                            !state
                                                                .missions
                                                                .is_offer_known(offer, day)
                                                        })
                                                        .count()
                                                })
                                            });
                                        message = station::hint(StationScreen::Military, rows, 0)
                                            .to_owned();
                                    }
                                    ffe_core::missions::BriefingStep::HangUp => {
                                        // F527: F460's "Hang up." rows return
                                        // to F453's bulletin board.
                                        keep = false;
                                        dock.open(StationScreen::Bulletin);
                                        reopen_board = true;
                                        let (bbs, hulls) =
                                            station_offer_counts(nav.as_mut(), &cache, state.ship);
                                        message =
                                            station::hint(StationScreen::Bulletin, bbs, hulls)
                                                .to_owned();
                                    }
                                    ffe_core::missions::BriefingStep::Accept => {
                                        let (day, system_code, system) = match nav.as_ref() {
                                            Some(nav) => (
                                                nav.day(),
                                                nav.current_system_code(),
                                                nav.system_name().to_owned(),
                                            ),
                                            None => (0, 0, String::new()),
                                        };
                                        let offer = briefing.offer.clone();
                                        // F467/F498: the 52-byte military
                                        // contract list holds six.
                                        let strikes = state
                                            .missions
                                            .missions
                                            .iter()
                                            .filter(|mission| {
                                                mission.kind
                                                    == ffe_core::missions::Kind::MilitaryStrike
                                                    && mission.status
                                                        == ffe_core::missions::Status::Active
                                            })
                                            .count();
                                        // F498: a bombing needs an empty missile
                                        // pylon for the nuclear warhead.
                                        let pylon = (offer.code == 0x9856)
                                            .then(|| {
                                                state
                                                    .loadout
                                                    .missiles
                                                    .iter()
                                                    .position(|code| *code == 0)
                                            })
                                            .flatten();
                                        if offer.kind == ffe_core::missions::Kind::MilitaryStrike
                                            && strikes >= 6
                                        {
                                            let text = ffe_core::missions::military_contract_full();
                                            briefing.page = text.clone();
                                            message = text.clone();
                                            pending_log.add(Source::Mission, text);
                                        } else if offer.code == 0x9856 && pylon.is_none() {
                                            let text = ffe_core::missions::bombing_refusal();
                                            briefing.page = text.clone();
                                            message = text.clone();
                                            pending_log.add(Source::Mission, text);
                                        } else {
                                            let removal = briefing.is_removal();
                                            let accepted = if removal {
                                                // F467: the removal
                                                // conversation prints 0x99ca
                                                // before F535 clears the ad.
                                                let page =
                                                    ffe_core::missions::removal_accepted_text(
                                                        &offer,
                                                        system_code,
                                                        &system,
                                                    );
                                                state.missions.accept_page(
                                                    &offer,
                                                    day,
                                                    system_code,
                                                    &system,
                                                    page,
                                                )
                                            } else {
                                                state.missions.accept(
                                                    &offer,
                                                    day,
                                                    system_code,
                                                    &system,
                                                )
                                            };
                                            match accepted {
                                                Ok(accepted) => {
                                                    // F467: the contract keeps
                                                    // F466's starport and F469's
                                                    // departure day (the advert's
                                                    // absolute date).
                                                    let depart = briefing
                                                        .date
                                                        .checked_sub(
                                                            ffe_core::bulletin::ABSOLUTE_EPOCH,
                                                        )
                                                        .unwrap_or(briefing.date);
                                                    state.missions.brief(
                                                        accepted.id,
                                                        &briefing.place,
                                                        depart,
                                                    );
                                                    if removal {
                                                        // F535: clear the
                                                        // advertisement this
                                                        // conversation came
                                                        // from.
                                                        let docked =
                                                            nav.as_ref().and_then(|nav| nav.docked);
                                                        if let (Some(nav), Some(station)) =
                                                            (nav.as_mut(), docked)
                                                        {
                                                            let _ = nav.clear_post(
                                                                &cache,
                                                                station,
                                                                briefing.row,
                                                            );
                                                        }
                                                    }
                                                    if offer.code == 0x9855 {
                                                        // F498: a photograph job
                                                        // comes with the Military
                                                        // Cameras (general bit 2).
                                                        state.loadout.general |= MILITARY_CAMERAS;
                                                    }
                                                    if let Some(slot) = pylon {
                                                        // F498: the nuclear
                                                        // warhead (0x89).
                                                        state.loadout.missiles[slot] = 0x89;
                                                    }
                                                    // F342/F348: only the way
                                                    // back remains.
                                                    briefing.closed = true;
                                                    briefing.page = accepted.text.clone();
                                                    message = accepted.text.clone();
                                                    pending_log.add(Source::Mission, accepted.text);
                                                    sound.play(Cue::Message);
                                                }
                                                Err(error) => {
                                                    briefing.page = error.clone();
                                                    message = error;
                                                }
                                            }
                                        }
                                    }
                                }
                                if keep {
                                    dock.briefing = Some(briefing);
                                    let rows = dock
                                        .briefing
                                        .as_ref()
                                        .map_or(0, |briefing| briefing.codes().len());
                                    dock.selected = dock.selected.min(rows.saturating_sub(1));
                                    dock.scroll = 0;
                                }
                            }
                        }
                        StationAction::ReadPage { row } => {
                            // F306/F307: the page's own song (7 or 10). The
                            // list is newest first, matching the comms view.
                            if let Some(page) = state.missions.pages.iter_mut().rev().nth(row) {
                                page.unread = false;
                                message = page.text.clone();
                                match page.kind.song() {
                                    Some(7) => sound.message_page_music(),
                                    Some(10) => sound.message_video_music(),
                                    _ => {}
                                }
                            }
                        }
                        // The port has no screen for this service. This is a
                        // port-only note, not a source F271 entry.
                        StationAction::NotPorted(text) => message = text.to_owned(),
                    }
                }
                // F1056: station-screen navigation and buttons beep.
                if dock_action.is_some() || dock != dock_before {
                    sound.play(Cue::UiBeep);
                }
                // F1056's launch action does nothing while a docking or launch
                // sequence is running (the lift, the door).
                let sequence_running = nav.as_ref().is_some_and(|nav| nav.sequence.is_some());
                let action = if pressed(Key::L)
                    && state.mode == ffe_rs::flight::Mode::Docked
                    && !sequence_running
                {
                    if let Some(nav) = nav.as_mut() {
                        if let Some(report) = nav.smuggling_scan(&cache, &state.hold) {
                            if !report.message.is_empty() {
                                pending_log.add(Source::Legal, report.message);
                            }
                        }
                    }
                    // F381: the crew test before the launch request.
                    let crew_refusal =
                        ffe_rs::ship_identity::launch_refusal(&state, enhancements.no_crew);
                    match nav.as_mut() {
                        Some(nav) if state.mode == ffe_rs::flight::Mode::Docked => {
                            match if let Some(why) = crew_refusal {
                                Err(why.to_owned())
                            } else if ffe_rs::scripts::permits(
                                &mut state,
                                nav,
                                &cache,
                                script_assets.as_ref(),
                                ffe_rs::scripts::veto::LAUNCH,
                                1,
                            ) {
                                nav.begin_launch()
                            } else {
                                // F381: a script holds the ship (global 4).
                                Err(String::new())
                            } {
                                Ok(()) if nav.takeoff.is_some() => {
                                    acceleration = 0;
                                    state.mode = ffe_rs::flight::Mode::Flight;
                                    state.system_flight = true;
                                    pad_board = false;
                                    sound.stop_for_sequence();
                                    sound.play(Cue::UiBeep);
                                    message = TAKEOFF_HINT.to_owned();
                                    None
                                }
                                Ok(()) => {
                                    acceleration = 0;
                                    sound.stop_for_sequence();
                                    message = LAUNCH_LIFT_HINT.to_owned();
                                    pending_log.add(Source::Launch, LAUNCH_LIFT_HINT);
                                    None
                                }
                                Err(error) => Some(Err(error)),
                            }
                        }
                        _ => Some(state.launch()),
                    }
                } else if (pressed(Key::D) || f5_click == Some(0x64))
                    && nav.as_ref().is_some_and(|nav| nav.landed.is_some())
                {
                    // F1122/F246/F247: `d` landed loads from a machine beside
                    // the ship, else drops one from the hold.
                    if let Some(nav) = nav.as_mut() {
                        let at = ship_position(&original, &state);
                        for line in mining_action(nav, &cache, &mut state, at) {
                            pending_log.add(Source::Mission, line);
                        }
                        sound.play(Cue::UiBeep);
                    }
                    None
                } else if (pressed(Key::D) || f5_click == Some(0x64))
                    && state.loadout.general & MILITARY_CAMERAS != 0
                    && state.mode == ffe_rs::flight::Mode::Flight
                    && nav.as_ref().is_some_and(|nav| {
                        nav.strike_base_near(ship_position(&original, &state), PHOTO_RANGE)
                            .is_some_and(|id| {
                                state.missions.missions.iter().any(|mission| {
                                    mission.id == id
                                        && mission.strike() == Some(0x9855)
                                        && !mission.done
                                })
                            })
                    })
                {
                    // F1122/F1125: the Military Cameras photograph the base.
                    let at = ship_position(&original, &state);
                    if let Some(id) = nav
                        .as_ref()
                        .and_then(|nav| nav.strike_base_near(at, PHOTO_RANGE))
                    {
                        let day = nav.as_ref().map_or(0, |nav| nav.day());
                        // F1125 keeps the base's best F1680 distance class.
                        if let Some(base) = nav
                            .as_ref()
                            .and_then(|nav| nav.ships.iter().find(|ship| ship.contract == Some(id)))
                        {
                            let class = ffe_core::dust::distance_class(base.position, at, 0);
                            state.missions.photographed(id, class.clamp(0, 0xff) as u8);
                        }
                        if let Some(text) = state.missions.strike_done(id, day) {
                            pending_log.add(Source::Mission, text);
                        }
                    }
                    sound.play(Cue::UiBeep);
                    None
                } else if pressed(Key::D)
                    && state.system_flight
                    && state.mode == ffe_rs::flight::Mode::Flight
                {
                    let ship = ship_position(&original, &state);
                    // Traffic control's replies are F349 comms messages: the
                    // log, not the port's status line.
                    let mut surface_exchange = false;
                    let reply = match nav.as_mut() {
                        Some(nav) if nav.sequence.is_some() => {
                            "Docking or launching is under way.".to_owned()
                        }
                        Some(nav) if nav.cleared_anywhere() => {
                            nav.cancel_clearance();
                            "Docking clearance cancelled.".to_owned()
                        }
                        Some(nav) => match nav.request_clearance(ship) {
                            // The executable's traffic-control strings.
                            Some((index, Reply::Granted(bay))) => {
                                surface_exchange = log_surface_player_atc(
                                    nav,
                                    &cache,
                                    &state,
                                    index,
                                    true,
                                    Ok(Some(bay.index)),
                                    &mut pending_log,
                                );
                                format!(
                                    "{}: Clearance {} Proceed to bay {}.",
                                    nav.bodies[index].name,
                                    if bay.fresh {
                                        "granted."
                                    } else {
                                        "already granted."
                                    },
                                    bay.index + 1,
                                )
                            }
                            Some((index, other)) => {
                                surface_exchange = log_surface_player_atc(
                                    nav,
                                    &cache,
                                    &state,
                                    index,
                                    true,
                                    Err(refusal(other)),
                                    &mut pending_log,
                                );
                                let mut text =
                                    format!("{}: {}", nav.bodies[index].name, refusal(other));
                                if nav.clearance_queued() && !surface_exchange {
                                    text.push_str(
                                        "\nRequest queued: accelerate time and traffic control will call you when a bay is free.",
                                    );
                                }
                                text
                            }
                            None => "No station or starport within 100 km to ask for clearance."
                                .to_owned(),
                        },
                        None => "No stations: navigation is unavailable.".to_owned(),
                    };
                    if !surface_exchange {
                        pending_log.add(Source::Docking, reply);
                    }
                    // F1020's docking-computer beep.
                    sound.play(Cue::UiBeep);
                    None
                } else if pressed(Key::D) {
                    // F650: the scripts may refuse the request (global 0x17).
                    let allowed = match nav.as_mut() {
                        Some(nav) => ffe_rs::scripts::permits(
                            &mut state,
                            nav,
                            &cache,
                            script_assets.as_ref(),
                            ffe_rs::scripts::veto::DOCKING,
                            ffe_rs::scripts::PLAYER_ID,
                        ),
                        None => true,
                    };
                    allowed.then(|| state.request_docking())
                } else if (pressed(Key::B) || pressed(Key::N))
                    && state.mode == ffe_rs::flight::Mode::Docked
                    && !status_page
                {
                    // At a station of a system the original's market; the prototype's
                    // one-item trade otherwise. Docked only: B is the brake in flight.
                    let buying = pressed(Key::B);
                    let station = nav.as_ref().and_then(|nav| nav.docked);
                    let shift = inp.is_key_down(Key::LeftShift) || inp.is_key_down(Key::RightShift);
                    match (nav.as_mut(), station) {
                        (Some(nav), Some(station))
                            if state.mode == ffe_rs::flight::Mode::Docked
                                && dock.screen == StationScreen::Market
                                && nav.market_tables().is_some() =>
                        {
                            if dock.fake_market {
                                let report = trade::police_sting(nav, station);
                                pending_log.add(Source::Legal, report.message);
                                // F542: F543's desk conversation with the fine.
                                let desk = nav.police_desk();
                                dock.open(StationScreen::Police);
                                dock.police = desk;
                                let page =
                                    police_page(Some(&*nav), &cache, dock.police.as_ref(), None);
                                if glass_on {
                                    message = page.clone();
                                }
                                pending_log.add(Source::Legal, page);
                                None
                            } else {
                                let rows = trade::listing_with(
                                    nav,
                                    &cache,
                                    station,
                                    &state,
                                    dock.black_market,
                                );
                                match rows.map(|rows| rows.get(dock.selected).map(|row| row.good)) {
                                    Ok(Some(good)) => {
                                        match trade::trade(
                                            nav,
                                            &cache,
                                            &mut state,
                                            station,
                                            good,
                                            buying,
                                            if shift { 10 } else { 1 },
                                        ) {
                                            Ok(text) => {
                                                if glass_on {
                                                    message = text.clone();
                                                }
                                                pending_log.add(Source::Trade, text);
                                            }
                                            Err(error) => {
                                                message = format!("Trade failed: {error}");
                                            }
                                        }
                                        None
                                    }
                                    Ok(None) => None,
                                    Err(error) => {
                                        message = format!("Market unavailable: {error}");
                                        None
                                    }
                                }
                            }
                        }
                        _ if buying => Some(state.buy()),
                        _ => Some(state.sell()),
                    }
                } else {
                    None
                };
                if let Some(result) = action {
                    match result {
                        Ok(text) => pending_log.add(Source::Trade, text),
                        Err(error) => {
                            eprintln!("ERROR: {error}");
                            message = format!("ERROR: {error}");
                        }
                    }
                }
                let shift = inp.is_key_down(Key::LeftShift) || inp.is_key_down(Key::RightShift);
                let ctrl = inp.is_key_down(Key::LeftCtrl) || inp.is_key_down(Key::RightCtrl);
                // Shift+F5 loads the quick save (or the newest numbered save when
                // there is none). A load never falls back silently: a corrupt file
                // leaves the live state alone and reports why.
                if pressed(Key::F5) && shift && !map_page_open {
                    match saves::load_quick_or_latest(&save_dir).and_then(|(path, loaded)| {
                        apply_save(
                            &cache,
                            scene.as_ref(),
                            loaded,
                            &mut state,
                            &mut nav,
                            &mut original,
                            &mut dock,
                            &mut acceleration,
                            &mut commander,
                            &mut message,
                        )
                        .map(|()| path)
                    }) {
                        Ok(path) => {
                            living = None;
                            living_source = Some(path.clone());
                            // A charge or route set up before the load belongs to the old game.
                            jump_charge = None;
                            jump_aim = None;
                            route_legs.clear();
                            staged_route.clear();
                            last_mode = state.mode;
                            launch_grace = None;
                            gameover = None;
                            reset_transition_input(
                                &mut held_controls,
                                &inp.get_keys(),
                                &mut held_since,
                                &mut mouse_accumulator,
                                &mut mouse_point,
                                &mut mouse_was_down,
                                &mut right_was_down,
                            );
                            message = format!(
                                "Loaded {}. Commander {}.",
                                path.file_name()
                                    .map(|name| name.to_string_lossy())
                                    .unwrap_or_default(),
                                commander.name
                            );
                        }
                        Err(error) => {
                            eprintln!("LOAD ERROR: {error}");
                            message = format!("LOAD ERROR: {error}");
                        }
                    }
                } else if pressed(Key::F5) && !map_page_open {
                    // F5 quick-saves; Ctrl+F5 writes a new numbered save. The
                    // source refuses no in-flight save, so only death and the
                    // post-death tombstone are invalid states here.
                    if gameover.is_some() || state.death.is_some() {
                        message = "SAVE REFUSED: the commander is dead.".to_owned();
                    } else {
                        // Reconcile the ship with the current clock before saving:
                        // the clock may have advanced past the last orbital refresh,
                        // and the saved position must match the bodies a load
                        // regenerates from that clock. Without this, a landed ship
                        // resumes displaced by the planet's orbital motion and can
                        // fall through the surface.
                        if let (Some(model), Some(nav)) = (original.as_mut(), nav.as_mut()) {
                            nav.refresh(&cache);
                            if let Some(moved) = nav.follow(model.absolute_position()) {
                                if !model.on_pad() {
                                    model.shift(moved);
                                }
                            }
                            state.position = model
                                .absolute_position()
                                .map(|p| p as f64 / ffe_rs::original_flight::UNITS_PER_FLIGHT_UNIT);
                        }
                        let save = build_save(
                            &commander,
                            &state,
                            nav.as_ref(),
                            original.is_some(),
                            acceleration,
                        );
                        let result = if ctrl {
                            saves::save_numbered(&save_dir, &save)
                        } else {
                            saves::save_quick(&save_dir, &save)
                        };
                        if let Ok(path) = &result {
                            living_saved(living.as_ref(), enhancements, path, nav.as_ref());
                        }
                        message = match result {
                            Ok(path) => format!(
                                "Saved {}.{}",
                                path.file_name()
                                    .map(|name| name.to_string_lossy())
                                    .unwrap_or_default(),
                                if ctrl { " Previous saves kept." } else { "" }
                            ),
                            Err(error) => {
                                eprintln!("SAVE ERROR: {error}");
                                format!("SAVE ERROR: {error}")
                            }
                        };
                    }
                }
            }
        }
        if active
            && !death_control
            && !sim_paused
            && !pad_board
            && model_lab.is_none()
            && model_viewer.is_none()
            && nav.as_ref().is_none_or(|nav| nav.transit.is_none())
        {
            // The original's "Reverse left-right controls" and "Reverse up-down
            // controls" (DATA_009021/DATA_009022, toggled by FUNC_000216).
            let reverse = [prefs.others[3], prefs.others[4]];
            let preset = input::Preset::from_modern(prefs.modern);
            let input = input::flight_controls(
                preset,
                input::View::of(views.mode),
                held_controls.keys(),
                mouse_steer,
                reverse,
            );
            if !options.dev && state.mode == ffe_rs::flight::Mode::Flight {
                ffe_rs::boot::ship_stats(&cache, state.ship)?;
            }
            if original.is_none()
                && !prototype_selected
                && state.mode == ffe_rs::flight::Mode::Flight
                && state.system_flight
            {
                original = Some(source_flight_model(
                    &cache,
                    scene.as_ref(),
                    &state,
                    acceleration,
                    options.dev,
                )?);
            }
            if let Some(model) = original.as_mut() {
                // F598/F600 clamp against the object's six limit words; a
                // damaged thruster or F929's engine failure changes them.
                model.set_limits(
                    state.limits(
                        scene
                            .as_ref()
                            .and_then(|scene| scene.ship_stats(state.ship))
                            .as_ref(),
                    ),
                );
                // F1006: another module (the F2 status screen, the map) has
                // replaced the flight view, so F1037 reads no flight keys.
                model.set_flight_view(input::flight_module_active(
                    status_page,
                    nav.as_ref().map_or(NavView::Closed, |nav| nav.view),
                ));
                let mut keys = input::original_keys(
                    preset,
                    input::View::of(views.mode),
                    held_controls.keys(),
                    mouse_accumulator,
                    mouse_steer.held,
                    reverse,
                );
                // "Elite control method in space" (`DATA_009023`): F1038's roll.
                keys.mouse_roll = prefs.others[5];
                keys.mouse_roll = prefs.others[5];
                keys.faster |= glass_lever > 0;
                keys.slower |= glass_lever < 0;
                glass_thrust = i8::from(keys.faster) - i8::from(keys.slower);
                // enhancement-15: while the drive charges the ship turns itself to the
                // destination's heading, whatever the player's hands do.
                if let (Some(_), Some(aim)) = (jump_charge.as_ref(), jump_aim) {
                    keys = OriginalKeys::default();
                    let off = ffe_rs::enhancements::hyperspace::heading::angle_between(
                        nose_of(model),
                        aim,
                    );
                    model.turn_toward(
                        ffe_rs::enhancements::hyperspace::heading::aim_point(
                            model.absolute_position(),
                            aim,
                        ),
                        elapsed,
                        ffe_rs::enhancements::hyperspace::heading::turn_rate(off),
                    );
                }
                // Reproduce the ordinary 1x launch before adding forward speed.
                // Do not turn the pad capture into a 10000x launch stress test.
                if capture_start
                    && frames >= 80
                    && nav
                        .as_ref()
                        .is_some_and(|nav| nav.takeoff.is_none() && !nav.landed_view())
                {
                    keys.faster = true;
                }
                // The scripted launch capture flies the takeoff itself: F1013's
                // fixed up-thrust does the first climb, then it pitches and
                // accelerates through F1031's 0x26 and the short free-flight
                // tail so the captured frames do not fall back to the planet.
                if capture_takeoff {
                    let climbing = nav.as_ref().is_some_and(|nav| {
                        nav.takeoff_state() == Some(ffe_core::traffic::state::TAKEOFF)
                    });
                    keys.pitch_up = !climbing;
                    keys.faster = model.set_speed_metres() < 500.0;
                }
                if let Some(nav) = nav.as_mut().filter(|nav| nav.holding()) {
                    keys = OriginalKeys::default();
                    model.teleport(model.absolute_position());
                    // The docking stages keep the ship in the station's frame
                    // (F1067's stage objects are station-relative): carry it
                    // with the station's orbit, or the closed lift is left
                    // kilometres behind in open space.
                    if let Some(moved) = nav.follow(model.absolute_position()) {
                        model.shift(moved);
                    }
                }
                if let Some(nav) = nav.as_mut().filter(|nav| !nav.holding()) {
                    // A landed ship has no autopilot input (F1012 runs no F1037
                    // and the target is cleared by F1021); the clock and the
                    // body's motion still carry it.
                    if nav.autopilot_engaged()
                        && !ffe_core::autopilot::can_engage(
                            if nav.landed_view() {
                                0x30
                            } else {
                                model.player().mode
                            },
                            true,
                            state.loadout.general,
                        )
                    {
                        nav.disengage();
                        message = if state.loadout.general & (1 << 21) == 0 {
                            "No autopilot fitted.".to_owned()
                        } else {
                            "Launch before engaging the autopilot.".to_owned()
                        };
                    }
                    // F1019/F1018: entering combat mode disengages the AI.
                    if model.player().combat {
                        nav.disengage();
                    }
                    if nav.target.is_some() && nav.autopilot_takeoff_handoff() {
                        model.end_pad_takeoff();
                    }
                    // Port addition: the Docking Options approach distances
                    // (index 0 keeps F741's own offset words).
                    nav.station_approach_km = (prefs.station_approach > 0)
                        .then(|| ffe_rs::prefs::STATION_APPROACH_KM[prefs.station_approach]);
                    nav.starport_approach_km = (prefs.starport_approach > 0)
                        .then(|| ffe_rs::prefs::STARPORT_APPROACH_KM[prefs.starport_approach]);
                    let modern = prefs.display.graphics == ffe_rs::modern::Graphics::Modern;
                    if !modern || model.engines_on() || nav.sequence.is_some() || nav.landed_view()
                    {
                        nav.clear_orbit();
                    }
                    // The ship rides its frame body before anything reads positions:
                    // the bodies were placed for this frame's clock in `advance`, and
                    // the autopilot aiming at a body that has moved while the ship
                    // has not yet would steer after a phantom offset of one frame's
                    // orbital motion (it slid the ship off a station's docking axis
                    // into the station's face).
                    let moved = nav.follow(model.absolute_position());
                    // The pad world is planet-relative; its bodies are moved below
                    // instead, because shifting the relative position by an
                    // absolute drift would double the planet's motion.
                    if !model.on_pad() {
                        if let Some(moved) = moved {
                            model.shift(moved);
                        }
                    }
                    let flying = nav.autopilot_engaged()
                        && nav.sequence.is_none()
                        && !nav.landed_view()
                        && model.player().mode != 0x2e;
                    let arrival = if flying {
                        nav.finish_celestial_arrival(model, modern)
                    } else {
                        None
                    };
                    if let Some(arrival) = arrival {
                        if modern {
                            acceleration = 0;
                        }
                        let text = match arrival {
                            ffe_rs::navigation::CelestialArrival::Braking => {
                                "Destination reached. Autopilot off."
                            }
                            ffe_rs::navigation::CelestialArrival::Orbiting => {
                                "Orbit established. Autopilot off. Cruise engines off."
                            }
                        };
                        pending_log.replace(Source::Autopilot, text);
                    } else if !nav.command_due(flying, autopilot_events, model.acceleration_step())
                    {
                        // Between events the thrust words, caps and turn words stay
                        // (F1020 itself only sets the state: the first second keeps
                        // what the ship was doing).
                        model.apply_guidance(model.held_guidance());
                        keys = OriginalKeys::default();
                    } else if let Some((guidance, _body)) =
                        nav.source_command_with(&cache, model, enhancements)
                    {
                        model.apply_guidance(guidance);
                        keys = OriginalKeys::default();
                    } else {
                        model.clear_guidance();
                    }
                    if std::mem::take(&mut nav.clearance_granted) {
                        sound.clearance_music();
                        // F656 → F349 → F217: the clearance drops time to 1x at
                        // once, whether or not its message line is a repeat, so
                        // the next autopilot event flies the final leg at 1x.
                        if in_transit.is_none() && acceleration != 0 {
                            acceleration = 0;
                            model.set_time_acceleration(0);
                        }
                    }
                    if let Some((index, pad, request)) = nav.surface_player_clearance.take() {
                        let port = &nav.bodies[index].name;
                        let callsign = surface_player_callsign(&cache, &state);
                        let exchange = ffe_rs::navigation::surface_atc_exchange(
                            &callsign,
                            port,
                            true,
                            Ok(Some(pad)),
                        );
                        for line in exchange.into_iter().skip(usize::from(!request)) {
                            pending_log.add(Source::Docking, line);
                        }
                    }
                    if let Some(notice) = nav.notice.take() {
                        // F654/F655's traffic-control refusal (`0x98b7..0x98b9`).
                        pending_log.add(Source::Docking, notice);
                    }
                    // The frame choice for the next placement, after this frame's
                    // autopilot (a docking it began puts the ship in the station's
                    // frame). The drift was already applied above.
                    if let Some(moved) = nav.follow(model.absolute_position()) {
                        if !model.on_pad() {
                            model.shift(moved);
                        }
                    }
                    // A landed ship turns with its body (F1012 keeps it in the
                    // body's rotating frame): pinned to the pose it landed in,
                    // so no clock step leaves it behind as the planet spins.
                    let landed_body = nav
                        .landed_body()
                        .filter(|_| !model.on_pad())
                        .and_then(|index| Some((index, nav.bodies.get(index)?)));
                    landed_pose = match (landed_body, landed_pose) {
                        (Some((index, body)), Some((pinned, pose))) if pinned == index => {
                            model.pin_to_body(&pose, body.position, body.rows);
                            Some((index, pose))
                        }
                        (Some((index, body)), _) => {
                            // An open-air starport's landing sits on F994's pad
                            // seat for the bay, the seat its launch climbs from.
                            if body.kind == NavKind::Starport {
                                let radius = ffe_core::objects::ModelInfo::read(
                                    model_records,
                                    model_stats,
                                    state.ship,
                                )
                                .map_or(0, |info| info.radii().1 as i32);
                                if let Some(seat) = nav
                                    .parked_pad_seat(index, i64::from(radius))
                                    .or_else(|| nav.takeoff_seat(index, radius))
                                {
                                    model.place(seat, body.rows);
                                }
                            }
                            Some((index, model.pose_in_body(body.position, body.rows)))
                        }
                        (None, _) => None,
                    };
                    // The planet capture continues to the nearest open-air
                    // starport once the planet's standoff is reached, so the saved
                    // frames show the buildings on the surface.
                    if options.capture_planet.is_some() && !capture_port && nav.target.is_none() {
                        let from = model.absolute_position();
                        let port = nav
                            .bodies
                            .iter()
                            .enumerate()
                            .filter(|(_, body)| body.kind == NavKind::Starport)
                            .min_by(|a, b| {
                                distance(from, a.1.position)
                                    .total_cmp(&distance(from, b.1.position))
                            })
                            .map(|(index, _)| index);
                        if let Some(index) = port {
                            nav.locked = Some(index);
                            nav.engage_locked();
                            capture_port = true;
                            message = format!("Capture: starport {}.", nav.bodies[index].name);
                        }
                    }
                }
                let view = match views.mode {
                    ViewMode::TopTurret => 2,
                    ViewMode::BottomTurret => 3,
                    _ => 4,
                };
                model.set_view(view, [views.turret.yaw, views.turret.pitch]);
                let ship_at = model.absolute_position();
                let player_info =
                    ffe_core::objects::ModelInfo::read(model_records, model_stats, state.ship);
                if let Some(info) = player_info {
                    model.set_collision_radius(info.radii().1);
                }
                // F1011/F1012 hold the ship on its pad/surface. F1039 permits
                // turret input; flight physics begins only after the launch action.
                let landed_state = nav
                    .as_ref()
                    .filter(|nav| nav.landed_view())
                    .map(|nav| nav.landed_state().unwrap_or(0x30));
                // The pad takeoff's own F1031 test has just put the starport's
                // effect region behind the ship; give the port's approach scan a
                // short grace so its terrain contact cannot re-settle the ship
                // on the pad's frame in the same second.
                let landing = if model.on_pad() || landed_state.is_some() {
                    None
                } else {
                    nav.as_ref()
                        .filter(|_| state.system_flight)
                        .and_then(|nav| {
                            let info = player_info?;
                            let index = if enhancements.autopilot_collisions {
                                nav.every_body_parent(ship_at, info.radii().0)?
                            } else {
                                nav.landing_parent(ship_at, info.radii().0)?
                            };
                            let body = nav.bodies.get(index)?;
                            if body.kind == NavKind::Starport {
                                // F994/F569: the player is parented to the starport's
                                // parent planet and the starport is a sibling, so the
                                // scan runs F576/F580 against its collision stream.
                                let planet_index = body.parent?;
                                let planet = nav.bodies.get(planet_index)?;
                                let planet_info = ffe_core::objects::ModelInfo::read(
                                    model_records,
                                    model_stats,
                                    planet.model,
                                )?;
                                let port_info = ffe_core::objects::ModelInfo::read(
                                    model_records,
                                    model_stats,
                                    body.model,
                                )?;
                                Some((
                                    index,
                                    ffe_rs::navigation::landing_body(planet, &planet_info),
                                    planet.position,
                                    info,
                                    Some((
                                        ffe_rs::navigation::landing_body(body, &port_info),
                                        body.position,
                                    )),
                                ))
                            } else {
                                let parent_info = ffe_core::objects::ModelInfo::read(
                                    model_records,
                                    model_stats,
                                    body.model,
                                )?;
                                Some((
                                    index,
                                    ffe_rs::navigation::landing_body(body, &parent_info),
                                    body.position,
                                    info,
                                    None,
                                ))
                            }
                        })
                };
                let mut landed_at = None;
                let mut region_touch = None;
                // Only a frame spent in a station's scan keeps the rows to turn
                // the ship by on the next one.
                let in_station = landing.as_ref().is_some_and(|(index, ..)| {
                    nav.as_ref()
                        .and_then(|nav| nav.bodies.get(*index))
                        .is_some_and(|body| body.kind == NavKind::Station)
                });
                if !in_station {
                    station_turn = None;
                }
                let step_result = if let Some(mode) = landed_state {
                    model.step_landed(elapsed, &keys, mode);
                    Ok(None)
                } else if model.on_pad() {
                    model
                        .step_pad(elapsed, &keys, landing_tools.as_ref())
                        .map(Some)
                } else if let Some((index, parent, at, info, sibling)) = landing {
                    let station = nav
                        .as_ref()
                        .and_then(|nav| nav.bodies.get(index))
                        .is_some_and(|body| body.kind == NavKind::Station);
                    if station {
                        // The station's rows now: its base rows turned by F866's
                        // spin at this clock, as the renderer draws it, so the slot
                        // the scan tests is the slot on screen.
                        let rows_now = nav
                            .as_ref()
                            .and_then(|nav| nav.spun_rows(&cache, index))
                            .unwrap_or([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]);
                        // F572: near the station the ship is in its rotating
                        // frame, at rest there unless it thrusts, so it turns
                        // with the station from one frame to the next.
                        if let Some((previous_index, previous)) = station_turn {
                            if previous_index == index {
                                // A point fixed in the station: abs = rows^T local,
                                // so it moves by rows_now^T * previous.
                                let turn: [[f64; 3]; 3] = std::array::from_fn(|i| {
                                    std::array::from_fn(|j| {
                                        (0..3).map(|k| rows_now[k][i] * previous[k][j]).sum()
                                    })
                                });
                                model.co_rotate(at, turn);
                            }
                        }
                        station_turn = Some((index, rows_now));
                        let mut parent = parent;
                        parent.orientation = std::array::from_fn(|k| {
                            (rows_now[k / 3][k % 3] * 2_147_483_647.0) as i32
                        });
                        // An orbital station: F569 in its spinning frame. A soft
                        // touch in its region (`0x20 | 0x40`, no crash bit) is
                        // F1021/F1024's docking or no-clearance test; a hull
                        // strike is F575's crash and bounce like any other.
                        model
                            .step_station(
                                elapsed,
                                &keys,
                                &parent,
                                at,
                                &info,
                                landing_tools.as_ref(),
                            )
                            .map(|contact| {
                                // F1088/F1089 leave the ship in mode 0x26 (F1031),
                                // which never docks and holds while the scan
                                // reports the region (0x20); outside it the ship is
                                // in free flight (mode 0) and F1021's test applies.
                                if launch_grace == Some(index) {
                                    if contact.flags & 0x20 == 0 {
                                        launch_grace = None;
                                    }
                                } else if contact.flags & 0x40 != 0
                                    && contact.flags & 0x20 != 0
                                    && contact.flags & 0x80 == 0
                                {
                                    region_touch = Some((index, contact.pad));
                                }
                                Some(contact)
                            })
                    } else if let Some((port, port_at)) = sibling {
                        // The starport's pad: F994's planet frame with the port as
                        // a sibling, so F569 runs F576/F580's contact stream.
                        model
                            .step_starport_landing(
                                elapsed,
                                &keys,
                                &parent,
                                at,
                                &port,
                                port_at,
                                &info,
                                landing_tools.as_ref(),
                            )
                            .map(|contact| {
                                // F1019/F1021 test 0x40 first but ignore it when
                                // 0x80 is set: a crash is not a landing. Inside
                                // the port's 0x20 region the mode decides
                                // (`Navigator::region_touch`).
                                if contact.flags & 0x40 != 0
                                    && contact.flags & 0x20 != 0
                                    && contact.flags & 0x80 == 0
                                {
                                    region_touch = Some((index, contact.pad));
                                }
                                Some(contact)
                            })
                    } else {
                        model
                            .step_landing(
                                elapsed,
                                &keys,
                                &parent,
                                at,
                                &info,
                                landing_tools.as_ref(),
                            )
                            .map(|contact| {
                                if contact.flags & 0x40 != 0 && contact.flags & 0x80 == 0 {
                                    landed_at = Some(index);
                                }
                                Some(contact)
                            })
                    }
                } else if let Some(body) = nav.as_ref().and_then(Navigator::orbit_body) {
                    model
                        .step_orbit(
                            elapsed,
                            &keys,
                            body.position,
                            ffe_rs::navigation::orbital_mu(body),
                        )
                        .map(|()| None)
                } else {
                    model.step(elapsed, &keys).map(|()| None)
                };
                // `gta` puts the ship where it likes: no landing, no docking.
                if debug.driving() {
                    landed_at = None;
                    region_touch = None;
                }
                match step_result {
                    Ok(contact) => {
                        // F1008: under the autopilot (mode 2) the gear follows
                        // the approach (raised in transit, lowered for the final
                        // leg, the port's stand-in for the AI state test
                        // `ship+0xff > 0x1e`); outside it, a lowered gear at
                        // 0x186a0 or more of `player+0xd8` posts 0x98ce once.
                        if let Some(nav) = nav.as_ref() {
                            if nav.target.is_some() {
                                gear_warned = false;
                                model.set_gear(nav.final_leg);
                            } else if model.gear_down()
                                && !nav.landed_view()
                                && state.speed() * 1000.0 / ffe_rs::original_flight::MM_PER_SECOND
                                    >= f64::from(0x186a0)
                                && !gear_warned
                            {
                                gear_warned = true;
                                pending_log.add(
                                    Source::Ship,
                                    "WARNING: Undercarriage down.\n   (It may be damaged by micrometeorites)",
                                );
                            }
                        }
                        model.animate_gear();
                        model.apply(&mut state);
                        if trace_flight {
                            trace_clock += elapsed;
                            if trace_clock >= 0.1 || std::env::var_os("FFE_TRACE_ALL").is_some() {
                                trace_clock = 0.0;
                                let player = model.player();
                                let at = model.absolute_position();
                                let frame = nav
                                    .as_ref()
                                    .and_then(|nav| nav.frame().and_then(|f| nav.bodies.get(f)))
                                    .map(|body| {
                                        let rel: [i64; 3] =
                                            std::array::from_fn(|k| at[k] - body.position[k]);
                                        (body.name.as_str(), rel, body.rows[3..6].to_vec())
                                    });
                                let world = nav.as_ref().and_then(|nav| {
                                    nav.bodies
                                        .iter()
                                        .filter(|b| {
                                            matches!(b.kind, NavKind::Planet | NavKind::Moon)
                                        })
                                        .map(|b| {
                                            let range =
                                                ffe_rs::navigation::distance(at, b.position);
                                            (
                                                b.name.as_str(),
                                                ((range - b.inner_radius as f64) / 1.0e6) as i64,
                                            )
                                        })
                                        .min_by_key(|(_, km)| *km)
                                });
                                let scan = nav.as_ref().and_then(|nav| {
                                    let body = nav.bodies.get(nav.landing_parent(at, 0)?)?;
                                    Some((
                                        body.name.as_str(),
                                        body.kind,
                                        body.radius,
                                        body.inner_radius,
                                    ))
                                });
                                let target = nav.as_ref().and_then(|nav| {
                                    let body = nav.bodies.get(nav.target?)?;
                                    let range = ffe_rs::navigation::distance(at, body.position);
                                    Some((
                                        body.name.as_str(),
                                        ffe_rs::navigation::describe(range),
                                        nav.final_leg,
                                    ))
                                });
                                eprintln!(
                                    "trace t={:.1} keys={:?} mode={:#x} pad={} gear={} set={} thrust={:?} vel={:?} contact={:?} frame={:?} scan={:?} world_km={:?} target={:?} behind={:?} station_m={:?} at={:?}",
                                    session.total,
                                    (keys.faster, keys.slower, keys.pitch_up, keys.pitch_down),
                                    player.mode,
                                    model.on_pad(),
                                    model.gear_down(),
                                    player.set_speed,
                                    player.motion.thrust,
                                    player.motion.velocity,
                                    contact.as_ref().map(|c| (c.altitude(), c.flags)),
                                    frame,
                                    scan,
                                    world,
                                    target,
                                    screen.target_hud.as_ref().map(|hud| hud.behind),
                                    nav.as_ref().and_then(|nav| {
                                        nav.bodies
                                            .iter()
                                            .filter(|b| {
                                                matches!(
                                                    b.kind,
                                                    NavKind::Station | NavKind::Starport
                                                )
                                            })
                                            .map(|b| {
                                                (
                                                    b.name.as_str(),
                                                    (ffe_rs::navigation::distance(at, b.position)
                                                        / 1000.0)
                                                        as i64,
                                                )
                                            })
                                            .min_by_key(|(_, m)| *m)
                                    }),
                                    at,
                                );
                            }
                        }
                        // F575's contact tail already bounced a crash (its
                        // reflected velocity is in the model) and handed the
                        // damage to F953: the shields take it first, then the
                        // hull (`+0xe0`/`+0xe4`). F953 plays the shield or hull
                        // sample; the source prints no message for a surface
                        // impact. A used-up hull is F942's destruction, and the
                        // destroyed-hull check later in the frame starts F1104
                        // (the death hold or an escape craft).
                        if let Some(contact) =
                            contact.as_ref().filter(|contact| contact.flags & 0x80 != 0)
                        {
                            let mass = scene
                                .as_ref()
                                .and_then(|scene| scene.ship_stats(state.ship))
                                .map_or(25, |stats| stats.mass);
                            if state.death.is_none() {
                                match state.take_contact_damage(contact, mass) {
                                    Some(ffe_core::laser::Damage::Shields) => {
                                        sound.play(Cue::ShieldHit);
                                    }
                                    Some(ffe_core::laser::Damage::Hull)
                                    | Some(ffe_core::laser::Damage::Destroyed) => {
                                        sound.play(Cue::HullDamage);
                                    }
                                    None => {}
                                }
                            }
                        }
                        // F1033's `DATA_008867`: the altitude F908 tests before a
                        // hyperspace jump. With no contact (free space) the port
                        // leaves it at the original's "no surface" maximum.
                        if let Some(nav) = nav.as_mut() {
                            nav.altitude = if nav.landed_view() {
                                0
                            } else {
                                contact.as_ref().map_or(i32::MAX, |c| c.altitude())
                            };
                        }
                        if let (Some((index, pad)), Some(nav)) = (region_touch, nav.as_mut()) {
                            let station = nav
                                .bodies
                                .get(index)
                                .is_some_and(|body| body.kind == NavKind::Station);
                            match nav.region_touch(index, pad) {
                                // F1024: a cleared ship touching the bay docks
                                // (F652, then the lift stages).
                                ffe_rs::navigation::RegionTouch::Land if station => {
                                    if nav.begin_docking(index) {
                                        acceleration = 0;
                                        model.set_time_acceleration(0);
                                        // F1019/F1024: the airlock cue (`0x13`).
                                        sound.play(Cue::Docking);
                                        let name = nav.bodies[index].name.clone();
                                        pending_log.replace(
                                            Source::Docking,
                                            format!("{name}: docking, aligning with the lift."),
                                        );
                                    }
                                }
                                ffe_rs::navigation::RegionTouch::Land => landed_at = Some(index),
                                ffe_rs::navigation::RegionTouch::Climb(warning) => {
                                    // F1021: no landing, F1013's climb again.
                                    model.set_mode(ffe_core::traffic::state::TAKEOFF);
                                    if let Some(warning) = warning {
                                        pending_log.add(Source::Docking, warning);
                                    }
                                }
                                ffe_rs::navigation::RegionTouch::WrongPad(warning) => {
                                    if let Some(warning) = warning {
                                        pending_log.add(Source::Docking, warning);
                                    }
                                }
                                ffe_rs::navigation::RegionTouch::Ignored => {}
                            }
                        }
                        // F1021's rough landing (`0x32`) then F1047's view frame
                        // (`0x34`): the ship is settled, its motion is F1042's
                        // zero and the surface view is the flight view from there.
                        if let Some(index) = landed_at {
                            let starport = nav
                                .as_ref()
                                .and_then(|nav| nav.bodies.get(index))
                                .is_some_and(|body| body.kind == NavKind::Starport);
                            if let Some(nav) = nav.as_mut() {
                                let landed = if starport {
                                    // F1019/F1048: the open-air pad's `0x2e`
                                    // then the view function's `0x30`. F1048
                                    // also stops the song (F1903); the rough
                                    // landing F1047 changes no music.
                                    let landed = nav.land_at_starport(index);
                                    if landed {
                                        sound.landed(true);
                                        autosave_due = true;
                                    }
                                    landed
                                } else {
                                    nav.land(index)
                                };
                                if landed {
                                    if starport {
                                        model.settle_starport_landing();
                                    } else {
                                        model.settle_landing();
                                    }
                                    if let Some(mode) = nav.landing_frame() {
                                        model.set_mode(mode);
                                    }
                                    // F1047/F1048 post no message.
                                    model.apply(&mut state);
                                }
                            }
                        }
                        // F1013/F1031: the open-air starport takeoff's mode
                        // word follows the contact scan and the set speed.
                        if let Some(contact) = contact {
                            if let Some(nav) = nav.as_mut().filter(|nav| nav.takeoff.is_some()) {
                                let altitude = contact.altitude();
                                // F1013 tested the previous contact before integration.
                                // F1031 first runs on the following frame.
                                let step = if nav.taking_off() {
                                    if model.mode() == ffe_core::traffic::state::AFTER_TAKEOFF {
                                        nav.takeoff_step(
                                            i32::MAX,
                                            model.set_speed_units(),
                                            contact.flags,
                                        )
                                    } else {
                                        None
                                    }
                                } else {
                                    nav.takeoff_step(
                                        altitude,
                                        model.set_speed_units(),
                                        contact.flags,
                                    )
                                };
                                match step {
                                    Some(ffe_core::traffic::TakeoffStep::HandOff) => {
                                        if let Some(mode) = nav.takeoff_state() {
                                            model.set_mode(mode);
                                        }
                                        message = TAKEOFF_HINT.to_owned();
                                    }
                                    Some(ffe_core::traffic::TakeoffStep::Cleared) => {
                                        model.set_mode(ffe_core::traffic::state::FREE);
                                        // F573/F1677: back to the system frame. A
                                        // surface launch never built the pad world.
                                        if model.on_pad() {
                                            model.end_pad_takeoff();
                                        }
                                        model.apply(&mut state);
                                        // F1031's region flags have cleared: ordinary
                                        // collision handling resumes immediately.
                                        message = "Clear of the surface: free flight.".to_owned();
                                    }
                                    Some(ffe_core::traffic::TakeoffStep::Retakeoff) => {
                                        model.begin_takeoff();
                                        message = "Back on the pad: lifting off again.".to_owned();
                                    }
                                    None => {}
                                }
                                if capture_takeoff
                                    && nav.takeoff.is_none()
                                    && takeoff_done_at.is_none()
                                {
                                    takeoff_done_at = Some(frames);
                                }
                                if capture_start
                                    && nav.takeoff.is_none()
                                    && start_clear_at.is_none()
                                {
                                    start_clear_at = Some(frames);
                                }
                            }
                        }
                        // Clear of the station's hull the launch's mode 0x26 is
                        // over too, even if the scan never ran past the region.
                        if let (Some(nav), Some(index)) = (nav.as_ref(), launch_grace) {
                            let ship = model.absolute_position();
                            let body = &nav.bodies[index];
                            let clear = nav
                                .port(index)
                                .map_or(body.radius as f64, |port| port.front * 1.1 + 1.0e3);
                            if distance(ship, body.position) >= clear {
                                launch_grace = None;
                            }
                        }
                        let (view, turret) = model.view();
                        if views.mode.is_turret() {
                            views.mode = if view == 3 {
                                ViewMode::BottomTurret
                            } else {
                                ViewMode::TopTurret
                            };
                            views.turret.yaw = turret[0];
                            views.turret.pitch = turret[1];
                        }
                        // Set:/Act: are F1099's HUD lines (`DATA_007310/312`),
                        // not F271 entries: the HUD reads them from the state.
                        if let Some(text) = state.finish_step() {
                            message = text.to_owned();
                            original = if state.mode == ffe_rs::flight::Mode::Flight {
                                Some(source_flight_model(
                                    &cache,
                                    scene.as_ref(),
                                    &state,
                                    acceleration,
                                    options.dev,
                                )?)
                            } else {
                                None
                            };
                        }
                    }
                    Err(error) => {
                        return Err(format!("Original flight cannot continue: {error}"));
                    }
                }
                accumulator = 0.0;
            } else if state.mode == ffe_rs::flight::Mode::Flight {
                if !options.dev || !prototype_selected {
                    return Err("Source flight is unavailable; prototype physics requires the explicit --dev toggle.".to_owned());
                }
                accumulator += elapsed;
                while accumulator >= STEP {
                    if let Some(text) = state.step(input)? {
                        message = text.to_owned();
                    }
                    accumulator -= STEP;
                }
            }
        } else {
            accumulator = 0.0;
        }
        // FUNC_001110's closest-camera limit for the current ship (applied when the
        // original sets a ship; doing it every frame is equivalent).
        if let Some(minimum) = scene
            .as_ref()
            .and_then(|scene| scene.camera_minimum(state.ship))
        {
            views.external.distance = views.external.distance.min(minimum.saturating_neg());
        }
        // The original returns to the front view when docking (FUNC_001048).
        if state.mode == ffe_rs::flight::Mode::Docked {
            views.mode = ViewMode::Front;
        }
        // Traffic control: doors, clearance timeouts and the docking and launch stages.
        if active && !death_control && !sim_paused && model_lab.is_none() && model_viewer.is_none()
        {
            if let Some(nav) = nav.as_mut() {
                // The launched ship holds its station's door open until it is clear.
                if launch_grace.is_none() {
                    nav.door_hold = None;
                }
                let modern_docking = prefs.display.graphics == ffe_rs::modern::Graphics::Modern
                    && nav.sequence.is_some_and(|sequence| !sequence.launching);
                let traffic_tics = if modern_docking {
                    acceleration = 0;
                    if let Some(model) = original.as_mut() {
                        model.set_time_acceleration(0);
                    }
                    // The frame may have started at the old rate before the
                    // ship touched the bay. Start the timed stages at 1x.
                    frame.real_tics
                } else {
                    frame.tics
                };
                for event in nav.tick_traffic(traffic_tics, frame.seconds()) {
                    match event {
                        Traffic::Stage(text) => {
                            // F863's progress line uses F271's replace flag, so
                            // the stages update one entry instead of filling the
                            // ring with near-identical dates.
                            let launching = nav.sequence.is_some_and(|s| s.launching);
                            let phase = if launching { "Launching" } else { "Docking" };
                            let progress = format!("{phase}: {text}.");
                            if launching {
                                message.clone_from(&progress);
                            }
                            pending_log.replace(Source::Docking, progress);
                            // F1026/F1029's airlock `0x12`/`0x13` on the door
                            // stages (the other stages have no cue).
                            if text.contains("door") {
                                sound.play(Cue::Door);
                            }
                        }
                        Traffic::Docked(_) => {
                            state.mode = ffe_rs::flight::Mode::Docked;
                            state.position = [0.0, 0.0, -60.0];
                            state.velocity = [0.0; 3];
                            state.thrust = 0.0;
                            state.docking_requested = false;
                            dock.open(StationScreen::Services);
                            // F1091: the docked state stops the song; F1092's
                            // station bed follows.
                            sound.play_station_ambience(
                                location_ambience(Some(nav)).unwrap_or_default(),
                            );
                            sound.stop_song();
                            message = station::SERVICES_HINT.to_owned();
                            autosave_due = true;
                        }
                        Traffic::LaunchOut(index) => {
                            // F1088 sets the station's door opening; the ship is
                            // still in the lift until it is open (LaunchDone). Keep
                            // the docked/inside view, not the flight view.
                            message = format!("Launching: leaving {}.", nav.bodies[index].name);
                            pending_log.add(Source::Launch, message.clone());
                            sound.play(Cue::Door);
                        }
                        Traffic::LaunchDone(index) => {
                            // F1088/F1089: the door is open and the ship leaves.
                            state.mode = ffe_rs::flight::Mode::Flight;
                            state.docking_requested = false;
                            state.system_flight = true;
                            launch_grace = Some(index);
                            // F651 (in the stages) set the door closing; it waits until the
                            // ship is out of the slot instead of coming down over it.
                            nav.door_hold = Some(index);
                            // F1098's `0x20` launch, F1092's engine bed. F1088/
                            // F1089 change no song: the random song is F1094's,
                            // after a hyperspace exit.
                            sound.play(Cue::Launch);
                            sound.play(Cue::Engine);
                            pending_log.add(
                                Source::Launch,
                                format!("Clear of {}.", nav.bodies[index].name),
                            );
                            // F688 spawns the system traffic on entering it;
                            // the sandbox has no new game, so the launch is its
                            // system-entry point.
                            let player = ship_position(&original, &state);
                            let forward = ship_axes(&state)[2];
                            nav.spawn_system_traffic(
                                &cache,
                                player,
                                forward,
                                thargoid_limit(&state),
                            );
                        }
                    }
                }
            }
        }
        // enhancement-21: the living galaxy. Its director keeps its own stream and
        // only touches ships it made (`NpcShip::life`); off, nothing here runs.
        let living_settings =
            ffe_rs::enhancements::living_galaxy::Settings::from_switches(enhancements);
        if let Some(nav) = nav.as_mut() {
            nav.surface_bay_reserve = if living_settings.enabled
                && prefs.display.graphics == ffe_rs::modern::Graphics::Modern
            {
                1 + usize::from(
                    state.missions.active().next().is_some()
                        || !state.missions.script_contracts.is_empty(),
                )
            } else {
                0
            };
        }
        if !living_settings.enabled {
            living = None;
        } else if active
            && !death_control
            && !sim_paused
            && model_lab.is_none()
            && model_viewer.is_none()
        {
            if let Some(nav) = nav.as_mut() {
                // After a load the galaxy comes from the save's sidecar when it
                // is this save's (its stamp is the save's clock); else it is
                // reseeded.
                let bridge = living.get_or_insert_with(|| {
                    living_source
                        .take()
                        .filter(|_| living_settings.persistent)
                        .and_then(|path| {
                            ffe_rs::enhancements::living_galaxy::sidecar::read(&path, nav.clock)
                        })
                        .map_or_else(
                            || ffe_rs::enhancements::living_galaxy::bridge::Living::seeded(nav),
                            ffe_rs::enhancements::living_galaxy::bridge::Living::new,
                        )
                });
                // F233's event-5 sum of illegal tonnes, refreshed every second or so.
                if frames % 60 == 0 {
                    living_illegal = nav.stock_flags(&cache).map_or(0, |flags| {
                        ffe_core::market::illegal_tonnes(&state.hold, &flags).max(0) as u32
                    });
                }
                let unit = ffe_rs::original_flight::UNITS_PER_FLIGHT_UNIT;
                let view = ffe_rs::enhancements::living_galaxy::bridge::PlayerView {
                    position: ship_position(&original, &state),
                    speed: state
                        .velocity
                        .iter()
                        .map(|v| (v * unit) * (v * unit))
                        .sum::<f64>()
                        .sqrt()
                        / 1000.0,
                    cargo_tonnes: state
                        .hold
                        .iter()
                        .take(ffe_core::market::GOODS)
                        .map(|t| u32::from(*t))
                        .sum(),
                    illegal_tonnes: living_illegal,
                    sheltered: state.mode != ffe_rs::flight::Mode::Flight
                        || nav.sequence.is_some()
                        || nav.landed_view(),
                };
                for line in bridge.frame(nav, &cache, living_settings, real_dt, view) {
                    pending_log.add(Source::Radio, line);
                }
                if options.living_dump && living_dumped != Some(nav.current_system_code()) {
                    living_dumped = Some(nav.current_system_code());
                    eprintln!("{}", bridge.dump(&cache));
                }
            }
        }
        // The system's NPC traffic: the flight/combat AI (F752/F725/F585, F931),
        // ticked in game time like the stations' doors. A hostile hit runs F953 on
        // the player's shields and hull. Inside a station the player's object is not
        // in the system (`Mode::Docked`), but a ship on a pad or the ground still is:
        // the executed original's police fly to the Hope pad and shoot the landed
        // player's hull from 100 to 12 (`FFE_POLICE_TRACE`, `phull`).
        if active
            && !death_control
            && !sim_paused
            && model_lab.is_none()
            && model_viewer.is_none()
            && state.mode == ffe_rs::flight::Mode::Flight
        {
            if let Some(nav) = nav.as_mut() {
                let player = ship_position(&original, &state);
                // Inside a docking or launch sequence the player's object is at
                // the station: no NPC shot can reach it (F817's box would have
                // nothing to test).
                let radius = if nav.sequence.is_some() {
                    0
                } else {
                    scene
                        .as_ref()
                        .and_then(|scene| scene.model_radius(state.ship))
                        .map_or(10_000, i64::from)
                };
                // DATA_008867: F1011/F1012 leave the player's speed there; F939's
                // sparks keep their thrower's velocity above 0x9c40.
                let unit = ffe_rs::original_flight::UNITS_PER_FLIGHT_UNIT;
                nav.effects.set_player_speed(
                    state
                        .velocity
                        .iter()
                        .map(|v| (v * unit) * (v * unit))
                        .sum::<f64>()
                        .sqrt(),
                );
                // What the hunting ships read from the player: F597's accelerated placement
                // (`DATA_009013`), the velocity a placed ship takes, and `DATA_008839`.
                // The threat tier adds the player's Elite rating and military rank to
                // the current system's patrol byte (Modern only; Classic ignores it).
                let military = nav.career.federal.max(nav.career.imperial);
                let threat = ffe_core::npc::threat_tier(
                    nav.career.elite,
                    military,
                    nav.patrol(&cache).unwrap_or(0),
                );
                nav.pursuit = ffe_core::npc::Pursuit {
                    dogfights: modern_dogfights && nav.docked.is_none() && !nav.landed_view(),
                    threat,
                    time_shift: ffe_core::npc::TIME_SHIFTS[acceleration.min(4)],
                    velocity: original
                        .as_ref()
                        .map_or([0; 3], |model| model.player().motion.velocity),
                    combat_velocity: original
                        .as_ref()
                        .map_or([0; 3], |model| model.combat_velocity()),
                };
                let was_dogfighting =
                    nav.pursuit.dogfights && nav.dogfight_threat(player).is_some();
                nav.defend_outposts(&cache, player);
                let events = nav.tick_ships(frame.seconds(), frame.tics, player, radius);
                if was_dogfighting && nav.dogfight_threat(player).is_none() {
                    pending_log.add(
                        Source::Combat,
                        "Pirate threat clear. You may continue on your way.",
                    );
                }
                let mut dogfight_alerted = was_dogfighting;
                // F239: the police F238 asked for this frame.
                nav.spawn_police(&cache, ffe_rs::camera::ship_axes(&state));
                // F714: canisters the ship's scoop takes into the hold.
                if nav.sequence.is_none() && nav.docked.is_none() && !nav.landed_view() {
                    let hold = trade::hold_of(&state, trade::capacity(nav, &cache, &state));
                    let space = (hold.capacity - hold.used).max(0) as usize;
                    let scoop = ffe_core::effects::Scoop {
                        position: player,
                        forward: ffe_rs::camera::ship_axes(&state)[2],
                        radius: radius as f64,
                        tractor: state.loadout.general & ffe_core::equipment::TRACTOR_BEAM_BIT != 0,
                        scoop: state.loadout.general & ffe_core::equipment::CARGO_SCOOP_BIT != 0,
                    };
                    for cargo in nav.scoop(&scoop, space) {
                        let commodity = usize::from(cargo);
                        if state.hold.len() < ffe_core::market::NAMES {
                            state.hold.resize(ffe_core::market::NAMES, 0);
                        }
                        if let Some(tonnes) = state.hold.get_mut(commodity) {
                            *tonnes = tonnes.saturating_add(1);
                        }
                        let name = cache
                            .asset("base:market/tables")
                            .and_then(|bytes| ffe_core::market::Tables::new(bytes).ok())
                            .and_then(|tables| tables.name(commodity).map(str::to_owned))
                            .unwrap_or_else(|| "cargo".to_owned());
                        pending_log.add(Source::Trade, format!("Scooping {name} into Cargo Bay."));
                    }
                }
                // F1035/F769: the space-dust spawn and lifecycle for this
                // flight frame. `DATA_009018` is the first "Other Options" row
                // ("Space dust, clouds etc"); `DATA_008867` is the altitude
                // F1033 measured above; `DATA_009123` is the time acceleration's
                // shift (F207 copies F208's `DATA_009013`: 0, 3, 7, 10, 12), which
                // keeps the dust about 1.3 real seconds ahead and makes its clouds
                // that much larger. The dust's own stream is seeded from the
                // system code (EXP-020).
                let velocity = state.velocity.map(|value| {
                    (value * ffe_rs::original_flight::UNITS_PER_FLIGHT_UNIT
                        / ffe_rs::original_flight::MM_PER_SECOND) as i64
                });
                // The docking and launch stages run their own state handlers
                // (F1028-F1030), not the flight frame that calls F1035.
                let flight_frame = nav.sequence.is_none();
                nav.tick_dust(
                    elapsed,
                    &ffe_core::dust::Spawn {
                        position: player,
                        velocity,
                        altitude: nav.altitude,
                        detail: prefs.others[0],
                        flight_active: flight_frame,
                        time_running: true,
                        speed: ffe_core::dust::ACCELERATION_SHIFT[acceleration.min(4)],
                    },
                );
                let mass = scene
                    .as_ref()
                    .and_then(|scene| scene.ship_stats(state.ship))
                    .map_or(25, |stats| stats.mass);
                for event in events {
                    match event {
                        ffe_rs::navigation::ShipEvent::Hit {
                            name,
                            damage,
                            beam,
                            code,
                            ..
                        } => {
                            // F953 lets the mission scripts change the damage
                            // (globals 0xc-0xe) before its rolls, which draw
                            // from the shared pair (PAR-17).
                            let damage = ffe_rs::scripts::damage(
                                &mut state,
                                nav,
                                &cache,
                                script_assets.as_ref(),
                                ffe_rs::scripts::PLAYER_ID,
                                0,
                                damage,
                            );
                            state.rng = nav.random;
                            let (outcome, system) = state.take_damage_with_systems(damage, mass);
                            nav.random = state.rng;
                            if let Some(event) = system {
                                pending_log.add(Source::Combat, event.message());
                            }
                            // F953 posts no log entry for a hit: only the
                            // subsystem damage above (0x98c9..0x98cb).
                            let _ = (&name, beam);
                            // F930's shot sample and F953's shield/hull sample
                            // are the player's audible "you are being shot"
                            // cue. A pulse is `laser1`, a beam `laser2`; the
                            // bank is the code's `(code & 0x78) >> 3` index,
                            // not the mount. F953's Destroyed branch leaves the
                            // sound to F942, which the death path plays.
                            sound.play(Cue::Laser {
                                bank: (code & 0x78) >> 3,
                            });
                            match outcome {
                                ffe_core::laser::Damage::Shields => {
                                    sound.play(Cue::ShieldHit);
                                }
                                ffe_core::laser::Damage::Hull => {
                                    sound.play(Cue::HullDamage);
                                }
                                ffe_core::laser::Damage::Destroyed => {}
                            }
                            match outcome {
                                ffe_core::laser::Damage::Shields
                                | ffe_core::laser::Damage::Hull => {}
                                ffe_core::laser::Damage::Destroyed => {
                                    if state.death.is_some() {
                                        // F1104's 81466 guard: further hits on a
                                        // ship already in the death hold do nothing.
                                        continue;
                                    }
                                    let outcome = playership_destroyed(
                                        &mut state,
                                        &mut original,
                                        nav,
                                        scene.as_ref(),
                                        &mut views,
                                        acceleration,
                                    );
                                    match outcome {
                                        Outcome::Escaped(craft) => {
                                            death::play_destroyed_escape_audio(&mut sound);
                                            pending_log.add(
                                                Source::Death,
                                                death::escaped_message(&name, craft),
                                            );
                                        }
                                        Outcome::Destroyed => {
                                            death::play_destroyed_audio(&mut sound);
                                        }
                                    }
                                }
                            }
                        }
                        ffe_rs::navigation::ShipEvent::MissileLaunch {
                            owner,
                            name,
                            code,
                            pylon,
                            target,
                            position,
                            axes,
                            launcher_radius,
                        } => {
                            // F941: resolve the pylon code through the missile
                            // model table and the cache's statistics, then add
                            // the object to the same field the player's missiles
                            // use.
                            let model = ffe_core::missile::model(code).unwrap_or(0);
                            let stats = scene.as_ref().and_then(|scene| scene.ship_stats(model));
                            let missile_radius = ffe_core::objects::ModelInfo::read(
                                model_records,
                                model_stats,
                                model,
                            )
                            .map_or(0, |info| info.radii().1);
                            if let Some(spec) =
                                ffe_rs::missile::MissileField::spec(code, stats, missile_radius)
                            {
                                nav.launch_npc_missile(
                                    spec,
                                    code,
                                    owner,
                                    target,
                                    position,
                                    axes,
                                    pylon,
                                    launcher_radius,
                                );
                                sound.play(Cue::MissileLaunch);
                                // F941: a missile aimed at the player posts
                                // 0x98c4 through F349 (which first drops time
                                // to 1x via F217) and plays the siren (0x1e).
                                let _ = &name;
                                if acceleration != 0 {
                                    acceleration = 0;
                                    if let Some(model) = original.as_mut() {
                                        model.set_time_acceleration(0);
                                    }
                                }
                                pending_log
                                    .add_repeating(Source::Combat, "WARNING: Incoming Missile");
                                sound.play(Cue::Siren);
                            }
                        }
                        ffe_rs::navigation::ShipEvent::Ecm { name, naval } => {
                            // F757's F935: the NPC's burst is the same global
                            // DATA_008835 flag the player's key sets, so F718
                            // destroys the models in DATA_000029 system-wide.
                            let losses = nav.ecm_with(naval, enhancements.ecm_nn500);
                            sound.play(if naval { Cue::NavalEcm } else { Cue::Ecm });
                            // F935 posts no log entry.
                            let _ = (&name, losses);
                        }
                        // The original logs none of these: police turning,
                        // the alert clearing (F783) or a ship jumping out
                        // (F738's hyperspace cloud is the only sign).
                        ffe_rs::navigation::ShipEvent::PoliceHostile { .. }
                        | ffe_rs::navigation::ShipEvent::AlertCleared => {}
                        ffe_rs::navigation::ShipEvent::Escaped { name, hostile } => {
                            if hostile && nav.pursuit.dogfights {
                                // It jumps to the nearest inhabited system.
                                let nearest = ffe_rs::navigation::inhabited_neighbours(
                                    &cache,
                                    nav.current_system_code(),
                                    10.0,
                                )
                                .into_iter()
                                .min_by(|a, b| a.1.total_cmp(&b.1))
                                .and_then(|(code, _)| nav.system_name_for(code).map(str::to_owned));
                                let text = match nearest {
                                    Some(system) => {
                                        format!("{name} retreated to {system}.")
                                    }
                                    None => format!("{name} retreated."),
                                };
                                pending_log.add(Source::Combat, text);
                            }
                        }
                        ffe_rs::navigation::ShipEvent::UnderAttack { name } => {
                            let pirate_intercept = nav.pursuit.dogfights
                                && nav.ships.iter().any(|ship| {
                                    ship.name == name
                                        && ship.role == ffe_core::npc::Role::Pirate
                                        && ship.in_combat
                                });
                            if pirate_intercept && dogfight_alerted {
                                continue;
                            }
                            dogfight_alerted |= pirate_intercept;
                            // F750: JJFFE's combat velocity, then F217 drops
                            // time to 1x. F349 posts 0x98c3 and F1906 plays the
                            // siren (0x1e) with song 14. The source gates that
                            // block on F217's "time was accelerated" return; the
                            // port posts it on every attack (owner report: a
                            // 1x pirate attack had no warning at all). The
                            // console lamp (0x37) is F753's always-on indicator.
                            let sheltered = sheltered_frame(nav);
                            if let Some(model) = original.as_mut() {
                                model.setup_combat_velocity(sheltered);
                            }
                            acceleration = 0;
                            if let Some(model) = original.as_mut() {
                                model.set_time_acceleration(0);
                            }
                            if pirate_intercept {
                                pending_log.add_repeating(
                                    Source::Combat,
                                    format!("Pirate intercept: {name}. Press T to target."),
                                );
                            } else {
                                pending_log
                                    .add_repeating(Source::Combat, "WARNING: Ship is Under Attack");
                            }
                            sound.attack_alert();
                        }
                    }
                }
                let player_velocity = state
                    .velocity
                    .map(|value| value * ffe_rs::original_flight::UNITS_PER_FLIGHT_UNIT);
                let missile_options = ffe_core::missile::TickOptions {
                    ignore_launcher: enhancements.missile_launch,
                    swept: enhancements.missile_swept,
                };
                for event in nav.tick_missiles_at_with(
                    frame.seconds(),
                    player,
                    player_velocity,
                    radius,
                    missile_options,
                ) {
                    match event {
                        ffe_rs::missile::MissileEvent::Hit { name, outcome, .. } => {
                            pending_log.add(
                                Source::Combat,
                                match outcome {
                                    ffe_core::laser::Damage::Shields => {
                                        let left = nav
                                            .ships
                                            .iter()
                                            .find(|ship| ship.name == name)
                                            .map_or(0, |ship| ship.shield_percent());
                                        format!(
                                            "{name}: missile absorbed by shields ({left}% left)."
                                        )
                                    }
                                    ffe_core::laser::Damage::Hull => {
                                        let hull = nav
                                            .ships
                                            .iter()
                                            .find(|ship| ship.name == name)
                                            .map_or(0, |ship| ship.hull_per_mille() / 10);
                                        format!("{name}: missile hit, hull {hull}%.")
                                    }
                                    ffe_core::laser::Damage::Destroyed => {
                                        format!("{name} destroyed by missile.")
                                    }
                                },
                            );
                        }
                        ffe_rs::missile::MissileEvent::HitPlayer { damage, .. } => {
                            // F720/F721/F953 on the player: the same shield ->
                            // hull path as a laser hit, with the missile's
                            // `DATA_006269` damage.
                            let outcome = state.take_damage(damage, mass);
                            match outcome {
                                // F953 logs nothing for a missile hit; the
                                // shield/hull samples are its only report.
                                ffe_core::laser::Damage::Shields => {
                                    sound.play(Cue::ShieldHit);
                                }
                                ffe_core::laser::Damage::Hull => {
                                    sound.play(Cue::HullDamage);
                                }
                                ffe_core::laser::Damage::Destroyed => {
                                    if state.death.is_none() {
                                        let outcome = playership_destroyed(
                                            &mut state,
                                            &mut original,
                                            nav,
                                            scene.as_ref(),
                                            &mut views,
                                            acceleration,
                                        );
                                        match outcome {
                                            Outcome::Escaped(craft) => {
                                                death::play_destroyed_escape_audio(&mut sound);
                                                pending_log.add(
                                                    Source::Death,
                                                    death::escaped_message("A missile", craft),
                                                );
                                            }
                                            Outcome::Destroyed => {
                                                death::play_destroyed_audio(&mut sound);
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        ffe_rs::missile::MissileEvent::HitDecoy { .. } => {}
                        ffe_rs::missile::MissileEvent::Expired { .. } => {}
                    }
                }
            }
        } else if death_control {
            // F1104's external view: the traffic AI is off, but F942's explosion
            // (model 0x9b) and F926's debris still age and draw.
            if let Some(nav) = nav.as_mut() {
                nav.tick_effects(frame.seconds(), frame.tics);
            }
        }
        // A new state (docking, a scenario, a load) ends the original flight model.
        if original.is_some()
            && (state.mode != ffe_rs::flight::Mode::Flight || state.axes.is_none())
        {
            original = None;
            state.axes = None;
        }
        // F1054's JUMP_004340 and F1102: the missile view camera is the
        // `DATA_008877` missile object (its position, axes and model eye). When
        // that missile dies, F1102 clears the view to the front.
        views.missile = nav.as_ref().and_then(|nav| {
            let missile = nav.viewed_missile()?;
            let stats = scene
                .as_ref()
                .and_then(|scene| scene.ship_stats(missile.spec.model));
            let unit = ffe_rs::original_flight::UNITS_PER_FLIGHT_UNIT;
            Some(MissileCamera {
                position: missile.position.map(|value| value as f64 / unit),
                velocity: missile.velocity.map(|value| value / unit),
                axes: missile.axes,
                eye: stats.map_or([0, 0], |stats| stats.eye),
            })
        });
        if state.mode == ffe_rs::flight::Mode::Flight
            && views.mode == ViewMode::Missile
            && views.missile.is_none()
        {
            views.mode = ViewMode::Front;
            message = "Missile view ended.".to_owned();
        }
        screen.select_cabin(
            state.ship,
            scene
                .as_ref()
                .and_then(|scene| scene.ship_stats(state.ship))
                .map(|stats| stats.mass),
        );
        let status_shown = status_page;
        if status_shown {
            status_spin += elapsed;
        }
        // enhancement-7 (fix 3): F312's full medal list.
        screen.mission_fixes = enhancements.mission_fixes;
        screen.status_backdrop = status_shown.then(|| ffe_rs::screen::StatusBackdrop {
            hold: status_hold(&cache, &state, nav.as_ref()),
            cargo_block: matches!(status_section, 0 | 3),
            ship: state.ship,
            tics: (session.total * 65_536.0) as u32,
            spin: (status_spin * 65_536.0) as u32,
            gear: state.gear,
        });
        screen.equipment_status = (status_shown && status_section == 0).then(|| {
            let mut page = equipment_status(&cache, &state, nav.as_ref(), scene.as_ref());
            page.scroll = equipment_scroll;
            page
        });
        screen.profile = if status_shown && status_section == 1 {
            nav.as_ref().map(|nav| nav.profile(&commander.name))
        } else {
            None
        };
        screen.cargo_inventory =
            (status_shown && status_section == 3).then(|| cargo_inventory(&cache, &state));
        screen.crew_roster = (status_shown && status_section == 2)
            .then(|| crew_roster(&cache, &state, nav.as_ref()));
        screen.roster = (status_shown && status_section == 4).then(|| mission_roster(&state));
        screen.contracts = (status_shown && status_section == 5).then(|| {
            let mut rows = mission_contracts(&state);
            if let (Some(nav), Some(assets), Some(messages)) = (
                nav.as_mut(),
                script_assets.as_ref(),
                script_messages.as_ref(),
            ) {
                rows.extend(script_contract_rows(
                    &mut state,
                    nav,
                    &cache,
                    assets,
                    messages,
                    &commander.name,
                ));
            }
            rows
        });
        screen.mining_list = (status_shown && status_section == 6).then(|| mining_rows(&state));
        views.console = ConsoleState {
            acceleration,
            paused,
            speed: (state.speed() * 9.7).round() as i32,
            set_speed: original
                .as_ref()
                .map(|model| model.set_speed_metres().round() as i32),
            labels,
            navigation: nav.as_ref().is_some_and(|nav| nav.view == NavView::Places),
            status_page: engines_page,
            status: status_page.then(|| {
                (
                    status_section,
                    status_sections(&cache, &state, nav.as_ref()),
                )
            }),
        };
        // A status screen opened while docked does not outlast the launch.
        if last_mode == ffe_rs::flight::Mode::Docked && state.mode == ffe_rs::flight::Mode::Flight {
            status_page = false;
        }
        // Launching from the station puts the ship out from it in this system, on the
        // original flight model (which the navigation moves).
        if last_mode == ffe_rs::flight::Mode::Docked
            && state.mode == ffe_rs::flight::Mode::Flight
            && nav.as_ref().is_some_and(|nav| nav.takeoff.is_some())
        {
            // An open-air starport: F994's pad seat, the station's rows as the
            // ship's orientation (F994 copies them), and F1042's zero motion
            // before F1013's climb. The ship is not put out 20 km; it leaves
            // the pad under its own thrust and F1031 releases the bay once the
            // starport's effect region is behind it.
            let player_info =
                ffe_core::objects::ModelInfo::read(model_records, model_stats, state.ship);
            let radius = player_info.map_or(0, |info| info.radii().1 as i32);
            if let Some((at, rows, station, station_info, planet, planet_info)) =
                nav.as_ref().and_then(|nav| {
                    nav.docked.and_then(|index| {
                        let body = &nav.bodies[index];
                        let station_info = ffe_core::objects::ModelInfo::read(
                            model_records,
                            model_stats,
                            body.model,
                        )?;
                        // F994's parent: the starport's own parent, the planet it
                        // stands on (`+0x56`). F603's gravity and F1033's altitude
                        // come from that frame; the starport is the sibling whose
                        // `0x20` region F1031 waits to clear.
                        let planet = body
                            .parent
                            .and_then(|parent| nav.bodies.get(parent))
                            .cloned()
                            .unwrap_or_else(|| body.clone());
                        let planet_info = ffe_core::objects::ModelInfo::read(
                            model_records,
                            model_stats,
                            planet.model,
                        )?;
                        Some((
                            nav.parked_pad_seat(index, i64::from(radius))
                                .or_else(|| nav.takeoff_seat(index, radius))?,
                            body.orientation,
                            body.clone(),
                            station_info,
                            planet,
                            planet_info,
                        ))
                    })
                })
            {
                state.position =
                    at.map(|v| v as f64 / ffe_rs::original_flight::UNITS_PER_FLIGHT_UNIT);
                state.velocity = [0.0; 3];
                state.thrust = 0.0;
                state.axes = Some(rows);
                state.system_flight = true;
                let mut model =
                    source_flight_model(&cache, scene.as_ref(), &state, acceleration, options.dev)?;
                if let Some(info) = player_info {
                    model.begin_takeoff();
                    // F570's frame switches persist while the ship is on the
                    // pad: a three-body world of the planet, the starport and
                    // the ship, as F994 parents the player to the planet.
                    let planet_body = ffe_rs::navigation::landing_body(&planet, &planet_info);
                    let station_body = ffe_rs::navigation::landing_body(&station, &station_info);
                    model.begin_pad_takeoff(
                        &planet_body,
                        planet.position,
                        &station_body,
                        station.position,
                        &info,
                    );
                }
                model.apply(&mut state);
                original = Some(model);
                message = TAKEOFF_HINT.to_owned();
            }
        } else if last_mode == ffe_rs::flight::Mode::Docked
            && state.mode == ffe_rs::flight::Mode::Flight
        {
            let mut model =
                source_flight_model(&cache, scene.as_ref(), &state, acceleration, options.dev)?;
            // F1088 copies the player's docked position (the station) to the ship:
            // the launch starts inside the station, at the open door.
            let at = nav.as_ref().and_then(|nav| {
                nav.docked
                    .and_then(|index| nav.launch_seat(index))
                    .or_else(|| nav.station().map(|(_, at)| at))
            });
            // The ship's co-rotation record is from the last frame the scan ran,
            // which for a docked ship is the docking: left in place the first
            // launch frame turns the ship by all the spin since. It is rebuilt
            // from the first scan frame, as the ship is placed on the rows now.
            station_turn = None;
            if let Some(at) = at {
                model.teleport(at);
                // The seat is the station's current place: the orbital drift
                // the navigator gathered while the ship was docked is spent.
                if let Some(nav) = nav.as_mut() {
                    nav.clear_drift();
                }
                // Out of the slot along the docking axis, else toward the nearest world.
                let port = nav
                    .as_ref()
                    .and_then(|nav| nav.docked.and_then(|index| nav.port(index)));
                // F1088 copies the station's rows to the ship, so it leaves
                // level with the door, not rolled to the system's y axis (the
                // station spins about its docking axis).
                let rows = nav.as_ref().and_then(|nav| {
                    let index = nav.docked?;
                    nav.spun_rows(&cache, index)
                        .or_else(|| nav.bodies.get(index).map(|body| body.orientation))
                });
                if let (Some(_), Some(rows)) = (port, rows) {
                    model.align_to(rows);
                    // The docking stages left the rows through F1520 (0.992 of unit
                    // length); F1088 only zeroes the motion (PAR-10).
                    model.docked_rows();
                } else if let Some(port) = port {
                    model.face(port.point(port.front + 1.0e12));
                } else if let Some(world) = nav.as_ref().and_then(|nav| nav.nearest_world(at)) {
                    model.face(world);
                }
                // F1088 sets `player+0x1b8`, the set speed, to 0xb5d, so the
                // ship flies itself out of the slot (the Thargoid stations'
                // reversed ship takes -0xb5d; the port faces every ship out).
                model.set_set_speed_units(STATION_LAUNCH_SET_SPEED);
                model.apply(&mut state);
                state.system_flight = true;
            }
            // The ship has left: it is no longer docked, so the launch action
            // cannot start the station's launch sequence again.
            if let Some(nav) = nav.as_mut() {
                nav.docked = None;
            }
            original = Some(model);
            message = if prefs.modern {
                "Launched. W/S speed, arrows pitch and yaw, Q/E roll; the map icons list systems."
            } else {
                "Launched. Hold right mouse to steer; Enter/Shift speed, Z/A pitch, comma/period yaw, [ ] roll."
            }
            .to_owned();
        }
        // The scripted traffic capture leaves the pad immediately and spawns
        // F688's traffic at the starport's launch point, so the camera can be
        // placed beside a pirate. The target is held still so the 2 km camera
        // keeps it in frame through the hit and the kill; traffic otherwise
        // closes at PIRATE_SPEED.
        if options.capture_traffic.is_some() && !capture_placed {
            state.mode = ffe_rs::flight::Mode::Flight;
            state.system_flight = true;
            if let Some(nav) = nav.as_mut() {
                let launch = nav.station().map_or([0; 3], |(_, at)| at);
                let forward = ship_axes(&state)[2];
                nav.respawn_traffic(&cache, launch, forward);
                let unit = ffe_rs::original_flight::UNITS_PER_FLIGHT_UNIT;
                let found = nav
                    .ships
                    .iter()
                    .position(|ship| ship.role == ffe_core::npc::Role::Pirate)
                    .or_else(|| (!nav.ships.is_empty()).then_some(0));
                if let Some(index) = found {
                    let target = nav.ships[index].position;
                    let ship = &mut nav.ships[index];
                    ship.state = ffe_core::npc::State::Hold;
                    ship.max_speed = 0.0;
                    ship.velocity = [0.0; 3];
                    let from_mm = [target[0], target[1], target[2] - 2_000_000];
                    let from = from_mm.map(|v| v as f64 / unit);
                    state.position = from;
                    state.velocity = [0.0; 3];
                    state.axes = Some(axes_looking_at(from, target.map(|v| v as f64 / unit)));
                    let id = nav.ships[index].id;
                    nav.lock_ship(id);
                    capture_placed = true;
                    original = None;
                }
            }
        }
        if last_mode != ffe_rs::flight::Mode::Docked && state.mode == ffe_rs::flight::Mode::Docked {
            // Docked (0x2a): F1092's view of the bay behind the cabin. The
            // services board is the console's to open (F4 or its icon); it
            // does not open by itself.
            station_eye = true;
            // F964's leave-flight path clears the current replace-mode message
            // (the autopilot/docking progress line) instead of dating it.
            pending_log.clear(Source::Autopilot);
        }
        last_mode = state.mode;
        // The CD videos (JJFFE F120 with F333/F382/F384's choices). A station
        // screen newly shown chooses its clip list from the shared stream
        // whether or not videos are there, as the original does; with the CD's
        // FMVs the clip plays at (1, 17) until it ends, any key or click, or
        // the screen changes.
        {
            let docked_now = nav.as_ref().is_some_and(|nav| nav.docked.is_some());
            if docked_now && !fmv_was_docked {
                fmv_arrival = true;
            }
            fmv_was_docked = docked_now;
            let board_open =
                (state.mode == ffe_rs::flight::Mode::Docked && !station_eye) || pad_board;
            let shown = board_open.then_some(dock.screen);
            let ended = fmv_player
                .as_mut()
                .is_some_and(|player| fmv_input || !player.advance(real_dt));
            if ended || (fmv_player.is_some() && shown != fmv_screen) {
                fmv_player = None;
                sound.audio_mut().stop_stream();
            }
            if shown != fmv_screen {
                if let Some(nav) = nav.as_mut() {
                    let (allegiance, tech_level) =
                        ffe_rs::navigation::allegiance_and_tech(&cache, nav.current_system_code());
                    let [hull, full] = state.hull;
                    let hull_percent = if full == 0 {
                        100
                    } else {
                        i32::from(hull) * 100 / i32::from(full)
                    };
                    use ffe_core::fmv_select;
                    let list = match shown {
                        Some(StationScreen::Services) if fmv_arrival => {
                            fmv_arrival = false;
                            let arrival = fmv_select::Arrival {
                                allegiance,
                                hull_percent,
                                fine: nav
                                    .legal
                                    .fines
                                    .get(usize::from(allegiance))
                                    .copied()
                                    .unwrap_or(0),
                                tech_level,
                                // `player+0x1a0`/`+0x1a4`: `DATA_008912`
                                // (Federal) and `DATA_008913` (Imperial).
                                points: [nav.career.federal, nav.career.imperial],
                                station_model: nav
                                    .docked
                                    .and_then(|index| nav.bodies.get(index))
                                    .map_or(0, |body| body.model),
                            };
                            fmv_select::services_root(&arrival, &mut nav.random)
                        }
                        Some(StationScreen::Shipyard) => {
                            fmv_select::shipyard(allegiance, hull_percent, &mut nav.random)
                        }
                        Some(StationScreen::Upgrades) => Some(fmv_select::upgrades()),
                        _ => None,
                    };
                    if let (Some(list), Some(library)) = (list, fmv_library.as_ref()) {
                        let name = list.pick(&mut nav.random);
                        // The player routine plays nothing with the "Video"
                        // option (`DATA_009027`) off.
                        match library.load(name) {
                            Ok(video) if prefs.others[9] => {
                                let player = ffe_rs::fmv::Player::new(name, video);
                                if let Some(pcm) = player.sound() {
                                    sound.audio_mut().play_stream(pcm, 63);
                                }
                                fmv_player = Some(player);
                            }
                            Ok(_) => {}
                            Err(error) => eprintln!("CD video {name}: {error}"),
                        }
                    }
                }
            }
            fmv_screen = shown;
        }
        // Lasers (F1040/F931): Space holds the fire input, the current view picks
        // the mount, and F931's refire/heat/energy gates decide whether a shot
        // happens this frame. The beam is F1776's model 0x9c at the gun.
        // DATA_009155 is elapsed time in the original's tics (F1418's
        // accelerated delta), not a 50 Hz frame count: F730's refire word
        // (0x795c) and F930's beam branch are both in those tics.
        let frame_tics = frame.tics;
        let player_stats = scene
            .as_ref()
            .and_then(|scene| scene.ship_stats(state.ship));
        // The Modern model keeps hydrogen for hyperspace and gives the ship its
        // own weapons reserve; Classic keeps F929's shared fuel pool.
        let modern_energy = active_graphics == ffe_rs::modern::Graphics::Modern;
        if active && !death_control && !sim_paused {
            state.combat.tick(frame_tics, 0);
            if let Some(stats) = player_stats {
                let mode = original.as_ref().map_or(0, |model| model.player().mode);
                let thrust = original
                    .as_ref()
                    .map_or(0, |model| state.thrust_sum(model.thrust_words()));
                if let Some(nav) = nav.as_ref() {
                    state.rng = nav.random;
                }
                let (failures, warning) =
                    state.player_events(event_seconds, mode, &stats, thrust, modern_energy);
                if let Some(nav) = nav.as_mut() {
                    nav.random = state.rng;
                }
                for event in failures {
                    pending_log.add(Source::Combat, event.message());
                }
                if warning {
                    pending_log.add(Source::Combat, "WARNING: Internal Fuel Tank Empty.");
                }
            }
        }
        autopilot_events = event_seconds;
        if active && !death_control && !sim_paused && state.mode == ffe_rs::flight::Mode::Flight {
            // F1014: the atmosphere heats the hull by speed below 20 km, in free
            // flight (F1021) and under the autopilot (F1019), as the flight step
            // reported; the same step applied F1014's drag. Over 0xffff it burns
            // up, and crossing 0x8000 posts JJFFE's warning.
            if let Some(speed) = original.as_mut().and_then(OriginalFlight::take_atmosphere) {
                match ffe_rs::damage::atmosphere_heat(
                    state.hull_heat,
                    speed,
                    frame_tics,
                    state.heat_shielded(),
                ) {
                    ffe_rs::damage::Heat::Rose { heat, warn } => {
                        state.hull_heat = heat;
                        if warn {
                            pending_log.add(Source::Combat, ffe_rs::damage::HEAT_WARNING);
                        }
                    }
                    ffe_rs::damage::Heat::Burnt => state.burn_up(),
                }
            }
            // F1033 -> F1034 in free flight: without the Cargo Bay Life Support
            // (bit 17) a tonne of slaves becomes fertiliser and a tonne of live
            // animals animal meat, each frame the step runs.
            if state.loadout.general & LIFE_SUPPORT_BIT == 0
                && nav
                    .as_ref()
                    .is_some_and(|nav| nav.sequence.is_none() && !nav.landed_view())
            {
                ffe_rs::cargo_life::spoil(&mut state.hold);
            }
            // F1033: a star contact heats the hull. Over 0xffff it burns up.
            if let Some(nav) = nav
                .as_ref()
                .filter(|nav| nav.sequence.is_none() && !nav.landed_view())
            {
                let player = ship_position(&original, &state);
                let surface = |body: &ffe_rs::navigation::Body| {
                    (distance(player, body.position) - body.radius as f64) as i64
                };
                let star = nav
                    .bodies
                    .iter()
                    .filter(|body| body.kind == NavKind::Star)
                    .find(|body| (0..=ffe_rs::damage::SCOOP_DISTANCE).contains(&surface(body)))
                    .map(|body| body.model);
                let heat = star.map_or(
                    ffe_rs::damage::Heat::Rose {
                        heat: state.hull_heat,
                        warn: false,
                    },
                    |model| ffe_rs::damage::star_heat(state.hull_heat, model, frame_tics),
                );
                match heat {
                    ffe_rs::damage::Heat::Rose { heat, warn } => {
                        state.hull_heat = heat;
                        if warn {
                            pending_log.add(Source::Combat, ffe_rs::damage::HEAT_WARNING);
                        }
                    }
                    ffe_rs::damage::Heat::Burnt => state.burn_up(),
                }
            }
            // F1033's fuel scoop: a star contact within 30 km at speed, one
            // tonne of hydrogen per about three seconds.
            state.scoop_cooldown = (state.scoop_cooldown - frame.seconds()).max(0.0);
            if state.loadout.fuel_scoop()
                && state.scoop_cooldown == 0.0
                && nav.as_ref().is_some_and(|nav| nav.sequence.is_none())
            {
                let player = ship_position(&original, &state);
                let surface = nav.as_ref().and_then(|nav| {
                    nav.bodies
                        .iter()
                        .filter(|body| body.kind == NavKind::Star)
                        .map(|body| (distance(player, body.position) - body.radius as f64) as i64)
                        .min()
                });
                let speed_word = (state.speed() * ffe_rs::original_flight::UNITS_PER_FLIGHT_UNIT
                    / ffe_rs::original_flight::MM_PER_SECOND)
                    as i32;
                if let Some(distance) = surface {
                    if ffe_rs::damage::scoop_ready(distance, speed_word, true) {
                        let capacity = nav
                            .as_ref()
                            .map_or(0, |nav| nav.cargo_space(&cache, state.ship).max(0) as u32);
                        if let Some(tonnes) = state.scoop_hydrogen(capacity) {
                            state.scoop_cooldown = ffe_rs::damage::SCOOP_COOLDOWN;
                            pending_log.add(
                                Source::Combat,
                                format!("Fuel Scoops Working: {tonnes}t Hydrogen in Hold."),
                            );
                        }
                    }
                }
            }
        }
        // F1536 draws a shot's beam (F1776) on the frame it fired. The port
        // runs several frames to one of the original's, so the beam is held
        // for one original frame's time (1/18 s) or it is never seen.
        beam_time -= elapsed;
        if beam_time <= 0.0 {
            screen.beam = None;
        } else if screen.beam.is_some() {
            // A held beam stays on the gun while the ship moves.
            let stats = scene
                .as_ref()
                .and_then(|scene| scene.ship_stats(state.ship));
            let length = screen.beam.map_or(combat::MISS_LENGTH, |beam| beam.length);
            screen.beam = Some(combat::LaserBeam {
                length,
                ..combat::beam(
                    &state,
                    stats.as_ref(),
                    views.mode,
                    [views.turret.yaw, views.turret.pitch],
                )
            });
        }
        let can_fire = active
            && !paused
            && !pad_board
            && state.mode == ffe_rs::flight::Mode::Flight
            && model_lab.is_none()
            && model_viewer.is_none()
            && nav
                .as_ref()
                .is_none_or(|nav| nav.view == NavView::Closed && nav.sequence.is_none());
        // F236's unlawful-discharge message is the frame's report when the
        // shot is the system's first; keep it over the hit text below.
        let mut legal_message: Option<String> = None;
        let mut contract_kills: Vec<u32> = Vec::new();
        if can_fire && (held_controls.contains(&Key::Space) || (mouse_flight && mouse_down)) {
            if let Some(mount) = combat::mount(views.mode) {
                // F931: a shot that would go off asks the scripts first
                // (global 5 = 0x7cf + the laser's type).
                let code = state.combat.lasers.get(mount).copied().unwrap_or(0);
                let reserve = if modern_energy {
                    state.nrg_level()
                } else {
                    state.combat.energy
                };
                let ready = code != 0
                    && state.combat.refire == 0
                    && state.combat.heat <= 0xf000
                    && reserve != 0;
                let allowed = !ready
                    || match nav.as_mut() {
                        Some(nav) => ffe_rs::scripts::permits(
                            &mut state,
                            nav,
                            &cache,
                            script_assets.as_ref(),
                            ffe_rs::scripts::veto::SHOT_OR_JETTISON,
                            0x7cf + ((i32::from(code) >> 3) & 0xf),
                        ),
                        None => true,
                    };
                let before = state.combat.energy;
                let fired = if allowed {
                    state.combat.fire(mount, frame_tics)
                } else {
                    Err(ffe_core::laser::FireError::Refire)
                };
                match fired {
                    Ok(shot) => {
                        // F930's cost through F929: paid from the pool, or the
                        // pool emptied and refilled from the hold when the Auto
                        // Refueller is fitted; else the engine fails.
                        if modern_energy {
                            // Modern keeps the fuel pool for FTL: undo F929 and
                            // draw the shot from the ship's own reserve instead.
                            state.combat.energy = before;
                            state.spend_nrg(shot.energy);
                        } else if state.charge_shot(before, shot.energy) {
                            pending_log.add(Source::Combat, "WARNING: Internal Fuel Tank Empty.");
                        }
                        if let Some(nav) = nav.as_mut() {
                            if let Some(report) = nav.player_fired(ship_position(&original, &state))
                            {
                                let mut text = report.offence.message;
                                if report.police {
                                    text.push_str(" Police are responding.");
                                }
                                legal_message = Some(text);
                            }
                        }
                        // F930: the code's `(DATA_008836 & 0x78) >> 3` index
                        // selects `laser1` for 0..3 and `laser2` for 4..15 (the
                        // beam codes), not the mount number.
                        sound.play(Cue::Laser {
                            bank: shot.index as u8,
                        });
                        let stats = scene
                            .as_ref()
                            .and_then(|scene| scene.ship_stats(state.ship));
                        let mut beam = combat::beam(
                            &state,
                            stats.as_ref(),
                            views.mode,
                            [views.turret.yaw, views.turret.pitch],
                        );
                        let origin = beam.origin.map(|v| {
                            (v * ffe_rs::original_flight::UNITS_PER_FLIGHT_UNIT).round() as i64
                        });
                        let body_count = nav.as_ref().map_or(0, |nav| nav.bodies.len());
                        let targets: Vec<laser::Target> =
                            nav.as_ref().map_or_else(Vec::new, |nav| {
                                let mut targets: Vec<laser::Target> = nav
                                    .bodies
                                    .iter()
                                    .enumerate()
                                    .filter(|(_, body)| body.radius > 0)
                                    .map(|(index, body)| laser::Target {
                                        index,
                                        centre: body.position,
                                        radius: body.radius,
                                    })
                                    .collect();
                                targets.extend(
                                    nav.ships
                                        .iter()
                                        .enumerate()
                                        .filter(|(_, ship)| ship.visible())
                                        .map(|(index, ship)| ship.target(body_count + index)),
                                );
                                targets
                            });
                        // Modern gimbal: a locked ship inside the cone pulls
                        // the shot onto it (the original's laser is fixed).
                        let aim = if modern_dogfights {
                            let locked = nav
                                .as_ref()
                                .and_then(|nav| nav.locked_ship())
                                .filter(|ship| ship.visible())
                                .map(|ship| ship.position);
                            combat::gimbal_aim(origin, beam.axes[2], locked)
                        } else {
                            beam.axes[2]
                        };
                        // The drawn beam follows the shot.
                        beam.axes[2] = aim;
                        if let Some(hit) = laser::hit(origin, aim, &targets) {
                            beam.length = combat::hit_length(hit.distance);
                            if hit.index < body_count {
                                if let Some(nav) = nav.as_ref() {
                                    if let Some(body) = nav.bodies.get(hit.index) {
                                        if !shot.beam {
                                            pending_log.add(
                                                Source::Combat,
                                                format!(
                                                    "{} hit: {}.",
                                                    body.name,
                                                    match shot.code {
                                                        laser::PULSE_1MW => "1MW pulse laser",
                                                        laser::PULSE_5MW => "5MW pulse laser",
                                                        laser::BEAM_1MW => "1MW beam laser",
                                                        laser::BEAM_4MW => "4MW beam laser",
                                                        laser::BEAM_20MW => "20MW beam laser",
                                                        laser::BEAM_100MW => "100MW beam laser",
                                                        laser::MINING_30MW => "30MW mining laser",
                                                        laser::THARGOID => "Thargoid laser",
                                                        _ => "laser",
                                                    },
                                                ),
                                            );
                                        }
                                        // F953's hull/impact sample for a
                                        // non-ship target.
                                        sound.play(Cue::HullDamage);
                                    }
                                }
                            } else if let Some(nav) = nav.as_mut() {
                                let index = hit.index - body_count;
                                if let Some(ship) = nav.ships.get(index) {
                                    let id = ship.id;
                                    let name = ship.name.clone();
                                    let model = ship.model;
                                    nav.lock_ship(id);
                                    // F953's script signal first (globals
                                    // 0xc-0xe): the scripts may change it.
                                    let damage = ffe_rs::scripts::damage(
                                        &mut state,
                                        nav,
                                        &cache,
                                        script_assets.as_ref(),
                                        id as i32 + ffe_rs::scripts::SHIP_IDS,
                                        0,
                                        shot.damage,
                                    );
                                    let outcome = nav.damage_ship_at(id, damage, Some(hit.point));
                                    if let Some(mut attack) = outcome {
                                        // F942 pays a pirate's bounty (whole credits, so
                                        // times ten into the cash's tenths) only when
                                        // the player has the Radar Mapper (bit 22).
                                        if state.loadout.general & RADAR_MAPPER_BIT == 0 {
                                            attack.bounty = 0;
                                        }
                                        state.credits = state
                                            .credits
                                            .saturating_add(attack.bounty.saturating_mul(10));
                                        let mut text = match attack.damage {
                                            ffe_core::laser::Damage::Shields => format!(
                                                "{name}: shields absorb the hit{}.",
                                                if attack.crime { ". You are wanted" } else { "" }
                                            ),
                                            ffe_core::laser::Damage::Hull => format!(
                                                "{name}: hull damaged.{}",
                                                if attack.crime { " You are wanted." } else { "" }
                                            ),
                                            ffe_core::laser::Damage::Destroyed => {
                                                if attack.bounty > 0 {
                                                    format!(
                                                        "{name} destroyed. Message from Elite Federation: Well done Commander! A bounty of ${}.0 has been paid.",
                                                        attack.bounty
                                                    )
                                                } else if attack.crime {
                                                    format!(
                                                        "{name} destroyed. You are wanted for murder."
                                                    )
                                                } else {
                                                    format!("{name} destroyed.")
                                                }
                                            }
                                        };
                                        if attack.police {
                                            text.push_str(" Police are responding.");
                                        }
                                        pending_log.add(Source::Combat, text);
                                        if attack.rating_changed {
                                            pending_log.add(
                                                Source::Combat,
                                                ffe_core::status::ELITE_MESSAGE,
                                            );
                                        }
                                    }
                                    // F750/F236: the first hit starts the battle
                                    // (siren + song 14 if enabled); F953/F942
                                    // then play the shield, hull or explosion
                                    // sample. F351's bong follows the message
                                    // log entry at the end of the frame.
                                    sound.start_battle();
                                    match outcome.map(|attack| attack.damage) {
                                        Some(ffe_core::laser::Damage::Shields) => {
                                            sound.play(Cue::ShieldHit);
                                        }
                                        Some(ffe_core::laser::Damage::Hull) => {
                                            sound.play(Cue::HullDamage);
                                        }
                                        Some(ffe_core::laser::Damage::Destroyed) => {
                                            sound.play(Cue::ShipExplosion);
                                            // F942: the `boom` for a hull whose
                                            // descriptor mass (`+0x6`) is >= 0xa.
                                            let large = scene
                                                .as_ref()
                                                .and_then(|scene| scene.ship_stats(model))
                                                .is_some_and(|stats| stats.mass >= 0x0a);
                                            if large {
                                                sound.play(Cue::LargeExplosion);
                                            }
                                        }
                                        None => {}
                                    }
                                    if let Some(contract) =
                                        outcome.and_then(|attack| attack.contract)
                                    {
                                        contract_kills.push(contract);
                                    }
                                    // F770: the last hostile's death ends the
                                    // battle and stops the song.
                                    if outcome.is_some_and(|attack| attack.destroyed)
                                        && !nav.ships.iter().any(|ship| {
                                            ship.alive() && ship.role == ffe_core::npc::Role::Pirate
                                        })
                                    {
                                        sound.end_battle();
                                    }
                                }
                            }
                        }
                        screen.beam = Some(beam);
                        beam_time = BEAM_HOLD_SECONDS;
                    }
                    Err(laser::FireError::Overheated) => {
                        pending_log.add(Source::Combat, "Lasers overheated.");
                    }
                    Err(laser::FireError::NoEnergy) => {
                        pending_log.add(Source::Combat, "No energy for the lasers.");
                    }
                    Err(laser::FireError::NoLaser | laser::FireError::Refire) => {}
                }
            }
        }
        if let Some(text) = legal_message {
            // F236's unlawful-discharge report is the frame's final F271 line.
            pending_log.add(Source::Legal, text);
        }
        screen.lasers = state.combat.lasers;
        screen.energy = state.combat.energy;
        screen.heat = state.combat.heat;
        screen.fuel_gauge = state.fuel_gauge();
        screen.nrg_gauge = state.nrg_gauge();
        screen.drive = state.combat.drive;
        screen.fixed_laser = enhancements.laser_sight;
        screen.velocity_markers = enhancements.velocity_markers;
        // The scripted traffic capture fires on frame 10 (shield hit) and frame
        // 20 (kill) through the same F953/F942 words a player shot uses.
        if options.capture_traffic.is_some() && (frames == 10 || frames == 20) {
            if let Some(nav) = nav.as_mut() {
                if let Some(id) = nav.ship_lock {
                    let damage = if frames == 10 { 50 } else { 1000 };
                    nav.damage_ship(id, damage);
                }
            }
        }
        if let Some(nav) = nav.as_ref() {
            screen.system = nav.system_name().to_owned();
            // DATA_008892: the cabins the active passenger contracts fill.
            state.loadout.occupied_cabins =
                u16::try_from(state.missions.passengers_aboard()).unwrap_or(u16::MAX);
            screen.station = nav
                .station()
                .map_or_else(String::new, |(n, _)| n.to_owned());
        }
        // F1535: the lighting star's class picks the shade table every model
        // copies.
        if let Some(viewer) = scene.as_mut() {
            let class = nav
                .as_ref()
                .and_then(|nav| nav.bodies.iter().find(|b| b.kind == NavKind::Star))
                .map(|star| star.class);
            viewer.set_star_class(class);
        }
        // The local star lights ships, stations and the lift scene in a system.
        screen.sun = nav
            .as_ref()
            .and_then(|nav| ffe_rs::screen::sun_toward(&nav.bodies, state.position));
        let landed_view = nav.as_ref().is_some_and(|nav| nav.landed.is_some());
        screen.discs = nav.as_ref().map_or_else(Vec::new, |nav| {
            // The approach draws the base sphere (inner); a settled ship draws the
            // outer radius the landing contact uses, so it sits on the ground.
            ffe_rs::screen::Disc::all(&nav.bodies, landed_view)
        });
        if active_graphics == ffe_rs::modern::Graphics::Modern {
            debug.preview_port(nav.as_ref(), &state, &mut screen);
        } else {
            screen.port_preview = None;
        }
        // The system's stations are listed for every view: the launch draws them
        // from inside the station before the ship is in flight.
        screen.stations = match nav.as_ref() {
            Some(nav) => {
                let tics = ffe_core::model_animation::START_TICS.wrapping_add(
                    (nav.clock * ffe_rs::original_flight::TICS_PER_SECOND) as u64 as u32,
                );
                ffe_rs::screen::SystemStation::all(nav, tics)
            }
            None => Vec::new(),
        };
        // `enhancement-25`: the settlements on a populated planet near the player.
        screen.city_models = city_models.clone();
        screen.eiffel_port = nav.as_ref().and_then(|nav| nav.eiffel_port());
        screen.port_site = nav
            .as_ref()
            .filter(|_| enhancements.living_planets)
            .and_then(|nav| {
                let character = nav.character();
                Some(ffe_rs::screen::PortSite {
                    allegiance: ffe_rs::navigation::allegiance_and_tech(
                        &cache,
                        nav.current_system_code(),
                    )
                    .0,
                    band: nav.population_band(),
                    character,
                    tier: character.tier(),
                    climate: nav.ground_climate(state.position)?,
                })
            });
        screen.scenery =
            if enhancements.living_planets && presenter.gpu_available() && state.system_flight {
                match nav.as_mut() {
                    Some(nav) => {
                        nav.set_raised_decks(
                            prefs.display.graphics == ffe_rs::modern::Graphics::Modern,
                        );
                        nav.scenery(
                            &cache,
                            scene.as_ref(),
                            state.position,
                            screen.surface_detail,
                        )
                    }
                    None => Vec::new(),
                }
            } else {
                Vec::new()
            };
        // F688's NPC ships: model, position and axes in flight space; a dead ship
        // keeps only F1536's flash marker (F942's particles are not ported).
        let mut parked_ships = Vec::new();
        let mut npc_ship_skins = Vec::new();
        screen.ships = match nav.as_ref() {
            Some(nav) => {
                let unit = ffe_rs::original_flight::UNITS_PER_FLIGHT_UNIT;
                let (allegiance, _) =
                    ffe_rs::navigation::allegiance_and_tech(&cache, nav.current_system_code());
                nav.ships
                    .iter()
                    .filter_map(|ship| {
                        let (position, axes) = if ship.visible() || !ship.alive() {
                            (ship.position, ship.axes())
                        } else {
                            nav.parked_surface_npc(ship)?
                        };
                        parked_ships.push(!ship.visible() && ship.alive());
                        let seed = ship
                            .life
                            .as_ref()
                            .map_or(ship.id ^ (ship.seed as u32).rotate_left(16), |life| {
                                (life.identity ^ (life.identity >> 32)) as u32
                            });
                        npc_ship_skins
                            .push(ffe_rs::ffed3d::ShipSkin::npc(ship.role, seed, allegiance));
                        Some(ffe_rs::screen::SystemShip {
                            model: ship.model,
                            centre: position.map(|v| v as f64 / unit),
                            axes,
                            flash: ship.flash > 0.0,
                            dead: !ship.alive(),
                        })
                    })
                    .collect()
            }
            None => Vec::new(),
        };
        screen.set_parked_ship_gear(&parked_ships);
        screen.npc_ship_skins = npc_ship_skins;
        // F1776 for the NPC ships whose guns fired (hit or miss, F931 sets the flag
        // either way): model 0x9c at the gun for the frame or so the shot is kept.
        screen.ship_beams = match nav.as_ref() {
            Some(nav) => {
                let unit = ffe_rs::original_flight::UNITS_PER_FLIGHT_UNIT;
                nav.ships
                    .iter()
                    .filter(|ship| ship.visible())
                    .filter_map(|ship| {
                        let shot = ship.shot?;
                        Some(ffe_rs::screen::ShipBeam {
                            model: ship.model,
                            centre: ship.position.map(|v| v as f64 / unit),
                            axes: ship.axes(),
                            code: shot.code,
                            length: shot.length,
                        })
                    })
                    .collect()
            }
            None => Vec::new(),
        };
        // F939/F942/F926: the system's hit particles, explosions and debris.
        screen.effects = match nav.as_ref() {
            Some(nav) => {
                let unit = ffe_rs::original_flight::UNITS_PER_FLIGHT_UNIT;
                let mut effects: Vec<ffe_rs::screen::SystemEffect> = nav
                    .effects
                    .iter()
                    .map(|effect| {
                        ffe_rs::screen::SystemEffect::from_effect(scene.as_ref(), effect, unit)
                    })
                    .collect();
                // F243: the deployed mining machines of this system (model
                // 0x6e/0x6f), standing on their planets.
                for machine in &state.mining {
                    if let Some(at) = nav.machine_position(machine) {
                        let axes = nav
                            .bodies
                            .iter()
                            .find(|body| body.name == machine.planet)
                            .map_or(
                                [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
                                |body| body.orientation,
                            );
                        effects.push(ffe_rs::screen::SystemEffect {
                            model: machine.model(),
                            centre: at.map(|v| v as f64 / unit),
                            axes,
                            timer: 0,
                            size: 0,
                            exit: false,
                            scale: None,
                        });
                    }
                }
                // F1054's chaff object (model 0xa4) is an ordinary object in
                // the source's list; the port draws it through the effect path.
                effects.extend(nav.decoys.iter().map(|decoy| ffe_rs::screen::SystemEffect {
                    model: ffe_core::missile::DECOY_MODEL,
                    centre: decoy.position.map(|v| v as f64 / unit),
                    axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
                    timer: 0,
                    size: 0,
                    exit: false,
                    scale: None,
                }));
                // F1035's space dust (model 0x6d): static objects the ship
                // flies past, turned by F1675's YZT matrix.
                if let Some(sine) = dust_sine.as_ref() {
                    effects.extend(nav.dust.particles().iter().filter(|p| !p.hidden).map(
                        |particle| {
                            let rows = particle.orientation(sine);
                            ffe_rs::screen::SystemEffect {
                                model: particle.model,
                                centre: particle.position.map(|v| v as f64 / unit),
                                axes: std::array::from_fn(|r| {
                                    std::array::from_fn(|c| {
                                        f64::from(rows[3 * r + c]) / 2_147_483_648.0
                                    })
                                }),
                                timer: 0,
                                size: 0,
                                // F1035's distance word `+0x7e` (-7..-4) is a
                                // shift on the model's own scale.
                                exit: false,
                                scale: scene
                                    .as_ref()
                                    .and_then(|scene| scene.find(particle.model))
                                    .map(|model| {
                                        (model.scale as i32 + particle.distance_bias).max(0) as u32
                                    }),
                            }
                        },
                    ));
                }
                effects
            }
            None => Vec::new(),
        };
        // F941's missile objects: the same renderer draws models 4..13. The
        // frame reads the live objects' `PhysObj` records (`missile_object_records`)
        // rather than the missile list, so the draw path and the object table
        // cannot disagree about a model, slot or position.
        screen.missiles = match nav.as_ref() {
            Some(nav) => {
                let unit = ffe_rs::original_flight::UNITS_PER_FLIGHT_UNIT;
                nav.missile_object_records()
                    .into_iter()
                    .map(|(_, record)| ffe_rs::screen::SystemMissile {
                        model: record.model,
                        centre: record.position.map(|v| v as f64 / unit),
                        axes: record.axes(),
                    })
                    .collect()
            }
            None => Vec::new(),
        };
        // F1111's cursor: DATA_007246's navigation box and DATA_007247's combat
        // circle, both while DATA_007252's blink is on. The armed flags are the
        // auto-targetter state, not the lock itself.
        screen.missile_lock = targeter.combat;
        screen.targeter = targeter
            .navigation
            .then_some(ffe_rs::targeter::Cursor::Navigation);
        screen.missile_blink = nav.as_ref().is_some_and(|nav| {
            ((nav.clock * ffe_rs::original_flight::TICS_PER_SECOND / 49_710.0) as u64) & 1 == 0
        });
        // enhancement-10: the NPC targeting button is enabled only in flight.
        // Leaving flight, opening a page or changing the view the list was
        // opened in closes it and drops the ship selected through it. With the
        // enhancement off, or while the list is closed, this is a no-op.
        let npc_flight = state.mode == ffe_rs::flight::Mode::Flight
            && !status_page
            && !prefs.open
            && nav.as_ref().is_some_and(|nav| nav.view == NavView::Closed)
            && galaxy.is_none()
            && enhanced_map.is_none()
            && system_map.is_none();
        // The button is part of the dashboard, so it also shows over the navigation computer's
        // places list (a click there closes that list and opens ours).
        let npc_button_shown = state.mode == ffe_rs::flight::Mode::Flight
            && !status_page
            && !prefs.open
            && nav
                .as_ref()
                .is_some_and(|nav| matches!(nav.view, NavView::Closed | NavView::Places))
            && galaxy.is_none()
            && enhanced_map.is_none()
            && system_map.is_none();
        let npc_view_still = npc_flight && combat_labels_view == Some(views.mode);
        if let Some(nav) = nav.as_mut() {
            if ffe_rs::enhancements::targeting_computer::close_on_leave(
                enhancements.npc_labels,
                combat_labels_open,
                npc_view_still,
                combat_labels_selection,
                &mut nav.ship_lock,
                &mut nav.missile_lock,
            ) {
                combat_labels_open = false;
                combat_labels_view = None;
                combat_labels_selection = None;
            }
        } else if enhancements.npc_labels && combat_labels_open && !npc_view_still {
            combat_labels_open = false;
            combat_labels_view = None;
            combat_labels_selection = None;
        }
        screen.npc_button = ffe_rs::enhancements::targeting_computer::npc_button_visible(
            enhancements.npc_labels,
            npc_button_shown,
        );
        screen.npc_list_open = ffe_rs::enhancements::targeting_computer::npc_list_visible(
            enhancements.npc_labels,
            combat_labels_open,
            npc_view_still,
        );
        screen.npc_list_selected = combat_labels_selection;
        // The labels toggle's object names (the original's F1108 reads the object's
        // +0x124 string): every body of the system, at its camera position.
        screen.labels.clear();
        screen.combat_labels.clear();
        if screen.npc_list_open {
            if let Some(nav) = nav.as_ref() {
                let unit = ffe_rs::original_flight::UNITS_PER_FLIGHT_UNIT;
                let player = ship_position(&original, &state);
                let names = cache
                    .asset("base:text/names")
                    .and_then(|bytes| ffe_core::names::Names::new(bytes).ok());
                screen.combat_labels = ffe_rs::enhancements::targeting_computer::npc_labels(
                    &nav.ships,
                    player,
                    unit,
                    names.as_ref(),
                );
            }
        } else if labels {
            if let Some(nav) = nav.as_ref() {
                let unit = ffe_rs::original_flight::UNITS_PER_FLIGHT_UNIT;
                screen
                    .labels
                    .extend(nav.bodies.iter().map(|body| ffe_rs::screen::BodyLabel {
                        name: body.name.clone(),
                        centre: body.position.map(|v| v as f64 / unit),
                    }));
                screen
                    .labels
                    .extend(nav.ships.iter().filter(|ship| ship.visible()).map(|ship| {
                        // F1108 prints the ship's `+0x124`: F703's registration.
                        ffe_rs::screen::BodyLabel {
                            name: if ship.registration.is_empty() {
                                ship.name.clone()
                            } else {
                                ship.registration.clone()
                            },
                            centre: ship.position.map(|v| v as f64 / unit),
                        }
                    }));
            }
        }
        // F11's combat computer view (6): F1099/F1109's readouts and F1054's
        // camera words, each frame the view is up.
        screen.combat_readouts.clear();
        if views.mode == ViewMode::Combat {
            let unit = ffe_rs::original_flight::UNITS_PER_FLIGHT_UNIT;
            let player = ship_position(&original, &state);
            if let Some(nav) = nav.as_ref() {
                screen.combat_readouts.extend(
                    nav.ships
                        .iter()
                        .filter_map(|ship| ffe_rs::combat_computer::readout(ship, player, unit)),
                );
            }
            let nearest = screen.combat_readouts.iter().map(|r| r.range).min();
            let yaw_rate = original
                .as_ref()
                .map_or(0, |model| model.player().motion.rate[2]);
            views.combat.step(nearest, yaw_rate);
        }
        // F1046/F1042/F1043's F1910 each flight frame: sample 0x10 follows the
        // largest thrust word less 0x221, quiet (1) without thrust.
        if !enhancements.ambient_sounds
            && !sim_paused
            && state.mode == ffe_rs::flight::Mode::Flight
            && state.death.is_none()
        {
            if let Some(model) = original.as_ref() {
                let raw = thrust_raw(model);
                sound.engine_noise(if raw >= 0 { raw } else { 1 });
            }
            // F1014 (atmospheric flight, contact flag bit 0, at or below
            // 0x1312d00 mm): with "Sound effects on" and "Wind noise" set and
            // the parent's `+0xe0` word under 0x116 it plays sample 0x0e every
            // call; F1908 leaves a playing wind voice alone.
            if let (Some(model), Some(nav)) = (original.as_ref(), nav.as_ref()) {
                let in_air =
                    model.player().contact_flags & 1 != 0 && nav.altitude <= ATMOSPHERE_ALTITUDE;
                let parent = nav.frame().and_then(|index| {
                    let body = nav.bodies.get(index)?;
                    if body.kind == ffe_rs::navigation::Kind::Starport {
                        body.parent.and_then(|parent| nav.bodies.get(parent))
                    } else {
                        Some(body)
                    }
                });
                if in_air && parent.is_some_and(|body| body.temperature < WIND_TEMPERATURE) {
                    sound.play(Cue::Wind);
                }
            }
        }
        // The lift scenes of the docking and launching stages (the front view).
        screen.lift = None;
        // Draw the inside view until the launch completes (LaunchDone), not
        // only while the current lift stage has objects: F1088 keeps the ship in
        // the station while the outer door opens.
        let launching_scene = (nav
            .as_ref()
            .is_some_and(|nav| nav.sequence.is_some_and(|s| s.launching))
            || station_eye)
            && state.mode == ffe_rs::flight::Mode::Docked;
        screen.station_view = launching_scene;
        // enhancement-27: in Modern a docking and a launch are each one scene between
        // the lift and open space.
        screen.station_interiors = enhancements.station_interiors;
        let modern_world = (prefs.display.graphics == ffe_rs::modern::Graphics::Modern
            || capture_modern.is_some())
            && presenter.gpu_available();
        let passage = nav
            .as_ref()
            .filter(|_| enhancements.station_interiors && modern_world)
            .and_then(|nav| {
                ffe_rs::enhancements::station_interiors::exit::passage(
                    nav,
                    &mut left_station,
                    state.mode == ffe_rs::flight::Mode::Flight,
                    ship_position(&original, &state),
                )
            });
        screen.station_tunnel =
            passage
                .zip(nav.as_ref())
                .map(|(passage, nav)| ffe_rs::screen::StationTunnel {
                    centre: nav.bodies[passage.station]
                        .position
                        .map(|v| v as f64 / ffe_rs::original_flight::UNITS_PER_FLIGHT_UNIT),
                    shut: passage.shut,
                    arriving: passage.arriving,
                });
        // The aligning time after a docking's touch: the original shows the ship held at
        // the entrance; here it has just come through the tunnel's outer door.
        screen.station_align = None;
        let aligning =
            passage
                .filter(|p| p.arriving)
                .zip(nav.as_ref())
                .and_then(|(passage, nav)| {
                    let stages = nav.sequence?.stages;
                    (stages.state == ffe_core::traffic::state::ALIGN).then_some((
                        passage.station,
                        nav,
                        stages.timeout,
                    ))
                });
        match aligning {
            Some((station, nav, timeout)) => {
                use ffe_rs::enhancements::station_interiors::exit::{Align, Touch};
                let touch = *docking_touch.get_or_insert_with(|| {
                    let ship = ship_position(&original, &state);
                    let body = &nav.bodies[station];
                    Touch::read(
                        ship_axes(&state),
                        nav.spun_rows(&cache, station).unwrap_or(body.orientation),
                        std::array::from_fn(|k| (ship[k] - body.position[k]) as f64),
                    )
                });
                screen.station_align = Some(Align {
                    touch,
                    done: 1.0 - f64::from(timeout) / f64::from(ffe_core::traffic::TOUCH_TIMEOUT),
                });
            }
            None => docking_touch = None,
        }
        // The original leaves the lift behind while a launch's outer door opens, and has
        // no lift yet while a docking aligns: hold the tunnel round the cockpit.
        let held = nav
            .as_ref()
            .filter(|_| passage.is_some())
            .and_then(|nav| nav.sequence)
            .and_then(|sequence| {
                use ffe_core::traffic::state;
                if let Some(align) = screen.station_align {
                    let mut objects = ffe_core::lift::objects(
                        state::OPEN_DOOR,
                        ffe_core::traffic::STAGE_TIMEOUT,
                    )?;
                    objects.first_mut()?.depth = align.depth();
                    return Some((objects, false));
                }
                (sequence.stages.state == state::LAUNCHING_STATION)
                    .then(|| ffe_core::lift::objects(state::LAUNCH_OUT, 0))
                    .flatten()
                    .map(|objects| (objects, true))
            });
        let docked_bay = station_eye
            .then(|| ffe_core::lift::objects(ffe_core::traffic::state::DOCKED, 0))
            .flatten()
            .map(|objects| (objects, false));
        if let Some((objects, launching)) = nav
            .as_ref()
            .and_then(|nav| nav.lift_scene())
            .or(held)
            .or(docked_bay)
        {
            views.mode = ViewMode::Front;
            let _ = launching;
            let station = nav.as_ref().and_then(|nav| {
                nav.sequence
                    .map(|s| s.station)
                    .or(nav.docked)
                    .map(|i| &nav.bodies[i])
            });
            // enhancement-27: a Thargoid station keeps its own look.
            screen.station_interiors = enhancements.station_interiors
                && !station.is_some_and(|body| matches!(body.model, 0x45 | 0x4f));
            let sees_entrance = prefs.display.graphics == ffe_rs::modern::Graphics::Modern
                && station.is_some_and(|body| body.kind == NavKind::Station)
                && nav
                    .as_ref()
                    .and_then(|nav| nav.sequence)
                    .and_then(|sequence| sequence.stages.drawn)
                    .is_some_and(|(stage, _)| {
                        use ffe_core::traffic::state::*;
                        matches!(stage, OPEN_DOOR | INTO_LIFT | LAUNCH_OPEN | LAUNCH_OUT)
                    });
            screen.lift = Some(ffe_rs::screen::LiftView {
                objects,
                seed: station.map_or(0, |body| body.seed),
                starport: station.is_some_and(|body| body.kind == NavKind::Starport),
                // Classic retains F1070's lift-only view. Modern draws the
                // station behind the cage while the entrance is in sight.
                world: sees_entrance || passage.is_some(),
                tics: ffe_core::model_animation::START_TICS.wrapping_add(
                    (nav.as_ref().map_or(0.0, |nav| nav.clock) * 49_700.0) as u64 as u32,
                ),
            });
            // The station screens' adverts and news, read without changing the game.
            let tuned = screen.station_channel.take();
            let index = nav
                .as_ref()
                .filter(|_| screen.station_interiors)
                .and_then(|nav| nav.sequence.map(|s| s.station).or(nav.docked));
            screen.station_channel = index.zip(nav.as_mut()).and_then(|(index, nav)| {
                let wallet = [i64::from(state.ship), i64::from(state.credits)];
                if let Some(tuned) = tuned.filter(|tuned| tuned.is_current(nav, index, wallet)) {
                    return Some(tuned);
                }
                use ffe_rs::enhancements::station_interiors::{Channel, News};
                let news = match (script_assets.as_ref(), script_messages.as_ref()) {
                    (Some(assets), Some(messages)) => ffe_rs::scripts::headlines(
                        &state,
                        nav,
                        &cache,
                        index,
                        assets,
                        messages,
                        &commander.name,
                    )
                    .iter()
                    .map(|(journal, headline, body)| News::new(journal, headline, body))
                    .collect(),
                    _ => Vec::new(),
                };
                Channel::tune(nav, &cache, index, wallet, scene.as_ref(), news)
            });
        }
        screen.galaxy = None;
        screen.map_vectors = None;
        screen.enhanced_galaxy = None;
        screen.system_map = None;
        screen.map_console = map_console;
        if let (Some(sm), Some(nav)) = (system_map.as_ref(), nav.as_ref()) {
            let range = sm
                .selected
                .and_then(|i| sm.bodies.get(i))
                .filter(|_| sm.home)
                .map(|body| {
                    ffe_rs::navigation::range_label(ship_position(&original, &state), body.position)
                });
            let models = |model: u32| {
                scene
                    .as_ref()
                    .and_then(|viewer| viewer.object_descriptor(model))
            };
            screen.system_map = Some(ffe_rs::screen::SystemMapScene {
                frame: sm.frame_with(&nav.date_at(sm.clock), range, &models),
                date: nav.date_text(),
            });
            system_map_view = Some(sm.view());
        }
        if let (Some(map), Some(tables), Some(viewer), Some(nav)) = (
            galaxy.as_mut(),
            sector_tables.as_ref(),
            scene.as_ref(),
            nav.as_ref(),
        ) {
            map.update_selection(tables);
            // Modern draws the map's own geometry; its text pages stay the frame's.
            let geometry = if prefs.display.graphics == ffe_rs::modern::Graphics::Modern
                && map_page.is_none()
            {
                map.render_vectors(viewer, tables)
                    .map(|vectors| (Vec::new(), Some(vectors)))
            } else {
                map.render(viewer, tables).map(|shapes| (shapes, None))
            };
            match geometry {
                Ok((shapes, vectors)) => {
                    screen.map_vectors = vectors;
                    let report = map.selected.as_ref().and_then(|selected| {
                        nav.report_for(ffe_core::sector::distance(map.home, selected.position))
                    });
                    screen.galaxy = Some(ffe_rs::screen::MapScene {
                        shapes,
                        sector: map.sector_text(),
                        fuel: map.fuel_text(report.as_ref()),
                        date: nav.date_text(),
                        page: map_page.clone(),
                        info: map
                            .describe(viewer, system_details.as_ref())
                            .unwrap_or_default(),
                    });
                }
                Err(error) => message = format!("Map error: {error}"),
            }
        }
        if let (Some(map), Some(tables), Some(viewer), Some(nav)) = (
            enhanced_map.as_mut(),
            sector_tables.as_ref(),
            scene.as_ref(),
            nav.as_ref(),
        ) {
            let mouse = inp
                .get_unscaled_mouse_pos(MouseMode::Pass)
                .and_then(|(x, y)| display::logical_point(&prefs.display, x, y, inp.get_size()));
            let context = ffe_rs::enhancements::galaxy_map::SceneContext {
                sectors: tables,
                systems: system_details.as_ref(),
                port_cache: (prefs.display.graphics == ffe_rs::modern::Graphics::Modern
                    && map_page.is_none())
                .then_some(&cache),
                name_of: &|code| {
                    viewer
                        .system_name(code)
                        .map(|name| name.iter().map(|b| char::from(*b)).collect())
                },
                string_of: &|selector| viewer.system_string(selector),
                report_for: &|distance| nav.report_for(distance),
                check_route: &|route| nav.check_route(route),
                drive_fuel: nav.drive.map_or(0, |drive| drive.fuel),
                leg_fuel: &|distance| nav.leg_fuel(distance),
                commodity_name: &|index| nav.market_tables()?.name(index).map(str::to_owned),
                date: nav.date_text(),
                mouse,
            };
            let mut scene_page = ffe_rs::enhancements::galaxy_map::scene(map, &context);
            scene_page.page = map_page.clone();
            // enhancement-17: every active contract's destination on the map.
            if enhancements.mission_tracker {
                let mut seen = std::collections::HashSet::new();
                let marks: Vec<([i32; 3], String)> =
                    ffe_rs::enhancements::mission_tracker::targets(&state.missions)
                        .iter()
                        .filter(|target| seen.insert(target.system))
                        .filter_map(|target| {
                            let position = ffe_rs::enhancements::mission_tracker::system_position(
                                tables,
                                target.system,
                            )?;
                            let name = (context.name_of)(target.system).unwrap_or_default();
                            Some((position, format!("Mission: {name}")))
                        })
                        .collect();
                scene_page.missions = ffe_rs::enhancements::galaxy_map::mission_marks(map, &marks);
            }
            screen.enhanced_galaxy = Some(scene_page);
        }
        screen.dock = None;
        screen.issue = None;
        screen.ship_view = None;
        screen.market = None;
        // F301/F302: settle contracts due at this system and mark overdue
        // ones. The original checks `DATA_008885` (the current system) each
        // event tick, not the docking state, so this runs in flight too. The
        // reward is whole credits and `DATA_008888` is in tenths, so it is
        // multiplied by ten (see `docs/notes/missions.md`).
        if let Some(nav) = nav.as_mut() {
            let day = nav.day();
            let code = nav.current_system_code();
            // F243's event 0x10: each deployed machine digs a tonne a day.
            for machine in &mut state.mining {
                machine.dig(day);
            }
            // F59/F296: every seventh day of `DATA_008807` the crew's wages come out
            // of the cash; what the cash cannot cover is owed.
            if let Some(crew) = state.crew.as_mut() {
                let today = ffe_core::bulletin::ABSOLUTE_EPOCH + day;
                let mut cash = i64::from(state.credits);
                if crew.weekly(today, &mut cash) > 0 {
                    state.credits = u32::try_from(cash.max(0)).unwrap_or(u32::MAX);
                }
            }
            // F291: an assassination's target is in its system once per visit.
            // F467: it leaves the briefed starport on the briefed day.
            let targets = state.missions.targets_due(code, day);
            for name in nav.place_briefed_targets(&cache, &targets) {
                pending_log.add(
                    Source::Mission,
                    format!("Your contract's target, the {name}, is leaving port."),
                );
            }
            // F703: every ship carries its registration (`+0x124`); a contract's target
            // carries the one its briefing named (F470's F791 kind 0x12 of the seed).
            name_ships(nav, &cache, &state.missions);
            // A photograph or bombing job's base, once per visit.
            let bases: Vec<(u32, String)> = state
                .missions
                .bases_in(code)
                .into_iter()
                .filter_map(|(id, _)| {
                    let mission = state.missions.missions.iter().find(|m| m.id == id)?;
                    Some((id, mission.cargo.clone()))
                })
                .collect();
            for name in nav.place_strike_bases(&cache, &bases) {
                pending_log.add(
                    Source::Mission,
                    format!("Military target located: the {name}."),
                );
            }
            let mut outcomes = state.missions.tick(day, code);
            for contract in contract_kills.drain(..) {
                let bombing = state
                    .missions
                    .missions
                    .iter()
                    .any(|mission| mission.id == contract && mission.strike() == Some(0x9856));
                if bombing {
                    if let Some(text) = state.missions.strike_done(contract, day) {
                        pending_log.add(Source::Mission, text);
                    }
                } else if let Ok(text) = state.missions.target_destroyed(contract, day) {
                    pending_log.add(Source::Mission, text);
                }
            }
            // F300 pays a target killed in this same system at once.
            outcomes.extend(state.missions.removal_pass(day, code));
            for outcome in outcomes {
                // F300's civilian removal moves the Elite score, clamped to
                // 0..=0xfffffff.
                if outcome.elite != 0 {
                    let elite = i64::from(nav.career.elite) + i64::from(outcome.elite);
                    nav.career.elite = elite.clamp(0, 0x0fff_ffff) as u32;
                }
                if outcome.reward > 0 {
                    state.credits = state
                        .credits
                        .saturating_add(outcome.reward.saturating_mul(10));
                }
                pending_log.add(Source::Mission, outcome.journal.text.clone());
                message = outcome.journal.text.clone();
                // F303's military branch: F307's medal (once per bit) and then
                // F306's two points, whose page shows only when the rank word
                // changes (F304 Federal, F305 Imperial).
                let mut military_page = false;
                if let Some(award) = outcome.military {
                    let mut notices = Vec::new();
                    if let Some(medal) = award.medal.map(usize::from) {
                        if nav.career.award_medal(medal) {
                            if let Some(name) = ffe_core::status::medal(medal) {
                                notices.push((
                                    ffe_core::missions::PageKind::Medal,
                                    ffe_core::status::medal_message(name),
                                ));
                            }
                        }
                    }
                    let change = if award.imperial {
                        nav.career.award_imperial(award.points)
                    } else {
                        nav.career.award_federal(award.points)
                    };
                    if let Some(change) = change {
                        let rank = if award.imperial {
                            nav.career.imperial_title()
                        } else {
                            nav.career.federal_rank()
                        };
                        notices.push((
                            ffe_core::missions::PageKind::Rank,
                            if change.promoted() {
                                ffe_core::status::promotion_message(rank)
                            } else {
                                ffe_core::status::demotion_message(rank)
                            },
                        ));
                    }
                    let points = if award.imperial {
                        nav.career.imperial
                    } else {
                        nav.career.federal
                    };
                    state.missions.military_points = points;
                    for (kind, text) in notices {
                        pending_log.add(Source::Mission, text.clone());
                        state.missions.military_notice(day, kind, text, points);
                        military_page = true;
                    }
                }
                // F306's rank page carries song 7 and F307's medal page song
                // 10. A failed or expired military contract is F302's 0x9c37
                // and only rings F349's bell, so the page decides.
                if military_page || outcome.page.kind == ffe_core::missions::PageKind::Rank {
                    // F304/F305/F306: the rank page's song 7. A package
                    // delivery has no medal code, so F307 (song 10) is
                    // skipped; `ReadPage` still plays it for a medal page.
                    sound.message_page_music();
                } else {
                    // F349/F351's bell.
                    sound.play(Cue::Message);
                }
            }
        }
        screen.pad_services = pad_board;
        let station_visible = |page| {
            if glass_on {
                bulletin::visible(page)
            } else {
                station::layout(page).visible()
            }
        };
        if state.mode == ffe_rs::flight::Mode::Docked || pad_board {
            if let Some(nav) = nav.as_mut() {
                if let Some(station) = nav.docked {
                    let hold = trade::hold_of(&state, trade::capacity(nav, &cache, &state));
                    let status = station::Status {
                        cargo_used: hold.used,
                        cargo_capacity: hold.capacity,
                        cash: i32::try_from(state.credits).unwrap_or(i32::MAX),
                        cabins_used: i32::from(state.loadout.occupied_cabins),
                        cabins_total: i32::from(state.loadout.cabin_capacity()),
                    };
                    let station_name = nav.bodies[station].name.clone();
                    if dock.screen == StationScreen::Market && nav.market_tables().is_some() {
                        if let Ok(rows) =
                            trade::listing_with(nav, &cache, station, &state, dock.black_market)
                        {
                            let visible = station_visible(StationScreen::Market);
                            dock.selected = dock.selected.min(rows.len().saturating_sub(1));
                            dock.scroll = dock.scroll.min(rows.len().saturating_sub(visible));
                            // enhancement-19: the galactic average follows the row under the
                            // pointer (read every frame, so it moves as the pointer does).
                            let hover = (enhancements.market_average && active)
                                .then(|| {
                                    inp.get_unscaled_mouse_pos(MouseMode::Pass)
                                        .and_then(|(x, y)| {
                                            display::logical_point(
                                                &prefs.display,
                                                x,
                                                y,
                                                inp.get_size(),
                                            )
                                        })
                                        .and_then(|(x, y)| {
                                            station::list_row_at(
                                                StationScreen::Market,
                                                dock.scroll,
                                                rows.len(),
                                                x,
                                                y,
                                            )
                                        })
                                })
                                .flatten();
                            // F454's title is 0x98d7 (the 0x920d company name),
                            // not "Starport Stockmarket".
                            let title = if dock.black_market {
                                dock.company_seed
                                    .and_then(|seed| nav.company_name(&cache, seed))
                                    .filter(|name| !name.is_empty())
                                    .unwrap_or_else(|| station_name.clone())
                            } else {
                                station_name.clone()
                            };
                            screen.market = Some(ffe_rs::screen::MarketView {
                                station: title,
                                system: nav.system_name().to_owned(),
                                rows: rows
                                    .into_iter()
                                    .map(|row| ffe_rs::screen::MarketRow {
                                        // enhancement-19: the galactic average beside it.
                                        average: nav
                                            .market_tables()
                                            .filter(|_| enhancements.market_average)
                                            .map(|tables| {
                                                ffe_rs::trade::galactic_average(&tables, row.good)
                                            }),
                                        name: row.name,
                                        price: row.price,
                                        stock: row.stock,
                                        held: row.held,
                                    })
                                    .collect(),
                                scroll: dock.scroll,
                                selected: dock.selected,
                                hover,
                                cash: status.cash,
                                used: status.cargo_used,
                                capacity: status.cargo_capacity,
                                black_market: dock.black_market,
                            });
                        }
                    } else if dock.screen == StationScreen::Upgrades {
                        let tech_level = nav.tech_level(&cache).unwrap_or(0);
                        let upgrades = station::upgrades_with(
                            tech_level,
                            &state.loadout,
                            &state.combat.lasers,
                            dock.price_multiplier,
                        );
                        let visible = station_visible(StationScreen::Upgrades);
                        // F428's menu takes the list's place (F342 cleared it).
                        let (rows, total): (Vec<ffe_rs::station::DockRow>, usize) =
                            if let Some(choice) = dock.mounting {
                                let rows = choice.rows();
                                let total = rows.len();
                                dock.selected = dock.selected.min(total.saturating_sub(1));
                                dock.scroll = 0;
                                (rows, total)
                            } else {
                                dock.selected = dock.selected.min(upgrades.len().saturating_sub(1));
                                dock.scroll =
                                    dock.scroll.min(upgrades.len().saturating_sub(visible));
                                let rows = upgrades
                                    .iter()
                                    .skip(dock.scroll)
                                    .map(|row| ffe_rs::station::DockRow {
                                        main: row.name.to_owned(),
                                        detail: None,
                                        columns: vec![
                                            (
                                                station::UPGRADE_PRICE_X,
                                                format!("{}", row.price),
                                                0x7d,
                                            ),
                                            (
                                                station::UPGRADE_REMOVAL_X,
                                                format!("{}", row.removal),
                                                0x7d,
                                            ),
                                            (
                                                station::UPGRADE_MASS_X,
                                                format!("{}t", row.mass),
                                                0x7d,
                                            ),
                                        ],
                                        fitted: row.fitted,
                                    })
                                    .collect();
                                (rows, upgrades.len())
                            };
                        screen.dock = Some(ffe_rs::station::DockView {
                            screen: dock.screen,
                            title: station::title(dock.screen, &station_name),
                            rows,
                            status,
                            scroll: dock.scroll,
                            selected: dock.selected,
                            total,
                        });
                    } else if dock.screen == StationScreen::Repairs {
                        let repairs = station_repairs(&state, scene.as_ref());
                        let visible = station_visible(StationScreen::Repairs);
                        dock.selected = dock.selected.min(repairs.len().saturating_sub(1));
                        dock.scroll = dock.scroll.min(repairs.len().saturating_sub(visible));
                        let rows = repairs
                            .iter()
                            .skip(dock.scroll)
                            .map(|row| ffe_rs::station::DockRow {
                                main: row.title.clone(),
                                detail: None,
                                columns: vec![(
                                    station::REPAIR_COST_X,
                                    format!("${}", row.cost),
                                    0x7d,
                                )],
                                fitted: false,
                            })
                            .collect();
                        screen.dock = Some(ffe_rs::station::DockView {
                            screen: dock.screen,
                            title: station::title(dock.screen, &station_name),
                            rows,
                            status,
                            scroll: dock.scroll,
                            selected: dock.selected,
                            total: repairs.len(),
                        });
                    } else if dock.screen == StationScreen::Bulletin {
                        let posts = nav
                            .station_offers(&cache, station)
                            .map(|offers| offers.posts.clone())
                            .unwrap_or_default();
                        // F326's board: the station's adverts with the scripts'
                        // among them (F453's signal), as the menu orders them.
                        let menu = state
                            .scripts
                            .as_ref()
                            .map(|scripts| &scripts.engine.menu)
                            .filter(|menu| menu.screen == 2);
                        let texts: Vec<String> = match menu {
                            Some(menu) => {
                                let adverts: Vec<String> =
                                    posts.iter().map(|post| post.text.clone()).collect();
                                ffe_rs::station::menu_rows(
                                    &menu.entries,
                                    &adverts,
                                    &script_text_cache.1,
                                )
                            }
                            None => posts.iter().map(|post| post.text.clone()).collect(),
                        };
                        let visible = station_visible(StationScreen::Bulletin);
                        dock.selected = dock.selected.min(texts.len().saturating_sub(1));
                        dock.scroll = dock.scroll.min(texts.len().saturating_sub(visible));
                        let rows = texts
                            .iter()
                            .skip(dock.scroll)
                            .map(|text| ffe_rs::station::DockRow {
                                main: text.clone(),
                                detail: None,
                                columns: Vec::new(),
                                fitted: false,
                            })
                            .collect();
                        screen.dock = Some(ffe_rs::station::DockView {
                            screen: dock.screen,
                            title: station::title(dock.screen, &station_name),
                            rows,
                            status,
                            scroll: dock.scroll,
                            selected: dock.selected,
                            total: texts.len(),
                        });
                    } else if dock.screen == StationScreen::Reply {
                        // F327/F541's screen 1: F521's 0x991d request went to
                        // the console, the page lists F522's suggested responses.
                        let code = nav.current_system_code();
                        let system = nav.system_name().to_owned();
                        let texts: Vec<String> =
                            dock.reply_texts(code, &system).unwrap_or_default();
                        // F329: a wrapped ten-pixel row is taller, so the
                        // scroll window follows the drawn heights.
                        let heights = station::row_heights(
                            StationScreen::Reply,
                            texts.iter().map(String::as_str),
                            |text| screen.text_width(text),
                        );
                        let from = dock.scroll.min(heights.len());
                        let visible = station::visible_rows(
                            station::layout(StationScreen::Reply).pitch,
                            &heights[from..],
                        );
                        let visible = if glass_on {
                            bulletin::visible(dock.screen)
                        } else {
                            visible
                        };
                        dock.selected = dock.selected.min(texts.len().saturating_sub(1));
                        dock.scroll = dock.scroll.min(texts.len().saturating_sub(visible));
                        let rows = texts
                            .iter()
                            .skip(dock.scroll)
                            .map(|text| ffe_rs::station::DockRow {
                                main: text.clone(),
                                detail: None,
                                columns: Vec::new(),
                                fitted: false,
                            })
                            .collect();
                        screen.dock = Some(ffe_rs::station::DockView {
                            screen: dock.screen,
                            title: station::title(dock.screen, &station_name),
                            rows,
                            status,
                            scroll: dock.scroll,
                            selected: dock.selected,
                            total: texts.len(),
                        });
                    } else if dock.screen == StationScreen::Briefing {
                        // F327/F541's screen 1: F495-F508's description went to
                        // the console, the page lists the offer's suggested
                        // responses. F460's removal conversation keeps F331's
                        // 0x98d8 "Video Link" title.
                        let texts: Vec<String> =
                            dock.briefing.as_ref().map_or_else(Vec::new, |briefing| {
                                briefing.rows().into_iter().map(|row| row.text).collect()
                            });
                        let title = dock.briefing.as_ref().map_or_else(
                            || station::title(dock.screen, &station_name),
                            |briefing| briefing.screen_title().to_owned(),
                        );
                        let heights = station::row_heights(
                            StationScreen::Briefing,
                            texts.iter().map(String::as_str),
                            |text| screen.text_width(text),
                        );
                        let from = dock.scroll.min(heights.len());
                        let visible = station::visible_rows(
                            station::layout(StationScreen::Briefing).pitch,
                            &heights[from..],
                        );
                        let visible = if glass_on {
                            bulletin::visible(dock.screen)
                        } else {
                            visible
                        };
                        dock.selected = dock.selected.min(texts.len().saturating_sub(1));
                        dock.scroll = dock.scroll.min(texts.len().saturating_sub(visible));
                        let rows = texts
                            .iter()
                            .skip(dock.scroll)
                            .map(|text| ffe_rs::station::DockRow {
                                main: text.clone(),
                                detail: None,
                                columns: Vec::new(),
                                fitted: false,
                            })
                            .collect();
                        screen.dock = Some(ffe_rs::station::DockView {
                            screen: dock.screen,
                            title,
                            rows,
                            status,
                            scroll: dock.scroll,
                            selected: dock.selected,
                            total: texts.len(),
                        });
                    } else if dock.screen == StationScreen::Script {
                        // F541/F540: the scripts' screen with their title and
                        // response entries.
                        let texts = script_text_cache.1.clone();
                        let title = script_text_cache.2.clone();
                        let heights = station::row_heights(
                            StationScreen::Script,
                            texts.iter().map(String::as_str),
                            |text| screen.text_width(text),
                        );
                        let from = dock.scroll.min(heights.len());
                        let visible = station::visible_rows(
                            station::layout(StationScreen::Script).pitch,
                            &heights[from..],
                        );
                        let visible = if glass_on {
                            bulletin::visible(dock.screen)
                        } else {
                            visible
                        };
                        dock.selected = dock.selected.min(texts.len().saturating_sub(1));
                        dock.scroll = dock.scroll.min(texts.len().saturating_sub(visible));
                        let rows = texts
                            .iter()
                            .skip(dock.scroll)
                            .map(|text| ffe_rs::station::DockRow {
                                main: text.clone(),
                                detail: None,
                                columns: Vec::new(),
                                fitted: false,
                            })
                            .collect();
                        screen.dock = Some(ffe_rs::station::DockView {
                            screen: dock.screen,
                            title,
                            rows,
                            status,
                            scroll: dock.scroll,
                            selected: dock.selected,
                            total: texts.len(),
                        });
                    } else if dock.screen == StationScreen::Military {
                        let day = nav.day();
                        let offers: Vec<ffe_core::missions::Offer> = nav
                            .military_offers(&cache, station, state.missions.military_points)
                            .unwrap_or_default()
                            .into_iter()
                            .filter(|offer| !state.missions.is_offer_known(offer, day))
                            .collect();
                        // F493's list: the station's offers with the scripts'
                        // rows (signal 3's F346 inserts) in menu order.
                        let menu = state
                            .scripts
                            .as_ref()
                            .map(|scripts| &scripts.engine.menu)
                            .filter(|menu| menu.screen == 7);
                        let texts: Vec<String> = match menu {
                            Some(menu) => {
                                let adverts: Vec<String> =
                                    offers.iter().map(|offer| offer.text.clone()).collect();
                                ffe_rs::station::menu_rows(
                                    &menu.entries,
                                    &adverts,
                                    &script_text_cache.1,
                                )
                            }
                            None => offers.iter().map(|offer| offer.text.clone()).collect(),
                        };
                        let visible = station_visible(StationScreen::Military);
                        dock.selected = dock.selected.min(texts.len().saturating_sub(1));
                        dock.scroll = dock.scroll.min(texts.len().saturating_sub(visible));
                        let rows = texts
                            .iter()
                            .skip(dock.scroll)
                            .map(|text| ffe_rs::station::DockRow {
                                main: text.clone(),
                                detail: None,
                                columns: Vec::new(),
                                fitted: false,
                            })
                            .collect();
                        screen.dock = Some(ffe_rs::station::DockView {
                            screen: dock.screen,
                            title: station::title(dock.screen, &station_name),
                            rows,
                            status,
                            scroll: dock.scroll,
                            selected: dock.selected,
                            total: texts.len(),
                        });
                    } else if matches!(dock.screen, StationScreen::Journal | StationScreen::Comms) {
                        // F76/F78/F81's journal text and F349's message pages.
                        // The date line is the port's calendar for the entry's
                        // game day (the original shows the MISSION.DAT issue's
                        // date).
                        // The ship library (F81/F79): the scripts' journals,
                        // then the port's own mission journal; a chosen
                        // journal shows its current issue.
                        let mut title = station::title(dock.screen, &station_name);
                        #[allow(clippy::type_complexity)]
                        let lines: Vec<(
                            Option<u32>,
                            String,
                            Vec<(i32, String, u8)>,
                        )> = if dock.screen == StationScreen::Journal {
                            let library = state
                                .scripts
                                .as_ref()
                                .map(ffe_rs::scripts::journals)
                                .unwrap_or_default();
                            match dock.journal {
                                Some(slot) => {
                                    // F81 opening a journal: F71/F78's text
                                    // of its issue, then F80/F79's page.
                                    if journal_issue.as_ref().map(|(at, _)| *at) != Some(slot) {
                                        let text = match (
                                            script_assets.as_ref(),
                                            script_messages.as_ref(),
                                        ) {
                                            (Some(assets), Some(messages)) => {
                                                let articles = ffe_rs::scripts::issue(
                                                    &mut state,
                                                    nav,
                                                    &cache,
                                                    station,
                                                    assets,
                                                    messages,
                                                    &commander.name,
                                                    slot,
                                                );
                                                ffe_rs::journal_page::issue_text(
                                                    &articles,
                                                    messages,
                                                    &cache,
                                                    |code| screen.glyph_advance(code),
                                                )
                                            }
                                            _ => Vec::new(),
                                        };
                                        journal_issue = Some((slot, text));
                                    }
                                    if let Some((_, name)) =
                                        library.iter().find(|(at, _)| *at == slot)
                                    {
                                        title = name.clone();
                                    }
                                    let masthead = state
                                        .scripts
                                        .as_ref()
                                        .and_then(|scripts| scripts.library.journals.get(slot))
                                        .map_or(0, |journal| journal.masthead.max(0) as u32);
                                    let more = script_messages
                                        .as_ref()
                                        .and_then(|messages| {
                                            messages.text(ffe_rs::journal_page::MORE.0)
                                        })
                                        .unwrap_or_default();
                                    screen.issue = Some(ffe_rs::screen::IssueView {
                                        masthead,
                                        text: journal_issue
                                            .as_ref()
                                            .map(|(_, text)| text.clone())
                                            .unwrap_or_default(),
                                        y: issue_scroll.y,
                                        more,
                                    });
                                    Vec::new()
                                }
                                None => library
                                    .iter()
                                    .map(|(slot, name)| {
                                        let status = state
                                            .scripts
                                            .as_ref()
                                            .and_then(|scripts| scripts.library.journals.get(*slot))
                                            .and_then(|journal| {
                                                script_messages.as_ref().and_then(|messages| {
                                                    ffe_rs::journal_page::subscription_status(
                                                        journal,
                                                        nav.clock(),
                                                        messages,
                                                    )
                                                })
                                            })
                                            .map(|text| vec![(200, text, 0x0f)])
                                            .unwrap_or_default();
                                        (None, name.clone(), status)
                                    })
                                    .chain(state.missions.journal.iter().rev().map(|entry| {
                                        (Some(entry.day), entry.text.clone(), Vec::new())
                                    }))
                                    .collect(),
                            }
                        } else {
                            state
                                .missions
                                .pages
                                .iter()
                                .rev()
                                .map(|page| (Some(page.day), page.text.clone(), Vec::new()))
                                .collect()
                        };
                        let visible = station_visible(dock.screen);
                        dock.selected = dock.selected.min(lines.len().saturating_sub(1));
                        dock.scroll = dock.scroll.min(lines.len().saturating_sub(visible));
                        let rows = lines
                            .iter()
                            .skip(dock.scroll)
                            .map(|(day, text, columns)| ffe_rs::station::DockRow {
                                main: match day {
                                    Some(day) => format!(
                                        "{}: {}",
                                        ffe_rs::galaxy_map::date_short_text(
                                            f64::from(*day) * 86_400.0
                                        ),
                                        text
                                    ),
                                    None => text.clone(),
                                },
                                detail: None,
                                columns: columns.clone(),
                                fitted: false,
                            })
                            .collect();
                        screen.dock = Some(ffe_rs::station::DockView {
                            screen: dock.screen,
                            title,
                            rows,
                            status,
                            scroll: dock.scroll,
                            selected: dock.selected,
                            total: lines.len(),
                        });
                    } else if dock.screen == StationScreen::Ships {
                        let hulls = nav
                            .station_offers(&cache, station)
                            .map(|offers| offers.rows(state.ship, None))
                            .unwrap_or_default();
                        let visible = station_visible(StationScreen::Ships);
                        // F439's View page lists only the viewed hull.
                        let viewed = dock.view_ship.filter(|row| *row < hulls.len());
                        if dock.view_ship.is_some() && viewed.is_none() {
                            dock.back();
                        }
                        let hulls = match viewed {
                            Some(row) => vec![hulls[row]],
                            None => hulls,
                        };
                        dock.selected = dock.selected.min(hulls.len().saturating_sub(1));
                        dock.scroll = dock.scroll.min(hulls.len().saturating_sub(visible));
                        if let Some(hull) = viewed.map(|_| hulls[0]) {
                            ship_view_spin += elapsed;
                            screen.ship_view =
                                ffe_rs::ship_view::page(&cache, hull.model, hull.seed).map(
                                    |page| ffe_rs::screen::ShipViewFrame {
                                        skin_seed: hull.seed,
                                        page,
                                        tics: (session.total * 65_536.0) as u32,
                                        spin: (ship_view_spin * 65_536.0) as u32,
                                    },
                                );
                        }
                        let rows = hulls
                            .iter()
                            .skip(dock.scroll)
                            .map(|hull| ffe_rs::station::DockRow {
                                main: hull.name.to_owned(),
                                detail: None,
                                columns: vec![
                                    (station::SHIP_COST_X, format!("${}", hull.price), 0x7d),
                                    (
                                        station::SHIP_EXCHANGE_X,
                                        if hull.net < 0 {
                                            format!("-${}", -hull.net)
                                        } else {
                                            format!("${}", hull.net)
                                        },
                                        0x7d,
                                    ),
                                    (station::SHIP_CAPACITY_X, format!("{}t", hull.cargo), 0x7d),
                                ],
                                fitted: false,
                            })
                            .collect();
                        screen.dock = Some(ffe_rs::station::DockView {
                            screen: dock.screen,
                            title: station::title(dock.screen, &station_name),
                            rows,
                            status,
                            scroll: dock.scroll,
                            selected: dock.selected,
                            total: hulls.len(),
                        });
                    } else if dock.screen == StationScreen::Police {
                        // F552/F543: the desk's replies (or only "Hang up.").
                        let codes = dock.police.as_ref().map_or_else(
                            || vec![ffe_core::police_desk::HANG_UP],
                            |desk| desk.codes(),
                        );
                        let rows: Vec<ffe_rs::station::DockRow> = codes
                            .iter()
                            .map(|code| ffe_rs::station::DockRow {
                                main: ffe_core::police_desk::row_text(*code),
                                detail: None,
                                columns: Vec::new(),
                                fitted: false,
                            })
                            .collect();
                        let total = rows.len();
                        screen.dock = Some(ffe_rs::station::DockView {
                            screen: dock.screen,
                            title: station::title(dock.screen, &station_name),
                            rows: rows.into_iter().skip(dock.scroll).collect(),
                            status,
                            scroll: dock.scroll,
                            selected: dock.selected,
                            total,
                        });
                    } else {
                        let entries: &[station::Entry] = match dock.screen {
                            StationScreen::Services if glass_on => &station::MODERN_SERVICES,
                            StationScreen::Services => &station::SERVICES,
                            StationScreen::Shipyard => &station::SHIPYARD,
                            _ => &[],
                        };
                        let rows = entries
                            .iter()
                            .skip(dock.scroll)
                            .map(|entry| ffe_rs::station::DockRow {
                                main: entry.title.to_owned(),
                                detail: entry.detail.map(str::to_owned),
                                columns: Vec::new(),
                                fitted: false,
                            })
                            .collect();
                        screen.dock = Some(ffe_rs::station::DockView {
                            screen: dock.screen,
                            title: station::title(dock.screen, &station_name),
                            rows,
                            status,
                            scroll: dock.scroll,
                            selected: dock.selected,
                            total: entries.len(),
                        });
                    }
                }
            }
        }
        // enhancement-18: the automatic save after a docking or a starport landing,
        // to its own slot, as the save key writes one (the ship reconciled with
        // the clock first). It only writes a file; nothing in the game changes.
        if std::mem::take(&mut autosave_due)
            && enhancements.autosave
            && gameover.is_none()
            && state.death.is_none()
        {
            if let (Some(model), Some(nav)) = (original.as_mut(), nav.as_mut()) {
                nav.refresh(&cache);
                if let Some(moved) = nav.follow(model.absolute_position()) {
                    if !model.on_pad() {
                        model.shift(moved);
                    }
                }
                state.position = model
                    .absolute_position()
                    .map(|p| p as f64 / ffe_rs::original_flight::UNITS_PER_FLIGHT_UNIT);
            }
            let save = build_save(
                &commander,
                &state,
                nav.as_ref(),
                original.is_some(),
                acceleration,
            );
            match saves::save_auto(&save_dir, &save) {
                Ok(path) => {
                    living_saved(living.as_ref(), enhancements, &path, nav.as_ref());
                    pending_log.add(Source::Docking, "Game saved automatically.")
                }
                Err(error) => {
                    pending_log.add(Source::Docking, format!("Automatic save failed: {error}"))
                }
            }
        }
        // The autopilot's target, else the locked body, else a locked NPC ship:
        // a line of text and brackets in the view.
        let engaged = nav.as_ref().and_then(|nav| nav.target);
        let locked_ship = nav.as_ref().and_then(|nav| nav.locked_ship());
        let player_at = ship_position(&original, &state);
        let dogfight_threat = nav
            .as_ref()
            .filter(|nav| modern_dogfights && nav.pursuit.dogfights)
            .and_then(|nav| nav.dogfight_threat(player_at));
        let marked = if locked_ship.is_none() {
            engaged.or_else(|| nav.as_ref().and_then(|nav| nav.locked))
        } else {
            None
        };
        screen.has_lock =
            locked_ship.is_some() || nav.as_ref().is_some_and(|nav| nav.locked.is_some());
        screen.lock = if let Some(ship) = locked_ship {
            format!(
                "TARGET: {} {}",
                ship.name.to_ascii_uppercase(),
                range_label(player_at, ship.position).to_ascii_uppercase()
            )
        } else {
            match nav.as_ref().zip(marked) {
                Some((nav, i)) => format!(
                    "{}: {} {}",
                    if engaged.is_some() {
                        "AUTOPILOT"
                    } else {
                        "TARGET"
                    },
                    nav.bodies[i].name.to_ascii_uppercase(),
                    range_label(player_at, nav.bodies[i].position).to_ascii_uppercase()
                ),
                None => String::new(),
            }
        };
        screen.target_mark = if let Some(ship) = locked_ship {
            (state.mode == ffe_rs::flight::Mode::Flight)
                .then(|| {
                    let unit = ffe_rs::original_flight::UNITS_PER_FLIGHT_UNIT;
                    Screen::body_screen(
                        &state,
                        &views,
                        scene.as_ref(),
                        ship.position.map(|v| v as f64 / unit),
                        ship.radius as f64 / unit,
                    )
                })
                .flatten()
                .map(|(x, y, radius)| ffe_rs::screen::TargetMark {
                    x,
                    y,
                    radius,
                    engaged: false,
                })
        } else {
            nav.as_ref()
                .zip(marked)
                .filter(|_| state.mode == ffe_rs::flight::Mode::Flight)
                .and_then(|(nav, i)| {
                    let unit = ffe_rs::original_flight::UNITS_PER_FLIGHT_UNIT;
                    let body = nav.bodies.get(i)?;
                    let (x, y, radius) = Screen::body_screen(
                        &state,
                        &views,
                        scene.as_ref(),
                        body.position.map(|v| v as f64 / unit),
                        body.radius as f64 / unit,
                    )?;
                    Some(ffe_rs::screen::TargetMark {
                        x,
                        y,
                        radius,
                        engaged: engaged.is_some(),
                    })
                })
        };
        // F272/F274/F275: the scanner's contacts and globe. Bodies are the
        // original's live objects (absolute system millimetres, with their
        // parent frame); NPC traffic is in the player's frame by construction.
        // F275 skips starports (`+0x14c` bit 0x20) and draws each contact's
        // colour from the model statistics' mass word.
        let mass = |model: u32| {
            scene
                .as_ref()
                .and_then(|scene| scene.ship_stats(model))
                .map(|stats| stats.mass)
        };
        screen.scanner = Some(match nav.as_ref() {
            Some(nav) => {
                if std::env::var_os("FFE_DBG_SCAN").is_some() {
                    for (i, b) in nav.bodies.iter().enumerate() {
                        eprintln!(
                            "body {i} kind={:?} type={:#x} class={:#x} model={} parent={:?}",
                            b.kind, b.system_type, b.class, b.model, b.parent
                        );
                    }
                }
                let mut contacts: Vec<ffe_rs::scanner::Contact> = nav
                    .bodies
                    .iter()
                    .enumerate()
                    .map(|(index, body)| ffe_rs::scanner::Contact {
                        position: body.position,
                        frame: body.parent,
                        body: Some(index),
                        starport: body.kind == NavKind::Starport,
                        mass: mass(body.model),
                    })
                    .collect();
                contacts.extend(nav.ships.iter().filter(|ship| ship.visible()).map(|ship| {
                    // F702 puts a pirate group on a far orbit round the root
                    // frame, so F275's same-frame filter never shows it until it
                    // has flown in. The port's stand-in orbit is 3 km to 30 km from
                    // the pad; keep such a ship off the scanner (root frame) until
                    // it is within F931's hit range (EXP-022).
                    let unseen = ship.role == ffe_core::npc::Role::Pirate
                        && (0..3)
                            .map(|k| ((ship.position[k] - player_at[k]) as f64).powi(2))
                            .sum::<f64>()
                            > PIRATE_SCANNER_RANGE * PIRATE_SCANNER_RANGE;
                    ffe_rs::scanner::Contact {
                        position: ship.position,
                        frame: if unseen { None } else { nav.frame() },
                        body: None,
                        starport: false,
                        mass: Some(ship.damage.mass),
                    }
                }));
                ffe_rs::scanner::View {
                    position: player_at,
                    axes: ship_axes(&state),
                    frame: nav.frame(),
                    orientation: ffe_rs::scanner::orientation(state.yaw),
                    contacts,
                }
            }
            // The prototype's station at the origin (the sandbox has no
            // navigator): the same contact F275 would project.
            None => ffe_rs::scanner::View {
                position: player_at,
                axes: ship_axes(&state),
                frame: None,
                orientation: ffe_rs::scanner::orientation(state.yaw),
                contacts: vec![ffe_rs::scanner::Contact {
                    position: [0; 3],
                    frame: None,
                    body: None,
                    starport: false,
                    mass: None,
                }],
            },
        });
        // The glass dashboard's radar and scan screen read true distances in the ship's frame.
        screen.glass_data = glass_on.then(|| {
            let mut data = glass_data(
                nav.as_ref(),
                player_at,
                ship_axes(&state),
                locked_ship.or(dogfight_threat),
                marked,
                scene.as_ref(),
                &mut glass_wires,
            );
            data.own = scene
                .as_ref()
                .and_then(|scene| glass_wires.get(scene, state.ship));
            data.thrust = glass_thrust;
            data.bulletin = (|| {
                let nav = nav.as_ref()?;
                let port = nav.bodies.get(nav.docked?)?;
                if nav.view != NavView::Closed || screen.station_view || status_page || station_eye
                {
                    return None;
                }
                let mut view = if let Some(market) = &screen.market {
                    market.dock_view(bulletin::visible(StationScreen::Market), true)
                } else {
                    screen.dock.clone()?
                };
                let preview = screen.ship_view.as_ref().map(|frame| bulletin::Preview {
                    wire: scene
                        .as_ref()
                        .and_then(|scene| glass_wires.get(scene, frame.page.model)),
                    spin: frame.spin,
                    specifications: frame.page.specifications(),
                });
                let issue = screen
                    .issue
                    .as_ref()
                    .map(|issue| issue.projection(|code| screen.glyph_advance(code)));
                let transmission = match view.screen {
                    StationScreen::Script => script_bulletin_transmission.clone(),
                    StationScreen::Briefing => dock
                        .briefing
                        .as_ref()
                        .map_or_else(String::new, |briefing| briefing.page.clone()),
                    _ if !station::is_prompt(&message) => message.clone(),
                    _ => String::new(),
                };
                let port_name = screen
                    .market
                    .as_ref()
                    .filter(|market| market.black_market)
                    .map_or_else(|| port.name.clone(), |market| market.station.clone());
                view.rows.truncate(bulletin::visible(view.screen));
                Some(bulletin::Board {
                    view,
                    port: port_name,
                    transmission,
                    mounting: dock.mounting.is_some(),
                    preview,
                    issue,
                })
            })();
            // The two view lists, projected in the glass style instead of the
            // classic rows (`Screen::draw_places`, `draw_npc_list`).
            data.ships = screen
                .npc_list_open
                .then(|| ships_projection(&screen.combat_labels, combat_labels_selection));
            data.places = (|| {
                let nav = nav.as_ref()?;
                (nav.view == NavView::Places).then(|| {
                    places_projection(nav.system_name(), &nav.lines(player_at), nav.selected)
                })
            })();
            data
        });
        // The Graphic Detail page's space colour and the Others page's stars
        // option (the original's DATA_008815..817 / DATA_009019).
        screen.sky = prefs::space_colour_rgb(prefs.space_colour);
        screen.stars_visible = prefs.others[1];
        // F1035 already gates cloud creation at 20 km. Do not hide live clouds
        // until a second altitude threshold: that reveals accumulated clouds
        // together as the ship crosses it.
        screen.dust_visible = prefs.others[0];
        // The Modern speed dust is a space effect: none on or near a world.
        if prefs.display.graphics == ffe_rs::modern::Graphics::Modern {
            screen.dust_visible &= nav.as_ref().is_none_or(|nav| {
                const DUST_CLEARANCE_MM: f64 = 75_000_000.0;
                if nav.landed_body().is_some()
                    || nav.takeoff.is_some()
                    || (0..DUST_CLEARANCE_MM as i32).contains(&nav.altitude)
                {
                    return false;
                }
                let eye = state
                    .position
                    .map(|v| v * ffe_rs::original_flight::UNITS_PER_FLIGHT_UNIT);
                !nav.bodies.iter().any(|body| {
                    matches!(body.kind, NavKind::Planet | NavKind::Moon)
                        && body.radius > 0
                        && (0..3)
                            .map(|k| (eye[k] - body.position[k] as f64).powi(2))
                            .sum::<f64>()
                            <= (body.radius as f64 + DUST_CLEARANCE_MM).powi(2)
                })
            });
        }
        screen.shape_detail = ffe_rs::prefs::shape_detail_words(prefs.shape_detail);
        screen.lock_external = prefs.others[2];
        // The Graphic Detail page's "Level of Shape Detail" row is stored one
        // less than the original's `DATA_008812` (High, the default, is 1);
        // F917 clamps its negative values to 0.
        screen.surface_detail = (prefs.shape_detail as i32 - 1).max(0);
        if let Some(nav) = nav.as_ref() {
            screen.set_terrain_bodies(
                nav.current_system_code(),
                &nav.bodies,
                screen.surface_detail,
            );
            screen.terrain_view_width = inp.get_size().0;
        }
        screen.set_terrain_approach(nav.as_ref());
        // F1100's range readout for the locked target, in the original's km/AU
        // conversion. A target that does not project is behind or off the view
        // and takes the fixed (50,50) text, as F1100 does.
        screen.target_hud = None;
        screen.target_damage = None;
        screen.target_info.clear();
        screen.target_notes.clear();
        screen.target_speed = None;
        screen.edge_indicator = None;
        screen.tunnels = None;
        // F343's comms list over the flight view.
        screen.comms = comms_menu
            .as_ref()
            .filter(|_| state.mode == ffe_rs::flight::Mode::Flight)
            .map(|menu| {
                menu.rows
                    .iter()
                    .map(|(row, text)| (text.clone(), row.selectable()))
                    .collect()
            });
        // enhancement-17: the most urgent contract's destination, jumps and time left.
        screen.mission_tracker = None;
        if enhancements.mission_tracker && state.mode == ffe_rs::flight::Mode::Flight {
            if let (Some(nav), Some(target)) = (
                nav.as_ref(),
                ffe_rs::enhancements::mission_tracker::targets(&state.missions)
                    .into_iter()
                    .next(),
            ) {
                let name = scene
                    .as_ref()
                    .and_then(|viewer| viewer.system_name(target.system))
                    .map(|name| name.iter().map(|b| char::from(*b)).collect::<String>())
                    .unwrap_or_default();
                let here = nav.current_system_code();
                let jumps = if target.system == here {
                    Some(0)
                } else {
                    sector_tables.as_ref().and_then(|tables| {
                        let from =
                            ffe_rs::enhancements::mission_tracker::system_position(tables, here)?;
                        let to = ffe_rs::enhancements::mission_tracker::system_position(
                            tables,
                            target.system,
                        )?;
                        Some(ffe_rs::enhancements::galaxy_map::course::jumps_needed(
                            from,
                            to,
                            nav.reach()?,
                        ))
                    })
                };
                let seconds = ffe_rs::enhancements::mission_tracker::seconds_left(
                    target.deadline_day,
                    nav.days(),
                );
                screen.mission_tracker = Some((
                    ffe_rs::enhancements::mission_tracker::hud_lines(
                        &target.place,
                        &name,
                        jumps,
                        seconds,
                    ),
                    seconds <= 0.0,
                ));
            }
        }
        if state.mode == ffe_rs::flight::Mode::Flight {
            let missile_view = views.mode == ViewMode::Missile;
            // F1099's missile view reads the combat target only (the navigation
            // target call is after its `cmp ship+0xea,5; jz`).
            let target = if let Some(ship) = locked_ship {
                Some((ship.position, Some(ship)))
            } else if missile_view {
                None
            } else {
                marked.and_then(|index| {
                    nav.as_ref()?
                        .bodies
                        .get(index)
                        .map(|body| (body.position, None))
                })
            };
            if let Some((position, ship)) = target {
                // F1100 measures from the missile (`DATA_008877`) in view 5,
                // otherwise from the player's ship.
                let from = match (missile_view, views.missile) {
                    (true, Some(camera)) => camera.position.map(|value| {
                        (value * ffe_rs::original_flight::UNITS_PER_FLIGHT_UNIT).round() as i64
                    }),
                    _ => player_at,
                };
                let (mantissa, exponent) = laser::range_words(from, position);
                let (value, au) = laser::range_value(mantissa, exponent);
                let forward = if missile_view {
                    views
                        .missile
                        .map_or(ship_axes(&state)[2], |camera| camera.axes[2])
                } else {
                    ship_axes(&state)[2]
                };
                let toward = [
                    (position[0] - from[0]) as f64,
                    (position[1] - from[1]) as f64,
                    (position[2] - from[2]) as f64,
                ];
                let behind =
                    forward[0] * toward[0] + forward[1] * toward[1] + forward[2] * toward[2] <= 0.0;
                // F1100 reads the target's unclipped screen words
                // (`object+0x98/+0x9a`), not just the pixels inside the view: an
                // off-view target still picks an arrow form from them.
                let unit = ffe_rs::original_flight::UNITS_PER_FLIGHT_UNIT;
                let projection = ffe_rs::screen::Screen::body_projection(
                    &state,
                    &views,
                    scene.as_ref(),
                    position.map(|component| component as f64 / unit),
                );
                // The navigation target (player+0xec, a body) takes F1100's
                // (50,50) and colour 0x11; the combat target (player+0xed, a
                // ship) (50,60) and colour 0x10; in the missile view F1099
                // passes 0x5f (amber), not 0x10.
                let navigation = ship.is_none();
                let colour = if navigation {
                    ffe_rs::targeter::NAVIGATION_COLOUR
                } else if missile_view {
                    ffe_rs::targeter::MISSILE_VIEW_COLOUR
                } else {
                    ffe_rs::targeter::COMBAT_COLOUR
                };
                let (x, y, offscreen) = match projection {
                    Some((sx, sy)) => (sx, sy, false),
                    None => (50, if navigation { 50 } else { 60 }, !behind),
                };
                screen.target_hud = Some(ffe_rs::screen::TargetHud {
                    x,
                    y,
                    value,
                    au,
                    behind,
                    offscreen,
                    colour,
                });
                // enhancement-11: when the target is outside the 320x158 view,
                // point at it from the nearest edge. The camera-space point is
                // the same one F1100 projects; behind-eye targets point down
                // unless they lie to one side. Off: `None`, no pixels.
                if enhancements.edge_indicator {
                    let camera_point = ffe_rs::screen::Screen::camera_point(
                        &state,
                        &views,
                        scene.as_ref(),
                        position.map(|component| component as f64 / unit),
                    );
                    screen.edge_indicator = ffe_rs::enhancements::edge_indicator::edge_indicator(
                        true,
                        camera_point,
                        colour,
                    );
                }
                // F1100/F1113's targeting tunnels: "Show targeting tunnels"
                // (DATA_009024), "Allow targeting tunnels for ships"
                // (DATA_009025), and the target's screen words within ±1000
                // (`ffe.asm:81165-81250`). The navigation target draws them in
                // every view but external (4)/combat computer (6); the combat
                // target only in the missile view (5), which the port does not
                // have.
                // The navigation target draws them in every view but external
                // (4)/combat computer (6); the combat target only in the
                // missile view (5).
                if prefs.others[6]
                    && (ship.is_none() || prefs.others[7])
                    && !matches!(views.mode, ViewMode::External | ViewMode::Combat)
                    && (navigation || missile_view)
                {
                    if let Some((sx, sy)) = projection
                        .filter(|(sx, sy)| (-1000..1000).contains(sx) && (-1000..1000).contains(sy))
                    {
                        screen.tunnels = Some(ffe_rs::targeter::Tunnels {
                            x: sx,
                            y: sy,
                            base: ffe_rs::targeter::tunnel_base(mantissa),
                            colour,
                        });
                    }
                }
                // F1099: a hyperspace cloud's lines need the Cloud Analyser and its
                // display bit (`/`, `+0xe9 & 0x40`); a ship's 0x8625/0x8626 need the
                // F5 page (`+0xe9 & 8`) and the Radar Mapper (`enhancement-9` shows
                // them whenever it is on).
                let cloud = ship.is_some_and(|ship| {
                    matches!(
                        ship.state,
                        ffe_core::npc::State::Flee | ffe_core::npc::State::Jump
                    )
                });
                if let (Some(ship), Some(navigator)) =
                    (ship.filter(|_| cloud && !missile_view), nav.as_ref())
                {
                    if analyser_display && state.loadout.general & CLOUD_ANALYSER_BIT != 0 {
                        screen.target_info = cloud_lines(navigator, ship);
                    }
                }
                let readout = ((engines_page || glass_on)
                    && state.loadout.general & RADAR_MAPPER_BIT != 0)
                    || enhancements.npc_speed;
                // enhancement-10: the Combat Targeting Computer names the
                // selected ship, its registration and its commander, with or
                // without the readout above.
                if let Some(ship) =
                    ship.filter(|_| !missile_view && !cloud && enhancements.npc_labels)
                {
                    let names = cache
                        .asset("base:text/names")
                        .and_then(|bytes| ffe_core::names::Names::new(bytes).ok());
                    let living_name = living.as_ref().and_then(|living| living.commander(ship));
                    let lines = ffe_rs::enhancements::targeting_computer::identity_lines(
                        ffe_rs::enhancements::targeting_computer::registration(
                            names.as_ref(),
                            ship,
                        ),
                        ffe_rs::enhancements::targeting_computer::commander(
                            names.as_ref(),
                            ship,
                            living_name,
                        ),
                    );
                    if !readout {
                        // Without the readout the panel still needs its type line.
                        screen.target_info = vec![if ship.type_name.is_empty() {
                            ship.name.clone()
                        } else {
                            ship.type_name.clone()
                        }];
                    }
                    screen.target_notes.extend(lines);
                }
                if let Some(ship) = ship.filter(|_| !missile_view && !cloud && readout) {
                    let drive = ffe_rs::ship_view::drive_name(ship.drive as i8);
                    screen.target_info = vec![
                        if ship.type_name.is_empty() {
                            ship.name.clone()
                        } else {
                            ship.type_name.clone()
                        },
                        String::from_utf8_lossy(&drive).into_owned(),
                    ];
                    if ship.general & CLOUD_ANALYSER_BIT != 0 {
                        screen.target_notes.push("Hyp.Analyser".to_owned());
                    }
                    if ship.role == ffe_core::npc::Role::Pirate && ship.bounty > 0 {
                        screen
                            .target_notes
                            .push(format!("Bounty: ${}", ship.bounty));
                    }
                    screen.target_damage = Some(ffe_rs::screen::TargetDamage {
                        hull: ship.hull_per_mille(),
                        shields: (ship.damage.shields_max > 0).then(|| ship.shield_percent()),
                        shield_strength: ship.shield_strength,
                    });
                    // enhancement-9: the NPC's speed relative to the player,
                    // in m/s, after the hull/shield lines.
                    let player_velocity = state.velocity.map(|component| {
                        component * ffe_rs::original_flight::UNITS_PER_FLIGHT_UNIT
                    });
                    screen.target_speed =
                        ffe_rs::enhancements::targeting_computer::relative_speed_line(
                            enhancements.npc_speed,
                            ship.velocity,
                            player_velocity,
                        );
                }
            }
        }
        screen.dogfight_hud = None;
        if state.mode == ffe_rs::flight::Mode::Flight {
            if let (Some((nav, ship)), Some(mount)) =
                (nav.as_ref().zip(dogfight_threat), combat::mount(views.mode))
            {
                let unit = ffe_rs::original_flight::UNITS_PER_FLIGHT_UNIT;
                let position = ship.position.map(|v| v as f64 / unit);
                let closing = nav.dogfight_closing_speed(ship, player_at);
                let range = (0..3)
                    .map(|axis| (ship.position[axis] as f64 - player_at[axis] as f64).powi(2))
                    .sum::<f64>()
                    .sqrt();
                let fitted = state.combat.lasers[mount] != 0;
                let in_range = fitted && range <= laser::RANGE;
                let change = if closing >= 0.0 { "Closing" } else { "Opening" };
                let rate = closing.abs() / 1000.0;
                let detail = if ship.state == ffe_core::npc::State::Pass {
                    format!("Breaking away | {change} {rate:.0} m/s")
                } else if range > ffe_core::npc::DOGFIGHT_FIRE_RANGE && closing > 1000.0 {
                    let seconds = (range - ffe_core::npc::DOGFIGHT_FIRE_RANGE) / closing;
                    format!("Closing {rate:.0} m/s | Pirate range in {seconds:.0}s")
                } else if in_range {
                    format!("{change} {rate:.0} m/s | Laser in range")
                } else {
                    format!("{change} {rate:.0} m/s")
                };
                let label = format!("{}  {}", ship.name, range_label(player_at, ship.position));
                let mark = Screen::body_screen(
                    &state,
                    &views,
                    scene.as_ref(),
                    position,
                    ship.radius as f64 / unit,
                )
                .filter(|(x, y, _)| (0..320).contains(x) && (0..158).contains(y));
                if mark.is_none() {
                    screen.edge_indicator = ffe_rs::enhancements::edge_indicator::edge_indicator(
                        true,
                        Screen::camera_point(&state, &views, scene.as_ref(), position),
                        ffe_rs::targeter::COMBAT_COLOUR,
                    );
                }
                screen.dogfight_hud = Some(ffe_rs::screen::DogfightHud {
                    label,
                    detail,
                    mark,
                    in_range,
                });
            }
        }
        // DATA_007252: F1023 takes `DATA_008799 / 0xc22e` (accelerated game
        // tics / tics per second) and keeps its low bit, so the targetter cursor
        // blinks once per game second.
        screen.blink = ((nav.as_ref().map_or(elapsed, |nav| nav.clock).max(0.0) as u64) & 1) == 1;
        // F1099's player text and the console's lamp/equipment inputs. The
        // damage words are F1533's hull (mass * 4) and F413's shield maximum
        // (0x40 per generator); the equipment bits and missile pylons come from
        // the saved loadout, so a damaged shield, a fitted ECM or a missile
        // icon is real state rather than a default.
        let stats = scene
            .as_ref()
            .and_then(|scene| scene.ship_stats(state.ship));
        let hull_full = stats.map_or(0, |stats| stats.mass.wrapping_mul(4));
        if stats.is_some() {
            state.ensure_damage(hull_full);
        }
        // Developer capture: `FFE_DEV_DESTROY_AT=<seconds>` ends the hull at that
        // session time, as the reference's death probe does with F953.
        if options.dev
            && state.death.is_none()
            && std::env::var("FFE_DEV_DESTROY_AT")
                .ok()
                .and_then(|value| value.parse::<f64>().ok())
                .is_some_and(|at| session.total >= at)
        {
            state.hull[0] = 0;
        }
        // A save or damage path that left the hull at zero without running F953's
        // lethal branch still enters F1104 once.
        if state.destroyed() && state.death.is_none() {
            if let Some(nav) = nav.as_mut() {
                let outcome = playership_destroyed(
                    &mut state,
                    &mut original,
                    nav,
                    scene.as_ref(),
                    &mut views,
                    acceleration,
                );
                match outcome {
                    Outcome::Escaped(craft) => {
                        death::play_destroyed_escape_audio(&mut sound);
                        pending_log.add(Source::Death, format!("{} launched.", craft.name()));
                    }
                    Outcome::Destroyed => {
                        death::play_destroyed_audio(&mut sound);
                    }
                }
            }
        }
        let autopilot = nav.as_ref().is_some_and(|nav| nav.autopilot_engaged());
        // F1099 prints DATA_009124, the name of the player's parent object
        // (`+0x56`): at the new game Hope, the planet under Old Blackelk; in
        // flight the body whose frame the ship is in. A surface landing names
        // the body itself.
        let parent_name = nav
            .as_ref()
            .and_then(|nav| {
                let index = nav.docked.or_else(|| nav.landed_body())?;
                let body = &nav.bodies[index];
                Some(
                    body.parent
                        .and_then(|p| nav.bodies.get(p))
                        .map_or_else(|| body.name.clone(), |parent| parent.name.clone()),
                )
            })
            .or_else(|| {
                nav.as_ref().and_then(|nav| {
                    let body = nav.bodies.get(nav.frame()?)?;
                    // A starport's frame is its planet's.
                    Some(match body.kind {
                        NavKind::Starport | NavKind::Station => body
                            .parent
                            .and_then(|p| nav.bodies.get(p))
                            .map_or_else(|| body.name.clone(), |p| p.name.clone()),
                        _ => body.name.clone(),
                    })
                })
            })
            .unwrap_or_else(|| {
                nav.as_ref()
                    .map_or(String::new(), |nav| nav.system_name().to_owned())
            });
        screen.free_camera = nav.as_mut().and_then(|nav| {
            debug.camera(
                &mut debug_cheats::World {
                    cache: &cache,
                    state: &mut state,
                    nav,
                    original: &mut original,
                    acceleration,
                    ships: &ships,
                    art: model_art.as_ref(),
                },
                measured,
            )
        });
        // F1099's speed words are the original's ~0.1 m/s units; the flight model
        // reports m/s, so scale by `1000 / MM_PER_SECOND` before F1393.
        let source_speed =
            |metres: f64| (metres * 1000.0 / ffe_rs::original_flight::MM_PER_SECOND).round() as i32;
        screen.hud = PlayerHud {
            shields: state.shields,
            hull: state.hull,
            hull_shown: state.hull_display != 0,
            set_speed: views
                .console
                .set_speed
                .map(|speed| source_speed(f64::from(speed))),
            actual_speed: source_speed(state.speed()),
            // `player+0xdc`, F1033's altitude in mm, printed in metres; F1099
            // leaves the line out beyond 0xea60 m (and in free space, where
            // F1033 stores 0x7fffffff).
            altitude: nav.as_ref().and_then(|nav| {
                if nav.landed_view() {
                    Some(0)
                } else {
                    (nav.altitude != i32::MAX).then(|| nav.altitude.max(0) / 1000)
                }
            }),
            registration: parent_name,
            autopilot,
            turret: views.mode.is_turret().then(|| {
                (
                    PlayerHud::angle(views.turret.yaw),
                    -PlayerHud::angle(views.turret.pitch),
                )
            }),
        };
        // `player+0xe8` (DATA_008870) is the flight mode word F1116 reads for the
        // status lamps: 0x30 on the new game's pad, 0x34/0x30 landed, 0x24/0x26
        // the takeoff climb, a docking/launch stage, 0x02 with the autopilot
        // engaged, else 0x00 free flight. Distinguishing only the autopilot left
        // `e8` below 0x28 at every landed state, so the 0x48 warning lamp stayed
        // lit while docked.
        let mode_word = nav
            .as_ref()
            .and_then(|nav| {
                if nav.on_pad() {
                    Some(ffe_core::traffic::state::LANDED)
                } else {
                    nav.landed_state()
                        .or_else(|| nav.takeoff_state())
                        .or_else(|| nav.sequence.map(|sequence| sequence.stages.state))
                }
            })
            .unwrap_or(if autopilot {
                ffe_core::traffic::state::AUTOPILOT
            } else {
                ffe_core::traffic::state::FREE
            });
        screen.systems = ShipSystems {
            e8: mode_word,
            // Bit 2 the labels, bit 1 the undercarriage raised (0x38/0x46),
            // bit 0 the engines off (F1116's 0x48 image).
            e9: if labels { 4 } else { 0 }
                | if original.as_ref().is_some_and(|model| !model.gear_down()) {
                    2
                } else {
                    0
                }
                | u8::from(original.as_ref().is_some_and(|model| !model.engines_on())),
            // F1116's jump icon (0x45): a destination (`+0x268`), F1033's
            // altitude at least 0xb71b00 (`+0xc6` bit 0x40) and F903's jump
            // possible (`+0xc7` bit 0).
            p268: u8::from(
                nav.as_ref()
                    .is_some_and(|nav| nav.destination.is_some() || nav.course_ready),
            ),
            // `player+0xec`, the 0x49 arrow. Port change (owner requested): lit
            // only while the autopilot flies, not whenever a target is locked.
            ec: u8::from(autopilot),
            status: nav.as_ref().map_or(0, |nav| {
                (if nav.altitude >= ffe_rs::navigation::HYPERSPACE_ALTITUDE {
                    0x40
                } else {
                    0
                }) | (if nav.jump_possible() { 0x100 } else { 0 })
            }),
            mounts: stats.map_or(1, |stats| stats.gun_mounts),
            slots: state.combat.missiles,
            // DATA_009046 bit 2: F753 lights the 0x37 lamp while a hostile is
            // attacking; `Navigator::combat_mode` mirrors the flag.
            combat: nav.as_ref().is_some_and(|nav| nav.combat_mode()),
            // DATA_007246/7247 are the armed targetters (F1054's T/Shift+T);
            // DATA_008877 (`player+0xef`) lights the missile-view icon while a
            // missile of the player's is in flight.
            data_246: targeter.navigation,
            data_247: targeter.combat,
            ef: u8::from(nav.as_ref().is_some_and(|nav| nav.missile_view.is_some())),
            general: state.loadout.general,
            // `player+0x174` is the cargo array's Chaff word (0x134 + 2*32);
            // F1120's 0x51 lamp and F1054's `c` read the same count.
            p174: state
                .hold
                .get(ffe_core::market::CHAFF)
                .copied()
                .unwrap_or(0),
            ..screen.systems
        };
        screen.clock = nav.as_ref().map(|nav| nav.date_text()).unwrap_or_default();
        // F271: one source-tagged game event per frame becomes a dated log
        // entry. `pending_log` never receives port-only notices (unported
        // buttons, view names, pause/status toggles, debug text); those stay in
        // `message` and are not dated. F351's bong accompanies a newly shown
        // message, not a replace-flag update (`ffe.asm:20776-20792`).
        // A station screen's prompt (F343/F327's line) is a log entry: white,
        // under the date and time.
        if message != last_prompt {
            if station::is_prompt(&message) {
                pending_log.add(Source::Station, message.clone());
            }
            last_prompt = message.clone();
        }
        while let Some(event) = pending_log.take() {
            // F349, the game message writer (traffic control, clearance, fines,
            // contracts, warnings, combat and market results), calls F217
            // first: time goes back to 1x unless the ship is in hyperspace
            // (mode 4). A clearance on the approach therefore stops a 10000x
            // run into the dock, and a warning is shown for its five seconds
            // instead of folding away in the next frame at 100x.
            let comms = event.source.resets_time_acceleration();
            if log_channel.post(&mut screen.messages, event, &screen.clock) == Post::Added {
                sound.play(Cue::Message);
                if comms && in_transit.is_none() && acceleration != 0 {
                    acceleration = 0;
                    if let Some(model) = original.as_mut() {
                        model.set_time_acceleration(0);
                    }
                }
            }
        }
        // F273's idle timer runs on DATA_008799, the accelerated game tics, so at
        // 100x a message that does not reset the acceleration (radio chatter,
        // F352's navigation lines, the journal notice) folded away before it had
        // slid into view: the bong played and nothing showed. EXP-066 (owner
        // report): the timer counts the 1x rate, so every new entry stays for five
        // real seconds at any time acceleration. TIME_ACCELERATION is
        // DATA_009122's tics per 1/50 s frame (994 at 1x).
        let log_tics =
            (elapsed * 50.0 * f64::from(ffe_rs::console::TIME_ACCELERATION[0])).max(0.0) as u32;
        screen.tick_messages(log_tics);
        // F273's Page Up/Down scroll the message log while flying (the original's
        // keyboard map: "PgUp/Dn Scroll the Message Log").
        if active
            && !death_control
            && !paused
            && state.mode == ffe_rs::flight::Mode::Flight
            && nav.as_ref().is_none_or(|nav| nav.view == NavView::Closed)
            && model_lab.is_none()
            && model_viewer.is_none()
        {
            let older = inp.is_key_pressed(Key::PageUp, KeyRepeat::Yes);
            let newer = inp.is_key_pressed(Key::PageDown, KeyRepeat::Yes);
            if older != newer {
                screen.scroll_messages(older);
            }
        }
        if let Some(error) = presenter.prepare_engine_change(&mut prefs.display, active_graphics) {
            message = error;
        }
        screen.water_view = if prefs.display.graphics == ffe_rs::modern::Graphics::Modern
            || capture_modern.is_some()
        {
            nav.as_ref().and_then(|nav| {
                let rates = ffe_rs::console::TIME_ACCELERATION;
                let rate =
                    f64::from(rates[acceleration.min(rates.len() - 1)]) / f64::from(rates[0]);
                ffe_rs::modern_water::at(&nav.bodies, state.position, rate)
            })
        } else {
            None
        };
        screen.weather_seconds = nav.as_ref().map_or(0.0, |nav| nav.clock);
        if options.dev
            && active
            && prefs.display.graphics == ffe_rs::modern::Graphics::Modern
            && state.mode == ffe_rs::flight::Mode::Flight
            && views.mode != ViewMode::External
            && !pad_board
            && nav.as_ref().is_some_and(|nav| nav.view == NavView::Closed)
            && (pressed(Key::NumPadPlus)
                || (pressed(Key::Equal)
                    && (inp.is_key_down(Key::LeftShift) || inp.is_key_down(Key::RightShift))))
        {
            message = screen.weather_override.cycle().to_owned();
        }
        // Modern graphics draw the view's models on the GPU (`modern3d`) when it
        // opened; otherwise the frame keeps them and Modern only upscales it.
        screen.modern_console = prefs.display.graphics == ffe_rs::modern::Graphics::Modern;
        let modern_3d = (prefs.display.graphics == ffe_rs::modern::Graphics::Modern
            || capture_modern.is_some())
            && presenter.gpu_available();
        let inside = if launching_scene {
            // Inside the station, from the cockpit: the flight view with only the lift in it.
            let mut inside = state.clone();
            inside.mode = ffe_rs::flight::Mode::Flight;
            inside.system_flight = true;
            inside.axes = None;
            // The ship waits in the station's lift, at the station's position (the
            // player's docked position, F1088 copies it to the ship), facing out
            // along the docking axis. The station's bay and door are the world seen
            // past the lift's open doors, not empty sky.
            let unit = ffe_rs::original_flight::UNITS_PER_FLIGHT_UNIT;
            if let Some(seat) = nav
                .as_ref()
                .and_then(|nav| nav.docked.and_then(|index| nav.launch_seat(index)))
            {
                inside.position = seat.map(|v| v as f64 / unit);
            }
            if let Some(port) = nav
                .as_ref()
                .and_then(|nav| nav.docked.and_then(|index| nav.port(index)))
            {
                let forward = port.axis;
                // The station's current rows, so the lift's view is level with
                // the door the ship will leave by.
                let rows = nav.as_ref().and_then(|nav| {
                    let index = nav.docked?;
                    nav.spun_rows(&cache, index)
                });
                inside.axes = Some(rows.unwrap_or([
                    [forward[2], 0.0, -forward[0]],
                    [0.0, 1.0, 0.0],
                    forward,
                ]));
            } else if let Some(body) = nav
                .as_ref()
                .and_then(|nav| nav.docked.and_then(|index| nav.bodies.get(index)))
            {
                if let Some(world) = nav
                    .as_ref()
                    .and_then(|nav| nav.nearest_world(body.position))
                {
                    let to = [
                        world[0] as f64 / unit - inside.position[0],
                        world[1] as f64 / unit - inside.position[1],
                        world[2] as f64 / unit - inside.position[2],
                    ];
                    let length = to.iter().map(|v| v * v).sum::<f64>().sqrt().max(1.0);
                    inside.yaw = (to[0] / length).atan2(to[2] / length);
                    inside.pitch = (to[1] / length).asin();
                }
            }
            Some(inside)
        } else {
            // enhancement-15 draws the streaks in place of F1066's tunnel.
            let transit = nav.as_ref().and_then(|nav| nav.transit);
            let streaks = enhancements.hyperspace_streaks;
            screen.hyperspace = transit.filter(|_| !streaks).map(|t| t.animation());
            screen.hyperspace_streaks = transit.filter(|_| streaks).map(|t| t.real_seconds());
            // The jump's end starts the arrival's streaks; they run on real time.
            let now = std::time::Instant::now();
            let in_transit = screen.hyperspace_streaks.is_some();
            if streak_transit && !in_transit {
                streak_arrived = Some(now);
            } else if let Some((_, whole)) = screen.hyperspace_streaks {
                streak_arrived = None;
                streak_whole = whole;
            }
            streak_transit = in_transit;
            screen.hyperspace_arrival = streak_arrived
                .map(|at| (now.duration_since(at).as_secs_f64(), streak_whole))
                .filter(|(since, _)| {
                    *since < ffe_rs::enhancements::hyperspace::streaks::ARRIVAL_SECONDS
                });
            if screen.hyperspace_arrival.is_none() {
                streak_arrived = None;
            }
            // A charge ends with the flight it began in: docked, dead or already jumping.
            if state.mode != ffe_rs::flight::Mode::Flight
                || state.death.is_some()
                || in_transit
                || !streaks
            {
                jump_charge = None;
            }
            // The star the charge is for, by name, for the "ALIGNING TO ..." label.
            screen.hyperspace_target = jump_charge.as_ref().and_then(|charge| {
                let code = charge
                    .legs
                    .first()
                    .map(|(code, _)| *code)
                    .or_else(|| nav.as_ref()?.destination.map(|d| d.code))?;
                let name = scene.as_ref()?.system_name(code)?;
                Some(
                    name.iter()
                        .map(|b| char::from(*b))
                        .collect::<String>()
                        .to_uppercase(),
                )
            });
            screen.hyperspace_aligning = jump_charge.is_some()
                && jump_aim.is_some_and(|aim| {
                    original.as_ref().is_some_and(|model| {
                        !ffe_rs::enhancements::hyperspace::heading::aligned(nose_of(model), aim)
                    })
                });
            screen.hyperspace_charge = jump_charge.as_ref().map(JumpCharge::left);
            if let Some(data) = screen.glass_data.as_mut() {
                data.hyper = ffe_rs::glass_dash::Hyper::from_flight(
                    state.mode == ffe_rs::flight::Mode::Flight
                        && nav
                            .as_ref()
                            .is_some_and(|nav| nav.destination.is_some() || nav.course_ready),
                    jump_charge.is_some(),
                    transit.is_some(),
                );
            }
            None
        };
        let loading = std::mem::take(&mut startup_loading);
        screen.capture = modern_3d;
        // The boost burns the exhaust yellow (and longer), and the boosters light
        // over a moment rather than in one frame.
        let wanted_boost =
            if modern_dogfights && original.as_ref().is_some_and(|model| model.boosting()) {
                1.0
            } else {
                0.0
            };
        let rate = if wanted_boost > boost_level { 0.9 } else { 1.8 };
        let step = (real_dt as f32 * rate).clamp(0.0, 1.0);
        boost_level += (wanted_boost - boost_level).clamp(-step, step);
        screen.boost = boost_level;
        let living =
            enhancements.living_planets && presenter.gpu_available() && state.system_flight;
        let drawn = draw_startup_view(
            &mut window,
            &mut presenter,
            &mut screen,
            loading,
            |screen| {
                if !living {
                    return false;
                }
                let Some(nav) = nav.as_mut() else {
                    return false;
                };
                screen.scenery = nav.scenery(
                    &cache,
                    scene.as_ref(),
                    screen
                        .free_camera
                        .map_or(state.position, |camera| camera.position),
                    screen.surface_detail,
                );
                nav.scenery_pending()
            },
            |screen| {
                if screen.free_camera.is_some() {
                    screen.lift = None;
                }
                screen.draw(
                    inside
                        .as_ref()
                        .filter(|_| screen.free_camera.is_none())
                        .unwrap_or(&state),
                    views,
                    scene.as_ref(),
                    prefs.modern,
                    &message,
                );
                Ok(())
            },
        );
        screen.capture = false;
        if !drawn? {
            return Ok(());
        }
        if enhancements.ambient_sounds && !paused {
            let location = location_ambience(nav.as_ref());
            if let Some((key, level)) = screen.weather_thunder.filter(|_| location.is_none()) {
                if last_thunder != Some(key) {
                    sound.weather_thunder(key, level);
                    last_thunder = Some(key);
                }
            }
            let cockpit_powered = state.mode == ffe_rs::flight::Mode::Flight
                && nav.as_ref().is_none_or(|nav| nav.transit.is_none())
                && original.as_ref().is_some_and(|model| model.engines_on());
            sound.set_ambience(if state.death.is_some() {
                ffe_rs::sound::Ambient::Silent
            } else {
                location.unwrap_or_else(|| cockpit_ambience(views.mode, cockpit_powered))
            });
        }
        let mut projected = None;
        if let Some(player) = &fmv_player {
            // enhancement-28 projects the clip over the finished Modern frame instead
            // of stamping it into the page, so the 3-D view stays behind it.
            if enhancements.holographic_video && window.projects_holograms() {
                projected = Some(player.hologram());
            } else {
                player.draw(screen.logical_pixels_mut(), ffe_rs::indexed::LOGICAL_WIDTH);
                screen.recompose();
            }
        }
        presenter.set_hologram(projected);
        if let Some(dir) = &options.capture {
            if frames % 10 == 0 {
                write_shot(dir, &format!("shot-{frames:04}.ppm"), &screen);
            }
        } else if let Some(dir) = &options.capture_planet {
            // Every tenth of a second of screen time (every 100 frames) through
            // the approach, plus the first frame.
            if frames % 100 == 0 {
                write_shot(dir, &format!("planet-{frames:04}.ppm"), &screen);
                if let Some(gpu) = capture_modern.as_mut() {
                    let path = dir.join(format!("planet-{frames:04}-modern.png"));
                    write_modern_png(&path, &screen, gpu)?;
                }
            }
        } else if let Some(dir) = &options.capture_traffic {
            if matches!(frames, 0 | 10 | 11 | 20 | 21 | 40 | 79) {
                write_shot(dir, &format!("traffic-{frames:02}.ppm"), &screen);
            }
        } else if let Some(dir) = &options.capture_start {
            if frames % 10 == 0 {
                write_shot(dir, &format!("start-{frames:04}.ppm"), &screen);
                if let Some(gpu) = capture_modern.as_mut() {
                    let path = dir.join(format!("start-{frames:04}-modern.png"));
                    write_modern_png(&path, &screen, gpu)?;
                }
            }
        }
        if let Some(viewer) = &model_viewer {
            screen.draw_model_viewer(viewer);
        } else if let Some(lab) = &model_lab {
            screen.draw_model_lab(lab)?;
        }
        if let Some(nav) = nav.as_ref().filter(|nav| {
            !death_control
                && state.mode == ffe_rs::flight::Mode::Flight
                && nav.view != NavView::Closed
                && galaxy.is_none()
                && enhanced_map.is_none()
        }) {
            let ship = original
                .as_ref()
                .map_or([0; 3], |model| model.absolute_position());
            let title = match nav.view {
                NavView::Galaxy => "SYSTEMS: H HYPERSPACES TO THE SELECTED".to_owned(),
                NavView::Places => nav.system_name().to_uppercase(),
                _ => format!(
                    "{}: CLICK ONE TO AUTOPILOT",
                    nav.system_name().to_uppercase()
                ),
            };
            if nav.view == NavView::System {
                let rows: Vec<(String, bool, bool)> = nav
                    .listed()
                    .into_iter()
                    .enumerate()
                    .map(|(row, i)| {
                        (
                            nav.bodies[i].name.clone(),
                            row == nav.selected,
                            nav.target == Some(i),
                        )
                    })
                    .collect();
                let detail = match nav.selected_body().map(|i| &nav.bodies[i]) {
                    Some(body) => format!(
                        "{} {} {} PAGE {}/{}  LEFT/RIGHT: PAGES",
                        body.name.to_ascii_uppercase(),
                        body.kind.label().to_ascii_uppercase(),
                        range_label(ship, body.position).to_ascii_uppercase(),
                        nav.page + 1,
                        nav.pages()
                    ),
                    None => String::new(),
                };
                screen.draw_nav_list(&rows, &detail);
            } else if nav.view == NavView::Places {
                // F1099's own list: markers and names only, over the view. It is
                // drawn after `screen.draw` (F1099's HUD and F272's message
                // window), so no console writing can cover it; its rows end at
                // y 133, above F272's window at y 158.
                screen.draw_places(&nav.lines(ship));
            } else {
                screen.draw_map(
                    &title,
                    &nav.lines(ship),
                    nav.selected,
                    &nav.points(ship),
                    if message.is_empty() {
                        "MAP ICON/G SYSTEMS  H HYPERSPACE  ENTER"
                    } else {
                        &message
                    },
                );
            }
        }
        if let Some(notice) = presenter.graphics_notice() {
            screen.draw_graphics_notice(notice);
        }
        if debug.take_viewer_art_reload() {
            presenter.reload_model_art();
        }
        let modern_viewer = active_graphics == ffe_rs::modern::Graphics::Modern;
        debug.preview_ship(
            scene.as_ref(),
            &mut screen,
            modern_viewer,
            modern_viewer && modern_3d,
        );
        let (corner, status, lines) = debug.overlay(nav.as_ref());
        screen.draw_debug_overlay(&corner, &status, &lines);
        presenter.modern_mut().set_text(screen.take_text());
        presenter.set_dashboard(screen.modern_dashboard());
        if let Some(error) = presenter.present_engine_change(
            &mut window,
            screen.logical_pixels(),
            screen.world(),
            &mut prefs.display,
            &mut active_graphics,
        )? {
            message = error;
        }
        for line in presenter.take_art_problems() {
            eprintln!("{line}");
        }

        if loading {
            last = Instant::now();
            audio_last = last;
            held_controls.disarm(&window.get_keys());
        }

        if trace_replay_state {
            let port = nav.as_ref().and_then(|nav| {
                let (system, index, bay) = replay_start_port?;
                if nav.current_system_code() != system {
                    return None;
                }
                let body = nav.bodies.get(index)?;
                Some((
                    body.name.as_str(),
                    nav.starport_pad_point(index, bay)?,
                    body.rows,
                ))
            });
            eprintln!(
                "REPLAY_STATE {}",
                serde_json::json!({
                    "frame": frames,
                    "state": {
                        "time": nav.as_ref().map(|nav| nav.clock),
                        "ship": state.ship,
                        "position": ship_position(&original, &state),
                        "velocity": state.velocity,
                        "axes": ship_axes(&state),
                        "view": format!("{:?}", views.mode),
                        "source_mode": original.as_ref().map(|flight| flight.player().mode),
                        "set_speed": original.as_ref().map(OriginalFlight::set_speed_units),
                        "gear_down": original.as_ref().map(OriginalFlight::gear_down),
                        "hull": state.hull,
                        "altitude": nav.as_ref().map(|nav| nav.altitude),
                        "docked": nav.as_ref().and_then(|nav| nav.docked),
                        "on_pad": nav.as_ref().is_some_and(Navigator::on_pad),
                        "takeoff": nav.as_ref().and_then(Navigator::takeoff_state),
                        "port": port,
                    },
                })
            );
        }
        frames += 1;
        if capture_start && (70..=400).contains(&frames) && frames % 20 == 0 {
            eprintln!(
                "STATE t={frames} mode={:?} takeoff={:?} alt={}",
                state.mode,
                nav.as_ref().and_then(|n| n.takeoff_state()),
                nav.as_ref().map_or(0, |n| n.altitude)
            );
        }
        let arrived = options.capture_planet.is_some()
            && options.smoke_frames.is_none()
            && nav.as_ref().is_some_and(|nav| !nav.autopilot_engaged());
        if options.smoke_frames.is_some_and(|limit| frames >= limit)
            || (options.capture.is_some() && frames >= 1000)
            || takeoff_done_at.is_some_and(|done| frames >= done + 100)
            || (options.capture_planet.is_some() && (frames >= 6000 || arrived))
            || (options.capture_traffic.is_some() && frames >= 80)
            || (capture_start
                && (start_clear_at.is_some_and(|done| frames >= done + 40) || frames >= 1_500))
        {
            break;
        }
    }
    if options.smoke_frames.is_some() {
        println!("PASS: native window presented {frames} frames using verified cabin artwork.");
    }
    Ok(())
}

/// The ship's hyperdrive as the jump sees it: the statistics' mass, the drive class (the low
/// byte of a negative drive word) and the fuel in the hold (military fuel from class 10).
fn drive_state(
    scene: Option<&ModelViewer>,
    state: &ffe_rs::flight::Flight,
) -> Option<ffe_rs::navigation::DriveState> {
    let stats = scene?.ship_stats(state.ship)?;
    // Object +0xd0 is authoritative. Model statistics describe the delivered
    // installation; falling back to them resurrects a removed/destroyed drive.
    let class = i32::from(state.combat.drive);
    let slot = if class >= ffe_core::hyperspace::MILITARY_CLASS {
        ffe_core::hyperspace::MILITARY_FUEL
    } else {
        ffe_core::hyperspace::HYDROGEN
    };
    Some(ffe_rs::navigation::DriveState {
        mass: i32::from(stats.mass as i16),
        class,
        fuel: i32::from(state.hold.get(slot).copied().unwrap_or(0)),
    })
}

/// The models a generated station can have (F892's tables): their docking faces
/// are read from their vertices at start-up.
const STATION_MODELS: [u32; 10] = [69, 72, 73, 74, 75, 76, 77, 78, 79, 80];

/// Whether F152's game clock runs this frame: the simulation is live, no
/// preference page or death/game-over screen owns it, and the developer model
/// tools are closed. Pausing (F224 or the meter) stops time; losing focus is the
/// port's pause-without-catch-up rule. The clock is not tied to the flight model:
/// it also runs on the pad, the landed view and the station/services screens.
fn clock_runs(
    active: bool,
    paused: bool,
    prefs_open: bool,
    death: bool,
    model_lab: bool,
    model_viewer: bool,
) -> bool {
    active && !paused && !prefs_open && !death && !model_lab && !model_viewer
}

/// F283's ship equipment status page for the player's ship.
fn equipment_status(
    cache: &ffe_content::VerifiedCache,
    state: &Flight,
    nav: Option<&ffe_rs::navigation::Navigator>,
    scene: Option<&ModelViewer>,
) -> ffe_rs::screen::EquipmentStatus {
    use ffe_core::equipment::{equipment, Category};
    let name_of = |category: Category, code: u8| {
        equipment()
            .iter()
            .find(|item| item.category == category && item.code == code)
            .map(|item| item.name.to_owned())
    };
    let ship = ffe_rs::ships::model_name(cache, state.ship).unwrap_or_default();
    // 0x9c12: the drive and its ranges, the hull and the shield generators.
    let drive = name_of(Category::Drive, state.loadout.drive).unwrap_or_else(|| "None".to_owned());
    let (max, now) = nav.and_then(|nav| nav.drive_ranges()).unwrap_or((0, 0));
    let ly = |value: i32| format!("{}.{:02}", value / 100, value % 100);
    let hull = if state.hull[1] > 0 {
        f64::from(state.hull[0]) * 100.0 / f64::from(state.hull[1])
    } else {
        100.0
    };
    let status = vec![
        format!("Drive System:\t{drive} (max.{} ly)", ly(max)),
        format!("Hull Condition:\t{hull:.1}%\t(current {} ly)", ly(now)),
        format!(
            "Shield Generators:\t{} unit(s)",
            state.loadout.shield_generators
        ),
    ];
    // DATA_005106 by the rotated general word: the record whose code is the
    // bit index ^ 0x10 (F393's selector).
    let equipment = (0u8..32)
        .filter(|code| state.loadout.general & (1 << ((code ^ 0x10) & 0x1f)) != 0)
        .filter_map(|code| name_of(Category::General, code))
        .map(|name| (name, false))
        .collect();
    let mounts = scene
        .and_then(|scene| scene.ship_stats(state.ship))
        .map_or(1, |stats| stats.gun_mounts.max(0) as usize);
    let laser = |code: u8| {
        if code == 0 {
            "Empty".to_owned()
        } else {
            name_of(Category::Laser, code).unwrap_or_else(|| "Empty".to_owned())
        }
    };
    const MOUNTS: [&str; 5] = [
        "Front Gun Mounting",
        "Rear Gun Mounting",
        "Top Turret Mounting",
        "Bottom Turret Mounting",
        "Turrets T-B",
    ];
    let lasers_fitted = state.combat.lasers;
    let mut lasers = Vec::new();
    let mut mount = 0;
    while mount < mounts.min(4) {
        if mounts == 4 && mount == 2 {
            lasers.push((
                MOUNTS[4].to_owned(),
                format!("{} - {}", laser(lasers_fitted[2]), laser(lasers_fitted[3])),
                0x1a * 2,
            ));
            mount += 2;
        } else {
            lasers.push((
                MOUNTS[mount].to_owned(),
                laser(lasers_fitted[mount]),
                0x2d * 2,
            ));
            mount += 1;
        }
    }
    ffe_rs::screen::EquipmentStatus {
        title: format!("SHIP EQUIPMENT STATUS - {ship}"),
        status,
        equipment,
        lasers,
        scroll: 0,
    }
}

/// F291's canister: model 0x99 behind the ship, its collision radius out
/// along `-forward`, with the ship's velocity less F291's push (the forward
/// row `>> 11` plus a random word, `>> 12`, in velocity units of
/// 49 700 / 512 mm/s, about 25 m/s).
fn jettison_canister(
    nav: &mut ffe_rs::navigation::Navigator,
    original: &Option<OriginalFlight>,
    state: &Flight,
    scene: Option<&ModelViewer>,
    commodity: usize,
) {
    let unit = ffe_rs::original_flight::UNITS_PER_FLIGHT_UNIT;
    let axes = ffe_rs::camera::ship_axes(state);
    let forward = axes[2];
    let radius = scene
        .and_then(|scene| scene.model_radius(state.ship))
        .map_or(0.0, f64::from);
    let at = ship_position(original, state);
    let position: [i64; 3] = std::array::from_fn(|i| at[i] - (forward[i] * radius).round() as i64);
    // F291's push and F926's canister draws come from the shared pair (PAR-17).
    let mut rng = nav.random;
    let unit_speed = 49_700.0 / 512.0;
    let push: [f64; 3] = std::array::from_fn(|i| {
        let jitter = f64::from(rng.bounded(0x1_0000)) - 32_768.0;
        (forward[i] * f64::from(0x7fff_ffff_u32 >> 11) + jitter) / 4096.0 * unit_speed
    });
    let velocity = state.velocity.map(|v| v * unit);
    // F291: the canister holds DATA_005112's form of the commodity.
    let cargo = ffe_core::effects::JETTISON_CARGO
        .get(commodity)
        .map_or(commodity as u16, |code| u16::from(*code));
    nav.effects.push(ffe_core::effects::canister(
        position, velocity, axes, push, cargo, &mut rng,
    ));
    nav.random = rng;
}

/// F1099's 0x8630/0x8631: a hyperspace cloud's lines. A departing ship's cloud
/// (F738's entrance cloud) is bound for its `+0xf2`; a ship waiting to arrive came
/// from the system before this one. Due is the object time `+0xa8`/`+0xac`.
fn cloud_lines(nav: &Navigator, ship: &ffe_core::npc::NpcShip) -> Vec<String> {
    let departing = ship.state == ffe_core::npc::State::Flee;
    let system = if departing {
        ship.jump.destination
    } else {
        nav.recent_systems[0]
    };
    let name = nav.system_name_for(system).unwrap_or("Unknown").to_owned();
    let [fraction, days] = ship.jump_clock;
    let seconds = (u64::from(fraction) * 86_400) >> 32;
    let mut lines = vec![
        if departing {
            "Departure Cloud".to_owned()
        } else {
            "Arrival Cloud".to_owned()
        },
        format!("{} {name}", if departing { "To:" } else { "From:" }),
    ];
    if ship.jump.jump_time != 0 {
        lines.push(format!("Due: {}", ffe_core::bulletin::date_day_text(days)));
        lines.push(format!(
            "{:02}:{:02}:{:02}",
            seconds / 3600,
            (seconds % 3600) / 60,
            seconds % 60
        ));
    }
    lines.push(format!("Mass: {}t", ship.damage.mass));
    lines
}

/// A board page `code` with `vars`, expanded against station `station`'s board.
fn board_text(
    nav: &Navigator,
    cache: &ffe_content::VerifiedCache,
    station: usize,
    code: u16,
    vars: [ffe_core::bulletin::Var; 5],
) -> String {
    nav.with_world(cache, station, |world| {
        ffe_core::bulletin::render_code(code, &vars, world).unwrap_or_default()
    })
    .unwrap_or_default()
    .trim_start_matches('\r')
    .replace('\r', " ")
}

/// A board conversation's response rows.
fn talk_rows(
    kind: &station::TalkKind,
    nav: &Navigator,
    cache: &ffe_content::VerifiedCache,
    station: usize,
    state: &Flight,
) -> Vec<String> {
    use ffe_core::bulletin::Var;
    use station::TalkKind;
    let hang_up = ffe_core::crew::row_text(0x983f);
    match kind {
        TalkKind::Crew(interview) => interview
            .codes()
            .into_iter()
            .map(ffe_core::crew::row_text)
            .collect(),
        TalkKind::Missing(inquiry) => inquiry
            .rows()
            .into_iter()
            .map(|answer| {
                nav.with_world(cache, station, |world| {
                    inquiry.text(answer.code(), Some(answer), world)
                })
                .unwrap_or_default()
            })
            .collect(),
        TalkKind::Donation { .. } => ffe_core::adverts::DONATIONS
            .iter()
            .map(|amount| {
                board_text(
                    nav,
                    cache,
                    station,
                    0x986e,
                    [
                        Var::Int(0),
                        Var::Int(0),
                        Var::Int(i64::from(*amount)),
                        Var::Int(0),
                        Var::Int(0),
                    ],
                )
            })
            .chain(std::iter::once(hang_up))
            .collect(),
        TalkKind::Wanted {
            good, name, price, ..
        } => {
            let held = state.hold.get(*good).copied().unwrap_or(0);
            vec![
                board_text(
                    nav,
                    cache,
                    station,
                    0x9840,
                    [
                        Var::Int(i64::from(held)),
                        Var::Text(name.clone()),
                        Var::Int(i64::from(*price)),
                        Var::Int(0),
                        Var::Int(0),
                    ],
                ),
                hang_up,
            ]
        }
    }
}

/// F471-F474, F483, F457 and F518: the conversation an advertisement opens, with
/// its first page. `None` for an advertisement that has none.
fn open_board_talk(
    post: &ffe_core::bulletin::Post,
    row: usize,
    nav: &Navigator,
    cache: &ffe_content::VerifiedCache,
    station: usize,
    state: &Flight,
) -> Option<(station::Talk, String)> {
    use ffe_core::bulletin::Var;
    use station::TalkKind;
    let int = |index: usize| match post.vars.get(index) {
        Some(Var::Int(value)) => *value,
        _ => 0,
    };
    let text_at = |index: usize| match post.vars.get(index) {
        Some(Var::Text(value)) => value.clone(),
        _ => String::new(),
    };
    let seed = ffe_core::bulletin::post_seed(post).unwrap_or(0);
    let reputation = state.missions.reputation;
    let (kind, intro) = match post.code {
        0x9823..=0x9826 => {
            let interview = ffe_core::crew::Interview::open(post.code, seed, row, reputation);
            let code = interview.intro();
            let intro = nav
                .with_world(cache, station, |world| interview.text(code, 0, world))
                .unwrap_or_default();
            (TalkKind::Crew(interview), intro)
        }
        0x981d | 0x981e => {
            let inquiry = ffe_core::missing_person::Inquiry::open(
                row,
                u32::try_from(int(0)).unwrap_or(0),
                u32::try_from(int(1)).unwrap_or(0),
                seed,
                reputation,
                nav.recent_systems,
                nav.remembered(),
            );
            let intro = nav
                .with_world(cache, station, |world| {
                    inquiry.text(inquiry.intro, None, world)
                })
                .unwrap_or_default();
            (TalkKind::Missing(inquiry), intro)
        }
        0x982c | 0x982d => {
            let charity = text_at(1);
            let intro = board_text(
                nav,
                cache,
                station,
                0x99df,
                [
                    Var::Int(0),
                    Var::Text(charity.clone()),
                    Var::Int(0),
                    Var::Int(0),
                    Var::Int(0),
                ],
            );
            (TalkKind::Donation { row, charity }, intro)
        }
        0x982a => {
            let name = text_at(1);
            let price = u32::try_from(int(2)).unwrap_or(0);
            let tables = nav.market_tables()?;
            let good = (0..ffe_core::market::GOODS)
                .find(|good| tables.name(*good) == Some(name.as_str()))?;
            let intro = board_text(
                nav,
                cache,
                station,
                0x992e,
                [
                    Var::Int(0),
                    Var::Text(name.clone()),
                    Var::Int(i64::from(price)),
                    Var::Seed(seed),
                    Var::Int(0),
                ],
            );
            (
                TalkKind::Wanted {
                    row,
                    good,
                    name,
                    price,
                },
                intro,
            )
        }
        _ => return None,
    };
    let rows = talk_rows(&kind, nav, cache, station, state);
    Some((
        station::Talk {
            kind,
            rows,
            closed: false,
        },
        intro,
    ))
}

/// One response of a board conversation: the conversation to keep showing
/// (`None` to go back to the board) and the page it prints.
fn talk_reply(
    mut talk: station::Talk,
    row: usize,
    nav: &mut Navigator,
    cache: &ffe_content::VerifiedCache,
    station: usize,
    state: &mut Flight,
) -> (Option<station::Talk>, Option<String>) {
    use ffe_core::bulletin::Var;
    use station::TalkKind;
    let said = match &mut talk.kind {
        TalkKind::Crew(interview) => {
            let code = interview.codes().get(row).copied().unwrap_or(0);
            let crew = state.crew.get_or_insert_with(Default::default);
            match interview.respond(crew, code) {
                ffe_core::crew::Step::Say { code, wage } => nav
                    .with_world(cache, station, |world| interview.text(code, wage, world))
                    .ok(),
                ffe_core::crew::Step::Hired { member } => {
                    let text = nav
                        .with_world(cache, station, |world| {
                            interview.text(ffe_core::crew::HIRED, member.wage, world)
                        })
                        .ok();
                    // F482's F535: the advertisement is cleared.
                    let _ = nav.clear_post(cache, station, interview.row);
                    text
                }
                ffe_core::crew::Step::HangUp => return (None, None),
            }
        }
        TalkKind::Missing(inquiry) => {
            let answer = inquiry
                .rows()
                .get(row)
                .copied()
                .unwrap_or(ffe_core::missing_person::Answer::HangUp);
            let aboard = state.missions.active().any(|mission| {
                mission.kind == ffe_core::missions::Kind::Passenger && mission.seed == inquiry.seed
            });
            let step = inquiry.respond(answer, aboard);
            if step.hang_up {
                return (None, None);
            }
            state.missions.reputation = state.missions.reputation.saturating_add(step.reputation);
            if step.hand_over {
                state.missions.hand_over(inquiry.seed, nav.day());
            }
            if let Some(reward) = step.reward {
                // F488: the reward (whole credits) and F535's cleared advert.
                state.credits = state.credits.saturating_add(reward.saturating_mul(10));
                let _ = nav.clear_post(cache, station, inquiry.row);
            }
            step.page.and_then(|page| {
                nav.with_world(cache, station, |world| inquiry.text(page, None, world))
                    .ok()
            })
        }
        TalkKind::Donation { .. } => match ffe_core::adverts::DONATIONS.get(row) {
            Some(&amount) => {
                let page = ffe_core::adverts::donate(
                    amount,
                    &mut state.credits,
                    &mut state.missions.reputation,
                );
                Some(board_text(
                    nav,
                    cache,
                    station,
                    page,
                    [
                        Var::Int(0),
                        Var::Int(0),
                        Var::Int(i64::from(amount)),
                        Var::Int(0),
                        Var::Int(0),
                    ],
                ))
            }
            None => return (None, None),
        },
        TalkKind::Wanted {
            good, name, price, ..
        } => {
            if row != 0 {
                return (None, None);
            }
            let page = if ffe_core::adverts::sell_tonne(
                *good,
                *price,
                &mut state.hold,
                &mut state.credits,
            ) {
                0x98e7
            } else {
                0x98e5
            };
            Some(board_text(
                nav,
                cache,
                station,
                page,
                [
                    Var::Text(name.clone()),
                    Var::Int(0),
                    Var::Int(0),
                    Var::Int(0),
                    Var::Int(0),
                ],
            ))
        }
    };
    talk.rows = talk_rows(&talk.kind, nav, cache, station, state);
    (Some(talk), said)
}

/// F343's surroundings: the combat target when it is a ship (model 0xf..0x3f)
/// or a station, the stations clearance may be asked of, this jurisdiction's
/// fine and whether a ship has replied.
fn comms_context(nav: &Navigator, ship: [i64; 3], last_sender: bool) -> ffe_rs::comms::Context {
    use ffe_rs::comms::Recipient;
    let locked = nav
        .ship_lock
        .and_then(|id| {
            nav.ships
                .iter()
                .find(|other| other.id == id && other.visible())
        })
        .filter(|other| (0x0f..=0x3f).contains(&other.model))
        .map(|other| {
            let name = if other.registration.is_empty() {
                other.name.clone()
            } else {
                other.registration.clone()
            };
            (Recipient::Ship(other.id), name)
        });
    let target = locked.or_else(|| {
        nav.target
            .and_then(|index| nav.bodies.get(index).map(|body| (index, body)))
            .filter(|(_, body)| matches!(body.kind, NavKind::Station | NavKind::Starport))
            .map(|(index, body)| (Recipient::Station(index), body.name.clone()))
    });
    ffe_rs::comms::Context {
        target,
        stations: nav.stations_in_range(ship),
        fine: nav.fine_here(),
        last_sender,
    }
}

fn log_surface_player_atc(
    nav: &Navigator,
    cache: &ffe_content::VerifiedCache,
    state: &Flight,
    station: usize,
    docking: bool,
    result: Result<Option<u16>, &str>,
    log: &mut PendingLog,
) -> bool {
    let Some(body) = nav.bodies.get(station) else {
        return false;
    };
    if nav.surface_bay_reserve == 0 || body.kind != NavKind::Starport {
        return false;
    }
    let callsign = surface_player_callsign(cache, state);
    for line in ffe_rs::navigation::surface_atc_exchange(&callsign, &body.name, docking, result) {
        log.add(
            if docking {
                Source::Docking
            } else {
                Source::Launch
            },
            line,
        );
    }
    if docking && nav.clearance_queued() {
        log.add(
            Source::Docking,
            "Request queued. Traffic Control will call you when a pad is free.",
        );
    }
    true
}

fn surface_player_callsign(cache: &ffe_content::VerifiedCache, state: &Flight) -> String {
    let hull = ffe_rs::ships::npc_spec(cache, state.ship)
        .map_or_else(|| "Ship".to_owned(), |ship| ship.name);
    match state.script_name.as_deref().filter(|name| !name.is_empty()) {
        Some(registration) => format!("{hull} {registration}"),
        None => hull,
    }
}

/// F364-F380 for one row of the comms list; returns the list to show next
/// (`None` where the source closes it with F359).
#[allow(clippy::too_many_arguments)]
fn comms_action(
    row: ffe_rs::comms::Row,
    current: ffe_rs::comms::Menu,
    nav: &mut Navigator,
    cache: &ffe_content::VerifiedCache,
    state: &mut Flight,
    last_sender: &mut Option<u32>,
    pending_log: &mut PendingLog,
    sound: &mut GameAudio,
    living: Option<&mut ffe_rs::enhancements::living_galaxy::bridge::Living>,
) -> Option<ffe_rs::comms::Menu> {
    use ffe_rs::comms::{self, Recipient, Reply as Answer, Row};
    match row {
        Row::Broadcast => Some(comms::broadcast_menu()),
        Row::MessageTo(to) => Some(comms::message_menu(to)),
        Row::Clearance { station, .. } => {
            // F364/F365: F655 at the named station, then F359 closes the list.
            let name = nav
                .bodies
                .get(station)
                .map_or_else(String::new, |body| body.name.clone());
            let reply = if nav.sequence.is_some() {
                "Docking or launching is under way.".to_owned()
            } else {
                let reply = nav.request_clearance_at(station);
                let result = match reply {
                    Reply::Granted(bay) => Ok(Some(bay.index)),
                    other => Err(refusal(other)),
                };
                if log_surface_player_atc(nav, cache, state, station, true, result, pending_log) {
                    sound.play(Cue::UiBeep);
                    return None;
                }
                match reply {
                    Reply::Granted(bay) => format!(
                        "{name}: Clearance {} Proceed to bay {}.",
                        if bay.fresh {
                            "granted."
                        } else {
                            "already granted."
                        },
                        bay.index + 1
                    ),
                    other => {
                        let mut text = format!("{name}: {}", refusal(other));
                        if nav.clearance_queued() {
                            text.push_str(
                                "\nRequest queued: accelerate time and traffic control will call you when a bay is free.",
                            );
                        }
                        text
                    }
                }
            };
            pending_log.add(Source::Docking, reply);
            sound.play(Cue::UiBeep);
            None
        }
        Row::PayFine { .. } => {
            // F366: all of the fine or nothing (0x9951 / 0x9950), then F359.
            let payment = nav.pay_fine(state.credits);
            if payment.ok() {
                state.credits = state.credits.saturating_sub(payment.paid);
                pending_log.add(Source::Comms, comms::text(0x9951, "", 0));
            } else {
                pending_log.add(Source::Comms, comms::text(0x9950, "", 0));
            }
            None
        }
        Row::LastSender => {
            // F380: the combat target becomes `DATA_008887`'s ship (sample 0x15).
            if let Some(id) = *last_sender {
                nav.lock_ship(id);
            }
            sound.play(Cue::UiBeep);
            Some(current)
        }
        Row::Listing => Some(current),
        Row::Say { code, to } => {
            match to {
                // enhancement-21: "Surrender or die" to a living ship is its
                // identity's choice (it may cut its drive and dump its cargo).
                Recipient::Ship(id)
                    if code == 0x9806
                        && nav
                            .ships
                            .iter()
                            .any(|other| other.id == id && other.life.is_some())
                        && living.is_some() =>
                {
                    if let Some(reply) = living.and_then(|bridge| bridge.surrender(nav, id)) {
                        pending_log.add(Source::Comms, reply);
                        *last_sender = Some(id);
                    }
                    sound.play(Cue::Message);
                    Some(current)
                }
                Recipient::Ship(id) => {
                    let destination = nav
                        .ships
                        .iter()
                        .find(|other| other.id == id)
                        .and_then(|other| other.station)
                        .and_then(|index| nav.bodies.get(index))
                        .map(|body| body.name.clone());
                    if let Some(other) = nav.ships.iter_mut().find(|other| other.id == id) {
                        match comms::reply(other, code, destination.as_deref()) {
                            Answer::Say { code: page, name } => {
                                // F372: the reply is a F349 message from the ship, and
                                // `DATA_008887` remembers it.
                                let sender = if other.registration.is_empty() {
                                    other.name.clone()
                                } else {
                                    other.registration.clone()
                                };
                                pending_log.add(
                                    Source::Comms,
                                    format!("{sender}: {}", comms::text(page, &name, 0)),
                                );
                                *last_sender = Some(id);
                            }
                            Answer::None => {}
                        }
                        // F377: an idle trader turns to intercept the player (state 4).
                        if code == 0x9806 && comms::threat_provokes(other) {
                            other.hostile = true;
                            other.state = ffe_core::npc::State::Attack;
                            other.attack_phase = 0;
                            other.waypoint = [0; 3];
                            other.npc_target = None;
                        }
                    }
                    sound.play(Cue::Message);
                    Some(current)
                }
                Recipient::Station(index) if code == 0x9831 => {
                    // F378: a dollar for the station's stockmarket listing.
                    if state.credits < 10 {
                        pending_log.add(Source::Comms, comms::text(0x9950, "", 0));
                        return Some(current);
                    }
                    state.credits -= 10;
                    let lines = trade::listing(nav, cache, index, state)
                        .map(|rows| {
                            rows.into_iter()
                                .map(|row| format!("{}  ${}", row.name, trade::credits(row.price)))
                                .collect()
                        })
                        .unwrap_or_default();
                    sound.play(Cue::Message);
                    Some(comms::listing_menu(lines))
                }
                Recipient::Station(_) => {
                    // F377 at a station: F237's offence 0xa.
                    if let Some(text) = nav.threaten_station() {
                        pending_log.add(Source::Legal, text);
                    }
                    sound.play(Cue::Message);
                    Some(current)
                }
                // F379: the calls for help only play the sample.
                Recipient::All => {
                    sound.play(Cue::Message);
                    Some(current)
                }
            }
        }
    }
}

/// F703 for every ship still without a registration: F791 of its type's kind and
/// its seed, or, for a contract's target, the registration its briefing gave.
fn name_ships(
    nav: &mut Navigator,
    cache: &ffe_content::VerifiedCache,
    missions: &ffe_core::missions::State,
) {
    if !nav.ships.iter().any(|ship| ship.needs_registration()) {
        return;
    }
    let Some(names) = cache
        .asset("base:text/names")
        .and_then(|bytes| ffe_core::names::Names::new(bytes).ok())
    else {
        return;
    };
    for ship in nav
        .ships
        .iter_mut()
        .filter(|ship| ship.needs_registration())
    {
        let briefed = ship
            .contract
            .and_then(|id| missions.active().find(|mission| mission.id == id))
            .map(|mission| ffe_core::missions::registration_name(Some(&names), mission.seed))
            .filter(|text| !text.is_empty());
        ship.registration = briefed.unwrap_or_else(|| ship.make_registration(&names));
    }
}

/// F313's page: each member's F791 name (kind 3 from the seed) and salary, the
/// money owed, the next payday and the requirement.
fn crew_roster(
    cache: &ffe_content::VerifiedCache,
    state: &Flight,
    nav: Option<&Navigator>,
) -> ffe_rs::screen::CrewRoster {
    let names = cache
        .asset("base:text/names")
        .and_then(|bytes| ffe_core::names::Names::new(bytes).ok());
    let money = |tenths: u32| format!("${}.{}", tenths / 10, tenths % 10);
    let crew = state.crew.clone().unwrap_or_default();
    let rows = crew
        .members
        .iter()
        .map(|member| {
            let name = names
                .as_ref()
                .and_then(|names| names.generate(3, member.seed))
                .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
                .unwrap_or_else(|| "???".to_owned());
            (name, money(u32::from(member.wage)))
        })
        .collect();
    let today = ffe_core::bulletin::ABSOLUTE_EPOCH + nav.map_or(0, Navigator::day);
    ffe_rs::screen::CrewRoster {
        rows,
        owed: (crew.owed > 0).then(|| money(crew.owed)),
        next_due: ffe_core::bulletin::date_day_text(ffe_core::crew::Crew::next_payday(today)),
        needed: crew.required,
    }
}

/// F295's rows: every active passenger, parcel and military package.
fn mission_roster(state: &Flight) -> Vec<ffe_rs::screen::RosterRow> {
    use ffe_core::missions::Kind;
    state
        .missions
        .active()
        .filter(|m| {
            matches!(
                m.kind,
                Kind::Passenger | Kind::Parcel | Kind::MilitaryDelivery
            )
        })
        .map(|m| {
            let (client, group) = match m.kind {
                Kind::Passenger => (m.client.clone(), m.passengers.to_string()),
                Kind::Parcel => (m.client.clone(), "Parcel".to_owned()),
                _ => {
                    let navy = if m.basic_data & 0x4000 != 0 {
                        "Imp. Navy"
                    } else {
                        "Fed.Military"
                    };
                    (
                        format!("{navy} (by {})", mission_date(m.deadline_day)),
                        "-".to_owned(),
                    )
                }
            };
            ffe_rs::screen::RosterRow {
                client,
                group,
                destination: m.destination_name.clone(),
                reward: m.reward,
            }
        })
        .collect()
}

/// F316's rows: every active removal job.
/// F317's rows: each machine aboard ("In Cargo Bay") and each deployed one
/// with its find, system, planet and hopper.
/// `F35(0x16)`: the mission scripts' global 22, F690's Thargoid limit.
fn thargoid_limit(state: &Flight) -> i32 {
    state
        .scripts
        .as_ref()
        .and_then(|scripts| scripts.engine.globals.get(0x16).copied())
        .unwrap_or(0)
}

fn mining_rows(state: &Flight) -> Vec<ffe_rs::screen::MiningRow> {
    let aboard = state
        .loadout
        .mining_machines()
        .map(|_| ffe_rs::screen::MiningRow {
            status: ffe_core::mining::string(0xa201).to_owned(),
            system: "-".to_owned(),
            planet: "-".to_owned(),
            hopper: String::new(),
        });
    let deployed = state
        .mining
        .iter()
        .map(|machine| ffe_rs::screen::MiningRow {
            status: machine.label().to_owned(),
            system: machine.system_name.clone(),
            planet: machine.planet.clone(),
            hopper: format!("{}t", machine.hopper),
        });
    deployed.chain(aboard).take(12).collect()
}

fn mission_contracts(state: &Flight) -> Vec<ffe_rs::screen::ContractRow> {
    state
        .missions
        .active()
        .filter(|m| {
            matches!(
                m.kind,
                ffe_core::missions::Kind::Assassination | ffe_core::missions::Kind::MilitaryStrike
            )
        })
        .map(|m| ffe_rs::screen::ContractRow {
            contract: m.row_text(),
            system: m.destination_name.clone(),
            station: m.origin_name.clone(),
            time: mission_date(m.deadline_day),
            reward: m.reward,
            wide: false,
        })
        .collect()
}

/// F316's rows for the scripts' own contracts: each record's row as the
/// scripts answer F316's signal, expanded.
fn script_contract_rows(
    state: &mut Flight,
    nav: &mut Navigator,
    cache: &ffe_content::VerifiedCache,
    assets: &ffe_rs::scripts::Assets,
    messages: &ffe_core::message_strings::Messages<'_>,
    commander: &str,
) -> Vec<ffe_rs::screen::ContractRow> {
    let ids: Vec<i32> = state
        .missions
        .script_contracts
        .iter()
        .map(|contract| contract.id)
        .collect();
    let entries: Vec<_> = ids
        .into_iter()
        .filter_map(|id| ffe_rs::scripts::contract_row(state, nav, cache, assets, id))
        .collect();
    let station = nav.docked.unwrap_or(0);
    ffe_rs::scripts::expand_all(
        state, nav, cache, station, assets, messages, commander, &entries,
    )
    .into_iter()
    .map(|contract| ffe_rs::screen::ContractRow {
        contract,
        system: String::new(),
        station: String::new(),
        time: String::new(),
        reward: 0,
        wide: true,
    })
    .collect()
}

/// A contract day as the status pages print it (`1-Jan-3250`).
fn mission_date(day: u32) -> String {
    let full = ffe_rs::galaxy_map::date_text(f64::from(day) * 86_400.0);
    full.split(' ').next().unwrap_or("").to_owned()
}

/// F310's cargo, cabins and cash (`DATA_008888..8892`).
fn status_hold(
    cache: &ffe_content::VerifiedCache,
    state: &Flight,
    nav: Option<&ffe_rs::navigation::Navigator>,
) -> ffe_rs::station::Status {
    let hold = nav.map(|nav| trade::hold_of(state, trade::capacity(nav, cache, state)));
    ffe_rs::station::Status {
        cargo_used: hold.as_ref().map_or(0, |hold| hold.used),
        cargo_capacity: hold.as_ref().map_or(0, |hold| hold.capacity),
        cash: i32::try_from(state.credits).unwrap_or(i32::MAX),
        cabins_used: i32::from(state.loadout.occupied_cabins),
        cabins_total: i32::from(state.loadout.cabin_capacity()),
    }
}

/// F308/F292's page conditions: the equipment and profile pages always, the
/// cargo page while anything is carried (F276 shows its button for
/// `DATA_008891`, the tonnes used), the crew roster while anyone is hired
/// (F286/F308 test `+0x5030`), and the passenger, contract and mining pages
/// while they have something to list.
fn status_sections(
    cache: &ffe_content::VerifiedCache,
    state: &Flight,
    nav: Option<&ffe_rs::navigation::Navigator>,
) -> [bool; 7] {
    use ffe_core::missions::Kind;
    let cargo = status_hold(cache, state, nav).cargo_used > 0;
    let active = |kinds: &[Kind]| state.missions.active().any(|m| kinds.contains(&m.kind));
    // F286: page 4 needs DATA_009073's contracts (passengers, parcels and
    // military packages), page 5 DATA_009084's (the removal jobs).
    let roster = active(&[Kind::Passenger, Kind::Parcel, Kind::MilitaryDelivery]);
    let contracts = active(&[Kind::Assassination, Kind::MilitaryStrike])
        || !state.missions.script_contracts.is_empty();
    // F286: page 6 needs DATA_009104's machine list.
    let mining = state.loadout.mining_count() > 0 || !state.mining.is_empty();
    // F286: page 2 needs `+0x5030`, the crew hired.
    let crew = state
        .crew
        .as_ref()
        .is_some_and(|crew| !crew.members.is_empty());
    [true, true, crew, cargo, roster, contracts, mining]
}

/// F294's list: each commodity in the hold (`DATA_008896` order) and its tonnes.
fn cargo_inventory(cache: &ffe_content::VerifiedCache, state: &Flight) -> Vec<(String, u16)> {
    let tables = cache
        .asset("base:market/tables")
        .and_then(|bytes| ffe_core::market::Tables::new(bytes).ok());
    state
        .hold
        .iter()
        .enumerate()
        .filter(|(_, tonnes)| **tonnes != 0)
        .map(|(index, tonnes)| {
            let name = tables
                .as_ref()
                .and_then(|tables| tables.name(index))
                .unwrap_or("?")
                .to_owned();
            (name, *tonnes)
        })
        .collect()
}

/// Where the pad world's planet and starport are now.
struct PadBodies {
    planet: [i64; 3],
    planet_rows: [i32; 9],
    station: [i64; 3],
    station_rows: [i32; 9],
}

/// The current absolute positions and rows of the planet and starport a pad
/// belongs to, for the pad world that follows the navigator's clock.
fn pad_bodies(nav: &ffe_rs::navigation::Navigator) -> Option<PadBodies> {
    let station = nav.bodies.get(nav.docked?)?;
    let planet = station.parent.and_then(|parent| nav.bodies.get(parent))?;
    // The rows as `landing_body` gives them to the pad world.
    let rows = |body: &ffe_rs::navigation::Body| -> [i32; 9] {
        std::array::from_fn(|k| (body.orientation[k / 3][k % 3] * 2_147_483_647.0) as i32)
    };
    Some(PadBodies {
        planet: planet.position,
        planet_rows: rows(planet),
        station: station.position,
        station_rows: rows(station),
    })
}

/// The player's position in system millimetres: the original flight model's when
/// it is running, else the prototype state's (the sandbox and the pre-launch
/// screens have no original model, and the old `[0; 3]` fallback put the ship at
/// the system origin for every lock and range readout).
/// `FUNC_SetupCombatVelocity`'s frame test: the player's frame (the root
/// when none) has class bit 0x10 (`+0x14c`).
fn sheltered_frame(nav: &Navigator) -> bool {
    nav.bodies
        .get(nav.frame().unwrap_or(0))
        .is_some_and(|body| body.class & 0x10 != 0)
}

fn ship_position(original: &Option<OriginalFlight>, state: &Flight) -> [i64; 3] {
    original.as_ref().map_or_else(
        || {
            let unit = ffe_rs::original_flight::UNITS_PER_FLIGHT_UNIT;
            state.position.map(|v| (v * unit).round() as i64)
        },
        |model| model.absolute_position(),
    )
}

/// A dock or landing site takes precedence over the cockpit, even when silent.
fn location_ambience(nav: Option<&Navigator>) -> Option<ffe_rs::sound::Ambient> {
    use ffe_rs::modern_world::Kind as WorldKind;
    use ffe_rs::navigation::Kind;
    use ffe_rs::sound::Ambient;

    let nav = nav?;
    let index = nav
        .sequence
        .map(|sequence| sequence.station)
        .or(nav.docked)
        .or(nav.landed.map(|landed| landed.index))?;
    let place = nav.bodies.get(index)?;
    if place.kind == Kind::Station {
        return Some(Ambient::Station);
    }
    let at_port = place.kind == Kind::Starport;
    let (planet, position) = if at_port {
        (nav.bodies.get(place.parent?)?, place.position)
    } else {
        (place, nav.player_at)
    };
    let world = WorldKind::from_model(planet.model);
    let snowy = world == WorldKind::Ice
        || ffe_rs::screen::Screen::surface_cover(planet, position)
            == Some(ffe_rs::modern_zones::Cover::Snow);
    Some(surface_ambience(world, snowy, at_port))
}

fn surface_ambience(
    world: ffe_rs::modern_world::Kind,
    snowy: bool,
    at_port: bool,
) -> ffe_rs::sound::Ambient {
    use ffe_rs::modern_world::Kind;
    use ffe_rs::sound::Ambient;
    match (world, snowy, at_port) {
        (Kind::Other, _, _) => Ambient::Silent,
        (_, true, _) => Ambient::Wind,
        (_, false, true) => Ambient::SpacePort,
        _ => Ambient::Silent,
    }
}

fn cockpit_ambience(view: ViewMode, powered: bool) -> ffe_rs::sound::Ambient {
    use ffe_rs::sound::Ambient;
    if powered && matches!(view, ViewMode::Front | ViewMode::Rear) {
        Ambient::Cockpit
    } else {
        Ambient::Silent
    }
}

/// The closest missile chasing the player and the closest of the player's own
/// missiles chasing its target, in metres, for the warning beeps.
fn missile_ranges(nav: &Navigator) -> (Option<f64>, Option<f64>) {
    use ffe_core::missile::PLAYER_TARGET;
    let mut incoming: Option<f64> = None;
    let mut outgoing: Option<f64> = None;
    for missile in nav
        .missiles
        .missiles
        .iter()
        .filter(|missile| missile.alive())
    {
        if missile.target == Some(PLAYER_TARGET) {
            let range = range_metres(missile.position, nav.player_at);
            incoming = Some(incoming.map_or(range, |near| near.min(range)));
        } else if missile.owner == PLAYER_TARGET {
            let Some(target) = missile
                .target
                .and_then(|id| nav.ships.iter().find(|ship| ship.id == id))
            else {
                continue;
            };
            let range = range_metres(missile.position, target.position);
            outgoing = Some(outgoing.map_or(range, |near| near.min(range)));
        }
    }
    (incoming, outgoing)
}

/// The distance between two system-frame positions, in metres.
fn range_metres(a: [i64; 3], b: [i64; 3]) -> f64 {
    let d = [0, 1, 2].map(|i| (a[i] - b[i]) as f64);
    (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt() / 1000.0
}

/// The largest thrust word less F1910's 0x221 floor: what F1046 hands to
/// `engine_noise` (negative when the ship is drifting with no thrust).
fn thrust_raw(model: &OriginalFlight) -> i32 {
    let strongest = model
        .player()
        .motion
        .thrust
        .iter()
        .map(|word| i32::from(*word).abs())
        .max()
        .unwrap_or(0);
    strongest - 0x221
}

/// F1098: the ship the player left becomes a derelict (AI state 0x16, thrust
/// zeroed) drifting where it was, and the wanted state (`DATA_008647` and
/// `DATA_008646` bit 0) is cleared.
fn leave_derelict(
    nav: &mut Navigator,
    model: u32,
    position: [i64; 3],
    velocity: [f64; 3],
    axes: [[f64; 3]; 3],
) {
    nav.effects
        .push(ffe_core::effects::derelict(model, position, velocity, axes));
    nav.legal.clear_alert();
}

/// F910's outcome for the player: the console message, F911's destroyed drive
/// (class 1, which cannot jump), or F925 removing the ship, which goes
/// straight to F1104's death state with no explosion and no escape. `true`
/// when the ship was lost.
fn apply_misjump(
    jumped: &ffe_rs::navigation::Jumped,
    state: &mut Flight,
    log: &mut PendingLog,
    views: &mut ViewState,
) -> bool {
    use ffe_rs::navigation::MisjumpEffect;
    let Some(misjump) = jumped.misjump else {
        return false;
    };
    if let Some(text) = misjump.message() {
        log.add(Source::Combat, text);
    }
    match misjump.effect {
        MisjumpEffect::DriveDestroyed => {
            state.misjump_drive();
            false
        }
        MisjumpEffect::ShipLost => {
            state.death = Some(death::Death::exploding());
            views.mode = ViewMode::External;
            true
        }
        MisjumpEffect::None => false,
    }
}

/// F942/F1104 on the player: spawn the destruction object at the old position,
/// then run F1104's F1098 test. With an escape craft fitted the player is moved
/// into it (F1098) and keeps flying; otherwise the external-view death hold
/// starts and [`Flight::death`] carries it to the game-over tombstone.
///
/// This replaces the earlier substitute that recovered the player at the
/// nearest starport.
/// F931's hit range (`0x7fffff` mm): a pirate group nearer than this is on the
/// scanner, a farther one is still on F702's far orbit (EXP-022).
/// What the glass dashboard's radar and scan screen show: every visible body and ship in the
/// ship's frame, in metres, and the selected target with its model's wireframe. The selected
/// target is shown at any distance, whether or not the scanner could see it. Presentation only.
fn glass_data(
    nav: Option<&Navigator>,
    player_at: [i64; 3],
    axes: [[f64; 3]; 3],
    locked_ship: Option<&ffe_core::npc::NpcShip>,
    marked: Option<usize>,
    scene: Option<&ModelViewer>,
    wires: &mut ffe_rs::glass_wire::Wires,
) -> ffe_rs::glass_dash::Data {
    use ffe_rs::glass_dash::{Contact, Data, Kind, Relation, Target};
    let mut wire = |model: u32| scene.and_then(|scene| wires.get(scene, model));
    let Some(nav) = nav else {
        return Data::default();
    };
    let frame = nav.frame();
    let in_ship_frame = |position: [i64; 3]| {
        let rel = [
            (position[0] - player_at[0]) as f64 / 1000.0,
            (position[1] - player_at[1]) as f64 / 1000.0,
            (position[2] - player_at[2]) as f64 / 1000.0,
        ];
        let at = axes.map(|row| (row[0] * rel[0] + row[1] * rel[1] + row[2] * rel[2]) as f32);
        (
            at,
            (rel[0] * rel[0] + rel[1] * rel[1] + rel[2] * rel[2]).sqrt(),
        )
    };
    let mut data = Data::default();
    for (index, body) in nav.bodies.iter().enumerate() {
        let contact = ffe_rs::scanner::Contact {
            position: body.position,
            frame: body.parent,
            body: Some(index),
            starport: body.kind == NavKind::Starport,
            mass: None,
        };
        let selected = locked_ship.is_none() && marked == Some(index);
        if !selected && !ffe_rs::scanner::visible(&contact, frame) {
            continue;
        }
        let kind = match body.kind {
            NavKind::Station | NavKind::Starport => Kind::Station,
            _ => Kind::Planet,
        };
        let (at, range) = in_ship_frame(body.position);
        data.contacts.push(Contact {
            right: at[0],
            up: at[1],
            ahead: at[2],
            kind,
            relation: Relation::Neutral,
            selected,
        });
        if selected {
            data.target = Some(Target {
                name: body.name.clone(),
                class: format!("{:?}", body.kind),
                kind,
                range,
                hull: None,
                shields: None,
                wire: (kind == Kind::Station).then(|| wire(body.model)).flatten(),
            });
        }
    }
    for ship in nav
        .ships
        .iter()
        .filter(|ship| ship.visible() || locked_ship.is_some_and(|locked| locked.id == ship.id))
    {
        let relation = match ship.role {
            ffe_core::npc::Role::Police | ffe_core::npc::Role::Military if !ship.hostile => {
                Relation::Friendly
            }
            ffe_core::npc::Role::Pirate | ffe_core::npc::Role::Thargoid => Relation::Hostile,
            _ if ship.hostile => Relation::Hostile,
            _ => Relation::Neutral,
        };
        let (at, range) = in_ship_frame(ship.position);
        let selected = locked_ship.is_some_and(|locked| locked.id == ship.id);
        data.contacts.push(Contact {
            right: at[0],
            up: at[1],
            ahead: at[2],
            kind: Kind::Ship,
            relation,
            selected,
        });
        if selected {
            let full = f32::from(ship.damage.mass.max(1)) * 4.0;
            data.target = Some(Target {
                // The ship's type fills the location's line, its role the second.
                name: if ship.type_name.is_empty() {
                    ship.name.clone()
                } else {
                    ship.type_name.clone()
                },
                class: format!("{:?}", ship.role),
                kind: Kind::Ship,
                range,
                hull: Some((f32::from(ship.damage.hull) / full).clamp(0.0, 1.0)),
                shields: (ship.damage.shields_max > 0)
                    .then(|| ship.shield_percent() as f32 / 100.0),
                wire: wire(ship.model),
            });
        }
    }
    data
}

/// The Combat Targeting Computer's ships as a projection panel: the rows the
/// classic list draws, in the glass style. The tone follows the row's status
/// colour and the value is the true range.
fn ships_projection(
    rows: &[ffe_rs::enhancements::targeting_computer::CombatLabel],
    selected: Option<u32>,
) -> ffe_rs::glass_dash::projection::Panel {
    use ffe_rs::enhancements::targeting_computer::LabelColour;
    use ffe_rs::glass_dash::projection::{Panel, Row, Tone};
    Panel {
        title: "Local Ships".into(),
        subtitle: if rows.is_empty() {
            "Combat targeting".into()
        } else {
            format!("{} in range", rows.len())
        },
        rows: rows
            .iter()
            .map(|label| Row {
                label: label.name.clone(),
                detail: label.registration.clone(),
                value: ffe_rs::glass_dash::format_range(f64::from(label.range) * 10.0),
                tone: match label.colour {
                    LabelColour::Red => Tone::Hostile,
                    LabelColour::Blue => Tone::Police,
                    LabelColour::Green => Tone::Friendly,
                },
                selected: selected == Some(label.ship),
                ..Row::default()
            })
            .collect(),
        empty: "No ships in range.".into(),
        footer: "Click a ship to target it".into(),
        ..Panel::default()
    }
}

/// The navigation computer's places list as a projection panel, the selected
/// row focused.
fn places_projection(
    system: &str,
    rows: &[String],
    selected: usize,
) -> ffe_rs::glass_dash::projection::Panel {
    use ffe_rs::glass_dash::projection::{Panel, Row, Tone};
    Panel {
        title: if system.is_empty() {
            "Local Places".into()
        } else {
            system.to_uppercase()
        },
        subtitle: "Navigation computer".into(),
        rows: rows
            .iter()
            .enumerate()
            .map(|(index, name)| Row {
                label: name.clone(),
                tone: if index == selected {
                    Tone::Focus
                } else {
                    Tone::Paper
                },
                selected: index == selected,
                ..Row::default()
            })
            .collect(),
        empty: "No local destinations.".into(),
        footer: "Click a place to engage the autopilot".into(),
        ..Panel::default()
    }
}

const PIRATE_SCANNER_RANGE: f64 = 8_388_607.0;

fn playership_destroyed(
    state: &mut Flight,
    original: &mut Option<OriginalFlight>,
    nav: &mut Navigator,
    scene: Option<&ModelViewer>,
    views: &mut ViewState,
    acceleration: usize,
) -> Outcome {
    let unit = ffe_rs::original_flight::UNITS_PER_FLIGHT_UNIT;
    let position = ship_position(original, state);
    let velocity = state.velocity.map(|value| value * unit);
    let axes = ship_axes(state);
    let stats = scene.and_then(|scene| scene.ship_stats(state.ship));
    let cargo = stats.map_or(0, |stats| stats.cargo.max(0) as u16);
    let mut burst = death::player_explosion_of(
        stats.map_or(0, |stats| stats.mass),
        position,
        velocity,
        cargo,
        axes,
        &mut nav.random,
    );
    // F926 clones the ship (F1533), fraction words included.
    if let Some(model) = original.as_ref() {
        for effect in &mut burst {
            effect.fraction = model.velocity_fraction();
        }
    }
    let explosion_slot = nav.push_burst(burst);
    let craft = death::escape_craft(&state.loadout);
    let craft_stats =
        craft.and_then(|craft| scene.and_then(|scene| scene.ship_stats(craft.model())));
    let old_model = state.ship;
    let outcome = death::begin(state, craft_stats.as_ref());
    match outcome {
        Outcome::Escaped(_) => {
            leave_derelict(nav, old_model, position, velocity, axes);
            // The new object is the player's ship now: rebuild the original
            // flight model around the capsule/fighter's statistics, keeping the
            // old position and velocity F1098 copied.
            if original.is_some() {
                *original = Some(
                    OriginalFlight::from_flight(state, craft_stats.as_ref())
                        .with_time_acceleration(acceleration),
                );
            }
            views.console.status_page = false;
            // F1098 selects the front view (`+0xea = 0`).
            views.mode = ViewMode::Front;
        }
        Outcome::Destroyed => {
            // F1104/F1105: follow the destruction object with the source
            // external distance, rather than watching the removed hull.
            views.mode = ViewMode::External;
            views.external.distance = death::DEATH_CAMERA_DISTANCE;
            if let (Some(death), Some(effect)) = (
                state.death.as_mut(),
                explosion_slot.and_then(|slot| nav.effects.get_slot(slot)),
            ) {
                death.track_explosion(effect);
            }
        }
    }
    outcome
}

/// The ship axes looking from `from` at `to` (flight units), for the scripted
/// traffic frame.
fn axes_looking_at(from: [f64; 3], to: [f64; 3]) -> [[f64; 3]; 3] {
    let unit = |v: [f64; 3]| {
        let length = v.iter().map(|x| x * x).sum::<f64>().sqrt().max(1e-9);
        v.map(|x| x / length)
    };
    let forward = unit(std::array::from_fn(|i| to[i] - from[i]));
    let right = if forward[1].abs() > 0.99 {
        unit([0.0, -forward[2], forward[1]])
    } else {
        unit([forward[2], 0.0, -forward[0]])
    };
    let up = [
        forward[1] * right[2] - forward[2] * right[1],
        forward[2] * right[0] - forward[0] * right[2],
        forward[0] * right[1] - forward[1] * right[0],
    ];
    [right, up, forward]
}

/// F386's Fit/Remove on the Upgrades row `row`, against the current starport
/// tech level (`DATA_008995`), the ship's gun/missile mounts and its free hold.
/// Returns the console line F387/F388/F389 (or the refusal) would print.
#[allow(clippy::too_many_arguments)]
fn fit_or_remove(
    nav: &Navigator,
    cache: &ffe_content::VerifiedCache,
    state: &mut Flight,
    scene: Option<&ModelViewer>,
    row: usize,
    remove: bool,
    mount: Option<usize>,
    dock: &mut station::DockState,
) -> String {
    let tech_level = nav.tech_level(cache).unwrap_or(0);
    let rows = station::upgrades_with(
        tech_level,
        &state.loadout,
        &state.combat.lasers,
        dock.price_multiplier,
    );
    let Some(entry) = rows.get(row).copied() else {
        return "No such equipment.".to_owned();
    };
    let stats = scene.and_then(|scene| scene.ship_stats(state.ship));
    let used: i32 = state.hold.iter().map(|tonnes| i32::from(*tonnes)).sum();
    let limits = Limits {
        mounts: stats.map_or(4, |stats| {
            usize::try_from(stats.gun_mounts.max(0)).unwrap_or(0)
        }),
        pylons: stats.map_or(10, |stats| usize::from(stats.missiles)),
        free_space: trade::capacity(nav, cache, state) - used,
        // F394 reads the statistics' +5 bit 0; no statistics means no refusal.
        fuel_scoop_mounting: stats.is_none_or(|stats| stats.fuel_scoop_mounting),
        // F410/F411 refuse to remove a drive whose statistics word is negative
        // (the integral part of the hull).
        drive_removable: stats.is_none_or(|stats| stats.drive >= 0),
        mount,
        price_multiplier: dock.price_multiplier,
    };
    // F428: a laser with more than one candidate mounting asks which (0x9902).
    if let Some(candidates) = outfitting::mount_choice(entry.index, &state.combat, limits, remove) {
        let mut mounts = [false; 4];
        for slot in candidates.into_iter().filter(|slot| *slot < 4) {
            mounts[slot] = true;
        }
        let choice = station::Mounting {
            row,
            remove,
            mounts,
        };
        dock.mounting = Some(choice);
        dock.selected = 0;
        dock.scroll = 0;
        return choice.prompt().to_owned();
    }
    let had_drive = state.loadout.drive != 0;
    let result = if remove {
        outfitting::remove(
            entry.index,
            tech_level,
            &mut state.loadout,
            &mut state.combat,
            &mut state.credits,
            limits,
        )
    } else {
        outfitting::fit(
            entry.index,
            tech_level,
            &mut state.loadout,
            &mut state.combat,
            &mut state.credits,
            limits,
        )
    };
    // F408: a newly fitted drive's service stamp and the cleared empty-tank latch.
    if result.is_ok() && !had_drive && state.loadout.drive != 0 {
        state.drive_fitted(nav.day());
    }
    result.unwrap_or_else(|why| why)
}

/// The BBS and hull-list counts of the station the player is docked at, for the
/// console hint (0/0 when there is no navigator).
/// F453's bulletin-board row action, for a mouse click or Enter: F454 opens
/// F536's black market when the advertisement is 0x9829 and the system has an
/// illegal commodity; otherwise the advertisement's full text goes to the
/// console. Returns the console line.
fn open_bulletin_post(
    nav: &mut Navigator,
    cache: &ffe_content::VerifiedCache,
    station: usize,
    index: usize,
    dock: &mut DockState,
) -> Option<String> {
    let post = nav
        .station_offers(cache, station)
        .ok()?
        .posts
        .get(index)?
        .clone();
    // F454: the smuggler advertisement always opens F537 with the 0x80 mask
    // (F639/F640 only post it where the stock string marks something illegal).
    if post.code == 0x9829 {
        dock.open_black_market(post.fake, ffe_core::bulletin::post_seed(&post));
        Some(station::MARKET_HINT.to_owned())
    } else {
        Some(post.text)
    }
}

/// F552/F543-F551's page: `page` (a code and its money), or the desk's greeting,
/// with the sergeant's name and the station's.
fn police_page(
    nav: Option<&Navigator>,
    cache: &ffe_content::VerifiedCache,
    desk: Option<&ffe_core::police_desk::Desk>,
    page: Option<(u16, u32)>,
) -> String {
    let (Some(nav), Some(desk), Some(station)) = (nav, desk, nav.and_then(|nav| nav.docked)) else {
        return station::POLICE_HINT.to_owned();
    };
    let (code, money) = page.unwrap_or_else(|| desk.intro(&nav.legal));
    let name = nav
        .bodies
        .get(station)
        .map_or_else(String::new, |body| body.name.clone());
    nav.with_world(cache, station, |world| desk.text(code, money, &name, world))
        .unwrap_or_default()
}

fn station_offer_counts(
    nav: Option<&mut Navigator>,
    cache: &ffe_content::VerifiedCache,
    ship: u32,
) -> (usize, usize) {
    let Some(nav) = nav else {
        return (0, 0);
    };
    let Some(station) = nav.docked else {
        return (0, 0);
    };
    match nav.station_offers(cache, station) {
        Ok(offers) => (offers.posts.len(), offers.rows(ship, None).len()),
        Err(_) => (0, 0),
    }
}

/// F438/F442/F441's buy: part exchange the current ship for row `row`, charge
/// ten times the net whole-credit price, install the new model and clear the
/// fitted items (the screen's hint: "a ship with no extra equipment"). F442
/// leaves the old hull in the station list; F441 resets the ship's damage and
/// equipment, which the port mirrors here.
fn buy_ship(
    nav: &mut Navigator,
    cache: &ffe_content::VerifiedCache,
    state: &mut Flight,
    row: usize,
) -> String {
    let Some(station) = nav.docked else {
        return "Not docked.".to_owned();
    };
    let result = match nav.station_offers(cache, station) {
        Ok(offers) => offers.buy(row, state.ship, i64::from(state.credits)),
        Err(error) => return error,
    };
    match result {
        Ok(purchase) => {
            state.credits = u32::try_from(purchase.cash_tenths).unwrap_or(0);
            state.ship = purchase.model;
            // F1533/F441: the hull comes with the drive its statistics name, and
            // the hold is the cargo statistic less that drive's mass.
            let (drive, _) = nav.hull_drive(cache, purchase.model);
            state.loadout = ffe_core::equipment::Loadout {
                drive,
                ..ffe_core::equipment::Loadout::default()
            };
            // The new hull's hold is no longer F998's new-game hold: F441 clears
            // the equipment and F2 quotes the new model's cargo statistic.
            // The start pad's record stays (state 0x30, the bay and the seat:
            // F4 still opens the services); only the hold and the delivered
            // equipment become the new hull's own.
            if let Some(start) = nav.new_game.as_mut() {
                start.bought = true;
            }
            state.install_hull_combat(drive);
            if drive != 0 {
                state.drive_fitted(nav.day());
            }
            state.hull = [0, 0];
            state.shields = [0, 0];
            // F441: the bought row's seed and registration, and the new hull's crew
            // requirement (the members stay aboard).
            ffe_rs::ship_identity::bought(state, cache, &purchase);
            "Congratulations on your purchase. Call our upgrade department for the latest in additional equipment.".to_owned()
        }
        Err(text) => text,
    }
}

/// F444's rows for the player's ship: the statistics' mass, the drive byte
/// (`ship+0xd0`), the hull words and the damage state (thruster words and
/// damaged general bits). The date-only form is what the 0x9816/0x9817
/// templates print.
fn station_repairs(state: &Flight, scene: Option<&ModelViewer>) -> Vec<station::RepairRow> {
    let mass = scene
        .and_then(|scene| scene.ship_stats(state.ship))
        .map_or(0, |stats| u32::from(stats.price_mass));
    let date = |day: u32| {
        ffe_rs::galaxy_map::date_text(f64::from(day) * 86_400.0)
            .split(' ')
            .next()
            .unwrap_or("")
            .to_owned()
    };
    station::repairs_for(
        mass,
        state.combat.drive != 0,
        state.hull,
        state.damage.equipment,
        state.damage.damaged_thrusters(),
        &date(state.service_days[0]),
        &date(state.service_days[1]),
    )
}

/// The route marked on the enhanced map (`enhancement-12`), whether the map is open or was
/// closed on it (it is parked for the system the player is still in): the stops, in order.
/// Whether a map parked under `parked_home` may be reopened with the ship at `home`: only
/// when the ship is still in the system the map was made for.
fn reusable_at(parked_home: [i32; 3], home: [i32; 3]) -> bool {
    parked_home == home
}

/// The unit vector along the ship's nose, in the system frame.
fn nose_of(model: &OriginalFlight) -> [f64; 3] {
    model.player().motion.orientation[2].map(|v| f64::from(v) / 2_147_483_648.0)
}

/// The heading the ship lines up on before a jump to the first of `legs` (or to the chosen
/// destination when there are none): the galaxy's direction there, turned off any planet,
/// station or star it would point at (see [`ffe_rs::enhancements::hyperspace::heading`]).
fn jump_heading_for(
    nav: &Navigator,
    model: &OriginalFlight,
    legs: &[(u32, [i32; 3])],
) -> Option<[f64; 3]> {
    let from = nav.current_position()?;
    let (to_code, to) = legs
        .first()
        .copied()
        .or_else(|| nav.destination.map(|d| (d.code, d.position)))?;
    let from_code = nav.current_system_code();
    let ship = model.absolute_position();
    let obstacles: Vec<_> = nav
        .bodies
        .iter()
        .filter_map(|body| {
            ffe_rs::enhancements::hyperspace::heading::Obstacle::of(
                ship,
                body.position,
                body.radius,
            )
        })
        .collect();
    let heading = ffe_rs::enhancements::hyperspace::heading::heading(from_code, from, to_code, to);
    Some(ffe_rs::enhancements::hyperspace::heading::clear_of(
        heading, &obstacles, from_code, to_code,
    ))
}

fn marked_route(
    open: &Option<ffe_rs::enhancements::galaxy_map::EnhancedMap>,
    parked: &Option<([i32; 3], ffe_rs::enhancements::galaxy_map::EnhancedMap)>,
    home: Option<[i32; 3]>,
) -> Option<Vec<(u32, [i32; 3])>> {
    let map = open.as_ref().or_else(|| {
        parked
            .as_ref()
            .filter(|(at, _)| Some(*at) == home)
            .map(|(_, map)| map)
    })?;
    (!map.route.is_empty()).then(|| {
        map.route
            .iter()
            .map(|waypoint| (waypoint.code, waypoint.position))
            .collect()
    })
}

fn main() {
    // `--help` and `--version` need no game files, window or cache.
    if let Some(text) = ffe_rs::cli::early_answer(std::env::args_os().skip(1)) {
        println!("{text}");
        return;
    }
    // The launcher's tile pictures: no window, then exit.
    if let Some(result) = ffe_rs::launcher_pictures::answer(std::env::args_os().skip(1)) {
        if let Err(error) = result {
            eprintln!("FFE-RS ERROR: {error}");
            std::process::exit(2);
        }
        return;
    }
    if let Err(error) = run() {
        eprintln!("FFE-RS ERROR: {error}");
        // Started by double-click, the console closes on exit: keep the message
        // readable. Piped or scripted runs (no terminal on stdin) exit at once.
        if std::io::IsTerminal::is_terminal(&std::io::stdin()) {
            eprintln!("Press Enter to close.");
            let _ = std::io::stdin().read_line(&mut String::new());
        }
        std::process::exit(2);
    }
}

#[cfg(test)]
mod lifecycle_input_tests {
    use super::*;

    #[test]
    fn modern_surface_ambience_is_exclusive() {
        use ffe_rs::modern_world::Kind;
        use ffe_rs::sound::Ambient;
        assert_eq!(surface_ambience(Kind::Other, true, true), Ambient::Silent);
        assert_eq!(surface_ambience(Kind::Ice, true, true), Ambient::Wind);
        assert_eq!(surface_ambience(Kind::Ice, true, false), Ambient::Wind);
        assert_eq!(surface_ambience(Kind::Wet, false, true), Ambient::SpacePort);
        assert_eq!(surface_ambience(Kind::Wet, false, false), Ambient::Silent);
    }

    #[test]
    fn modern_cockpit_ambience_requires_a_powered_cockpit_view() {
        use ffe_rs::sound::Ambient;
        assert_eq!(cockpit_ambience(ViewMode::Front, true), Ambient::Cockpit);
        assert_eq!(cockpit_ambience(ViewMode::Rear, true), Ambient::Cockpit);
        assert_eq!(cockpit_ambience(ViewMode::Front, false), Ambient::Silent);
        assert_eq!(cockpit_ambience(ViewMode::External, true), Ambient::Silent);
        assert_eq!(cockpit_ambience(ViewMode::Missile, true), Ambient::Silent);
    }

    #[test]
    fn a_route_does_not_survive_a_jump() {
        // The map was made at `old`; a jump moved the ship to `new`. A map parked under its
        // own home is not marked as a route from the new system, and is not reused there.
        let (old, new) = ([1, 2, 3], [4, 5, 6]);
        let mut map = ffe_rs::enhancements::galaxy_map::EnhancedMap::new(old, 0);
        map.add_waypoint(7, new);
        let parked = Some((map.home, map));
        assert!(marked_route(&None, &parked, Some(new)).is_none());
        assert!(!reusable_at(parked.as_ref().unwrap().0, new));
        // Still in the same system, the route is there to edit.
        assert_eq!(
            marked_route(&None, &parked, Some(old)).map(|r| r.len()),
            Some(1)
        );
        assert!(reusable_at(parked.as_ref().unwrap().0, old));
    }

    #[test]
    fn the_loading_screen_always_ends() {
        // Pending terrain or towns keep it up...
        assert!(keep_loading(true, false, false, false));
        assert!(keep_loading(false, true, false, false));
        // ...until each one's own limit is spent.
        assert!(!keep_loading(true, false, true, false));
        assert!(!keep_loading(false, true, false, true));
        // The limits are independent: towns still settling keep the screen up
        // after the cover's limit, and a cover still arriving outlasts them.
        assert!(keep_loading(true, true, true, false));
        assert!(keep_loading(true, true, false, true));
        // A pending cover after its limit is what used to hang: it is let go.
        assert!(!keep_loading(true, true, true, true));
        // Nothing pending is nothing to wait for.
        assert!(!keep_loading(false, false, false, false));
    }

    #[test]
    fn lifecycle_transition_clears_input_and_blocks_keys_until_release() {
        let mut held_controls = input::HeldControls::default();
        held_controls.update(&[Key::Up], &[Key::Up], true);
        let mut held_since = HashMap::from([(Key::Up, Instant::now())]);
        let mut mouse_accumulator = input::MouseAccumulator::default();
        mouse_accumulator.update(input::MouseSteer {
            held: true,
            dx: 4,
            dy: -2,
        });
        let mut mouse_point = Some((20, 30));
        let mut mouse_was_down = true;
        let mut right_was_down = true;

        reset_transition_input(
            &mut held_controls,
            &[Key::Up],
            &mut held_since,
            &mut mouse_accumulator,
            &mut mouse_point,
            &mut mouse_was_down,
            &mut right_was_down,
        );

        assert!(held_controls.keys().is_empty());
        held_controls.update(&[Key::Up], &[Key::Up], true);
        assert!(
            held_controls.keys().is_empty(),
            "a held key must stay blocked"
        );
        held_controls.update(&[], &[], true);
        held_controls.update(&[Key::Up], &[Key::Up], true);
        assert_eq!(held_controls.keys(), &[Key::Up]);
        assert!(held_since.is_empty());
        assert_eq!(mouse_accumulator.packed(), 0);
        assert_eq!(mouse_point, None);
        assert!(!mouse_was_down);
        assert!(!right_was_down);
    }

    #[test]
    fn the_rip_screen_restarts_on_a_fresh_click_or_key_only() {
        // No input: F917 plays its full loop and the intro follows.
        assert!(!game_over_restart_edge(false, false, false));
        // A left button already held when the screen appeared is not a click;
        // a fresh press on the RIP screen is.
        assert!(!game_over_restart_edge(false, true, true));
        assert!(game_over_restart_edge(false, true, false));
        // Any fresh key press restarts, with or without the mouse.
        assert!(game_over_restart_edge(true, false, false));
        assert!(game_over_restart_edge(true, true, true));
    }

    #[test]
    fn the_rip_screen_restart_skips_the_intro() {
        // Default: F917's end returns to the front end (the intro).
        assert!(game_over_shows_intro(false, false, false));
        // The restart shortcut goes straight to the new-game reset.
        assert!(!game_over_shows_intro(true, false, false));
        // `--skip-intro` and the scripted captures keep their old path.
        assert!(!game_over_shows_intro(false, true, false));
        assert!(!game_over_shows_intro(false, false, true));
    }
}
