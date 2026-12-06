//! The Classic launcher: verify original game files, edit shared settings
//! and start the game. The look
//! follows the approved launcher mockup (`assets/`): a 1536x1024 design
//! canvas, scaled to the window, over the cleaned mockup artwork.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod checks;
mod config;
mod controls_ui;
mod draw;
mod ffed3d_assets;
mod update;

use checks::{Kind, Level, Report};
use config::{IntroChoice, Launcher, Videos};
use draw::{Icon, CREAM, CYAN, DIM, OLIVE, PANEL, VERIFIED};
use eframe::egui::{
    self, pos2, vec2, Align2, Color32, CornerRadius, Rect, RichText, Sense, Stroke, TextureHandle,
    UiBuilder, Vec2,
};
use ffe_rs::display::{Filter, FitMode, PixelAspect, RenderMode};
use ffe_rs::enhancements::catalog::{self, Entry, Group};
use ffe_rs::modern::Graphics;
use ffe_rs::prefs;
use ffe_rs::settings::{self, Config};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::mpsc::{self, Receiver};

/// The design canvas (the mockup's size).
const CANVAS: Vec2 = vec2(1536.0, 1024.0);
const WARNING: Color32 = Color32::from_rgb(240, 190, 70);
const FAILED: Color32 = Color32::from_rgb(255, 96, 80);
/// Corner radii of the sidebar panel and of its items.
const SIDEBAR_RADIUS: f32 = 18.0;
const ITEM_RADIUS: f32 = 12.0;
/// The sidebar items' label size: one size for all, which "Enhancements" (the
/// longest label) fits.
const SIDEBAR_LABEL_SIZE: f32 = 23.0;

/// The project's home on GitHub.
const GITHUB_URL: &str = "https://github.com/louisvarley/ffers";

/// The game's console output from the last launch.
const GAME_LOG: &str = "last-run.log";
/// The launcher's own errors (a Windows GUI program has no console).
const LAUNCHER_LOG: &str = "launcher.log";

fn main() {
    // A GUI program on Windows has no console: a panic would vanish without
    // a word. Log it beside the saves and show it.
    std::panic::set_hook(Box::new(|info| {
        let message = format!("The launcher stopped unexpectedly:\n\n{info}");
        report_fatal(&message);
    }));
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Frontier: First Encounters (Elite 3) Launcher")
            .with_inner_size([1152.0, 768.0])
            .with_min_inner_size([768.0, 512.0])
            .with_icon(draw::window_icon()),
        ..Default::default()
    };
    if let Err(error) = eframe::run_native(
        "ffe-rs Launcher",
        options,
        Box::new(|cc| Ok(Box::new(App::new(&cc.egui_ctx)))),
    ) {
        report_fatal(&format!(
            "The launcher could not open its window.\n\n{error}"
        ));
        std::process::exit(1);
    }
}

