//! Game-event sound cues and music, the port's side of the original's
//! `F1906`/`F1907`/`F1908` effects and `F1902`/`F1903`/`F1904` music.
//!
//! The original never calls a sample by name. A game routine pushes a sample
//! table index and calls `F1906` (default level 63) or `F1907` (log volume from
//! the object's `+0x88` byte); `F1908` gates the special cases and forwards the
//! index to the platform mixer. This module keeps that shape: the game posts a
//! [`Cue`], the cue resolves to the original's sample-table index, and the
//! [`Audio`](crate::audio::Audio) player receives `play_sample(index, level,
//! pitch)`.
//!
//! Music follows `F1902`: [`GameAudio`] holds the scene rules and calls
//! `play_song(index)` or `play_song(-1)` for the source's random selector. Cache
//! v29 supplies all 17 songs (v28 supplies song 0 only), and the numbered table
//! lives in `ffe_audio::SONGS`/`docs/notes/music.md`.
//!
//! Two implementation notes:
//!
//! - The effect mixer (`ffe_audio::Mixer`) decodes the cache WAVs and mixes 16
//!   voices. The system engine opens a WinMM `waveOut` device and installs the
//!   cache's `base:effect/*` payloads; a missing device (and every test/capture)
//!   falls back to the same mixer headless. The cue mapping and event wiring are
//!   independent of the device.
//! - The continuous engine/station/wind beds are one-shot cue calls here. The
//!   original re-sends `0x0f`/`0x10` with `F1910`/volume envelopes and loops a
//!   50-copy sample; the mixer implements the loop count, but the port does not
//!   yet drive the envelope from the flight state.
//!
//! Citations are to `jjffe-master/ffe.asm`; sample names are the `FX/*.RAW`
//! table in `win32/w32sound.cpp` (`pSoundSampleDescs`).

use crate::art_source::ArtSource;
use crate::audio::{
    Audio, AudioEngine, AudioSettings, EffectLibrary, MusicLibrary, SoundFlags, EFFECT_NAMES,
    SONG_NAMES,
};
use crate::prefs::Prefs;
use ffe_content::VerifiedCache;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

/// `F1906`'s fixed level (`push dword 0x3f`): the default for a cue that the
/// original plays with `F1906`.
pub const DEFAULT_LEVEL: u8 = 0x3f;

/// The original sample-table indices (`pSoundSampleDescs`, 40 entries). The
/// files are `FX/<name>.RAW`; the cache stores them as `audio/fx/<name>.wav`.
pub mod sample {
    /// `shipexp`: ship destruction (`F942`, `F937`).
    pub const SHIP_EXPLOSION: u8 = 0x05;
    /// `missexpl`: missile/mine explosion (`F719`, `F720`).
    pub const MISSILE_EXPLOSION: u8 = 0x06;
    /// `laser1`: player laser bank 0..3 (`F930`).
    pub const LASER_1: u8 = 0x0a;
    /// `laser2`: player laser bank 4..15 (`F930`).
    pub const LASER_2: u8 = 0x0b;
    /// `airopen`: airlock/door/collision (`F745`, `F1056`).
    pub const AIRLOCK: u8 = 0x0c;
    /// `wind`: atmosphere wind (`F1014`).
    pub const WIND: u8 = 0x0e;
    /// `station`: engine noise bed, voice 1 (`F1092`).
    pub const ENGINE: u8 = 0x0f;
    /// `station`: space-station ambience, voice 2 (`F1910`).
    pub const STATION: u8 = 0x10;
    /// `airopen`: door/airlock (`F1026`).
    pub const AIRLOCK_INNER: u8 = 0x12;
    /// `airopen`: docking/airlock approach (`F1019`, `F1024`, `F1029`).
    pub const DOCKING: u8 = 0x13;
    /// `bip`: icon/UI beep (`F150`, `F209`, `F216`, `F361`, `F1056`).
    pub const BIP: u8 = 0x14;
    /// `bip`: the second selection beep (`F380`, `F983`, `F1059`..`F1065`).
    pub const BIP_2: u8 = 0x15;
    /// `bong`: message/notification (`F351`).
    pub const BONG: u8 = 0x16;
    /// `ecm`: ECM (`F935`).
    pub const ECM: u8 = 0x19;
    /// `necm`: naval ECM (`F935`).
    pub const NAVAL_ECM: u8 = 0x1a;
    /// `shipexp`: ship destroyed by energy damage (`F937`).
    pub const SHIP_EXPLOSION_ENERGY: u8 = 0x1b;
    /// `missexpl`: shields absorb a missile/laser hit (`F953`).
    pub const MISSILE_EXPLOSION_SHIELD: u8 = 0x1c;
    /// `damage`: hull/energy damage (`F953`).
    pub const DAMAGE: u8 = 0x1d;
    /// `siren`: battle alert/player hit (`F750`, `F941`).
    pub const SIREN: u8 = 0x1e;
    /// `boom`: large explosion (`F942`, mass >= 0xa).
    pub const BOOM: u8 = 0x1f;
    /// `launch`: launch/escape pod (`F291`, `F941`, `F1098`).
    pub const LAUNCH: u8 = 0x20;
    /// `hype`: hyperspace (`F908`).
    pub const HYPERSPACE: u8 = 0x21;
    /// `wind`: the second wind voice (`F1908`'s random second call).
    pub const WIND_2: u8 = 0x25;
    /// `camera`: view change (`F1125`).
    pub const CAMERA: u8 = 0x27;
}

/// A game event that has an original sample cue. The variants are named after
/// the situation, not the file, because several indices share `airopen` and
/// `shipexp`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cue {
    /// F1056's `u`: the undercarriage motor (`0x0c`).
    Undercarriage,
    /// A GUI button/hot-area click (`F150`, `F209`, `F216`, `F361`, `F1056`).
    UiBeep,
    /// A selection/icon change (`F380`, `F983`, `F1059`..`F1065`).
    UiBeep2,
    /// A message/notification on an object event (`F351`).
    Message,
    /// The player's laser. `bank` is the original's
    /// `(DATA_008836 & 0x78) >> 3`: 0..3 is `laser1`, 4..15 `laser2`.
    Laser { bank: u8 },
    /// ECM activation (`F935`).
    Ecm,
    /// Naval ECM activation (`F935`).
    NavalEcm,
    /// A missile/object launch (`F291`).
    MissileLaunch,
    /// F1054's chaff dispenser (`0x14`, the `bip` sample).
    Chaff,
    /// A missile/mine explosion (`F719`, `F720`, `F953`).
    MissileExplosion,
    /// A ship destroyed by hull damage (`F937`, `F942`).
    ShipExplosion,
    /// The larger `boom` a destroyed hull of mass >= 0xa gets (`F942`).
    LargeExplosion,
    /// Hull/energy damage (`F953`).
    HullDamage,
    /// Shields absorb a hit (`F953`).
    ShieldHit,
    /// Battle alert or the player being hit (`F750`, `F941`).
    Siren,
    /// Undock/launch (`F1098`); `F941`'s escape launch uses the same sample.
    Launch,
    /// Hyperspace (`F908`).
    Hyperspace,
    /// A camera/view change (`F1125`).
    Camera,
    /// An airlock/door (`F745`, `F1019`, `F1024`, `F1026`, `F1029`).
    Door,
    /// A docking/landing transition (`F1088`, `F1019`).
    Docking,
    /// The engine-noise bed (`F1092`).
    Engine,
    /// The station-ambience bed (`F1910`).
    Station,
    /// Atmospheric wind (`F1014`).
    Wind,
}

/// One resolved effect call: the original table index, the linear level and
/// the pitch argument (`-1` is the 22,050 Hz default, as `F1908` passes).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct CueSample {
    pub code: u8,
    pub level: u8,
    pub pitch: i32,
}

impl Cue {
    /// Resolve this cue to the original's sample call. `None` means the
    /// original's user switch suppresses it (`F1908`'s `DATA_009028`,
    /// `DATA_009030`, `DATA_009032`, `DATA_009034`, `DATA_009036`) or the cue
    /// is a deliberately silent scene marker.
    ///
    /// `AudioSettings::effects_on` and the effects volume are applied by the
    /// player, not here, exactly as `F1908` checks `DATA_009028` before the
    /// per-sample switches.
    pub fn sample(self, flags: SoundFlags) -> Option<CueSample> {
        let (code, pitch) = match self {
            Self::UiBeep => {
                if !flags.icon_beeps {
                    return None;
                }
                (sample::BIP, -1)
            }
            Self::UiBeep2 => (sample::BIP_2, -1),
            Self::Message => (sample::BONG, -1),
            Self::Laser { bank } => {
                if bank < 4 {
                    (sample::LASER_1, -1)
                } else {
                    (sample::LASER_2, -1)
                }
            }
            Self::Ecm => (sample::ECM, -1),
            Self::NavalEcm => (sample::NAVAL_ECM, -1),
            Self::MissileLaunch | Self::Launch => (sample::LAUNCH, -1),
            Self::Chaff => (sample::BIP, -1),
            Self::MissileExplosion => (sample::MISSILE_EXPLOSION, -1),
            Self::ShipExplosion => (sample::SHIP_EXPLOSION, -1),
            Self::LargeExplosion => (sample::BOOM, -1),
            Self::HullDamage => (sample::DAMAGE, -1),
            Self::ShieldHit => (sample::MISSILE_EXPLOSION_SHIELD, -1),
            Self::Siren => (sample::SIREN, -1),
            Self::Hyperspace => (sample::HYPERSPACE, -1),
            Self::Camera => (sample::CAMERA, -1),
            Self::Door => (sample::DOCKING, -1),
            Self::Docking => (sample::DOCKING, -1),
            Self::Undercarriage => (sample::AIRLOCK, -1),
            Self::Engine => {
                if !flags.engine_sound {
                    return None;
                }
                (sample::ENGINE, -1)
            }
            Self::Station => {
                if !flags.space_station {
                    return None;
                }
                (sample::STATION, -1)
            }
            Self::Wind => {
                if !flags.wind_noise {
                    return None;
                }
                (sample::WIND, -1)
            }
        };
        Some(CueSample {
            code,
            level: DEFAULT_LEVEL,
            pitch,
        })
    }
}

