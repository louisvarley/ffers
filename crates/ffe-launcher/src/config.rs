//! The launcher's own choices (`saves/launcher.cfg`): where the game files
//! are, and how to start the Classic game. The game's settings
//! live in `saves/config.cfg` (`ffe_rs::settings`), which the launcher edits
//! through the game's own reader and writer.

use std::path::{Path, PathBuf};

pub const LAUNCHER_FILE: &str = "launcher.cfg";
const MAX_BYTES: u64 = 16 * 1024;

/// The start points the game accepts (`--start`), with their names.
/// The code is the game's `--start` type (F998's arms; the list index is the code).
pub const STARTS: [(u8, &str, &str); 4] = [
    (0, "Gateway (Hope)", "Default: a Saker Mk III on Hope."),
    (1, "Ross 154", "An Eagle on a starport pad in Ross 154."),
    (2, "Sol (Mars)", "An Eagle on a starport pad on Mars."),
    (
        3,
        "Lave Station",
        "Docked at the station in the Lave system.",
    ),
];

/// Which intro the game opens with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum IntroChoice {
    #[default]
    FirstEncounters,
    /// The built-in Frontier-style flight (the game's `--intro elite-ii`).
    Frontier,
    None,
}

impl IntroChoice {
    /// The game's `--intro` value, also the one saved.
    pub fn code(self) -> &'static str {
        match self {
            Self::FirstEncounters => "first-encounters",
            Self::Frontier => "elite-ii",
            Self::None => "none",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Launcher {
    pub game: PathBuf,
    pub start: u8,
    pub intro: IntroChoice,
    pub record: bool,
    /// A folder of the CD videos chosen by the player; `None` uses the game
    /// folder's own `DATA` folder when it has one.
    pub videos: Option<PathBuf>,
    /// Look for a newer release on GitHub when the launcher starts.
    pub check_updates: bool,
    /// The release tag whose update popup was skipped (the popup does not come back for it,
    /// only for a newer release); empty when none was.
    pub skipped_update: String,
    /// The launcher version that last ran, to say when an update has landed.
    pub last_version: String,
    /// The debug start's settings (`ffe_rs::debug_start`), used only when the
    /// launcher runs with `--debug`.
    pub debug_start: String,
    /// Whether they are applied.
    pub debug_on: bool,
    /// Whether the game's debug console is there, under `--debug`.
    pub debug_console: bool,
}

/// Where the videos are and how many clips (AVI files) are there.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Videos {
    /// The folder looked in (a chosen one even when it holds no videos).
    pub folder: Option<PathBuf>,
    pub count: usize,
    /// The player chose the folder (rather than the game's own `DATA`).
    pub custom: bool,
}

impl Videos {
    pub fn found(&self) -> bool {
        self.count > 0
    }
}

/// The videos: the `FMVs` folder beside the launcher when it holds clips, else
/// the game's own `DATA` folder (a `game.bin` has none).
pub fn fmv_videos(root: &Path, game: &Path) -> Videos {
    let folder = root.join(ffe_rs::fmv::FOLDER);
    let count = ffe_rs::fmv::count_avi(&folder);
    if count > 0 {
        return Videos {
            folder: Some(folder),
            count,
            custom: false,
        };
    }
    resolve_videos(game, None)
}

/// The videos for `game`: the player's `custom` folder (or the `DATA` folder
/// inside it) when set, else the game folder's own `DATA` folder.
pub fn resolve_videos(game: &Path, custom: Option<&Path>) -> Videos {
    let folder = match custom {
        Some(path) => Some(ffe_rs::fmv::video_folder(path)),
        None => ffe_rs::fmv::data_folder(game),
    };
    let count = folder.as_deref().map_or(0, ffe_rs::fmv::count_avi);
    Videos {
        folder,
        count,
        custom: custom.is_some(),
    }
}

impl Launcher {
    pub fn defaults(root: &Path) -> Self {
        Self {
            game: game_pack(root),
            start: 0,
            intro: IntroChoice::FirstEncounters,
            record: false,
            videos: None,
            check_updates: true,
            skipped_update: String::new(),
            last_version: String::new(),
            debug_start: String::new(),
            debug_on: false,
            debug_console: true,
        }
    }