/// Write `message` to `saves/launcher.log` and show it (a message box on
/// Windows and macOS, standard error elsewhere).
fn report_fatal(message: &str) {
    let saves = config::find_root().join("saves");
    let _ = std::fs::create_dir_all(&saves);
    let _ = std::fs::write(saves.join(LAUNCHER_LOG), message);
    eprintln!("{message}");
    #[cfg(any(windows, target_os = "macos"))]
    {
        let _ = rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title("Frontier: First Encounters Launcher")
            .set_description(message)
            .set_buttons(rfd::MessageButtons::Ok)
            .show();
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Play,
    Settings,
    Enhancements,
    About,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Display,
    Game,
    Controls,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Job {
    Game,
}

/// Where the check for a newer GitHub release has got to.
enum UpdateState {
    /// Not looked yet (the check is off, or has not started).
    Idle,
    Checking(Receiver<Result<update::Release, String>>),
    UpToDate,
    Available(update::Release),
    Installing(Receiver<Result<usize, String>>, update::Release),
    Failed(String),
}

enum ArtInstallState {
    Installing {
        receive: Receiver<ffed3d_assets::InstallEvent>,
        progress: f32,
        phase: &'static str,
    },
    Failed(String),
}

struct App {
    root: PathBuf,
    saves: PathBuf,
    launcher: Launcher,
    /// Where the game videos are, and how many (AVI files).
    videos: Videos,
    /// The Elite II folder last looked in, and whether its intro loads.
    elite_ii_seen: Option<(PathBuf, bool)>,
    config: Config,
    page: Page,
    tab: Tab,
    game_text: String,
    game_report: Option<Report>,
    jobs: Vec<(Job, Receiver<Report>)>,
    child: Option<Child>,
    notice: Option<(Level, String)>,
    background: TextureHandle,
    /// The folder the launcher's program files are in (and updates are written to).
    install_dir: PathBuf,
    update: UpdateState,
    ffed3d_install: Option<ArtInstallState>,
    /// The action whose new Custom binding the Controls tab is waiting for a press of.
    listening: Option<ffe_rs::input::Action>,
    /// The controller reader the Controls tab uses to hear a binding (made when first needed).
    pads: Option<ffe_rs::gamepad::Gamepads>,
    /// The Controls tab's filter text for the action list.
    control_filter: String,
    /// "Reset all" is waiting for a yes.
    confirm_reset: bool,
    /// The Enhancements page's chosen category ([`catalog::GROUPS`] index;
    /// `None` shows every group).
    enhancement_group: Option<usize>,
    /// The Enhancements page's search text.
    enhancement_search: String,
}

impl App {
    fn new(ctx: &egui::Context) -> Self {
        draw::fonts(ctx);
        draw::style(ctx);
        let background = draw::background(ctx);
        let root = config::find_root();
        let saves = root.join("saves");
        let launcher = Launcher::load(&saves, &root);
        let config = settings::load_config(&saves).unwrap_or_default();
        let videos = config::resolve_videos(&launcher.game, launcher.videos.as_deref());
        let mut app = Self {
            game_text: launcher.game.display().to_string(),
            root,
            saves,
            launcher,
            videos,
            elite_ii_seen: None,
            config,
            page: Page::Play,
            tab: Tab::Display,
            game_report: None,
            jobs: Vec::new(),
            child: None,
            notice: None,
            background,
            install_dir: std::env::current_exe()
                .ok()
                .and_then(|exe| exe.parent().map(Path::to_path_buf))
                .unwrap_or_else(|| PathBuf::from(".")),
            update: UpdateState::Idle,
            ffed3d_install: None,
            listening: None,
            pads: None,
            control_filter: String::new(),
            confirm_reset: false,
            enhancement_group: None,
            enhancement_search: String::new(),
        };
        update::remove_leftovers(&app.install_dir);
        app.start(Job::Game);
        if app.launcher.check_updates {
            app.check_for_update();
        }
        app
    }

    /// Ask GitHub, in the background, whether a newer release exists.
    fn check_for_update(&mut self) {
        if matches!(
            self.update,
            UpdateState::Checking(_) | UpdateState::Installing(..)
        ) {
            return;
        }
        let (send, receive) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = send.send(update::fetch_latest());
        });
        self.update = UpdateState::Checking(receive);
    }

    /// Download and install `release`, then (in [`Self::poll`]) restart the launcher.
    fn install_update(&mut self, release: update::Release) {
        if self.child.is_some() {
            self.notice = Some((Level::Warning, "Close the game before updating.".to_owned()));
            return;
        }
        let (send, receive) = mpsc::channel();
        let install = self.install_dir.clone();
        let job = release.clone();
        std::thread::spawn(move || {
            let _ = send.send(update::download_and_install(&job, &install));
        });
        self.update = UpdateState::Installing(receive, release);
    }

    fn poll_update(&mut self) {
        let state = std::mem::replace(&mut self.update, UpdateState::Idle);
        self.update = match state {
            UpdateState::Checking(receive) => match receive.try_recv() {
                Ok(Ok(release)) if update::is_newer(update::current_version(), release.version) => {
                    UpdateState::Available(release)
                }
                Ok(Ok(_)) => UpdateState::UpToDate,
                Ok(Err(error)) => UpdateState::Failed(error),
                Err(mpsc::TryRecvError::Empty) => UpdateState::Checking(receive),
                Err(mpsc::TryRecvError::Disconnected) => {
                    UpdateState::Failed("The update check stopped.".to_owned())
                }
            },
            UpdateState::Installing(receive, release) => match receive.try_recv() {
                Ok(Ok(_)) => {
                    // The new launcher is in place: start it and leave.
                    if let Some(exe) = update::relaunch_path(&self.install_dir) {
                        if Command::new(exe).spawn().is_ok() {
                            std::process::exit(0);
                        }
                    }
                    self.notice = Some((
                        Level::Good,
                        format!("Updated to {}. Restart the launcher.", release.tag),
                    ));
                    UpdateState::UpToDate
                }
                Ok(Err(error)) => {
                    self.notice = Some((Level::Bad, error.clone()));
                    UpdateState::Available(release)
                }
                Err(mpsc::TryRecvError::Empty) => UpdateState::Installing(receive, release),
                Err(mpsc::TryRecvError::Disconnected) => {
                    UpdateState::Failed("The update stopped unexpectedly.".to_owned())
                }
            },
            other => other,
        };
    }

    /// A popup when a newer version has been found: download it (install it where the launcher
    /// can, else open its page) or skip it. A skipped version is remembered, so the popup comes
    /// back only for a newer one; the footer's update button stays for later.
    fn update_popup(&mut self, ctx: &egui::Context) {
        if let UpdateState::Installing(_, release) = &self.update {
            // The install runs in the background and the launcher restarts when it is done.
            let tag = release.tag.clone();
            egui::Modal::new(egui::Id::new("update_progress"))
                .frame(popup_frame(ctx))
                .show(ctx, |ui| {
                    ui.set_width(360.0);
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(
                            RichText::new(format!("Updating to {tag}..."))
                                .font(draw::font(20.0, draw::REGULAR))
                                .color(CREAM),
                        );
                    });
                });
            return;
        }
        let UpdateState::Available(release) = &self.update else {
            return;
        };
        if self.launcher.skipped_update == release.tag {
            return;
        }
        let release = release.clone();
        let installs = update::can_install(&self.install_dir) && release.asset_url.is_some();
        let (mut update_now, mut skip) = (false, false);
        egui::Modal::new(egui::Id::new("update_popup"))
            .frame(popup_frame(ctx))
            .show(ctx, |ui| {
                ui.set_width(360.0);
                ui.label(
                    RichText::new("New version available")
                        .font(draw::font(24.0, draw::BOLD))
                        .color(CREAM),
                );
                ui.add_space(6.0);
                ui.label(
                    RichText::new(format!(
                        "{} (you have v{})",
                        release.tag,
                        env!("CARGO_PKG_VERSION")
                    ))
                    .font(draw::font(18.0, draw::REGULAR))
                    .color(DIM),
                );
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    let label = if installs {
                        "Update"
                    } else {
                        "Open download page"
                    };
                    if ui.add(pill(label, true)).clicked() {
                        update_now = true;
                    }
                    if ui.add(pill("Skip", false)).clicked() {
                        skip = true;
                    }
                });
            });
        if update_now {
            self.update_action(release);
        } else if skip {
            self.launcher.skipped_update = release.tag;
            self.save_launcher();
        }
    }

    /// What the update button does for `release`: install it when this is a packaged Windows
    /// release with a package to download, else open its page.
    fn update_action(&mut self, release: update::Release) {
        if update::can_install(&self.install_dir) && release.asset_url.is_some() {
            self.install_update(release);
        } else {
            open_url(&release.page);
        }
    }

    fn busy(&self, job: Job) -> bool {
        self.jobs.iter().any(|(j, _)| *j == job)
    }

    fn start(&mut self, job: Job) {
        if self.busy(job) {
            return;
        }
        let (send, receive) = mpsc::channel();
        let game = self.launcher.game.clone();
        let music_bin = self.root.join("music.bin");
        std::thread::spawn(move || {
            let report = match job {
                Job::Game => checks::verify_game_and_prepare_music(&game, &music_bin),
            };
            let _ = send.send(report);
        });
        self.jobs.push((job, receive));
    }

    fn game_ok(&self) -> bool {
        self.game_report
            .as_ref()
            .is_some_and(|report| report.level != Level::Bad)
    }

    fn poll(&mut self) {
        self.poll_update();
        self.poll_ffed3d_install();
        let mut finished = Vec::new();
        self.jobs.retain(|(job, receive)| match receive.try_recv() {
            Ok(report) => {
                finished.push((*job, report));
                false
            }
            Err(mpsc::TryRecvError::Empty) => true,
            Err(mpsc::TryRecvError::Disconnected) => false,
        });
        for (job, report) in finished {
            match job {
                Job::Game => self.game_report = Some(report),
            }
        }
        if let Some(child) = &mut self.child {
            if let Ok(Some(status)) = child.try_wait() {
                self.notice = Some(if status.success() {
                    (Level::Good, "The game has closed.".to_owned())
                } else {
                    // The game prints its reason last (see About > game log).
                    let reason = std::fs::read_to_string(self.saves.join(GAME_LOG))
                        .ok()
                        .and_then(|log| {
                            log.lines()
                                .map(str::trim)
                                .rfind(|line| !line.is_empty() && !line.starts_with("Press Enter"))
                                .map(str::to_owned)
                        });
                    match reason {
                        Some(reason) => (Level::Bad, format!("The game stopped: {reason}")),
                        None => (Level::Bad, format!("The game stopped with {status}.")),
                    }
                });
                self.child = None;
                // The game saves its own options; pick up what it changed.
                if let Some(config) = settings::load_config(&self.saves) {
                    self.config = config;
                }
            }
        }
    }

    fn poll_ffed3d_install(&mut self) {
        let Some(ArtInstallState::Installing {
            receive,
            mut progress,
            mut phase,
        }) = self.ffed3d_install.take()
        else {
            return;
        };
        loop {
            match receive.try_recv() {
                Ok(ffed3d_assets::InstallEvent::Downloading(value)) => {
                    progress = value.clamp(0.0, 1.0);
                    phase = "Downloading FFED3D-AJ art";
                }
                Ok(ffed3d_assets::InstallEvent::Extracting) => {
                    progress = 0.94;
                    phase = "Extracting model and texture files";
                }
                Ok(ffed3d_assets::InstallEvent::Installing) => {
                    progress = 0.98;
                    phase = "Installing the art files";
                }
                Ok(ffed3d_assets::InstallEvent::Finished(Ok(count))) => {
                    self.notice =
                        Some((Level::Good, format!("Installed {count} FFED3D art files.")));
                    self.ffed3d_install = None;
                    return;
                }
                Ok(ffed3d_assets::InstallEvent::Finished(Err(error))) => {
                    self.ffed3d_install = Some(ArtInstallState::Failed(error));
                    return;
                }
                Err(mpsc::TryRecvError::Empty) => {
                    self.ffed3d_install = Some(ArtInstallState::Installing {
                        receive,
                        progress,
                        phase,
                    });
                    return;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.ffed3d_install = Some(ArtInstallState::Failed(
                        "The FFED3D download stopped unexpectedly.".to_owned(),
                    ));
                    return;
                }
            }
        }
    }

    fn start_ffed3d_install(&mut self) {
        if matches!(
            self.ffed3d_install,
            Some(ArtInstallState::Installing { .. })
        ) {
            return;
        }
        let root = self.root.clone();
        let (send, receive) = mpsc::channel();
        std::thread::spawn(move || {
            let outcome = ffed3d_assets::install(&root, send.clone());
            let _ = send.send(ffed3d_assets::InstallEvent::Finished(outcome));
        });
        self.ffed3d_install = Some(ArtInstallState::Installing {
            receive,
            progress: 0.0,
            phase: "Checking for saved archive",
        });
    }

    fn ffed3d_popup(&mut self, ctx: &egui::Context) {
        let Some(state) = self.ffed3d_install.as_ref() else {
            return;
        };
        let mut close = false;
        let mut retry = false;
        egui::Modal::new(egui::Id::new("ffed3d_assets_popup"))
            .frame(popup_frame(ctx))
            .show(ctx, |ui| {
                ui.set_width(440.0);
                ui.heading("Modern graphics need FFED3D art");
                ui.add_space(8.0);
                match state {
                    ArtInstallState::Installing { progress, phase, .. } => {
                        ui.label(*phase);
                        ui.add(
                            egui::ProgressBar::new(*progress)
                                .desired_width(ui.available_width())
                                .show_percentage(),
                        );
                        ui.label("The archive is about 1.05 GB. Download and installation can take a while.");
                        ui.add_space(12.0);
                        ui.spinner();
                    }
                    ArtInstallState::Failed(error) => {
                        ui.label(format!(
                            "The FFED3D art could not be installed. A completed archive is kept as FFED3DAJ.zip in the game folder; an interrupted download is kept as FFED3DAJ.zip.part so it can resume.\n\n{error}"
                        ));
                        ui.add_space(12.0);
                        ui.horizontal(|ui| {
                            if ui.button("Retry / resume").clicked() {
                                retry = true;
                            }
                            if ui.button("Close").clicked() {
                                close = true;
                            }
                        });
                    }
                }
            });
        if retry {
            self.start_ffed3d_install();
        }
        if close {
            self.ffed3d_install = None;
        }
    }

    fn verify_game_folder(&mut self, path: PathBuf) {
        let next = config::detect_game(&path).unwrap_or(path);
        if let Err(error) = config::invalidate_assets(&self.root, &self.launcher.game, &next) {
            self.notice = Some((Level::Bad, error));
            return;
        }
        self.jobs.clear(); // Discard results for the previously selected folder.
        self.launcher.game = next;
        self.game_text = self.launcher.game.display().to_string();
        self.refresh_videos();
        self.save_launcher();
        self.game_report = None;
        self.start(Job::Game);
    }

    /// Whether the chosen Elite II folder has an intro to show. Reading it
    /// means reading the disc image, so the answer is kept for the folder.
    fn elite_ii_found(&mut self) -> bool {
        let folder = &self.launcher.elite_ii;
        match &self.elite_ii_seen {
            Some((seen, found)) if seen == folder => *found,
            _ => {
                let found = ffe_content::fe2_intro::load(folder).is_ok();
                self.elite_ii_seen = Some((folder.clone(), found));
                found
            }
        }
    }

    /// The Play page's choice of intro, with the Elite II folder when wanted.
    fn intro_row(&mut self, ui: &mut egui::Ui) {
        let elite = self.launcher.intro == IntroChoice::EliteIi;
        let found = elite && self.elite_ii_found();
        let about = match self.launcher.intro {
            IntroChoice::FirstEncounters => "The First Encounters intro.".to_owned(),
            IntroChoice::None => "Go straight to the game.".to_owned(),
            IntroChoice::EliteIi if found => {
                format!("Your Elite II intro, from {}", self.launcher.elite_ii.display())
            }
            IntroChoice::EliteIi => "A built-in flight in to Earth's starport. Choose your                  Frontier: Elite II folder (English DOS) to show its intro instead."
                .to_owned(),
        };
        let mut picked = None;
        option_row(ui, "Intro", &about, |ui| {
            choice(
                ui,
                &mut self.launcher.intro,
                &[
                    (IntroChoice::FirstEncounters, "First Encounters"),
                    (IntroChoice::EliteIi, "Frontier"),
                    (IntroChoice::None, "None"),
                ],
            );
            if elite && ui.button("Folder...").clicked() {
                picked = pick_folder(
                    "Choose your Frontier: Elite II folder",
                    &self.launcher.elite_ii,
                );
            }
        });
        if let Some(path) = picked {
            self.launcher.elite_ii = path;
            self.elite_ii_seen = None;
        }
    }

    /// Look for the videos again: the player's folder, else the game's `DATA`.
    fn refresh_videos(&mut self) {
        self.videos = config::resolve_videos(&self.launcher.game, self.launcher.videos.as_deref());
    }

    /// Use `picked` (or the `DATA` folder inside it) for the videos, or say why not.
    fn choose_videos(&mut self, picked: PathBuf) {
        let folder = ffe_rs::fmv::video_folder(&picked);
        if ffe_rs::fmv::count_avi(&folder) == 0 {
            self.notice = Some((
                Level::Warning,
                format!("No AVI files in {}.", folder.display()),
            ));
            return;
        }
        self.launcher.videos = Some(folder);
        self.refresh_videos();
        self.save_launcher();
        self.notice = None;
    }

    /// Go back to the game folder's own `DATA` folder for the videos.
    fn auto_videos(&mut self) {
        self.launcher.videos = None;
        self.refresh_videos();
        self.save_launcher();
    }

    fn save_launcher(&mut self) {
        if let Err(error) = self.launcher.save(&self.saves) {
            self.notice = Some((Level::Bad, format!("Could not save launcher.cfg: {error}")));
        }
    }

    fn save_config(&mut self) {
        let result = std::fs::create_dir_all(&self.saves)
            .map_err(|e| e.to_string())
            .and_then(|()| settings::save_config(&self.saves, &self.config));
        if let Err(error) = result {
            self.notice = Some((Level::Bad, format!("Could not save config.cfg: {error}")));
        }
    }

    fn launch(&mut self) {
        if !self.game_ok() || self.busy(Job::Game) || self.child.is_some() {
            return;
        }
        if self.config.display.graphics == ffe_rs::modern::Graphics::Modern
            && !ffed3d_assets::is_installed(&self.root)
        {
            self.start_ffed3d_install();
            return;
        }
        self.save_config();
        let Some(game) = config::game_executable() else {
            self.notice = Some((
                Level::Bad,
                "ffe-rs was not found beside the launcher.".to_owned(),
            ));
            return;
        };
        let mut command = Command::new(game);
        command.arg("--root").arg(&self.root);
        command.arg("--game").arg(&self.launcher.game);
        command.arg("--start").arg(self.launcher.start.to_string());
        if let Some(videos) = self.videos.folder.as_ref().filter(|_| self.videos.found()) {
            command.arg("--videos").arg(videos);
        }
        command
            .arg("--accurate-earth")
            .arg(if self.launcher.accurate_earth {
                "on"
            } else {
                "off"
            });
        command.arg("--intro").arg(self.launcher.intro.code());
        if self.launcher.intro == IntroChoice::EliteIi {
            command.arg("--elite-ii").arg(&self.launcher.elite_ii);
        }
        if self.launcher.record {
            let dir = self.root.join("recordings");
            let _ = std::fs::create_dir_all(&dir);
            let seconds = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs());
            command
                .arg("--record")
                .arg(dir.join(format!("{}.ffe-input", config::stamp(seconds))));
        }
        command.current_dir(&self.root);
        // No console window: the game's messages go to saves/last-run.log,
        // and with no terminal on stdin it exits at once on an error instead
        // of waiting for Enter.
        let _ = std::fs::create_dir_all(&self.saves);
        command.stdin(std::process::Stdio::null());
        if let Ok(log) = std::fs::File::create(self.saves.join(GAME_LOG)) {
            if let Ok(copy) = log.try_clone() {
                command.stdout(copy);
            }
            command.stderr(log);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        match command.spawn() {
            Ok(child) => {
                self.child = Some(child);
                self.notice = Some((Level::Good, "The game is running.".to_owned()));
            }
            Err(error) => {
                self.notice = Some((Level::Bad, format!("Could not start the game: {error}")));
            }
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll();
        if !self.jobs.is_empty()
            || self.child.is_some()
            || matches!(
                self.ffed3d_install,
                Some(ArtInstallState::Installing { .. })
            )
            || matches!(
                self.update,
                UpdateState::Checking(_) | UpdateState::Installing(..)
            )
        {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }
        // Scale the design canvas to the window (letterboxed).
        let native = ctx.input(|i| i.screen_rect().size()) * ctx.zoom_factor();
        let zoom = (native.x / CANVAS.x).min(native.y / CANVAS.y).max(0.3);
        if (zoom - ctx.zoom_factor()).abs() > 0.001 {
            ctx.set_zoom_factor(zoom);
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(Color32::BLACK))
            .show(ctx, |ui| {
                let screen = ui.max_rect();
                let canvas = Rect::from_center_size(screen.center(), CANVAS);
                let at = |x: f32, y: f32| canvas.min + vec2(x, y);
                let rect =
                    |x0: f32, y0: f32, x1: f32, y1: f32| Rect::from_min_max(at(x0, y0), at(x1, y1));
                ui.painter().image(
                    self.background.id(),
                    canvas,
                    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                    Color32::WHITE,
                );
                self.sidebar(ui, &rect);
                match self.page {
                    Page::Play => self.play(ui, &rect),
                    Page::Settings => {
                        let before = self.config.display.graphics;
                        self.settings(ui, rect(309.0, 372.0, 1515.0, 932.0));
                        if before != ffe_rs::modern::Graphics::Modern
                            && self.config.display.graphics == ffe_rs::modern::Graphics::Modern
                            && !ffed3d_assets::is_installed(&self.root)
                        {
                            self.start_ffed3d_install();
                        }
                    }
                    Page::Enhancements => {
                        self.enhancements(ui, rect(309.0, 372.0, 1515.0, 932.0));
                    }
                    Page::About => self.about(ui, rect(309.0, 372.0, 1515.0, 932.0)),
                }
                self.footer(ui, &at);
            });
        self.update_popup(ctx);
        self.ffed3d_popup(ctx);
    }
}