/// `F1907`'s logarithmic volume: clamp negative to 0, `>> 2`, then
/// `0x3f >> shift`. `0 -> 63`, `4 -> 31`, `8 -> 15`, `12 -> 7`, `16 -> 3`,
/// `20 -> 1`, `>= 24 -> 0`.
pub fn log_volume(logvol: i16) -> u8 {
    let logvol = logvol.max(0) as u32;
    let shift = logvol >> 2;
    if shift >= 8 {
        0
    } else {
        DEFAULT_LEVEL >> shift
    }
}

/// The first burst of a multi-burst alarm clip, with a short fade at the cut.
/// The supplied claxon holds three bursts and the game already fires the
/// original's three siren triggers, so one burst is what its sample should be.
fn first_burst(pcm: Vec<i16>) -> Vec<i16> {
    const WINDOW: usize = 220; // 10 ms at the mixer's rate
    const GAP: usize = 15; // 150 ms of quiet ends the burst
    if pcm.len() <= WINDOW * (GAP + 1) {
        return pcm;
    }
    let levels: Vec<f64> = pcm
        .chunks(WINDOW)
        .map(|chunk| {
            (chunk.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>() / chunk.len() as f64).sqrt()
        })
        .collect();
    let loudest = levels.iter().copied().fold(0.0, f64::max);
    if loudest <= 0.0 {
        return pcm;
    }
    let threshold = loudest * 0.15;
    let (mut quiet, mut started) = (0, false);
    for (index, level) in levels.iter().enumerate() {
        if *level >= threshold {
            started = true;
            quiet = 0;
        } else if started {
            quiet += 1;
            if quiet >= GAP {
                let end = ((index + 1 - GAP) * WINDOW).min(pcm.len());
                let mut kept = pcm[..end].to_vec();
                let fade = WINDOW.min(kept.len());
                let start = kept.len() - fade;
                for (i, value) in kept[start..].iter_mut().enumerate() {
                    *value = (f32::from(*value) * (1.0 - i as f32 / fade as f32)) as i16;
                }
                return kept;
            }
        }
    }
    pcm
}

/// The game-facing cue and music director. It owns the [`Audio`] player so the
/// game loop has one object, and keeps the original's scene rules (F232, F750,
/// F908/F656, F1048, F1094, F919) in one testable place.
pub struct GameAudio {
    audio: Box<dyn Audio>,
    /// F919: the front end restarts song 0 whenever it finishes.
    front_end: bool,
    /// The front end's theme: song 0, or the Elite II intro's.
    front_end_song: i16,
    /// F750/F770: a battle is in progress (song 14 / silence when it ends).
    battle: bool,
    /// `enhancement-29`'s weapon sounds.
    weapons: WeaponSounds,
    /// `enhancement-31`'s ambient beds and thunder claps.
    ambient: AmbientSounds,
    /// The missile warning and tracking beeps.
    missiles: MissileBeeps,
    /// The owner's claxon replaced the `siren` sample. It is a whole alarm
    /// sequence, so one trigger plays it, not the original's three.
    alert_claxon: bool,
    /// The claxon's length in seconds and how much of it is still running.
    claxon_seconds: f64,
    claxon_left: f64,
}

/// `enhancement-29`'s clips (`assets/Sounds/weapons/`, shipped in `asset.bin`):
/// the 1MW pulse laser, the 5MW pulse laser, the ECM burst and the beam's loop. They are
/// David Dumais Audio's (`docs/THIRD_PARTY.md`), converted to mono 16-bit WAV at the
/// mixer's rate; they are not original game data.
pub const WEAPON_FILES: [&str; 4] = [
    "Sounds/weapons/pulse_low.wav",
    "Sounds/weapons/pulse_high.wav",
    "Sounds/weapons/ecm.wav",
    "Sounds/weapons/beam.wav",
];
/// The interface click (`enhancement-29`): the button and selection cues.
pub const CLICK_FILE: &str = "Sounds/interface/click.wav";
/// The new-message click (`enhancement-29`): the message cue, in place of `bong`.
pub const MESSAGE_FILE: &str = "Sounds/interface/message.wav";
/// The docking and landing power-down (`enhancement-29`): `Cue::Docking`, in place of `airopen`.
pub const DOCKING_FILE: &str = "Sounds/docking/power_down.wav";
/// Owner-supplied alert claxon, replacing the original `siren` effect sample.
pub const ALERT_CLAXON_FILE: &str = "Sounds/alerts/claxon.wav";
/// The undercarriage gear up and gear down (`enhancement-29`): F1056's motor, in place of `airopen`.
pub const GEAR_FILES: [&str; 2] = [
    "Sounds/undercarriage/gear_up.wav",
    "Sounds/undercarriage/gear_down.wav",
];
/// The mixer layer the beam's loop plays on (the hyperspace clips use 0 to 2).
const BEAM_LAYER: usize = 3;
/// `enhancement-31`'s ambient beds (`assets/Sounds/ambient/`, shipped in `asset.bin`):
/// the cockpit hum, the wind, a surface starport and an orbital station.
pub const AMBIENT_FILES: [&str; 4] = [
    "Sounds/ambient/cockpit_hum.wav",
    "Sounds/ambient/wind.wav",
    "Sounds/ambient/space_port.wav",
    "Sounds/ambient/station_hum.wav",
];
/// The owner's thunder claps (`assets/Sounds/thunder/`). The first replaces the
/// synthesized `modern-thunder` sample; the rest are extra one-shots.
pub const THUNDER_FILES: [&str; 4] = [
    "Sounds/thunder/clap_1.wav",
    "Sounds/thunder/clap_2.wav",
    "Sounds/thunder/clap_3.wav",
    "Sounds/thunder/clap_4.wav",
];
/// The boost roar, if the owner supplies one; the synthesized sample is the fallback.
pub const BOOST_FILE: &str = "Sounds/engine/boost.wav";
/// All ambient loops share one layer (0 to 2 are hyperspace, 3 is the beam).
const AMBIENT_LAYER: usize = 4;
/// A beam fires every frame it is held (F930 sets no refire delay), so its loop keeps
/// playing until this long passes without a shot ...
const BEAM_HOLD: f64 = 0.15;
/// ... and then fades out over this long.
const BEAM_FADE: f64 = 0.12;

/// `enhancement-29`: Modern's own laser and ECM sounds in place of `laser1`, `laser2`,
/// `ecm` and `necm`. A pulse shot and an ECM burst are one-shot mixer samples (they can
/// overlap, as the original's do); a beam is one looping layer that plays while any beam
/// keeps firing. A clip that is missing leaves its cue on the original sample.
#[derive(Debug, Default)]
pub struct WeaponSounds {
    /// The feature is on this frame (Modern graphics).
    on: bool,
    /// Which of the pulse low, pulse high, ECM and click samples were installed.
    samples: [bool; 4],
    /// The new-message click was installed.
    message: bool,
    /// The docking power-down was installed.
    docking: bool,
    /// The gear up and gear down clips were installed.
    gear: [bool; 2],
    beam: Option<Arc<Vec<i16>>>,
    /// Seconds since the last beam shot while the loop plays.
    beam_idle: Option<f64>,
}

impl WeaponSounds {
    /// Read the clips from the project's art. The one-shot clips go into `effects` under
    /// [`ffe_audio::mixer::MODERN_SAMPLE_NAMES`]; an unreadable one is reported and skipped.
    pub fn load(art: &ArtSource, effects: &mut EffectLibrary) -> Self {
        let read = |name: &str| -> Option<Vec<i16>> {
            let bytes = art.read(name)?;
            crate::enhancements::hyperspace::sound::read_wav(&bytes)
                .map_err(|error| eprintln!("weapon sound {name}: {error}"))
                .ok()
        };
        let mut sounds = Self::default();
        for (index, file) in WEAPON_FILES[..3].iter().enumerate() {
            if let Some(pcm) = read(file) {
                effects.insert_sample(
                    ffe_audio::mixer::MODERN_SAMPLE_NAMES[index + 1],
                    ffe_audio::mixer::EffectSample {
                        pcm,
                        sample_rate: ffe_audio::mixer::SAMPLE_RATE,
                    },
                );
                sounds.samples[index] = true;
            }
        }
        sounds.beam = read(WEAPON_FILES[3]).map(Arc::new);
        if let Some(pcm) = read(CLICK_FILE) {
            effects.insert_sample(
                ffe_audio::mixer::MODERN_SAMPLE_NAMES[7],
                ffe_audio::mixer::EffectSample {
                    pcm,
                    sample_rate: ffe_audio::mixer::SAMPLE_RATE,
                },
            );
            sounds.samples[3] = true;
        }
        if let Some(pcm) = read(MESSAGE_FILE) {
            effects.insert_sample(
                ffe_audio::mixer::MODERN_SAMPLE_NAMES[8],
                ffe_audio::mixer::EffectSample {
                    pcm,
                    sample_rate: ffe_audio::mixer::SAMPLE_RATE,
                },
            );
            sounds.message = true;
        }
        if let Some(pcm) = read(DOCKING_FILE) {
            effects.insert_sample(
                ffe_audio::mixer::MODERN_SAMPLE_NAMES[9],
                ffe_audio::mixer::EffectSample {
                    pcm,
                    sample_rate: ffe_audio::mixer::SAMPLE_RATE,
                },
            );
            sounds.docking = true;
        }
        for (index, file) in GEAR_FILES.iter().enumerate() {
            if let Some(pcm) = read(file) {
                effects.insert_sample(
                    ffe_audio::mixer::MODERN_SAMPLE_NAMES[10 + index],
                    ffe_audio::mixer::EffectSample {
                        pcm,
                        sample_rate: ffe_audio::mixer::SAMPLE_RATE,
                    },
                );
                sounds.gear[index] = true;
            }
        }
        sounds
    }