    pub fn to_text(&self) -> String {
        let mut out = String::from("# ffe-rs launcher\nversion=1\n");
        out.push_str(&format!("game={}\n", self.game.display()));
        out.push_str(&format!("start={}\n", self.start));
        out.push_str(&format!("intro={}\n", self.intro.code()));
        out.push_str(&format!("record={}\n", on_off(self.record)));
        out.push_str(&format!("check_updates={}\n", on_off(self.check_updates)));
        if !self.skipped_update.is_empty() {
            out.push_str(&format!("skipped_update={}\n", self.skipped_update));
        }
        if !self.last_version.is_empty() {
            out.push_str(&format!("last_version={}\n", self.last_version));
        }
        if let Some(videos) = &self.videos {
            out.push_str(&format!("videos={}\n", videos.display()));
        }
        if !self.debug_start.is_empty() {
            out.push_str(&format!("debug_start={}\n", self.debug_start));
        }
        if !self.debug_console {
            out.push_str("debug_console=off\n");
        }
        if self.debug_on {
            out.push_str("debug_on=on\n");
        }
        out
    }

    /// Read `text` over `self`; unknown or malformed lines are ignored.
    pub fn read(&mut self, text: &str) {
        for line in text.lines() {
            let line = line.trim();
            if line.starts_with('#') {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let value = value.trim();
            match key.trim() {
                "game" if !value.is_empty() => self.game = PathBuf::from(value),
                "start" => {
                    if let Ok(start) = value.parse::<u8>() {
                        if STARTS.iter().any(|(code, _, _)| *code == start) {
                            self.start = start;
                        }
                    }
                }
                // Older files had only a switch to leave the intro out.
                "skip_intro" if value == "on" => self.intro = IntroChoice::None,
                "intro" => {
                    let all = [
                        IntroChoice::FirstEncounters,
                        IntroChoice::Frontier,
                        IntroChoice::None,
                    ];
                    if let Some(choice) = all.into_iter().find(|c| c.code() == value) {
                        self.intro = choice;
                    }
                }
                "record" => self.record = value == "on",
                "check_updates" => self.check_updates = value != "off",
                "skipped_update" => self.skipped_update = value.to_owned(),
                "last_version" => self.last_version = value.to_owned(),
                "debug_start" => self.debug_start = value.to_owned(),
                "debug_on" => self.debug_on = value == "on",
                "debug_console" => self.debug_console = value != "off",
                "videos" => {
                    self.videos = (!value.is_empty()).then(|| PathBuf::from(value));
                }
                _ => {}
            }
        }
    }

    pub fn load(saves: &Path, root: &Path) -> Self {
        let mut launcher = Self::defaults(root);
        let path = saves.join(LAUNCHER_FILE);
        if let Ok(meta) = std::fs::symlink_metadata(&path) {
            if meta.is_file() && meta.len() <= MAX_BYTES {
                if let Ok(text) = std::fs::read_to_string(&path) {
                    launcher.read(&text);
                }
            }
        }
        // The game is the shareware pack beside the launcher; folders saved by older builds are ignored.
        launcher.game = game_pack(root);
        launcher
    }

    pub fn save(&self, saves: &Path) -> Result<(), String> {
        std::fs::create_dir_all(saves).map_err(|e| e.to_string())?;
        let path = saves.join(LAUNCHER_FILE);
        let temporary = saves.join(format!("{LAUNCHER_FILE}.tmp"));
        std::fs::write(&temporary, self.to_text()).map_err(|e| e.to_string())?;
        std::fs::rename(&temporary, &path).map_err(|e| e.to_string())
    }
}

fn on_off(value: bool) -> &'static str {
    if value {
        "on"
    } else {
        "off"
    }
}

/// The folder that holds `saves` and `recordings`: the nearest of the
/// launcher's folder and four parents with saved launcher settings, a
/// `game\FIRSTENC.EXE` (the checkout's layout, `target\release\` below it)
/// or the workspace's `Cargo.toml`, else the launcher's own folder. The game
/// searches the same way.
pub fn find_root() -> PathBuf {
    // An AppImage runs from a read-only mount that vanishes when it exits: the player's `game`,
    // `saves` and `music.bin` belong beside the `.AppImage` file itself (`$APPIMAGE`).
    let beside = std::env::var_os("APPIMAGE")
        .map(PathBuf::from)
        .and_then(|image| image.parent().map(Path::to_path_buf))
        .filter(|dir| dir.is_dir())
        .or_else(|| {
            std::env::current_exe()
                .ok()
                .and_then(|exe| exe.parent().map(Path::to_path_buf))
        })
        .unwrap_or_else(|| PathBuf::from("."));
    // A macOS app bundle must not be written into: keep the player's files beside the `.app` when
    // that folder already holds them, else in `~/Library/Application Support/ffe-rs`.
    if let Some(app_folder) = std::env::current_exe()
        .ok()
        .and_then(|exe| bundle_parent(&exe))
    {
        if has_player_files(&app_folder) {
            return app_folder;
        }
        if let Some(home) = std::env::var_os("HOME") {
            let support = Path::new(&home).join("Library/Application Support/ffe-rs");
            if std::fs::create_dir_all(&support).is_ok() {
                return support;
            }
        }
    }
    root_from(&beside)
}

/// For a program inside `Name.app/Contents/MacOS/`, the folder that holds `Name.app`.
pub fn bundle_parent(exe: &Path) -> Option<PathBuf> {
    let macos = exe.parent()?;
    let contents = macos.parent()?;
    let app = contents.parent()?;
    (macos.file_name()? == "MacOS"
        && contents.file_name()? == "Contents"
        && app.extension()? == "app")
        .then(|| app.parent().map(Path::to_path_buf))?
}

/// Whether `dir` already holds a game folder or the launcher's saved settings.
fn has_player_files(dir: &Path) -> bool {
    dir.join("saves").join(LAUNCHER_FILE).is_file()
        || dir.join("game").join("FIRSTENC.EXE").is_file()
        || dir.join(ffe_tools::BIN_FILE).is_file()
}

pub fn root_from(beside: &Path) -> PathBuf {
    let candidates = || beside.ancestors().take(5);
    candidates()
        .find(|dir| dir.join("saves").join(LAUNCHER_FILE).is_file())
        .or_else(|| candidates().find(|dir| dir.join("game").join("FIRSTENC.EXE").is_file()))
        .or_else(|| candidates().find(|dir| dir.join(ffe_tools::BIN_FILE).is_file()))
        .or_else(|| {
            candidates().find(|dir| dir.join("Cargo.toml").is_file() && dir.join("crates").is_dir())
        })
        .map_or_else(|| beside.to_path_buf(), Path::to_path_buf)
}

/// The game executable beside the launcher.
pub fn game_executable() -> Option<PathBuf> {
    let dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
    let name = if cfg!(windows) { "ffers.exe" } else { "ffers" };
    let path = dir.join(name);
    path.is_file().then_some(path)
}

/// `yyyymmdd-hhmmss` (UTC) for a recording's file name.
pub fn stamp(seconds: u64) -> String {
    let days = (seconds / 86_400) as i64;
    let rest = seconds % 86_400;
    // Days since 1970-01-01 to a civil date (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}{month:02}{day:02}-{:02}{:02}{:02}",
        rest / 3600,
        rest / 60 % 60,
        rest % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_round_trips() {
        let root = Path::new("/games/ffe");
        let mut launcher = Launcher::defaults(root);
        launcher.start = 1;
        launcher.intro = IntroChoice::Frontier;
        launcher.last_version = "0.9.29".to_owned();
        launcher.record = false;
        launcher.check_updates = false;
        launcher.videos = Some(PathBuf::from("/discs/elite3/DATA"));
        launcher.skipped_update = "v0.9.20".to_owned();
        launcher.debug_start = "place=44341016:96;ship=31;items=2,16".to_owned();
        launcher.debug_on = true;
        launcher.debug_console = false;
        let mut read = Launcher::defaults(root);
        read.read(&launcher.to_text());
        assert_eq!(read, launcher);
        // No skipped update writes nothing and reads back empty.
        let fresh = Launcher::defaults(root);
        assert!(!fresh.to_text().contains("skipped_update"));
    }

    #[test]
    fn retired_accurate_earth_key_does_not_change_other_preferences() {
        let mut launcher = Launcher::defaults(Path::new("/games/ffe"));
        launcher.read("accurate_earth=off\nrecord=on\n");
        assert!(launcher.record);
        assert!(!launcher.to_text().contains("accurate_earth="));
    }

    #[test]
    fn an_old_skip_intro_switch_still_means_no_intro() {
        let mut launcher = Launcher::defaults(Path::new("/games/ffe"));
        launcher.read("skip_intro=off\n");
        assert_eq!(launcher.intro, IntroChoice::FirstEncounters);
        launcher.read("skip_intro=on\n");
        assert_eq!(launcher.intro, IntroChoice::None);
    }

    #[test]
    fn an_app_bundles_files_belong_outside_it() {
        assert_eq!(
            bundle_parent(Path::new(
                "/Applications/ffers.app/Contents/MacOS/ffe-launcher"
            )),
            Some(PathBuf::from("/Applications"))
        );
        assert_eq!(bundle_parent(Path::new("/games/ffe/ffe-launcher")), None);
        assert_eq!(
            bundle_parent(Path::new("/x/Contents/MacOS/ffe-launcher")),
            None
        );
    }

    #[test]
    fn every_listed_start_round_trips_and_codes_are_list_indices() {
        for (index, (code, _, _)) in STARTS.iter().enumerate() {
            assert_eq!(usize::from(*code), index);
            let mut read = Launcher::defaults(Path::new("/games/ffe"));
            read.read(&format!("start={code}\n"));
            assert_eq!(read.start, *code);
        }
        let mut read = Launcher::defaults(Path::new("/games/ffe"));
        read.read("start=4\n");
        assert_eq!(read.start, 0, "types 4 and 5 repeat the default arm");
    }

    #[test]
    fn videos_come_from_the_games_data_folder_unless_one_is_chosen() {
        let game = tempfile::tempdir().unwrap();
        let none = resolve_videos(game.path(), None);
        assert!(!none.found() && none.folder.is_none() && !none.custom);
        let data = game.path().join("DATA");
        std::fs::create_dir(&data).unwrap();
        std::fs::write(data.join("BB1.AVI"), b"x").unwrap();
        std::fs::write(data.join("BB1.BMP"), b"x").unwrap();
        let auto = resolve_videos(game.path(), None);
        assert_eq!((auto.count, auto.custom), (1, false));
        assert_eq!(auto.folder, Some(data));
        // A chosen disc root resolves to its DATA folder and wins.
        let disc = tempfile::tempdir().unwrap();
        std::fs::create_dir(disc.path().join("DATA")).unwrap();
        std::fs::write(disc.path().join("DATA").join("G1.AVI"), b"x").unwrap();
        std::fs::write(disc.path().join("DATA").join("G2.AVI"), b"x").unwrap();
        let chosen = resolve_videos(game.path(), Some(disc.path()));
        assert_eq!((chosen.count, chosen.custom), (2, true));
        // A chosen folder with no videos is kept, and not found.
        let empty = tempfile::tempdir().unwrap();
        let missing = resolve_videos(game.path(), Some(empty.path()));
        assert!(!missing.found() && missing.custom);
        assert_eq!(missing.folder, Some(empty.path().to_path_buf()));
    }

    #[test]
    fn bad_lines_keep_the_defaults() {
        let root = Path::new("/games/ffe");
        let mut read = Launcher::defaults(root);
        read.read("start=9\nnonsense\nrecord=maybe\n");
        assert_eq!(read.start, 0);
        assert!(!read.record);
    }

    #[test]
    fn the_root_is_the_checkout_without_saved_settings() {
        let dir = tempfile::tempdir().unwrap();
        let release = dir.path().join("target").join("release");
        std::fs::create_dir_all(&release).unwrap();
        // A plain folder: the launcher's own.
        assert_eq!(root_from(&release), release);
        // The checkout's game folder.
        std::fs::create_dir_all(dir.path().join("game")).unwrap();
        std::fs::write(dir.path().join("game").join("FIRSTENC.EXE"), b"x").unwrap();
        assert_eq!(root_from(&release), dir.path());
        // Saved launcher settings win.
        std::fs::create_dir_all(release.join("saves")).unwrap();
        std::fs::write(release.join("saves").join(LAUNCHER_FILE), b"x").unwrap();
        assert_eq!(root_from(&release), release);
    }

    #[test]
    fn stamps_are_utc_dates() {
        assert_eq!(stamp(0), "19700101-000000");
        assert_eq!(stamp(1_793_667_723), "20261103-010203");
    }
}

/// The shareware game pack the launcher plays, beside the launcher's `saves` folder.
pub fn game_pack(root: &Path) -> PathBuf {
    root.join(ffe_tools::BIN_FILE)
}

/// Remove the music pack, made from the game's files, before switching installations.
/// A failed removal leaves the caller on the previous source directory.
pub fn invalidate_music(root: &Path, previous: &Path, next: &Path) -> Result<(), String> {
    let identity = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    if identity(previous) == identity(next) {
        return Ok(());
    }
    let path = root.join("music.bin");
    match std::fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!(
            "Could not remove {}: {error}. Game folder was not changed.",
            path.display()
        )),
    }
}

#[cfg(test)]
mod music_invalidation_tests {
    use super::*;
    #[test]
    fn switching_folders_removes_the_music_pack_only() {
        let root = tempfile::tempdir().unwrap();
        let previous = root.path().join("previous");
        let next = root.path().join("next");
        std::fs::create_dir(&previous).unwrap();
        std::fs::create_dir(&next).unwrap();
        let assets = root.path().join("asset.bin");
        let music = root.path().join("music.bin");
        std::fs::write(&assets, b"shipped pack").unwrap();
        std::fs::write(&music, b"old music").unwrap();
        invalidate_music(root.path(), &previous, &previous.join(".")).unwrap();
        assert!(assets.is_file());
        assert!(music.is_file());
        invalidate_music(root.path(), &previous, &next).unwrap();
        assert!(assets.is_file());
        assert!(!music.exists());
        invalidate_music(root.path(), &previous, &next).unwrap();
    }
    #[test]
    fn removal_failure_is_reported() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join("music.bin")).unwrap();
        assert!(invalidate_music(root.path(), Path::new("old"), Path::new("new")).is_err());
    }
}