// --- Frame: sidebar and footer -------------------------------------------

impl App {
    fn sidebar(&mut self, ui: &mut egui::Ui, rect: &dyn Fn(f32, f32, f32, f32) -> Rect) {
        let painter = ui.painter().clone();
        // The sidebar's own translucent olive panel, with rounded corners.
        let frame = rect(22.0, 372.0, 287.0, 945.0);
        draw::chamfer_gradient(
            &painter,
            frame,
            SIDEBAR_RADIUS,
            &[
                (0.0, Color32::from_rgba_unmultiplied(26, 34, 8, 210)),
                (0.6, Color32::from_rgba_unmultiplied(10, 16, 8, 200)),
                (1.0, Color32::from_rgba_unmultiplied(30, 40, 8, 120)),
            ],
        );
        painter.rect_stroke(
            frame,
            SIDEBAR_RADIUS,
            Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(220, 225, 200, 90)),
            egui::StrokeKind::Inside,
        );
        let entries = [
            (Some(Page::Play), "Play", Icon::Play, 388.0),
            (Some(Page::Settings), "Settings", Icon::Settings, 448.0),
            (
                Some(Page::Enhancements),
                "Enhancements",
                Icon::Sparkle,
                508.0,
            ),
            (Some(Page::About), "About", Icon::Info, 568.0),
            // A link, not a page: pinned to the bottom of the panel.
            (None, "GitHub", Icon::Code, 877.0),
        ];
        // A thin divider above the link.
        painter.line_segment(
            [
                rect(46.0, 862.0, 0.0, 0.0).min,
                rect(263.0, 862.0, 0.0, 0.0).min,
            ],
            Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(220, 225, 200, 60)),
        );
        for (index, (page, label, icon, top)) in entries.into_iter().enumerate() {
            let item = rect(34.0, top, 275.0, top + 54.0);
            let response = ui.interact(item, ui.id().with(("nav", index)), Sense::click());
            let selected = page.is_some_and(|page| self.page == page);
            if selected {
                draw::chamfer_gradient(
                    &painter,
                    item,
                    ITEM_RADIUS,
                    &[
                        (0.0, Color32::from_rgb(150, 164, 20)),
                        (0.5, Color32::from_rgb(98, 112, 6)),
                        (1.0, Color32::from_rgb(44, 54, 2)),
                    ],
                );
                painter.rect_stroke(
                    item,
                    ITEM_RADIUS,
                    Stroke::new(1.5_f32, CREAM),
                    egui::StrokeKind::Inside,
                );
            } else if response.hovered() {
                painter.rect_filled(
                    item,
                    ITEM_RADIUS,
                    Color32::from_rgba_unmultiplied(120, 130, 30, 55),
                );
            }
            let centre = pos2(item.left() + 36.0, item.center().y);
            draw::icon(
                &painter,
                icon,
                Rect::from_center_size(centre, Vec2::splat(34.0)),
                CREAM,
            );
            // One size for every item, small enough for "Enhancements",
            // the longest label, to sit inside its item.
            painter.text(
                pos2(item.left() + 76.0, item.center().y),
                Align2::LEFT_CENTER,
                label,
                draw::font(SIDEBAR_LABEL_SIZE, draw::BOLD),
                CREAM,
            );
            let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
            let response = if page.is_none() {
                response.on_hover_text(GITHUB_URL)
            } else {
                response
            };
            if response.clicked() {
                match page {
                    Some(page) => self.page = page,
                    None => open_url(GITHUB_URL),
                }
            }
        }
    }

    fn footer(&mut self, ui: &mut egui::Ui, at: &dyn Fn(f32, f32) -> egui::Pos2) {
        let painter = ui.painter().clone();
        // A newer release: one click installs it (or opens its page where it cannot).
        let button = Rect::from_center_size(at(830.0, 978.0), vec2(380.0, 30.0));
        match &self.update {
            UpdateState::Available(release) => {
                let label = if update::can_install(&self.install_dir) && release.asset_url.is_some()
                {
                    format!("Update to {} - click to install", release.tag)
                } else {
                    format!("{} is available - click for the page", release.tag)
                };
                let release = release.clone();
                if ui
                    .put(
                        button,
                        egui::Button::new(RichText::new(label).color(WARNING)),
                    )
                    .clicked()
                {
                    self.update_action(release);
                }
            }
            UpdateState::Installing(_, release) => {
                painter.text(
                    button.center(),
                    Align2::CENTER_CENTER,
                    format!("Installing {}...", release.tag),
                    draw::font(19.0, draw::ITALIC),
                    WARNING,
                );
            }
            _ => {}
        }
        painter.text(
            at(1508.0, 978.0),
            Align2::RIGHT_CENTER,
            format!(
                "Frontier: First Encounters (Elite 3) Launcher v{}",
                env!("CARGO_PKG_VERSION")
            ),
            draw::font(19.0, draw::ITALIC),
            CREAM,
        );
        if let Some((level, text)) = &self.notice {
            painter.text(
                at(330.0, 978.0),
                Align2::LEFT_CENTER,
                text,
                draw::font(19.0, draw::ITALIC),
                level_colour(*level),
            );
        }
    }
}