    /// The Modern sample that replaces a one-shot cue, when it is on and installed.
    fn sample(&self, cue: Cue) -> Option<u8> {
        use ffe_audio::mixer::{ECM_SAMPLE, PULSE_HIGH_SAMPLE, PULSE_LOW_SAMPLE};
        let (slot, code) = match cue {
            // The `(code & 0x78) >> 3` index: 1 is the 1MW pulse, 2 the 5MW pulse.
            Cue::Laser { bank } if bank < 2 => (0, PULSE_LOW_SAMPLE),
            Cue::Laser { bank } if bank < 4 => (1, PULSE_HIGH_SAMPLE),
            Cue::Ecm | Cue::NavalEcm => (2, ECM_SAMPLE),
            _ => return None,
        };
        (self.on && self.samples[slot]).then_some(code)
    }
}

/// The single ambient loop for the current scene.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Ambient {
    #[default]
    Silent,
    Cockpit,
    Wind,
    SpacePort,
    Station,
}

impl Ambient {
    fn bed(self) -> Option<(usize, u8)> {
        match self {
            Self::Silent => None,
            Self::Cockpit => Some((0, 18)),
            Self::Wind => Some((1, 26)),
            Self::SpacePort => Some((2, 48)),
            Self::Station => Some((3, 48)),
        }
    }
}

/// `enhancement-31`: the owner's ambient beds and thunder claps (`assets/Sounds/`,
/// shipped in `asset.bin`). The beds are long mono loops played on their own mixer layers,
/// faded by level; the thunder claps are one-shot samples chosen by a strike's key. A clip
/// that is missing simply leaves its bed silent (the thunder keeps the synthesized sample).
#[derive(Debug, Default)]
pub struct AmbientSounds {
    /// The feature is on this frame (Modern graphics).
    on: bool,
    /// Whether the missing-bed report has been made, so the log is not spammed.
    reported: bool,
    /// The looping beds, in [`AMBIENT_FILES`] order.
    beds: [Option<Arc<Vec<i16>>>; 4],
    /// Which thunder claps are installed; 0 is always playable (the synth fallback).
    thunder: [bool; 4],
    playing: Ambient,
}

impl AmbientSounds {
    /// Read the clips from the project's art. The thunder claps go into `effects` under
    /// [`ffe_audio::mixer::MODERN_SAMPLE_NAMES`]; the beds stay here to be looped.
    pub fn load(art: &ArtSource, effects: &mut EffectLibrary) -> Self {
        let read = |name: &str| -> Option<Arc<Vec<i16>>> {
            let bytes = art.read(name)?;
            crate::enhancements::hyperspace::sound::read_wav(&bytes)
                .map_err(|error| eprintln!("ambient sound {name}: {error}"))
                .map(Arc::new)
                .ok()
        };
        let mut sounds = Self {
            beds: AMBIENT_FILES.map(read),
            // The synthesized thunder is installed by `cached_effects`.
            thunder: [true, false, false, false],
            ..Self::default()
        };
        let names = [
            "modern-thunder",
            "modern-thunder-2",
            "modern-thunder-3",
            "modern-thunder-4",
        ];
        for (index, (file, name)) in THUNDER_FILES.iter().zip(names).enumerate() {
            let Some(pcm) = read(file) else {
                continue;
            };
            effects.insert_sample(
                name,
                ffe_audio::mixer::EffectSample {
                    pcm: (*pcm).clone(),
                    sample_rate: ffe_audio::mixer::SAMPLE_RATE,
                },
            );
            sounds.thunder[index] = true;
        }
        if let Some(pcm) = read(BOOST_FILE) {
            effects.insert_sample(
                "modern-boost",
                ffe_audio::mixer::EffectSample {
                    pcm: (*pcm).clone(),
                    sample_rate: ffe_audio::mixer::SAMPLE_RATE,
                },
            );
        }
        sounds
    }

    /// The thunder clap for a strike `key`: one of the installed claps, or the
    /// synthesized one.
    pub fn thunder(&self, key: u32) -> u8 {
        let pick = key as usize % 4;
        let pick = if self.thunder[pick] { pick } else { 0 };
        ffe_audio::mixer::THUNDER_SAMPLES[pick]
    }
}

/// The missile beep alarms: the closest range of each and the countdown to its
/// next beep. A range of `None` is a silent alarm.
#[derive(Debug, Default)]
struct MissileBeeps {
    incoming: Option<f64>,
    outgoing: Option<f64>,
    warning_in: f64,
    track_in: f64,
}

/// The gap between missile beeps at `range` metres: slow far out, quick close in.
fn beep_interval(range: f64) -> f64 {
    const FAR: f64 = 60_000.0;
    const NEAR: f64 = 300.0;
    const SLOW: f64 = 0.9;
    const FAST: f64 = 0.07;
    let t = ((range - NEAR) / (FAR - NEAR)).clamp(0.0, 1.0);
    FAST + (SLOW - FAST) * t.sqrt()
}

impl GameAudio {
    /// Wrap any player. Tests pass a recording implementation; the game passes
    /// [`AudioEngine::system`] or [`AudioEngine::silent`].
    pub fn new(audio: impl Audio + 'static) -> Self {
        Self {
            audio: Box::new(audio),
            front_end: false,
            front_end_song: 0,
            battle: false,
            weapons: WeaponSounds::default(),
            ambient: AmbientSounds::default(),
            missiles: MissileBeeps::default(),
            alert_claxon: false,
            claxon_seconds: 0.0,
            claxon_left: 0.0,
        }
    }

    /// The normal game engine: the WinMM system synth when a device opens,
    /// silence otherwise. Never fails. It has no effect samples; the game uses
    /// [`Self::from_cache`], so the cache's WAVs are installed.
    pub fn from_game_dir(game_dir: impl AsRef<Path>) -> Self {
        Self::new(AudioEngine::system(MusicLibrary::from_game_dir(game_dir)))
    }

    /// The normal game engine with the cache's decoded effects and the
    /// launcher's pre-rendered `music.bin`. Missing bundles are reported; the
    /// launcher owns first-run generation.
    ///
    /// `art` is the project's art (`asset.bin` or the `assets` folders): weapon and ambient
    /// sounds are read from it, and the alert claxon replaces the `siren` effect when present.
    pub fn from_cache(
        root: impl AsRef<Path>,
        cache: &VerifiedCache,
        art: Option<&ArtSource>,
    ) -> Self {
        let root = root.as_ref();
        let mut effects = cached_effects(cache);
        let mut claxon_seconds = 0.0;
        if let Some(bytes) = art.and_then(|art| art.read(ALERT_CLAXON_FILE)) {
            match crate::enhancements::hyperspace::sound::read_wav(&bytes) {
                Ok(pcm) => {
                    // The supplied clip is a three-burst alarm; the game fires
                    // the original's three siren triggers itself, so one burst
                    // is all this sample should be.
                    let pcm = first_burst(pcm);
                    claxon_seconds = pcm.len() as f64 / f64::from(ffe_audio::mixer::SAMPLE_RATE);
                    effects.insert_sample(
                        "siren",
                        ffe_audio::mixer::EffectSample {
                            pcm,
                            sample_rate: ffe_audio::mixer::SAMPLE_RATE,
                        },
                    );
                }
                Err(error) => eprintln!("alert sound {ALERT_CLAXON_FILE}: {error}"),
            }
        }
        let weapons = art
            .map(|art| WeaponSounds::load(art, &mut effects))
            .unwrap_or_default();
        let ambient = art
            .map(|art| AmbientSounds::load(art, &mut effects))
            .unwrap_or_default();
        let mut audio = Self::new(AudioEngine::system_with_effects_from_music_bin(
            cached_music(root, cache),
            effects,
            &root.join("music.bin"),
        ));
        audio.weapons = weapons;
        audio.ambient = ambient;
        audio.alert_claxon = claxon_seconds > 0.0;
        audio.claxon_seconds = claxon_seconds;
        audio
    }

    /// The closest ranges in metres of a missile chasing the player and of one
    /// of the player's missiles chasing its target; `None` clears that alarm.
    /// The beeps quicken as either range closes.
    pub fn missile_ranges(&mut self, incoming: Option<f64>, outgoing: Option<f64>) {
        if incoming.is_some() && self.missiles.incoming.is_none() {
            self.missiles.warning_in = 0.0;
        }
        if outgoing.is_some() && self.missiles.outgoing.is_none() {
            self.missiles.track_in = 0.0;
        }
        self.missiles.incoming = incoming;
        self.missiles.outgoing = outgoing;
    }

    /// One frame of the missile beeps: each alarm beeps at its range's interval.
    fn tick_missile_beeps(&mut self, elapsed: f64) {
        if !self.weapons.on {
            self.missiles = MissileBeeps::default();
            return;
        }
        let elapsed = elapsed.max(0.0);
        if let Some(range) = self.missiles.incoming {
            self.missiles.warning_in -= elapsed;
            if self.missiles.warning_in <= 0.0 {
                self.missiles.warning_in = beep_interval(range);
                self.audio
                    .play_sample(ffe_audio::mixer::MISSILE_WARNING_SAMPLE, DEFAULT_LEVEL, -1);
            }
        } else {
            self.missiles.warning_in = 0.0;
        }
        if let Some(range) = self.missiles.outgoing {
            self.missiles.track_in -= elapsed;
            if self.missiles.track_in <= 0.0 {
                self.missiles.track_in = beep_interval(range);
                self.audio
                    .play_sample(ffe_audio::mixer::MISSILE_TRACK_SAMPLE, DEFAULT_LEVEL, -1);
            }
        } else {
            self.missiles.track_in = 0.0;
        }
    }

    /// The undercarriage motor (F1056's `u`): Modern's gear up or gear down clip for the
    /// new state (`down` is the gear now down), else the original's cue.
    pub fn play_gear(&mut self, down: bool) -> bool {
        if self.weapons.on && self.weapons.gear[usize::from(down)] {
            let code = if down {
                ffe_audio::mixer::GEAR_DOWN_SAMPLE
            } else {
                ffe_audio::mixer::GEAR_UP_SAMPLE
            };
            self.audio.play_sample(code, DEFAULT_LEVEL, -1);
            return true;
        }
        self.play(Cue::Undercarriage)
    }