fn level_colour(level: Level) -> Color32 {
    match level {
        Level::Good => VERIFIED,
        Level::Warning => WARNING,
        Level::Bad => FAILED,
    }
}

// --- Settings ------------------------------------------------------------

impl App {
    fn settings(&mut self, ui: &mut egui::Ui, panel: Rect) {
        draw::rounded_panel(
            ui.painter(),
            panel,
            16.0,
            Color32::from_rgba_unmultiplied(7, 18, 15, 236),
            Stroke::new(1.5_f32, Color32::from_rgb(215, 222, 210)),
        );
        let inner = panel.shrink2(vec2(30.0, 22.0));
        ui.scope_builder(UiBuilder::new().max_rect(inner), |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Settings")
                        .font(draw::font(30.0, draw::BOLD))
                        .color(CREAM),
                );
                ui.add_space(20.0);
                for (tab, label) in [
                    (Tab::Display, "Display"),
                    (Tab::Game, "Game options"),
                    (Tab::Controls, "Controls"),
                ] {
                    if ui.add(pill(label, self.tab == tab)).clicked() {
                        self.tab = tab;
                    }
                }
            });
            ui.add_space(4.0);
            let running = self.child.is_some();
            ui.label(
                RichText::new(if running {
                    "The game is running: it saves its own options when it closes."
                } else {
                    "Saved to saves/config.cfg, the file the in-game options pages use."
                })
                .italics()
                .color(if running { WARNING } else { DIM }),
            );
            ui.add_space(6.0);
            let before = self.config.clone();
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.add_enabled_ui(!running, |ui| match self.tab {
                        Tab::Display => self.display_tab(ui),
                        Tab::Game => self.game_tab(ui),
                        Tab::Controls => self.controls_tab(ui),
                    });
                    {
                        ui.add_space(10.0);
                        if ui
                            .add_enabled(!running, egui::Button::new("Restore defaults"))
                            .on_hover_text("Key bindings (bind.*) are kept.")
                            .clicked()
                        {
                            let defaults = Config::default();
                            match self.tab {
                                Tab::Display => self.config.display = defaults.display,
                                Tab::Game => {
                                    self.config.others = defaults.others;
                                    self.config.maps = defaults.maps;
                                }
                                Tab::Controls => {
                                    self.config.modern = defaults.modern;
                                    self.config.custom = defaults.custom;
                                    self.config.custom_controls = defaults.custom_controls;
                                    self.listening = None;
                                }
                            }
                        }
                    }
                });
            if self.config != before {
                self.save_config();
            }
        });
    }

    fn display_tab(&mut self, ui: &mut egui::Ui) {
        let display = &mut self.config.display;
        section(ui, "Window");
        option_row(
            ui,
            "Window size",
            "The starting window, in multiples of 320x240.",
            |ui| {
                let mut index = display.scale.clamp(1, 6) as usize - 1;
                if combo(
                    ui,
                    "scale",
                    &mut index,
                    &prefs::WINDOW_SCALE_LABELS.map(str::to_owned),
                ) {
                    display.scale = index as u32 + 1;
                }
            },
        );
        option_row(
            ui,
            "Full screen",
            "Start in a borderless full-screen window. Alt+Enter switches while playing.",
            |ui| {
                toggle(ui, &mut self.config.fullscreen);
            },
        );
        option_row(
            ui,
            "Fit",
            "Whole-pixel scaling with borders, or fill the window.",
            |ui| {
                choice(
                    ui,
                    &mut display.fit,
                    &[
                        (FitMode::PixelPerfect, prefs::FIT_LABELS[0]),
                        (FitMode::FillWindow, prefs::FIT_LABELS[1]),
                    ],
                );
            },
        );
        option_row(
            ui,
            "Pixel aspect",
            "The original's 4:3 DOS monitor, or a widescreen (16:10) picture with square pixels.",
            |ui| {
                choice(
                    ui,
                    &mut display.aspect,
                    &[
                        (PixelAspect::Dos43, prefs::ASPECT_LABELS[0]),
                        (PixelAspect::Wide, prefs::ASPECT_LABELS[1]),
                    ],
                );
            },
        );
        section(ui, "Rendering");
        option_row(
            ui,
            "Graphics engine",
            "Classic uses the original graphics. Modern uses FFED3D assets and higher-resolution planet rendering; it requires Hardware mode. The first time you enable Modern, the launcher downloads about 1 GB of art.",
            |ui| {
                choice(
                    ui,
                    &mut display.graphics,
                    &[
                        (ffe_rs::modern::Graphics::Classic, "Classic"),
                        (ffe_rs::modern::Graphics::Modern, "Modern"),
                    ],
                );
                if display.graphics == ffe_rs::modern::Graphics::Modern {
                    display.render = RenderMode::Hardware;
                }
            },
        );
        option_row(
            ui,
            "Rendering mode",
            "Software scales the picture with the processor. Hardware uses the graphics card, which \
             keeps big windows and 4K screens smooth and adds the Sharp, Smooth and CRT filters. \
             If no graphics card is found the game uses Software.",
            |ui| {
                let modern = display.graphics == ffe_rs::modern::Graphics::Modern;
                let mut index = if modern { 0 } else { usize::from(display.render == RenderMode::Hardware) };
                let labels = if modern { vec!["Hardware".to_owned()] } else { vec!["Software".to_owned(), "Hardware".to_owned()] };
                if combo(
                    ui,
                    "render_mode",
                    &mut index,
                    &labels,
                ) {
                    display.render = if index == 1 {
                        RenderMode::Hardware
                    } else {
                        RenderMode::Software
                    };
                }
                if modern {
                    display.render = RenderMode::Hardware;
                }
            },
        );
        // A filter only Hardware has gives way to Nearest when the mode goes back to Software.
        if !display.filter.available(display.render) {
            display.filter = Filter::Nearest;
        }
        section(ui, "Video filter");
        filter_list(ui, &mut display.filter, display.render);
        section(ui, "Scanlines");
        option_row(
            ui,
            "Scanlines",
            if display.render == RenderMode::Hardware {
                "Dark lines between the picture's rows with a phosphor mask and a light vignette: a CRT monitor's look."
            } else {
                "Dark lines between the picture's rows, like the original's monitor."
            },
            |ui| {
                toggle(ui, &mut display.scanlines);
            },
        );
    }

    fn game_tab(&mut self, ui: &mut egui::Ui) {
        self.videos_section(ui);
        let config = &mut self.config;
        section(ui, "Other options");
        toggle_grid(ui, "others", &mut config.others, &prefs::OTHER_LABELS);
        section(ui, "Galaxy map");
        toggle_grid(ui, "maps", &mut config.maps, &prefs::MAP_LABELS);
    }

    /// Where the videos are, with a way to pick another folder and to go back
    /// to the game folder's own `DATA` folder.
    fn videos_section(&mut self, ui: &mut egui::Ui) {
        section(ui, "Game videos");
        let about = match (&self.videos.folder, self.videos.found()) {
            (Some(folder), true) => {
                format!("{} AVI files in {}", self.videos.count, folder.display())
            }
            (Some(folder), false) => format!("No AVI files in {}", folder.display()),
            (None, _) => "None found: the game folder has no DATA folder. Browse to the CD-ROM's DATA folder."
                .to_owned(),
        };
        let custom = self.videos.custom;
        let start = self
            .videos
            .folder
            .clone()
            .unwrap_or_else(|| self.launcher.game.clone());
        let mut picked = None;
        let mut reset = false;
        option_row(ui, "Video folder", &about, |ui| {
            if ui.button("Browse...").clicked() {
                picked = pick_folder("Choose the folder with the game's AVI videos", &start);
            }
            if custom && ui.button("Use the game's DATA folder").clicked() {
                reset = true;
            }
        });
        if let Some(path) = picked {
            self.choose_videos(path);
        }
        if reset {
            self.auto_videos();
        }
    }
}