    /// `enhancement-29`, set every frame: Modern's weapon sounds replace the original
    /// laser and ECM samples. Turning it off stops a beam's loop.
    pub fn set_weapon_sounds(&mut self, on: bool) {
        self.weapons.on = on;
        if !on && self.weapons.beam_idle.take().is_some() {
            self.audio.stop_layer(BEAM_LAYER);
        }
    }

    /// `enhancement-31`, set once: Modern's ambient beds and the owner's thunder
    /// claps. Turning it off stops every bed.
    pub fn set_ambient_sounds(&mut self, on: bool) {
        self.ambient.on = on;
        if on && !self.ambient.reported {
            self.ambient.reported = true;
            for (file, bed) in AMBIENT_FILES.iter().zip(&self.ambient.beds) {
                if bed.is_none() {
                    eprintln!("ambient sound {file}: not loaded; its bed stays silent");
                }
            }
        }
        if !on {
            self.stop_ambience();
        }
    }

    fn stop_ambience(&mut self) {
        if self.ambient.playing != Ambient::Silent {
            self.audio.stop_layer(AMBIENT_LAYER);
            self.ambient.playing = Ambient::Silent;
        }
    }

    /// Start or switch the Modern ambient loop. A missing clip leaves the layer silent.
    pub fn set_ambience(&mut self, wanted: Ambient) {
        if !self.ambient.on {
            self.stop_ambience();
            return;
        }
        if !self.uses_legacy_station_ambience(wanted) {
            self.audio.stop_sample(sample::STATION);
        }
        if wanted == self.ambient.playing {
            return;
        }
        self.stop_ambience();
        if let Some((index, level)) = wanted.bed() {
            if let Some(pcm) = self.ambient.beds[index].clone() {
                self.audio.play_layer(AMBIENT_LAYER, pcm, level, 1.0, true);
                self.ambient.playing = wanted;
            }
        }
    }

    fn uses_legacy_station_ambience(&self, wanted: Ambient) -> bool {
        !self.ambient.on
            || (matches!(wanted, Ambient::SpacePort | Ambient::Station)
                && wanted
                    .bed()
                    .is_some_and(|(index, _)| self.ambient.beds[index].is_none()))
    }

    /// Keep the original cue in Classic, or at a port or station missing its WAV.
    pub fn play_station_ambience(&mut self, wanted: Ambient) {
        if self.uses_legacy_station_ambience(wanted) {
            self.play(Cue::Station);
        }
    }

    /// `enhancement-29`'s beam: start the loop, or keep it playing, for one beam shot.
    fn beam_shot(&mut self, level: u8) -> bool {
        let Some(beam) = self.weapons.beam.clone().filter(|_| self.weapons.on) else {
            return false;
        };
        if self.weapons.beam_idle.is_some() {
            self.audio.set_layer_fade(BEAM_LAYER, level, 1.0);
        } else {
            self.audio.play_layer(BEAM_LAYER, beam, level, 1.0, true);
        }
        self.weapons.beam_idle = Some(0.0);
        true
    }

    /// No device, for captures and the smoke test. Cues are no-ops; music is
    /// silent; nothing in the game or its tests depends on a device.
    pub fn silent(game_dir: impl AsRef<Path>) -> Self {
        Self::new(AudioEngine::silent(MusicLibrary::from_game_dir(game_dir)))
    }

    pub fn audio(&self) -> &dyn Audio {
        &*self.audio
    }

    pub fn audio_mut(&mut self) -> &mut dyn Audio {
        &mut *self.audio
    }

    pub fn settings(&self) -> AudioSettings {
        self.audio.settings()
    }

    pub fn set_settings(&mut self, settings: AudioSettings) {
        self.audio.set_settings(settings);
    }

    pub fn flags(&self) -> SoundFlags {
        self.audio.sound_flags()
    }

    pub fn set_flags(&mut self, flags: SoundFlags) {
        self.audio.set_sound_flags(flags);
    }

    /// Set the port-extension volumes (`0..=100`). The original only has the
    /// on/off switches, so this is for a preferences page that adds sliders.
    pub fn set_volumes(&mut self, music_volume: u8, effects_volume: u8) {
        let mut settings = self.audio.settings();
        settings.music_volume = music_volume;
        settings.effects_volume = effects_volume;
        self.audio.set_settings(settings.clamped());
    }

    /// Apply the ESC "Sound Effects" page to the player. The ten rows map
    /// element-for-element to `DATA_009028..009037` (the original's order in
    /// `DATA_004965`).
    pub fn apply_prefs(&mut self, prefs: &Prefs) {
        let previous = self.audio.sound_flags();
        let mut flags = previous;
        flags.engine_sound = prefs.sound[2];
        flags.music_after_hyperspace = prefs.sound[3];
        flags.space_station = prefs.sound[4];
        flags.docking_music = prefs.sound[5];
        flags.wind_noise = prefs.sound[6];
        flags.music_in_battles = prefs.sound[7];
        flags.icon_beeps = prefs.sound[8];
        flags.continuous_music = prefs.sound[9];
        // F215: the music list's choices; turning off the song that is playing
        // stops it.
        for (index, on) in prefs.songs.iter().enumerate() {
            flags.set_song_enabled(index, *on);
        }
        let stopped = self
            .audio
            .current_song()
            .is_some_and(|song| previous.song_enabled(song) && !flags.song_enabled(song));

        let mut settings = self.audio.settings();
        settings.effects_on = prefs.sound[0];
        settings.music_on = prefs.sound[1];
        self.audio.set_sound_flags(flags);
        self.audio.set_settings(settings.clamped());
        if stopped {
            self.audio.stop_song();
        }

        // F216's action 0x8a: turning continuous music on chooses a song.
        if !previous.continuous_music && flags.continuous_music {
            let _ = self.audio.play_song(-1);
        }
    }

    /// Post a cue at `F1906`'s default level.
    pub fn play(&mut self, cue: Cue) -> bool {
        self.play_level(cue, DEFAULT_LEVEL)
    }

    /// Post a cue at an explicit linear level (0..=63, as `F1908` receives).
    pub fn play_level(&mut self, cue: Cue, level: u8) -> bool {
        // The owner's claxon already contains the original's three siren bursts,
        // so the repeated F750/F941 triggers play it once, not three times over.
        if cue == Cue::Siren && self.alert_claxon {
            if self.claxon_left > 0.0 {
                return false;
            }
            self.claxon_left = self.claxon_seconds;
        }
        if let Cue::Laser { bank: 4.. } = cue {
            if self.beam_shot(level) {
                return true;
            }
        }
        // The button and selection clicks become Modern's click. The button click keeps
        // its "Icon beeps" switch (F1908's DATA_009036).
        if cue == Cue::Docking && self.weapons.on && self.weapons.docking {
            self.audio
                .play_sample(ffe_audio::mixer::DOCKING_SAMPLE, level, -1);
            return true;
        }
        if cue == Cue::Message && self.weapons.on && self.weapons.message {
            self.audio
                .play_sample(ffe_audio::mixer::MESSAGE_SAMPLE, level, -1);
            return true;
        }
        if matches!(cue, Cue::UiBeep | Cue::UiBeep2) && self.weapons.on && self.weapons.samples[3] {
            if cue == Cue::UiBeep && !self.audio.sound_flags().icon_beeps {
                return false;
            }
            self.audio
                .play_sample(ffe_audio::mixer::CLICK_SAMPLE, level, -1);
            return true;
        }
        if let Some(code) = self.weapons.sample(cue) {
            self.audio.play_sample(code, level, -1);
            return true;
        }
        let Some(sample) = cue.sample(self.audio.sound_flags()) else {
            return false;
        };
        self.audio.play_sample(sample.code, level, sample.pitch);
        true
    }

    /// The Modern engine's weather: thunder after a lightning flash, one of the
    /// owner's claps chosen by the strike's `key` (`enhancement-31`).
    pub fn weather_thunder(&mut self, key: u32, level: u8) {
        self.audio.play_sample(self.ambient.thunder(key), level, -1);
    }

    /// The boost's ignition roar (the owner's clip when present, else the
    /// synthesized one). One shot when a held boost starts.
    pub fn boost(&mut self) {
        self.audio
            .play_sample(ffe_audio::mixer::BOOST_SAMPLE, DEFAULT_LEVEL, -1);
    }

    /// F1910 (JJFFE's build) as F1042/F1043/F1046 drive it each flight frame:
    /// sample 0x10 re-sent with volume `raw` and pitch `raw + 0x10000`, gated
    /// by the "Space station" sound switch (`DATA_009030`). `raw` is the
    /// largest thrust word less 0x221 (F1046), or 1 with no thrust (F1042,
    /// F1043). The mixer's 0x10 rule updates the playing voice in place. The
    /// level is F1908's `level << 9` read back.
    pub fn engine_noise(&mut self, raw: i32) -> bool {
        if !self.audio.sound_flags().space_station {
            return false;
        }
        let raw = raw.clamp(0, 0x7fff);
        self.audio
            .play_sample(sample::STATION, (raw >> 9) as u8, raw + 0x1_0000);
        true
    }

    /// Post a cue using `F1907`'s log volume, e.g. an object's `+0x88` byte.
    pub fn play_log(&mut self, cue: Cue, logvol: i16) -> bool {
        self.play_level(cue, log_volume(logvol))
    }

    pub fn song_done(&self) -> bool {
        self.audio.song_done()
    }

    /// The current song index (`player+0x5334`), or `None` when stopped.
    pub fn current_song(&self) -> Option<usize> {
        self.audio.current_song()
    }

    pub fn play_song(&mut self, index: i16) -> bool {
        self.audio.play_song(index).is_ok()
    }

    pub fn stop_song(&mut self) {
        self.audio.stop_song();
    }

    /// `F919`: the front end plays song 0 and restarts it when it finishes.
    pub fn front_end_music(&mut self) {
        self.front_end_theme(0);
    }

    /// The front end with another theme, replayed in the same way.
    pub fn front_end_theme(&mut self, song: i16) {
        self.front_end = true;
        self.front_end_song = song;
        let _ = self.audio.play_song(song);
    }

    /// `F919` cleanup: leaving the front end stops its theme.
    pub fn leave_front_end(&mut self) {
        self.front_end = false;
        self.audio.stop_song();
    }

    /// `F306`: an FF-code page/row change plays song 7 (`qqparadi`). The current
    /// port has no FF-code message renderer, so this is the source rule exposed
    /// for the future message path rather than a trigger invented by the UI.
    pub fn message_page_music(&mut self) {
        let _ = self.audio.play_song(7);
    }

    /// `F307`: the message/video sequence plays song 10 (`intro`) once per
    /// message bit. Like [`Self::message_page_music`], the feed itself is not
    /// ported; the rule is kept here so a future FF-code path cannot drift.
    pub fn message_video_music(&mut self) {
        let _ = self.audio.play_song(10);
    }

    /// `F750`/`F236`: battle start. Song 14 plays only when "Music in battles"
    /// (`DATA_009035`) and "Music on" (`DATA_009029`) are set; otherwise the
    /// original stops the song. The siren is `F750`'s `0x1e`.
    pub fn start_battle(&mut self) {
        if self.battle {
            return;
        }
        self.battle = true;
        self.play(Cue::Siren);
        self.battle_music();
    }

    /// `F750`: a hostile entered combat with the player. F1906 plays sample
    /// `0x1e` unconditionally on that path (the port only starts the fight's
    /// music the first time), unlike [`Self::start_battle`], whose siren is
    /// skipped when the battle is already on.
    ///
    /// The owner's claxon is one whole alarm, so it sounds once a fight, not
    /// once per attack event; the original's siren keeps its repeats.
    pub fn attack_alert(&mut self) {
        if !self.battle || !self.alert_claxon {
            self.play(Cue::Siren);
        }
        if !self.battle {
            self.battle = true;
            self.battle_music();
        }
    }

    /// `F770`: combat ends (or the player dies); stop the song.
    pub fn end_battle(&mut self) {
        self.battle = false;
        self.audio.stop_song();
    }

    /// `F770`/`F941`: the player's ship was destroyed. The original stops the
    /// song and clears the scene music; the port's recovery at the starport must
    /// not leave battle music playing.
    pub fn player_death(&mut self) {
        self.front_end = false;
        self.battle = false;
        self.audio.stop_song();
    }

    fn battle_music(&mut self) {
        if self.audio.sound_flags().music_in_battles && self.audio.settings().music_on {
            let _ = self.audio.play_song(14);
        } else {
            self.audio.stop_song();
        }
    }

    /// `F1094`: the hyperspace exit plays a random song (`F1902(-2)`) when
    /// "Music on" (`player+0x3f5d`, `DATA_009029`) and "Music after
    /// hyperspace" (`player+0x3f5f`, `DATA_009031`) are set.
    pub fn hyperspace_music(&mut self) {
        if self.audio.sound_flags().music_after_hyperspace && self.audio.settings().music_on {
            let _ = self.audio.play_song(-1);
        }
    }

    /// `F656`: traffic control's clearance to the player (message `0x98ba`)
    /// plays song 15 (`bluedan`) when "Docking music" (`DATA_009033`) is set
    /// and it is not already playing.
    pub fn clearance_music(&mut self) {
        if self.audio.sound_flags().docking_music
            && self.audio.settings().music_on
            && self.current_song() != Some(15)
        {
            let _ = self.audio.play_song(15);
        }
    }

    /// `F1047`/`F1048`: a rough landing changes no music; an open-air starport's
    /// F1048 stops the song (F1903) before F1049/F1050 draw the landed view.
    pub fn landed(&mut self, starport: bool) {
        if starport {
            self.audio.stop_song();
        }
    }

    /// `F1048`/`F1091`: a docking or launch transition stops the song.
    pub fn stop_for_sequence(&mut self) {
        self.front_end = false;
        self.battle = false;
        self.audio.stop_song();
    }

    /// `F919`'s song-done restart and `F232`'s continuous-music event. Called
    /// from [`GameAudio::tick`]; the original's F232 is the SysMenu event 10,
    /// but checking once per frame is equivalent because `F1904` is a state
    /// query.
    pub fn update_music(&mut self) {
        if self.front_end {
            if self.audio.song_done() {
                let _ = self.audio.play_song(self.front_end_song);
            }
            return;
        }
        let flags = self.audio.sound_flags();
        if flags.continuous_music && self.audio.settings().music_on && self.audio.song_done() {
            let _ = self.audio.play_song(-1);
        }
    }

    /// Advance the player and the scene music. Call once per frame with the
    /// wall time; the MIDI player is tick-driven and does not spin a thread.
    pub fn tick(&mut self, elapsed: Duration) {
        self.audio.tick(elapsed);
        self.tick_missile_beeps(elapsed.as_secs_f64());
        self.claxon_left = (self.claxon_left - elapsed.as_secs_f64()).max(0.0);
        self.update_music();
        // `enhancement-29`: the beam's loop fades once no beam has fired for a moment.
        if let Some(idle) = self.weapons.beam_idle.as_mut() {
            *idle += elapsed.as_secs_f64();
            let fade = 1.0 - ((*idle - BEAM_HOLD) / BEAM_FADE).clamp(0.0, 1.0);
            if fade <= 0.0 {
                self.weapons.beam_idle = None;
                self.audio.stop_layer(BEAM_LAYER);
            } else if fade < 1.0 {
                self.audio.set_layer_fade(BEAM_LAYER, DEFAULT_LEVEL, fade);
            }
        }
    }
}

/// Seed a [`MusicLibrary`] from every `base:music/<name>` payload the cache has.
/// A v29 cache supplies all 17; a v28 cache supplies only `qqfront`; older
/// caches supply none. The caller's `MUSIC/` folder remains the fallback.
fn cached_music(game_dir: impl AsRef<Path>, cache: &VerifiedCache) -> MusicLibrary {
    let mut music = MusicLibrary::from_game_dir(game_dir);
    for (index, name) in SONG_NAMES.iter().enumerate() {
        let id = format!("base:music/{name}");
        if let Some(bytes) = cache.asset(&id) {
            music.insert_hmp(index, bytes.to_vec());
        }
    }
    music
}

/// Decode every cached `base:effect/<name>` WAV. A missing asset is not an
/// error (a v27 cache has them all; a hand-built cache may not), and a malformed
/// one is reported once and skipped rather than disabling the rest.
fn cached_effects(cache: &VerifiedCache) -> EffectLibrary {
    let mut effects = EffectLibrary::new();
    for name in EFFECT_NAMES {
        let id = format!("base:effect/{name}");
        let Some(bytes) = cache.asset(&id) else {
            continue;
        };
        if let Err(error) = effects.insert_wav(name, bytes) {
            eprintln!("Effect {id}: {error}");
        }
    }
    effects.insert_sample("modern-thunder", thunder_sample());
    effects.insert_sample("modern-boost", boost_sample());
    effects.insert_sample("modern-missile-warning", beep_sample(1_800.0, 90));
    effects.insert_sample("modern-missile-track", beep_sample(1_250.0, 70));
    effects
}

/// A short fighter-style warning beep: a sine at `frequency` with a fast attack
/// and decay, without an external asset.
fn beep_sample(frequency: f32, milliseconds: u32) -> ffe_audio::mixer::EffectSample {
    const RATE: u32 = 22_050;
    let length = (RATE as usize * milliseconds as usize / 1000).max(1);
    let pcm = (0..length)
        .map(|frame| {
            let time = frame as f32 / RATE as f32;
            let attack = (time * 1_200.0).min(1.0);
            let decay = (-time * 26.0).exp();
            let tone = (time * frequency * std::f32::consts::TAU).sin();
            (tone * attack * decay * 24_000.0) as i16
        })
        .collect();
    ffe_audio::mixer::EffectSample {
        pcm,
        sample_rate: RATE,
    }
}

/// Generate a short crack over a slower low-frequency rumble, without an external asset.
fn thunder_sample() -> ffe_audio::mixer::EffectSample {
    const RATE: u32 = 22_050;
    let mut rumble = 0.0;
    let mut body = 0.0;
    let mut crack = 0.0;
    let pcm = (0..RATE * 4)
        .map(|frame| {
            let time = frame as f32 / RATE as f32;
            let noise = crate::modern_world::pcg(frame) as f32 / u32::MAX as f32 * 2.0 - 1.0;
            rumble += (noise - rumble) * 0.018;
            body += (noise - body) * 0.055;
            crack += (noise - crack) * 0.32;
            let onset = (time * 90.0).min(1.0);
            let tail = (-time * 1.55).exp() * ((4.0 - time) * 2.0).clamp(0.0, 1.0);
            let rolls = 0.58 + 0.23 * (time * 9.6).sin() + 0.19 * (time * 19.1).cos();
            let wave = (time * 53.0 + 1.4 * (time * 12.0).sin()).sin();
            let signal = (rumble * 2.8 + body * 1.4 + wave * 0.095) * rolls
                + crack * 0.6 * (-time * 11.0).exp();
            (signal * onset * tail * 28_000.0).clamp(-32767.0, 32767.0) as i16
        })
        .collect();
    ffe_audio::mixer::EffectSample {
        pcm,
        sample_rate: RATE,
    }
}