// --- Enhancements --------------------------------------------------------

impl App {
    /// The Enhancements page: every optional enhancement
    /// (`docs/notes/enhancements.md`) as a card, by category, with a search.
    /// Like Settings it saves `config.cfg` whenever something changes, so the
    /// keys go to the file the game reads.
    fn enhancements(&mut self, ui: &mut egui::Ui, panel: Rect) {
        draw::rounded_panel(
            ui.painter(),
            panel,
            16.0,
            Color32::from_rgba_unmultiplied(7, 18, 15, 236),
            Stroke::new(1.5_f32, Color32::from_rgb(215, 222, 210)),
        );
        let inner = panel.shrink2(vec2(30.0, 22.0));
        let running = self.child.is_some();
        let before = self.config.clone();
        ui.scope_builder(UiBuilder::new().max_rect(inner), |ui| {
            let total = settings::Enhancements::KEYS.len();
            let on = catalog::entries()
                .filter(|entry| self.enhancement_on(entry.key))
                .count();
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Enhancements")
                        .font(draw::font(30.0, draw::BOLD))
                        .color(CREAM),
                );
                ui.add_space(14.0);
                ui.label(
                    RichText::new(format!("{on} of {total} on"))
                        .font(draw::font(18.0, draw::BOLD))
                        .color(if on > 0 { VERIFIED } else { DIM }),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add_enabled(!running && on > 0, egui::Button::new("Turn all off"))
                        .on_hover_text("Every enhancement off: the original game.")
                        .clicked()
                    {
                        self.config.enhancements = Config::default().enhancements;
                    }
                    ui.add_space(8.0);
                    ui.add(
                        egui::TextEdit::singleline(&mut self.enhancement_search)
                            .hint_text("Search enhancements")
                            .desired_width(250.0),
                    );
                });
            });
            ui.add_space(2.0);
            ui.label(
                RichText::new(if running {
                    "The game is running: it saves its own options when it closes."
                } else {
                    "Optional changes to the original game, all off unless switched on. \
                     Saved in saves/config.cfg, never in a commander save."
                })
                .italics()
                .color(if running { WARNING } else { DIM }),
            );
            ui.add_space(10.0);
            let height = ui.available_height();
            ui.horizontal_top(|ui| {
                ui.allocate_ui_with_layout(
                    vec2(220.0, height),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| self.enhancement_categories(ui),
                );
                ui.add_space(18.0);
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), height),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        egui::ScrollArea::vertical()
                            .id_salt("enhancement_cards")
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                ui.add_enabled_ui(!running, |ui| self.enhancement_cards(ui));
                            });
                    },
                );
            });
        });
        if self.config != before {
            self.save_config();
        }
    }

    fn enhancement_on(&mut self, key: &str) -> bool {
        self.config.enhancements.by_key(key).is_some_and(|on| *on)
    }

    /// The category column: every group with its on/total badge, "All" first.
    fn enhancement_categories(&mut self, ui: &mut egui::Ui) {
        let total = settings::Enhancements::KEYS.len();
        let on = catalog::entries()
            .filter(|entry| self.enhancement_on(entry.key))
            .count();
        let searching = !self.enhancement_search.trim().is_empty();
        if category_row(
            ui,
            "All",
            on,
            total,
            self.enhancement_group.is_none() && !searching,
        ) {
            self.enhancement_group = None;
            self.enhancement_search.clear();
        }
        ui.add_space(6.0);
        for (index, group) in catalog::GROUPS.iter().enumerate() {
            let on = group
                .entries
                .iter()
                .filter(|item| self.enhancement_on(item.key))
                .count();
            let selected = self.enhancement_group == Some(index) && !searching;
            if category_row(ui, group.heading, on, group.entries.len(), selected) {
                self.enhancement_group = Some(index);
                self.enhancement_search.clear();
            }
        }
    }

    /// The cards of the chosen category, or of every group matching the search.
    fn enhancement_cards(&mut self, ui: &mut egui::Ui) {
        let query = self.enhancement_search.trim().to_lowercase();
        let searching = !query.is_empty();
        let mut shown = 0;
        // The engine chosen in Settings: what it cannot run is greyed.
        let engine = self.config.display.graphics;
        for (index, group) in catalog::GROUPS.iter().enumerate() {
            if !searching && self.enhancement_group.is_some_and(|chosen| chosen != index) {
                continue;
            }
            let items: Vec<&Entry> = group
                .entries
                .iter()
                .filter(|item| !searching || matches(item, &query))
                .collect();
            if items.is_empty() {
                continue;
            }
            shown += items.len();
            self.group_header(ui, group, !searching);
            for item in items {
                let needs = item.needs.map(|key| (key, self.enhancement_on(key)));
                let value = self
                    .config
                    .enhancements
                    .by_key(item.key)
                    .expect("one toggle per listed enhancement");
                enhancement_card(ui, item, value, needs, engine);
            }
            if group.living_settings {
                self.living_settings_card(ui);
            }
            ui.add_space(6.0);
        }
        if shown == 0 {
            ui.add_space(20.0);
            ui.label(
                RichText::new(format!(
                    "No enhancement matches \"{}\".",
                    self.enhancement_search.trim()
                ))
                .color(DIM)
                .italics(),
            );
        }
    }

    /// A group's title and blurb, with All on / All off for the whole group.
    fn group_header(&mut self, ui: &mut egui::Ui, group: &Group, buttons: bool) {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(group.heading.to_uppercase())
                    .font(draw::font(17.0, draw::BOLD))
                    .color(CYAN)
                    .extra_letter_spacing(1.5),
            );
            ui.add_space(10.0);
            ui.label(RichText::new(group.blurb).color(DIM).italics());
            if buttons {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let mut set = None;
                    if ui.small_button("All off").clicked() {
                        set = Some(false);
                    }
                    if ui.small_button("All on").clicked() {
                        set = Some(true);
                    }
                    if let Some(on) = set {
                        for item in group.entries {
                            if let Some(value) = self.config.enhancements.by_key(item.key) {
                                *value = on;
                            }
                        }
                    }
                });
            }
        });
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
        ui.painter()
            .rect_filled(rect, 0.0, Color32::from_rgba_unmultiplied(0, 169, 230, 90));
        ui.add_space(8.0);
    }

    /// The Living galaxy's two numbers (`living.density`, `living.max_ships`).
    fn living_settings_card(&mut self, ui: &mut egui::Ui) {
        let living = self.enhancement_on(catalog::LIVING_GALAXY);
        let config = &mut self.config;
        card(ui, false, |ui| {
            ui.label(
                RichText::new("Living galaxy traffic")
                    .font(draw::font(19.0, draw::BOLD))
                    .color(CREAM),
            );
            ui.label(
                RichText::new(
                    "How many living ships each system holds, and the most of them flying \
                     near you at once.",
                )
                .color(DIM)
                .italics(),
            );
            if !living {
                needs_line(ui, "Living galaxy");
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Traffic density").color(CREAM));
                ui.add_space(12.0);
                for (value, label) in [(0u8, "Quiet"), (1, "Normal"), (2, "Busy")] {
                    if ui
                        .add(pill(label, config.living_density == value))
                        .clicked()
                    {
                        config.living_density = value;
                    }
                }
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Most living ships at once").color(CREAM));
                ui.add_space(12.0);
                ui.add(egui::Slider::new(&mut config.living_max_ships, 4..=100));
            });
        });
    }
}

/// What the control keys are, as the Settings row says it for each preset.
const CLASSIC_CONTROLS: &str = "The original's keys. Hold the right mouse button and drag to steer; \
Enter and right Shift raise and lower the speed; A and Z pitch, comma and full stop yaw, [ and ] roll.";
const MODERN_CONTROLS: &str = "W and S raise and lower the speed, the arrow keys pitch and yaw, \
Q and E roll. The mouse does not steer.";

/// The title of the enhancement `key`, for "needs" lines.
fn enhancement_title(key: &str) -> &'static str {
    catalog::entry(key).map_or("another enhancement", |entry| entry.title)
}

/// Whether the search `query` (lower case) is in the title, description or note.
fn matches(entry: &Entry, query: &str) -> bool {
    [Some(entry.title), Some(entry.about), entry.note]
        .into_iter()
        .flatten()
        .any(|text| text.to_lowercase().contains(query))
}