/// Generate a boost roar: a rising, filtered-noise rush with a low growl under it,
/// without an external asset (the owner's `Sounds/engine/boost.wav` replaces it).
fn boost_sample() -> ffe_audio::mixer::EffectSample {
    const RATE: u32 = 22_050;
    let mut low = 0.0;
    let mut band = 0.0;
    let pcm = (0..RATE * 3 / 2)
        .map(|frame| {
            let time = frame as f32 / RATE as f32;
            let envelope = (time * 14.0).min(1.0) * (-time * 2.4).exp();
            let noise = crate::modern_world::pcg(frame) as f32 / u32::MAX as f32 * 2.0 - 1.0;
            low += (noise - low) * 0.02;
            band += (noise - band) * 0.18;
            let sweep = 60.0 + time * 90.0;
            let tone = (time * sweep * std::f32::consts::TAU).sin();
            let signal = low * 3.2 + band * 0.8 + tone * 0.22;
            (signal * envelope * 26_000.0).clamp(-32767.0, 32767.0) as i16
        })
        .collect();
    ffe_audio::mixer::EffectSample {
        pcm,
        sample_rate: RATE,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::{AudioError, SONG_COUNT};
    use std::sync::{Arc, Mutex};

    #[derive(Debug, Default)]
    struct Recorded {
        samples: Vec<(u8, u8, i32)>,
        songs: Vec<i16>,
        stops: usize,
        done: bool,
        current: Option<usize>,
        settings: AudioSettings,
        flags: SoundFlags,
        /// Layer calls: `("play" | "fade" | "stop", slot, fade)`.
        layers: Vec<(&'static str, usize, f64)>,
        /// Sample codes stopped as a group.
        stopped: Vec<u8>,
        /// Layer speed changes: `(slot, speed)`.
        speeds: Vec<(usize, f64)>,
    }

    #[derive(Clone, Default)]
    struct Recorder(Arc<Mutex<Recorded>>);

    impl Recorder {
        fn recorded(&self) -> std::sync::MutexGuard<'_, Recorded> {
            self.0.lock().unwrap_or_else(|poison| poison.into_inner())
        }

        fn codes(&self) -> Vec<u8> {
            self.recorded().samples.iter().map(|call| call.0).collect()
        }
    }

    impl Audio for Recorder {
        fn play_song(&mut self, index: i16) -> Result<(), AudioError> {
            let mut recorded = self.recorded();
            if !recorded.settings.music_on {
                return Ok(());
            }
            if let Ok(index) = usize::try_from(index) {
                if !recorded.flags.song_enabled(index) {
                    return Ok(());
                }
            }
            recorded.songs.push(index);
            recorded.done = false;
            recorded.current = usize::try_from(index).ok();
            Ok(())
        }

        fn stop_song(&mut self) {
            let mut recorded = self.recorded();
            recorded.stops += 1;
            recorded.done = true;
            recorded.current = None;
        }

        fn song_done(&self) -> bool {
            self.recorded().done
        }

        fn current_song(&self) -> Option<usize> {
            self.recorded().current
        }

        fn play_sample(&mut self, code: u8, volume: u8, pitch: i32) {
            self.recorded().samples.push((code, volume, pitch));
        }

        fn stop_sample(&mut self, code: u8) {
            self.recorded().stopped.push(code);
        }

        fn tick(&mut self, _elapsed: Duration) {}

        fn settings(&self) -> AudioSettings {
            self.recorded().settings
        }

        fn set_settings(&mut self, settings: AudioSettings) {
            self.recorded().settings = settings;
        }

        fn sound_flags(&self) -> SoundFlags {
            self.recorded().flags
        }

        fn set_sound_flags(&mut self, flags: SoundFlags) {
            self.recorded().flags = flags;
        }

        fn play_layer(
            &mut self,
            slot: usize,
            _pcm: Arc<Vec<i16>>,
            _volume: u8,
            fade: f64,
            _looping: bool,
        ) {
            self.recorded().layers.push(("play", slot, fade));
        }

        fn set_layer_fade(&mut self, slot: usize, _volume: u8, fade: f64) {
            self.recorded().layers.push(("fade", slot, fade));
        }

        fn set_layer_speed(&mut self, slot: usize, speed: f64) {
            self.recorded().speeds.push((slot, speed));
        }

        fn stop_layer(&mut self, slot: usize) {
            self.recorded().layers.push(("stop", slot, 0.0));
        }
    }

    /// A [`GameAudio`] with every `enhancement-29` clip installed.
    fn with_weapon_sounds(recorder: &Recorder) -> GameAudio {
        let mut game = GameAudio::new(recorder.clone());
        game.weapons = WeaponSounds {
            samples: [true; 4],
            message: true,
            docking: true,
            gear: [true; 2],
            beam: Some(Arc::new(vec![0; 100])),
            ..WeaponSounds::default()
        };
        game
    }

    #[test]
    fn modern_weapon_sounds_replace_the_pulse_and_ecm_samples_only_when_on() {
        use ffe_audio::mixer::{ECM_SAMPLE, PULSE_HIGH_SAMPLE, PULSE_LOW_SAMPLE};
        let recorder = Recorder::default();
        let mut game = with_weapon_sounds(&recorder);
        let cues = [
            Cue::Laser { bank: 1 },
            Cue::Laser { bank: 2 },
            Cue::Ecm,
            Cue::NavalEcm,
            Cue::Siren,
        ];
        for cue in cues {
            game.play(cue);
        }
        let original = vec![
            sample::LASER_1,
            sample::LASER_1,
            sample::ECM,
            sample::NAVAL_ECM,
            sample::SIREN,
        ];
        assert_eq!(recorder.codes(), original);

        recorder.recorded().samples.clear();
        game.set_weapon_sounds(true);
        for cue in cues {
            game.play(cue);
        }
        assert_eq!(
            recorder.codes(),
            vec![
                PULSE_LOW_SAMPLE,
                PULSE_HIGH_SAMPLE,
                ECM_SAMPLE,
                ECM_SAMPLE,
                sample::SIREN
            ]
        );
        assert!(recorder.recorded().samples.iter().all(|call| call.2 == -1));

        // A clip that did not load leaves its cue on the original sample.
        recorder.recorded().samples.clear();
        game.weapons.samples[1] = false;
        game.play(Cue::Laser { bank: 2 });
        assert_eq!(recorder.codes(), vec![sample::LASER_1]);
    }

    #[test]
    fn modern_clicks_replace_the_button_and_selection_beeps_and_keep_icon_beeps() {
        use ffe_audio::mixer::CLICK_SAMPLE;
        let recorder = Recorder::default();
        let mut game = with_weapon_sounds(&recorder);
        game.set_weapon_sounds(true);
        recorder.recorded().flags = SoundFlags {
            icon_beeps: true,
            ..SoundFlags::default()
        };
        assert!(game.play(Cue::UiBeep));
        assert!(game.play(Cue::UiBeep2));
        assert_eq!(recorder.codes(), vec![CLICK_SAMPLE, CLICK_SAMPLE]);

        // "Icon beeps" off silences the button click, as the original's switch does.
        recorder.recorded().samples.clear();
        recorder.recorded().flags.icon_beeps = false;
        assert!(!game.play(Cue::UiBeep));
        assert!(recorder.codes().is_empty());

        // Modern off, or the clip missing: the original bip plays.
        game.set_weapon_sounds(false);
        recorder.recorded().flags.icon_beeps = true;
        assert!(game.play(Cue::UiBeep));
        assert_eq!(recorder.codes(), vec![sample::BIP]);

        // New messages use Modern's message click; off, the original bong.
        recorder.recorded().samples.clear();
        assert!(game.play(Cue::Message));
        assert_eq!(recorder.codes(), vec![sample::BONG]);
        game.set_weapon_sounds(true);
        recorder.recorded().samples.clear();
        assert!(game.play(Cue::Message));
        assert_eq!(recorder.codes(), vec![ffe_audio::mixer::MESSAGE_SAMPLE]);

        // Docking and landing use the power-down; the airlock door keeps its sample.
        recorder.recorded().samples.clear();
        assert!(game.play(Cue::Docking));
        assert!(game.play(Cue::Door));
        assert_eq!(
            recorder.codes(),
            vec![ffe_audio::mixer::DOCKING_SAMPLE, sample::DOCKING]
        );

        // The gear: up and down each have their clip; off, the original motor.
        recorder.recorded().samples.clear();
        assert!(game.play_gear(true));
        assert!(game.play_gear(false));
        assert_eq!(
            recorder.codes(),
            vec![
                ffe_audio::mixer::GEAR_DOWN_SAMPLE,
                ffe_audio::mixer::GEAR_UP_SAMPLE
            ]
        );
        game.set_weapon_sounds(false);
        recorder.recorded().samples.clear();
        game.play_gear(true);
        assert_eq!(recorder.codes(), vec![sample::AIRLOCK]);
    }

    #[test]
    fn a_held_beam_loops_one_layer_and_fades_after_the_last_shot() {
        let recorder = Recorder::default();
        let mut game = with_weapon_sounds(&recorder);
        game.set_weapon_sounds(true);
        let frame = Duration::from_millis(20);
        for _ in 0..10 {
            assert!(game.play(Cue::Laser { bank: 5 }));
            game.tick(frame);
        }
        assert!(
            recorder.codes().is_empty(),
            "no laser2 while the loop plays"
        );
        let layers = recorder.recorded().layers.clone();
        assert_eq!(layers[0], ("play", BEAM_LAYER, 1.0));
        assert_eq!(layers.iter().filter(|call| call.0 == "play").count(), 1);

        // Released: it holds, fades, then stops.
        recorder.recorded().layers.clear();
        for _ in 0..20 {
            game.tick(frame);
        }
        let layers = recorder.recorded().layers.clone();
        assert!(layers.iter().any(|call| call.0 == "fade" && call.2 < 1.0));
        assert_eq!(layers.last(), Some(&("stop", BEAM_LAYER, 0.0)));
        assert!(game.weapons.beam_idle.is_none());

        // Firing again restarts it; turning the feature off stops it.
        game.play(Cue::Laser { bank: 5 });
        game.set_weapon_sounds(false);
        assert_eq!(
            recorder.recorded().layers.last(),
            Some(&("stop", BEAM_LAYER, 0.0))
        );
        game.play(Cue::Laser { bank: 5 });
        assert_eq!(recorder.codes(), vec![sample::LASER_2]);
    }

    #[test]
    fn the_shipped_weapon_clips_decode() {
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
        let mut effects = EffectLibrary::new();
        let sounds = WeaponSounds::load(&ArtSource::Folder(folder), &mut effects);
        assert_eq!(sounds.samples, [true; 4]);
        assert!(sounds.beam.as_ref().is_some_and(|beam| beam.len() > 22_050));
        for name in &ffe_audio::mixer::MODERN_SAMPLE_NAMES[1..4] {
            assert!(
                effects.get(name).is_some_and(|clip| !clip.pcm.is_empty()),
                "{name}"
            );
        }
    }

    #[test]
    fn the_shipped_ambient_clips_decode() {
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
        let mut effects = EffectLibrary::new();
        let sounds = AmbientSounds::load(&ArtSource::Folder(folder), &mut effects);
        for (file, bed) in AMBIENT_FILES.iter().zip(&sounds.beds) {
            assert!(bed.as_ref().is_some_and(|pcm| pcm.len() > 22_050), "{file}");
        }
        assert_eq!(sounds.thunder, [true; 4]);
        let names = ffe_audio::mixer::MODERN_SAMPLE_NAMES;
        for name in [names[0]].into_iter().chain(names[4..7].iter().copied()) {
            assert!(
                effects.get(name).is_some_and(|clip| !clip.pcm.is_empty()),
                "{name}"
            );
        }
    }

    #[test]
    fn the_boost_plays_its_own_sample() {
        let recorder = Recorder::default();
        let mut game = GameAudio::new(recorder.clone());
        game.boost();
        assert_eq!(recorder.codes(), vec![ffe_audio::mixer::BOOST_SAMPLE]);
    }

    #[test]
    fn thunder_claps_are_chosen_by_strike_key_and_fall_back() {
        use ffe_audio::mixer::THUNDER_SAMPLES;
        let sounds = AmbientSounds {
            thunder: [true, false, true, false],
            ..AmbientSounds::default()
        };
        assert_eq!(sounds.thunder(0), THUNDER_SAMPLES[0]);
        assert_eq!(sounds.thunder(1), THUNDER_SAMPLES[0], "clap 2 is missing");
        assert_eq!(sounds.thunder(2), THUNDER_SAMPLES[2]);
        assert_eq!(sounds.thunder(3), THUNDER_SAMPLES[0], "clap 4 is missing");
    }

    #[test]
    fn ambient_loops_switch_exclusively_and_keep_their_recorded_pitch() {
        let recorder = Recorder::default();
        let mut game = GameAudio::new(recorder.clone());
        game.ambient.on = true;
        game.ambient.beds = std::array::from_fn(|_| Some(Arc::new(vec![0; 100])));

        game.set_ambience(Ambient::Cockpit);
        game.set_ambience(Ambient::Cockpit);
        assert_eq!(
            recorder.recorded().layers,
            vec![("play", AMBIENT_LAYER, 1.0)]
        );
        assert!(recorder.recorded().speeds.is_empty());

        for bed in [Ambient::Wind, Ambient::SpacePort, Ambient::Station] {
            recorder.recorded().layers.clear();
            game.set_ambience(bed);
            assert_eq!(
                recorder.recorded().layers,
                vec![("stop", AMBIENT_LAYER, 0.0), ("play", AMBIENT_LAYER, 1.0)]
            );
        }

        recorder.recorded().layers.clear();
        game.set_ambience(Ambient::Silent);
        assert_eq!(
            recorder.recorded().layers,
            vec![("stop", AMBIENT_LAYER, 0.0)]
        );
        assert!(recorder
            .recorded()
            .stopped
            .iter()
            .all(|&code| code == sample::STATION));

        game.set_ambience(Ambient::SpacePort);
        recorder.recorded().layers.clear();
        game.set_ambient_sounds(false);
        assert_eq!(
            recorder.recorded().layers,
            vec![("stop", AMBIENT_LAYER, 0.0)]
        );
    }

    #[test]
    fn only_ports_and_stations_missing_their_wav_can_use_the_original_cue() {
        let recorder = Recorder::default();
        recorder.recorded().flags = SoundFlags::default();
        let mut game = GameAudio::new(recorder.clone());
        game.ambient.beds[2] = Some(Arc::new(vec![0; 100]));
        game.ambient.on = true;

        for bed in [Ambient::Silent, Ambient::Wind, Ambient::SpacePort] {
            game.play_station_ambience(bed);
        }
        assert!(recorder.recorded().samples.is_empty());
        game.play_station_ambience(Ambient::Station);
        assert_eq!(recorder.recorded().samples.len(), 1);

        game.ambient.beds[3] = Some(Arc::new(vec![0; 100]));
        game.play_station_ambience(Ambient::Station);
        assert_eq!(recorder.recorded().samples.len(), 1);
        game.set_ambient_sounds(false);
        game.play_station_ambience(Ambient::SpacePort);
        assert_eq!(
            recorder.recorded().samples,
            vec![(sample::STATION, DEFAULT_LEVEL, -1); 2]
        );
    }

    #[test]
    fn engine_noise_follows_f1910() {
        let recorder = Recorder::default();
        recorder.recorded().flags = SoundFlags::default();
        let mut game = GameAudio::new(recorder.clone());
        // F1046: thrust 0x2000 less 0x221; F1042/F1043: 1 with no thrust.
        let raw = 0x2000 - 0x221;
        assert!(game.engine_noise(raw));
        assert!(game.engine_noise(1));
        assert_eq!(
            recorder.recorded().samples,
            vec![
                (sample::STATION, (raw >> 9) as u8, raw + 0x1_0000),
                (sample::STATION, 0, 1 + 0x1_0000)
            ]
        );
        // The "Space station" switch (DATA_009030) gates it.
        recorder.recorded().flags.space_station = false;
        assert!(!game.engine_noise(raw));
        assert_eq!(recorder.recorded().samples.len(), 2);
    }

    #[test]
    fn cue_table_is_the_original_sample_indices() {
        let flags = SoundFlags::default();
        let cases = [
            (Cue::UiBeep, sample::BIP),
            (Cue::UiBeep2, sample::BIP_2),
            (Cue::Message, sample::BONG),
            (Cue::Ecm, sample::ECM),
            (Cue::NavalEcm, sample::NAVAL_ECM),
            (Cue::MissileLaunch, sample::LAUNCH),
            (Cue::MissileExplosion, sample::MISSILE_EXPLOSION),
            (Cue::ShipExplosion, sample::SHIP_EXPLOSION),
            (Cue::LargeExplosion, sample::BOOM),
            (Cue::HullDamage, sample::DAMAGE),
            (Cue::ShieldHit, sample::MISSILE_EXPLOSION_SHIELD),
            (Cue::Siren, sample::SIREN),
            (Cue::Launch, sample::LAUNCH),
            (Cue::Hyperspace, sample::HYPERSPACE),
            (Cue::Camera, sample::CAMERA),
            (Cue::Door, sample::DOCKING),
            (Cue::Docking, sample::DOCKING),
            (Cue::Engine, sample::ENGINE),
            (Cue::Station, sample::STATION),
            (Cue::Wind, sample::WIND),
        ];
        for (cue, code) in cases {
            let resolved = cue.sample(flags).unwrap();
            assert_eq!(resolved.code, code, "{cue:?}");
            assert_eq!(resolved.level, DEFAULT_LEVEL);
            assert_eq!(resolved.pitch, -1);
        }
    }

    #[test]
    fn laser_bank_selects_f930s_two_samples() {
        let flags = SoundFlags::default();
        for bank in 0..4 {
            assert_eq!(
                Cue::Laser { bank }.sample(flags).unwrap().code,
                sample::LASER_1
            );
        }
        for bank in 4..16 {
            assert_eq!(
                Cue::Laser { bank }.sample(flags).unwrap().code,
                sample::LASER_2
            );
        }
    }

    #[test]
    fn the_preference_switches_gate_the_special_cases() {
        let mut flags = SoundFlags {
            icon_beeps: false,
            ..SoundFlags::default()
        };
        assert!(Cue::UiBeep.sample(flags).is_none());
        assert!(Cue::UiBeep2.sample(flags).is_some());
        flags.engine_sound = false;
        assert!(Cue::Engine.sample(flags).is_none());
        flags.space_station = false;
        assert!(Cue::Station.sample(flags).is_none());
        flags.wind_noise = false;
        assert!(Cue::Wind.sample(flags).is_none());
        // Everything else is only gated by the master effects switch, which
        // the player applies.
        assert!(Cue::Laser { bank: 0 }.sample(flags).is_some());
    }

    #[test]
    fn log_volume_is_f1907s_shift() {
        assert_eq!(log_volume(-1), 0x3f);
        assert_eq!(log_volume(0), 63);
        assert_eq!(log_volume(3), 63);
        assert_eq!(log_volume(4), 31);
        assert_eq!(log_volume(8), 15);
        assert_eq!(log_volume(12), 7);
        assert_eq!(log_volume(16), 3);
        assert_eq!(log_volume(20), 1);
        assert_eq!(log_volume(24), 0);
        assert_eq!(log_volume(0x7fff), 0);
    }

    #[test]
    fn game_audio_records_cues_at_the_default_level() {
        let recorder = Recorder::default();
        let mut game = GameAudio::new(recorder.clone());
        assert!(game.play(Cue::Laser { bank: 0 }));
        assert!(game.play(Cue::ShieldHit));
        assert!(game.play(Cue::ShipExplosion));
        assert!(game.play(Cue::Launch));
        assert_eq!(recorder.recorded().samples[0], (sample::LASER_1, 63, -1));
        assert_eq!(
            recorder.codes(),
            vec![
                sample::LASER_1,
                sample::MISSILE_EXPLOSION_SHIELD,
                sample::SHIP_EXPLOSION,
                sample::LAUNCH
            ]
        );

        assert!(game.play_log(Cue::Laser { bank: 0 }, 8));
        assert_eq!(
            recorder.recorded().samples.last(),
            Some(&(sample::LASER_1, 15, -1))
        );
    }

    #[test]
    fn battle_hyperspace_and_sequence_music_follow_the_original_rules() {
        let recorder = Recorder::default();
        let mut game = GameAudio::new(recorder.clone());
        game.start_battle();
        game.start_battle();
        assert_eq!(recorder.recorded().songs, vec![14]);
        assert_eq!(recorder.codes(), vec![sample::SIREN]);

        game.end_battle();
        assert_eq!(recorder.recorded().stops, 1);

        game.hyperspace_music();
        game.clearance_music();
        assert_eq!(recorder.recorded().songs, vec![14, -1, 15]);

        let mut flags = game.flags();
        flags.music_after_hyperspace = false;
        flags.docking_music = false;
        game.set_flags(flags);
        let before = recorder.recorded().songs.len();
        game.hyperspace_music();
        game.clearance_music();
        assert_eq!(recorder.recorded().songs.len(), before);
    }

    #[test]
    fn f750s_attack_alert_always_sounds_the_siren() {
        // F750 calls SoundPlaySample(0x1e) on every hostile entry into combat,
        // even when F236/F931 already started the fight's music. `start_battle`
        // stays idempotent for the player's first hit.
        let recorder = Recorder::default();
        let mut game = GameAudio::new(recorder.clone());
        game.start_battle();
        game.attack_alert();
        game.attack_alert();
        assert_eq!(
            recorder.codes(),
            vec![sample::SIREN, sample::SIREN, sample::SIREN]
        );
        assert_eq!(recorder.recorded().songs, vec![14], "one battle song");
    }

    #[test]
    fn the_owners_claxon_plays_once_for_the_original_three_siren_bursts() {
        let recorder = Recorder::default();
        let mut game = GameAudio::new(recorder.clone());
        // `from_cache` sets these when the supplied claxon replaces the siren.
        game.alert_claxon = true;
        game.claxon_seconds = 2.0;
        game.start_battle();
        game.attack_alert();
        game.attack_alert();
        assert_eq!(
            recorder.codes(),
            vec![sample::SIREN],
            "one alarm, not three"
        );
        // Another attack in the same fight stays quiet...
        game.tick(std::time::Duration::from_secs_f64(2.0));
        game.attack_alert();
        assert_eq!(recorder.codes(), vec![sample::SIREN]);
        // ...and a new fight sounds the alarm again.
        game.end_battle();
        game.attack_alert();
        assert_eq!(recorder.codes(), vec![sample::SIREN, sample::SIREN]);
    }

    #[test]
    fn missile_beeps_quicken_as_the_missile_closes() {
        use ffe_audio::mixer::{MISSILE_TRACK_SAMPLE, MISSILE_WARNING_SAMPLE};
        assert!((beep_interval(300.0) - 0.07).abs() < 1e-9);
        assert!((beep_interval(60_000.0) - 0.9).abs() < 1e-9);
        assert!(beep_interval(1_000.0) < beep_interval(10_000.0));
        assert!(beep_interval(10_000.0) < beep_interval(50_000.0));

        let recorder = Recorder::default();
        let mut game = GameAudio::new(recorder.clone());
        game.weapons.on = true;
        // One missile close on us and one of ours still far from its target.
        game.missile_ranges(Some(200.0), Some(55_000.0));
        game.tick(std::time::Duration::from_millis(1));
        assert_eq!(
            recorder.codes(),
            vec![MISSILE_WARNING_SAMPLE, MISSILE_TRACK_SAMPLE]
        );
        // The close warning beeps again within the far one's slow gap.
        game.tick(std::time::Duration::from_millis(100));
        assert_eq!(
            recorder.codes(),
            vec![
                MISSILE_WARNING_SAMPLE,
                MISSILE_TRACK_SAMPLE,
                MISSILE_WARNING_SAMPLE
            ]
        );
        // Both gone: no more beeps.
        game.missile_ranges(None, None);
        game.tick(std::time::Duration::from_secs(1));
        assert_eq!(recorder.codes().len(), 3);
    }

    #[test]
    fn only_the_first_burst_of_a_multi_burst_claxon_is_kept() {
        let mut pcm = vec![0i16; 2000];
        pcm.extend(vec![8000i16; 4000]);
        pcm.extend(vec![0i16; 5000]);
        pcm.extend(vec![8000i16; 4000]);
        let kept = first_burst(pcm.clone());
        assert!(kept.len() < pcm.len() - 5000, "{}", kept.len());
        assert!(kept.len() > 5000, "{}", kept.len());
        // The cut fades to silence rather than clicking.
        assert_eq!(*kept.last().unwrap(), 0);
        // A clip with one burst is kept whole.
        let single = vec![8000i16; 4000];
        assert_eq!(first_burst(single.clone()), single);
    }

    #[test]
    fn a_starport_landing_stops_the_song_and_a_rough_landing_leaves_it() {
        let recorder = Recorder::default();
        let mut game = GameAudio::new(recorder.clone());
        game.landed(false);
        assert_eq!(recorder.recorded().stops, 0);
        game.landed(true);
        assert_eq!(recorder.recorded().stops, 1);
    }

    #[test]
    fn front_end_theme_loops_and_continuous_music_chooses_again() {
        let recorder = Recorder::default();
        let mut game = GameAudio::new(recorder.clone());
        game.front_end_music();
        assert_eq!(recorder.recorded().songs, vec![0]);
        // F919: song_done -> play song 0 again.
        recorder.recorded().done = true;
        game.update_music();
        assert_eq!(recorder.recorded().songs, vec![0, 0]);

        let mut flags = game.flags();
        flags.continuous_music = true;
        game.set_flags(flags);
        game.leave_front_end();
        recorder.recorded().done = true;
        game.update_music();
        assert_eq!(recorder.recorded().songs, vec![0, 0, -1]);
    }

    #[test]
    fn the_scene_music_sequence_never_leaves_a_stale_song() {
        let recorder = Recorder::default();
        let mut game = GameAudio::new(recorder.clone());
        game.front_end_music();
        assert_eq!(game.current_song(), Some(0));

        game.leave_front_end();
        assert_eq!(game.current_song(), None);
        assert_eq!(recorder.recorded().stops, 1);

        game.start_battle();
        assert_eq!(game.current_song(), Some(14));
        game.player_death();
        assert_eq!(game.current_song(), None);
        assert_eq!(recorder.recorded().stops, 2);

        game.hyperspace_music();
        assert_eq!(recorder.recorded().songs.last(), Some(&-1));
        game.stop_for_sequence();
        assert_eq!(game.current_song(), None);

        game.clearance_music();
        assert_eq!(game.current_song(), Some(15));
    }

    #[test]
    fn music_off_suppresses_every_scene_start_and_message_songs_use_their_indices() {
        let recorder = Recorder::default();
        let mut game = GameAudio::new(recorder.clone());
        game.set_settings(AudioSettings {
            music_on: false,
            ..AudioSettings::default()
        });
        game.front_end_music();
        game.start_battle();
        game.hyperspace_music();
        game.clearance_music();
        game.message_page_music();
        game.message_video_music();
        // The recorder accepts the calls (the engine gates them), so check the
        // source indices directly rather than the recorded song list.
        game.set_settings(AudioSettings::default());
        game.message_page_music();
        game.message_video_music();
        assert_eq!(recorder.recorded().songs, vec![7, 10]);
    }

    #[test]
    fn cache_music_seeds_all_v29_songs_and_only_song_zero_from_v28() {
        fn hmp() -> Vec<u8> {
            fn delta(value: u32) -> Vec<u8> {
                let mut bytes = Vec::new();
                let mut rest = value;
                loop {
                    let group = (rest & 0x7f) as u8;
                    rest >>= 7;
                    if rest == 0 {
                        bytes.push(group | 0x80);
                        break;
                    }
                    bytes.push(group);
                }
                bytes
            }
            let mut track = Vec::new();
            track.extend_from_slice(&delta(0));
            track.extend_from_slice(&[0x90, 60, 64]);
            track.extend_from_slice(&delta(192));
            track.extend_from_slice(&[0xff, 0x2f, 0x00]);
            let mut image = vec![0u8; 0x40];
            image[..14].copy_from_slice(b"HMIMIDIP013195");
            image[0x30] = 2;
            image.extend_from_slice(&[0xff, 0x2f, 0x00]);
            image.extend_from_slice(&1u32.to_le_bytes());
            image.extend_from_slice(&((track.len() as u32) + 12).to_le_bytes());
            image.extend_from_slice(&[0, 0, 0, 0]);
            image.extend_from_slice(&track);
            image.extend_from_slice(&[0, 0, 0, 0]);
            image
        }

        fn cache(version: u32, indices: std::ops::Range<usize>) -> VerifiedCache {
            let manifest = ffe_content::Manifest {
                format: "ffe-content-cache".to_owned(),
                format_version: version,
                tool_version: "test".to_owned(),
                source_profile: "synthetic".to_owned(),
                source_files: vec![ffe_content::SourceFile {
                    path: "FIRSTENC.EXE".to_owned(),
                    size: 1,
                    sha256: "a".repeat(64),
                }],
                complete_game_assets: false,
                unresolved: vec!["synthetic".to_owned()],
                files: Vec::new(),
            };
            let assets = indices
                .map(|index| ffe_content::Asset {
                    id: format!("base:music/{}", SONG_NAMES[index]),
                    path: format!("music/{}.hmp", SONG_NAMES[index]),
                    kind: ffe_content::AssetKind::MusicHmp {
                        index: index as u32,
                    },
                    bytes: hmp(),
                })
                .collect();
            let bytes = ffe_content::build(manifest, assets).unwrap();
            ffe_content::read(&bytes).unwrap()
        }

        let v29 = cache(29, 0..SONG_COUNT);
        let music = cached_music("missing-music", &v29);
        assert_eq!(
            music.cached_indices().collect::<Vec<_>>(),
            (0..SONG_COUNT).collect::<Vec<_>>()
        );

        let v28 = cache(28, 0..1);
        let music = cached_music("missing-music", &v28);
        assert_eq!(music.cached_indices().collect::<Vec<_>>(), vec![0]);
    }

    #[test]
    fn the_sound_page_maps_to_settings_and_flags() {
        let recorder = Recorder::default();
        let mut game = GameAudio::new(recorder.clone());
        let mut prefs = Prefs {
            sound: [
                true, true, false, false, true, false, true, false, true, true,
            ],
            ..Prefs::default()
        };
        game.apply_prefs(&prefs);
        let settings = game.audio().settings();
        assert!(settings.effects_on);
        assert!(settings.music_on);
        let flags = game.audio().sound_flags();
        assert!(!flags.engine_sound);
        assert!(!flags.music_after_hyperspace);
        assert!(flags.space_station);
        assert!(!flags.docking_music);
        assert!(flags.wind_noise);
        assert!(!flags.music_in_battles);
        assert!(flags.icon_beeps);
        assert!(flags.continuous_music);

        prefs.sound[0] = false;
        prefs.sound[1] = false;
        game.apply_prefs(&prefs);
        assert!(!game.audio().settings().effects_on);
        assert!(!game.audio().settings().music_on);
    }
}