/// An engine's name tag on a card: lit when the enhancement supports it.
fn engine_tag(ui: &mut egui::Ui, name: &str, supported: bool) {
    let colour = if supported {
        CYAN
    } else {
        DIM.gamma_multiply(0.45)
    };
    egui::Frame::new()
        .stroke(Stroke::new(1.0_f32, colour))
        .corner_radius(6)
        .inner_margin(egui::Margin::symmetric(6, 1))
        .show(ui, |ui| {
            let text = RichText::new(name)
                .font(draw::font(13.0, draw::BOLD))
                .color(colour);
            let text = if supported {
                text
            } else {
                text.strikethrough()
            };
            ui.label(text).on_hover_text(if supported {
                format!("Works with the {name} graphics engine.")
            } else {
                format!("Not available with the {name} graphics engine.")
            });
        });
}

/// One row of the Enhancements page's category column: its name and an
/// on/total badge. `true` when clicked.
fn category_row(ui: &mut egui::Ui, label: &str, on: usize, of: usize, selected: bool) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 42.0), Sense::click());
    let painter = ui.painter().clone();
    if selected {
        draw::chamfer_gradient(
            &painter,
            rect,
            ITEM_RADIUS,
            &[
                (0.0, Color32::from_rgb(150, 164, 20)),
                (0.5, Color32::from_rgb(98, 112, 6)),
                (1.0, Color32::from_rgb(44, 54, 2)),
            ],
        );
        painter.rect_stroke(
            rect,
            ITEM_RADIUS,
            Stroke::new(1.2_f32, CREAM),
            egui::StrokeKind::Inside,
        );
    } else if response.hovered() {
        painter.rect_filled(
            rect,
            ITEM_RADIUS,
            Color32::from_rgba_unmultiplied(120, 130, 30, 55),
        );
    }
    painter.text(
        pos2(rect.left() + 16.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        draw::font(19.0, if selected { draw::BOLD } else { draw::REGULAR }),
        CREAM,
    );
    let badge =
        Rect::from_center_size(pos2(rect.right() - 32.0, rect.center().y), vec2(46.0, 24.0));
    painter.rect_filled(
        badge,
        12.0,
        if on > 0 {
            Color32::from_rgba_unmultiplied(141, 255, 0, 38)
        } else {
            Color32::from_rgba_unmultiplied(215, 222, 210, 22)
        },
    );
    painter.text(
        badge.center(),
        Align2::CENTER_CENTER,
        format!("{on}/{of}"),
        draw::font(15.0, draw::BOLD),
        if on > 0 { VERIFIED } else { DIM },
    );
    ui.add_space(4.0);
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

/// A rounded card on the Enhancements page, lit (olive) when `lit`.
fn card<R>(ui: &mut egui::Ui, lit: bool, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let inner = egui::Frame::new()
        .fill(if lit {
            Color32::from_rgba_unmultiplied(62, 74, 8, 120)
        } else {
            Color32::from_rgba_unmultiplied(14, 28, 22, 215)
        })
        .stroke(Stroke::new(
            1.0_f32,
            if lit {
                Color32::from_rgba_unmultiplied(200, 214, 120, 160)
            } else {
                Color32::from_rgba_unmultiplied(215, 222, 210, 45)
            },
        ))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(egui::Margin::symmetric(18, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner;
    ui.add_space(8.0);
    inner
}

/// "Needs X": the line a card shows while the enhancement it depends on is off.
fn needs_line(ui: &mut egui::Ui, title: &str) {
    ui.label(
        RichText::new(format!("Needs {title}: no effect until it is on."))
            .font(draw::font(15.0, draw::BOLD))
            .color(WARNING),
    );
}

/// One enhancement's card: its title, description, tip and dependency, with
/// the switch on the right. `needs` is the depended-on slot and whether it is on.
fn enhancement_card(
    ui: &mut egui::Ui,
    item: &Entry,
    value: &mut bool,
    needs: Option<(&str, bool)>,
    engine: Graphics,
) {
    let available = item.engines.supports(engine);
    let lit = *value && available;
    card(ui, lit, |ui| {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.set_width((ui.available_width() - 80.0).max(200.0));
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(item.title)
                            .font(draw::font(20.0, draw::BOLD))
                            .color(if available { CREAM } else { DIM }),
                    );
                    ui.add_space(6.0);
                    engine_tag(ui, "Classic", item.engines.supports(Graphics::Classic));
                    engine_tag(ui, "Modern", item.engines.supports(Graphics::Modern));
                });
                ui.label(RichText::new(item.about).color(DIM));
                if let Some(note) = item.note {
                    ui.label(
                        RichText::new(note)
                            .font(draw::font(15.0, draw::ITALIC))
                            .color(CYAN),
                    );
                }
                if let Some((key, false)) = needs {
                    needs_line(ui, enhancement_title(key));
                }
                if !available {
                    let name = match engine {
                        Graphics::Classic => "Classic",
                        Graphics::Modern => "Modern",
                    };
                    ui.label(
                        RichText::new(format!(
                            "Not available with the {name} engine chosen in Settings. \
                             Your choice is kept for the other."
                        ))
                        .color(WARNING),
                    );
                }
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_enabled_ui(available, |ui| toggle(ui, value));
            });
        });
    });
}

/// Every video filter the game offers, with what each does.
const FILTERS: [(Filter, &str, &str); 6] = [
    (
        Filter::Nearest,
        "Crisp",
        "Sharp square pixels: the original look.",
    ),
    (
        Filter::Linear,
        "Linear",
        "Smooth scaling; differs from Nearest only when the size is not a whole number.",
    ),
    (
        Filter::XbrzX2,
        "xBRZ 2x",
        "Edge-smoothing pixel-art upscaler, doubled before fitting the window.",
    ),
    (
        Filter::Scale2x,
        "Scale2x",
        "A fast edge-directed doubling that keeps edges sharper than xBRZ.",
    ),
    (
        Filter::Sharp,
        "Sharp",
        "Crisp pixels at any window size, blended only at the seams.",
    ),
    (Filter::Bicubic, "Smooth", "A soft, clean bicubic scale."),
];

/// The filters `mode` offers, one per row, the chosen one marked.
fn filter_list(ui: &mut egui::Ui, current: &mut Filter, mode: RenderMode) {
    for (filter, name, about) in FILTERS {
        if !filter.available(mode) {
            continue;
        }
        let selected = *current == filter;
        let (rect, response) =
            ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::click());
        let painter = ui.painter();
        if selected || response.hovered() {
            painter.rect_filled(
                rect,
                CornerRadius::same(8),
                if selected {
                    Color32::from_rgba_unmultiplied(113, 128, 0, 70)
                } else {
                    Color32::from_rgba_unmultiplied(120, 130, 30, 35)
                },
            );
        }
        let dot = pos2(rect.left() + 22.0, rect.center().y);
        painter.circle_stroke(dot, 9.0, Stroke::new(1.5_f32, CREAM));
        if selected {
            painter.circle_filled(dot, 5.0, VERIFIED);
        }
        painter.text(
            pos2(rect.left() + 46.0, rect.center().y),
            Align2::LEFT_CENTER,
            name,
            draw::font(19.0, draw::BOLD),
            CREAM,
        );
        painter.text(
            pos2(rect.left() + 176.0, rect.center().y),
            Align2::LEFT_CENTER,
            about,
            draw::font(17.0, draw::ITALIC),
            DIM,
        );
        if response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
        {
            *current = filter;
        }
    }
}

// --- About ---------------------------------------------------------------

impl App {
    fn about(&mut self, ui: &mut egui::Ui, panel: Rect) {
        draw::rounded_panel(
            ui.painter(),
            panel,
            16.0,
            Color32::from_rgba_unmultiplied(7, 18, 15, 236),
            Stroke::new(1.5_f32, Color32::from_rgb(215, 222, 210)),
        );
        let inner = panel.shrink2(vec2(30.0, 22.0));
        ui.scope_builder(UiBuilder::new().max_rect(inner), |ui| {
            ui.label(RichText::new("About").font(draw::font(30.0, draw::BOLD)).color(CREAM));
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                ui.label(RichText::new(
                    "ffe-rs is a native Rust port of Frontier: First Encounters, checked against the JJFFE \
                     reconstruction of the original. It needs your own copy of the game: the launcher \
                     fingerprints the files and the game reads its content straight from them at startup.",
                ).color(CREAM));
                ui.add_space(4.0);
                ui.label(RichText::new(format!("Saves and recordings: {}", self.root.display())).color(DIM));
                section(ui, "Game files");
                report(ui, self.game_report.as_ref(), self.busy(Job::Game));
                ui.horizontal(|ui| {
                    if ui.button("Open saves folder").clicked() {
                        open_folder(&self.saves);
                    }
                    let log = self.saves.join(GAME_LOG);
                    if ui.add_enabled(log.is_file(), egui::Button::new("Open last game log")).clicked() {
                        open_folder(&log);
                    }
                });
                section(ui, "Updates");
                let text = match &self.update {
                    UpdateState::Idle => "Updates are checked when you ask, or at start if enabled below.".to_owned(),
                    UpdateState::Checking(_) => "Checking GitHub for a newer release...".to_owned(),
                    UpdateState::UpToDate => format!("You have the latest release (v{}).", env!("CARGO_PKG_VERSION")),
                    UpdateState::Available(release) => format!("{} is available (you have v{}).", release.tag, env!("CARGO_PKG_VERSION")),
                    UpdateState::Installing(_, release) => format!("Installing {}...", release.tag),
                    UpdateState::Failed(error) => error.clone(),
                };
                ui.label(RichText::new(text).color(CREAM));
                ui.horizontal(|ui| {
                    let busy = matches!(self.update, UpdateState::Checking(_) | UpdateState::Installing(..));
                    if ui.add_enabled(!busy, egui::Button::new("Check for updates")).clicked() {
                        self.check_for_update();
                    }
                    if let UpdateState::Available(release) = &self.update {
                        let release = release.clone();
                        let installs = update::can_install(&self.install_dir) && release.asset_url.is_some();
                        if ui.button(if installs { "Install update" } else { "Open release page" }).clicked() {
                            self.update_action(release.clone());
                        }
                        if ui.button("Release notes").clicked() {
                            open_url(&release.page);
                        }
                    }
                });
                let before = self.launcher.check_updates;
                option_row(
                    ui,
                    "Check for updates at start",
                    "Asks GitHub for the latest release when the launcher opens. Nothing but the request is sent.",
                    |ui| {
                        toggle(ui, &mut self.launcher.check_updates);
                    },
                );
                if self.launcher.check_updates != before {
                    self.save_launcher();
                }
                section(ui, "Source code");
                ui.horizontal(|ui| {
                    ui.label(RichText::new(GITHUB_URL).color(CREAM));
                    if ui.button("Open on GitHub").clicked() {
                        open_url(GITHUB_URL);
                    }
                });
                section(ui, "Notes");
                ui.label(RichText::new(
                    "Never share the game files or recordings of copyrighted content. The \
                     launcher artwork is concept art, not original game assets.",
                ).color(DIM));
            });
        });
    }
}

// --- Widgets -------------------------------------------------------------

fn section(ui: &mut egui::Ui, text: &str) {
    ui.add_space(12.0);
    ui.label(
        RichText::new(text.to_uppercase())
            .font(draw::font(16.0, draw::BOLD))
            .color(CYAN)
            .extra_letter_spacing(1.5),
    );
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, 0.0, Color32::from_rgba_unmultiplied(0, 169, 230, 90));
    ui.add_space(2.0);
}

fn option_row(ui: &mut egui::Ui, title: &str, about: &str, control: impl FnOnce(&mut egui::Ui)) {
    noted_option_row(ui, title, about, None, control);
}

/// An option row with an optional bold `note` under its description.
fn noted_option_row(
    ui: &mut egui::Ui,
    title: &str,
    about: &str,
    note: Option<&str>,
    control: impl FnOnce(&mut egui::Ui),
) {
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.set_width((ui.available_width() - 420.0).max(300.0));
            ui.label(
                RichText::new(title)
                    .font(draw::font(19.0, draw::BOLD))
                    .color(CREAM),
            );
            ui.label(RichText::new(about).color(DIM).italics());
            if let Some(note) = note {
                ui.label(
                    RichText::new(note)
                        .font(draw::font(15.0, draw::BOLD))
                        .color(CREAM),
                );
            }
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), control);
    });
    ui.add_space(4.0);
}

/// The frame of the launcher's pop-up windows: the standard pop-up look with room around its
/// contents.
fn popup_frame(ctx: &egui::Context) -> egui::Frame {
    egui::Frame::popup(&ctx.style()).inner_margin(egui::Margin::same(22))
}

fn pill(label: &str, selected: bool) -> egui::Button<'static> {
    let text = RichText::new(label.to_owned())
        .font(draw::font(
            17.0,
            if selected { draw::BOLD } else { draw::REGULAR },
        ))
        .color(CREAM);
    egui::Button::new(text)
        .fill(if selected {
            OLIVE
        } else {
            Color32::from_rgb(16, 30, 24)
        })
        .stroke(Stroke::new(
            1.0_f32,
            if selected {
                CREAM
            } else {
                Color32::from_rgba_unmultiplied(215, 222, 210, 80)
            },
        ))
        .corner_radius(CornerRadius::same(8))
}

fn choice<T: PartialEq + Copy>(ui: &mut egui::Ui, value: &mut T, options: &[(T, &str)]) {
    // Right-to-left layout: add in reverse so they read left to right.
    for (option, label) in options.iter().rev() {
        if ui.add(pill(label, *value == *option)).clicked() {
            *value = *option;
        }
    }
}

fn combo(ui: &mut egui::Ui, id: &str, index: &mut usize, labels: &[String]) -> bool {
    let before = *index;
    *index = (*index).min(labels.len().saturating_sub(1));
    egui::ComboBox::from_id_salt(id)
        .width(220.0)
        .selected_text(labels.get(*index).cloned().unwrap_or_default())
        .show_ui(ui, |ui| {
            for (i, label) in labels.iter().enumerate() {
                ui.selectable_value(index, i, label);
            }
        });
    *index != before
}

fn toggle(ui: &mut egui::Ui, on: &mut bool) -> bool {
    let (rect, mut response) = ui.allocate_exact_size(vec2(52.0, 26.0), Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    let t = ui.ctx().animate_bool_responsive(response.id, *on);
    let off = Color32::from_rgb(30, 44, 38);
    let fill = off.lerp_to_gamma(OLIVE, t);
    let painter = ui.painter();
    painter.rect(
        rect,
        CornerRadius::same(13),
        fill,
        Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(215, 222, 210, 120)),
        egui::StrokeKind::Inside,
    );
    let x = egui::lerp(rect.left() + 13.0..=rect.right() - 13.0, t);
    painter.circle_filled(pos2(x, rect.center().y), 9.5, CREAM);
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .changed()
}

fn toggle_grid(ui: &mut egui::Ui, id: &str, values: &mut [bool], labels: &[&str]) {
    egui::Grid::new(id)
        .num_columns(2)
        .spacing([60.0, 12.0])
        .show(ui, |ui| {
            for (i, (value, label)) in values.iter_mut().zip(labels).enumerate() {
                ui.horizontal(|ui| {
                    toggle(ui, value);
                    ui.label(RichText::new(*label).color(CREAM));
                });
                if i % 2 == 1 {
                    ui.end_row();
                }
            }
        });
}

fn report(ui: &mut egui::Ui, report: Option<&Report>, busy: bool) {
    if busy {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(RichText::new("Working...").color(DIM));
        });
        return;
    }
    let Some(report) = report else {
        ui.label(RichText::new("Not checked yet.").color(DIM));
        return;
    };
    ui.label(
        RichText::new(&report.summary)
            .font(draw::font(19.0, draw::BOLD))
            .color(level_colour(report.level)),
    );
    for line in &report.lines {
        ui.horizontal_wrapped(|ui| {
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::hover());
            draw::icon(
                ui.painter(),
                match line.level {
                    Level::Good => Icon::Verified,
                    Level::Warning => Icon::Warning,
                    Level::Bad => Icon::Failed,
                },
                rect,
                level_colour(line.level),
            );
            ui.label(RichText::new(&line.text).color(CREAM));
        });
    }
}

// --- Platform ------------------------------------------------------------

fn open_folder(folder: &Path) {
    let program = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let _ = Command::new(program).arg(folder).spawn();
}

/// Open a web address in the default browser (the same helpers open folders).
fn open_url(url: &str) {
    open_folder(Path::new(url));
}

#[cfg(any(windows, target_os = "macos"))]
fn pick_folder(title: &str, start: &Path) -> Option<PathBuf> {
    let mut dialog = rfd::FileDialog::new().set_title(title);
    if start.is_dir() {
        dialog = dialog.set_directory(start);
    }
    dialog.pick_folder()
}

#[cfg(not(any(windows, target_os = "macos")))]
fn pick_folder(title: &str, start: &Path) -> Option<PathBuf> {
    // zenity (GNOME) or kdialog (KDE); without either, type the path in
    // Settings > Files & start.
    let start = if start.is_dir() {
        start.display().to_string()
    } else {
        String::from(".")
    };
    let attempts: [(&str, Vec<String>); 2] = [
        (
            "zenity",
            vec![
                "--file-selection".into(),
                "--directory".into(),
                format!("--title={title}"),
                format!("--filename={start}/"),
            ],
        ),
        (
            "kdialog",
            vec![
                "--getexistingdirectory".into(),
                start.clone(),
                "--title".into(),
                title.into(),
            ],
        ),
    ];
    for (program, args) in attempts {
        if let Ok(output) = Command::new(program).args(&args).output() {
            let path = String::from_utf8_lossy(&output.stdout).trim().to_owned();
            return (output.status.success() && !path.is_empty()).then(|| PathBuf::from(path));
        }
    }
    None
}

struct Status {
    icon: Icon,
    text: String,
    colour: Color32,
    busy: bool,
}

impl App {
    fn game_status(&self) -> Status {
        let busy = |text: &str| Status {
            icon: Icon::Circle,
            text: text.to_owned(),
            colour: CREAM,
            busy: true,
        };
        if self.busy(Job::Game) {
            return busy("Verifying...");
        }
        match &self.game_report {
            None if !self.launcher.game.is_dir() => Status {
                icon: Icon::Circle,
                text: "Not configured".to_owned(),
                colour: CREAM,
                busy: false,
            },
            None => busy("Verifying..."),
            Some(report) if report.level == Level::Bad => Status {
                icon: Icon::Failed,
                text: if self.launcher.game.join("FIRSTENC.EXE").is_file() {
                    "Not recognised"
                } else {
                    "Not found"
                }
                .to_owned(),
                colour: FAILED,
                busy: false,
            },
            Some(report)
                if report
                    .lines
                    .iter()
                    .any(|line| line.text.starts_with("Shareware identified;")) =>
            {
                Status {
                    icon: Icon::Warning,
                    text: "Experimental".to_owned(),
                    colour: WARNING,
                    busy: false,
                }
            }
            Some(_) => Status {
                icon: Icon::Verified,
                text: "Verified".to_owned(),
                colour: VERIFIED,
                busy: false,
            },
        }
    }

    fn video_status(&self) -> Status {
        if self.videos.found() {
            Status {
                icon: Icon::Verified,
                text: "Verified".to_owned(),
                colour: VERIFIED,
                busy: false,
            }
        } else {
            Status {
                icon: Icon::Circle,
                text: "Not found".to_owned(),
                colour: DIM,
                busy: false,
            }
        }
    }

    fn play(&mut self, ui: &mut egui::Ui, rect: &dyn Fn(f32, f32, f32, f32) -> Rect) {
        let status = self.game_status();
        let running = self.child.is_some();
        // The icon and the line under the title say which release was found.
        let release = self
            .game_report
            .as_ref()
            .and_then(|report| report.release.clone());
        let (game_icon, game_subtitle) = match &release {
            Some(release) => (
                match release.kind {
                    Kind::CdRom => Icon::Disc,
                    Kind::Floppy => Icon::Floppy,
                    Kind::Shareware => Icon::Shareware,
                },
                release.text.clone(),
            ),
            None => (Icon::Disc, "Original game files (required)".to_owned()),
        };
        ui.add_enabled_ui(!running, |ui| {
            let action = self.file_row(
                ui,
                rect(309.0, 495.0, 1515.0, 567.0),
                &RowSpec {
                    icon: game_icon,
                    title: "Frontier: First Encounters (Elite 3)",
                    subtitle: &game_subtitle,
                    status: &status,
                    status_opens_details: true,
                    folder: &self.launcher.game.clone(),
                    id: "game",
                    browse_title: "Choose the folder with FIRSTENC.EXE",
                },
            );
            match action {
                RowAction::Status => self.page = Page::About,
                RowAction::Browse(path) => self.verify_game_folder(path),
                RowAction::None => {}
            }
            // The game's videos: the game folder's DATA folder when there is
            // one, else the folder the player picks.
            let video_status = self.video_status();
            let video_subtitle = match (&self.videos.folder, self.videos.found()) {
                (Some(folder), true) => format!(
                    "{} AVI files found in {}",
                    self.videos.count,
                    folder.file_name().map_or_else(
                        || folder.display().to_string(),
                        |n| n.to_string_lossy().into_owned()
                    )
                ),
                (Some(_), false) => "No AVI files in that folder".to_owned(),
                (None, _) => "Optional: Browse to the CD-ROM's DATA folder".to_owned(),
            };
            let action = self.file_row(
                ui,
                rect(309.0, 576.0, 1515.0, 648.0),
                &RowSpec {
                    icon: Icon::Film,
                    title: "Game videos (FMV)",
                    subtitle: &video_subtitle,
                    status: &video_status,
                    status_opens_details: false,
                    folder: &self.videos.folder.clone().unwrap_or_default(),
                    id: "videos",
                    browse_title:
                        "Choose the folder with the game's AVI videos (the CD-ROM's DATA folder)",
                },
            );
            if let RowAction::Browse(path) = action {
                self.choose_videos(path);
            }
        });
        let panel = rect(309.0, 658.0, 1515.0, 826.0);
        draw::rounded_panel(
            ui.painter(),
            panel,
            14.0,
            PANEL,
            Stroke::new(1.5_f32, CREAM),
        );
        ui.scope_builder(
            UiBuilder::new().max_rect(panel.shrink2(vec2(28.0, 10.0))),
            |ui| {
                ui.add_enabled_ui(!running, |ui| {
                    let before = self.launcher.clone();
                    let mut start = config::STARTS
                        .iter()
                        .position(|(code, _, _)| *code == self.launcher.start)
                        .unwrap_or(0);
                    let labels: Vec<String> = config::STARTS
                        .iter()
                        .map(|(_, name, _)| (*name).to_owned())
                        .collect();
                    option_row(ui, "Starting location", config::STARTS[start].2, |ui| {
                        combo(ui, "start-location", &mut start, &labels);
                    });
                    self.launcher.start = config::STARTS[start].0;
                    self.intro_row(ui);
                    option_row(
                        ui,
                        "Accurate Earth",
                        "Sol's Earth with the real continents, and its starports in London, Paris, Tokyo and the rest. Off leaves the original's brown Earth.",
                        |ui| {
                            toggle(ui, &mut self.launcher.accurate_earth);
                        },
                    );
                    if self.launcher != before {
                        self.save_launcher();
                    }
                });
            },
        );
        let ready = self.game_ok() && !self.busy(Job::Game) && !running;
        let button = rect(309.0, 840.0, 1515.0, 946.0);
        let response = ui.interact(
            button,
            ui.id().with("launch"),
            if ready {
                Sense::click()
            } else {
                Sense::hover()
            },
        );
        draw::launch_button(
            ui.painter(),
            button,
            if running { "GAME RUNNING" } else { "LAUNCH" },
            ready,
            response.hovered() && ready,
            response.is_pointer_button_down_on(),
        );
        if ready
            && response
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
        {
            self.launch();
        }
    }

    /// One of the Play page's rounded rows: icon, title and subtitle, a status
    /// (click for details when `status_opens_details`), the open-folder button
    /// and Browse.
    fn file_row(&self, ui: &mut egui::Ui, row: Rect, spec: &RowSpec) -> RowAction {
        let painter = ui.painter().clone();
        draw::rounded_panel(
            &painter,
            row,
            14.0,
            PANEL,
            Stroke::new(1.5_f32, Color32::from_rgb(215, 222, 210)),
        );
        let mid = row.center().y;
        draw::icon(
            &painter,
            spec.icon,
            Rect::from_center_size(pos2(row.left() + 69.0, mid), Vec2::splat(48.0)),
            CREAM,
        );
        painter.text(
            pos2(row.left() + 132.0, mid - 13.0),
            Align2::LEFT_CENTER,
            spec.title,
            draw::font(25.0, draw::BOLD),
            CREAM,
        );
        painter.text(
            pos2(row.left() + 132.0, mid + 14.0),
            Align2::LEFT_CENTER,
            spec.subtitle,
            draw::font(20.0, draw::ITALIC),
            CREAM,
        );
        let id = spec.id;
        let status = spec.status;
        let folder = spec.folder;
        let mut action = RowAction::None;
        // Status: icon and text.
        let status_rect = Rect::from_min_max(
            pos2(row.left() + 722.0, mid - 22.0),
            pos2(row.left() + 930.0, mid + 22.0),
        );
        let response = ui.interact(
            status_rect,
            ui.id().with((id, "status")),
            if spec.status_opens_details {
                Sense::click()
            } else {
                Sense::hover()
            },
        );
        let icon_rect = Rect::from_center_size(pos2(row.left() + 743.0, mid), Vec2::splat(34.0));
        if status.busy {
            let t = ui.input(|i| i.time) as f32;
            draw::spinner(&painter, icon_rect, t, CYAN);
            ui.ctx().request_repaint();
        } else {
            draw::icon(&painter, status.icon, icon_rect, status.colour);
        }
        painter.text(
            pos2(row.left() + 775.0, mid),
            Align2::LEFT_CENTER,
            &status.text,
            draw::font(21.0, draw::REGULAR),
            status.colour,
        );
        if spec.status_opens_details
            && !status.busy
            && response
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text("Details")
                .clicked()
        {
            action = RowAction::Status;
        }
        // Open the folder, and Browse.
        let open = Rect::from_min_max(
            pos2(row.left() + 946.0, mid - 21.0),
            pos2(row.left() + 1012.0, mid + 21.0),
        );
        let response = ui.interact(open, ui.id().with((id, "open")), Sense::click());
        draw::small_button(&painter, open, response.hovered());
        draw::icon(
            &painter,
            Icon::Folder,
            Rect::from_center_size(open.center(), Vec2::splat(30.0)),
            CREAM,
        );
        let tooltip = if folder.as_os_str().is_empty() {
            "No folder chosen".to_owned()
        } else {
            format!("Open {}", folder.display())
        };
        if response.on_hover_text(tooltip).clicked() && folder.is_dir() {
            open_folder(folder);
        }
        let browse = Rect::from_min_max(
            pos2(row.left() + 1036.0, mid - 21.0),
            pos2(row.left() + 1181.0, mid + 21.0),
        );
        let response = ui.interact(browse, ui.id().with((id, "browse")), Sense::click());
        draw::small_button(&painter, browse, response.hovered());
        painter.text(
            browse.center(),
            Align2::CENTER_CENTER,
            "Browse...",
            draw::font(21.0, draw::REGULAR),
            CREAM,
        );
        if response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
        {
            if let Some(path) = pick_folder(spec.browse_title, folder) {
                action = RowAction::Browse(path);
            }
        }
        action
    }
}

/// What a Play-page row shows.
struct RowSpec<'a> {
    icon: Icon,
    title: &'a str,
    subtitle: &'a str,
    status: &'a Status,
    status_opens_details: bool,
    folder: &'a Path,
    id: &'a str,
    browse_title: &'a str,
}

enum RowAction {
    None,
    Status,
    Browse(PathBuf),
}
