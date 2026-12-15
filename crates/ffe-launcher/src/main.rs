//! The Classic launcher: verify original game files, edit shared settings
//! and start the game. The look
//! follows the approved launcher mockup (`assets/`): a 1536x1024 design
//! canvas, scaled to the window, over the cleaned mockup artwork.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod about_ui;
mod art_ui;
mod checks;
mod config;
mod controls_ui;
mod debug_ui;
mod draw;
mod ffed3d_assets;
mod pictures;
mod play_ui;
mod settings_ui;
mod shareware;
mod shareware_ui;
mod tiles;
mod update;
mod update_ui;
mod widgets;

use checks::{Level, Report};
use config::{IntroChoice, Launcher, Videos};
use draw::{Icon, CREAM, CYAN, DIM, OLIVE, PANEL, VERIFIED};
use eframe::egui::{
    self, pos2, vec2, Align2, Color32, CornerRadius, Rect, RichText, Sense, Stroke, TextureHandle,
    UiBuilder, Vec2,
};
use ffe_rs::display::{Filter, FitMode, PixelAspect, RenderMode};
use ffe_rs::modern::Graphics;
use ffe_rs::prefs;
use ffe_rs::settings::{self, Config};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};
use widgets::{choice, level_colour, option_row, pill, section, toggle, EDGE, FAILED, WARNING};

/// The design canvas (the mockup's size).
const CANVAS: Vec2 = vec2(1536.0, 1024.0);
/// Corner radii of the sidebar panel and of its items.
const SIDEBAR_RADIUS: f32 = 18.0;
const ITEM_RADIUS: f32 = 12.0;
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
        // The debug list leaves out a system that cannot be generated.
        if std::thread::current().name() == Some(ffe_rs::debug_start::CATALOGUE_THREAD) {
            return;
        }
        let message = format!("The launcher stopped unexpectedly:\n\n{info}");
        report_fatal(&message);
    }));
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Frontier: First Encounters (Elite 3) Launcher")
            .with_inner_size([1152.0, 768.0])
            .with_min_inner_size([960.0, 640.0])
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
    /// Only with `--debug`.
    Debug,
    About,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    General,
    Display,
    Game,
    Controls,
}

/// A line in the footer.
struct Notice {
    level: Level,
    text: String,
    since: Instant,
    /// Offer the game's log with it.
    log: bool,
}

/// How long a good-news notice stays.
const NOTICE_TIME: Duration = Duration::from_secs(8);

struct App {
    root: PathBuf,
    saves: PathBuf,
    launcher: Launcher,
    /// Where the game videos are, and how many (AVI files).
    videos: Videos,
    config: Config,
    page: Page,
    tab: Tab,
    game_report: Option<Report>,
    /// The game files check under way.
    check: Option<Receiver<Report>>,
    child: Option<Child>,
    notice: Option<Notice>,
    background: TextureHandle,
    /// The drawn Classic and Modern pictures.
    tiles: tiles::Tiles,
    /// The real screenshots, once the game has made them.
    pictures: pictures::Pictures,
    /// The folder the launcher's program files are in (and updates are written to).
    install_dir: PathBuf,
    update: update_ui::UpdateState,
    /// The update window is open.
    update_dialog: bool,
    update_error: Option<String>,
    art: art_ui::Art,
    /// The first-run game download and its dialogs.
    share: shareware_ui::Share,
    /// The action whose new Custom binding the Controls tab is waiting for a press of.
    listening: Option<ffe_rs::input::Action>,
    /// The controller reader the Controls tab uses to hear a binding (made when first needed).
    pads: Option<ffe_rs::gamepad::Gamepads>,
    /// The Controls tab's filter text for the action list.
    control_filter: String,
    /// "Reset all" is waiting for a yes.
    confirm_reset: bool,
    /// Settings' "Restore defaults" is waiting for a yes.
    confirm_defaults: bool,
    /// Started with `--debug`, as `launcher.bat` does.
    debug: bool,
    debug_page: debug_ui::DebugPage,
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
        let videos = config::fmv_videos(&root, &launcher.game);
        let art = art_ui::Art::new(&root);
        let share = shareware_ui::Share::new(!config::game_pack(&root).is_file());
        let mut app = Self {
            root,
            saves,
            launcher,
            videos,
            config,
            page: Page::Play,
            tab: Tab::General,
            game_report: None,
            check: None,
            child: None,
            notice: None,
            background,
            tiles: tiles::load(ctx),
            pictures: Default::default(),
            install_dir: std::env::current_exe()
                .ok()
                .and_then(|exe| exe.parent().map(Path::to_path_buf))
                .unwrap_or_else(|| PathBuf::from(".")),
            update: update_ui::UpdateState::Idle,
            update_dialog: false,
            update_error: None,
            art,
            share,
            listening: None,
            pads: None,
            control_filter: String::new(),
            confirm_reset: false,
            confirm_defaults: false,
            debug: std::env::args_os().skip(1).any(|arg| arg == "--debug"),
            debug_page: Default::default(),
        };
        update::remove_leftovers(&app.install_dir);
        update::remove_legacy_pack(&app.install_dir, &app.root);
        app.note_new_version();
        app.start_check();
        if app.launcher.check_updates {
            app.check_for_update();
        }
        app
    }

    /// Say so the first time a newer launcher runs.
    fn note_new_version(&mut self) {
        let version = env!("CARGO_PKG_VERSION");
        if self.launcher.last_version == version {
            return;
        }
        if update::parse_version(&self.launcher.last_version)
            .is_some_and(|last| update::is_newer(last, update::current_version()))
        {
            self.notify(Level::Good, &format!("Updated to v{version}."));
        }
        self.launcher.last_version = version.to_owned();
        // Only an existing settings file is rewritten: the first real choice creates it.
        if self.saves.join(config::LAUNCHER_FILE).is_file() {
            self.save_launcher();
        }
    }

    fn notify(&mut self, level: Level, text: &str) {
        self.notice = Some(Notice {
            level,
            text: text.to_owned(),
            since: Instant::now(),
            log: false,
        });
    }

    fn busy_checking(&self) -> bool {
        self.check.is_some()
    }

    fn start_check(&mut self) {
        let (send, receive) = mpsc::channel();
        let game = self.launcher.game.clone();
        let music_bin = self.root.join("music.bin");
        std::thread::spawn(move || {
            let _ = send.send(checks::verify_game_and_prepare_music(&game, &music_bin));
        });
        // Replacing the receiver discards a check of a previously chosen folder.
        self.check = Some(receive);
    }

    fn set_engine(&mut self, engine: Graphics) {
        if self.config.display.graphics == engine {
            return;
        }
        self.config.display.graphics = engine;
        if engine == Graphics::Modern {
            self.config.display.render = RenderMode::Hardware;
        }
        self.save_config();
    }

    fn game_ok(&self) -> bool {
        self.game_report
            .as_ref()
            .is_some_and(|report| report.level != Level::Bad)
    }

    fn poll(&mut self) {
        self.poll_update();
        self.poll_art();
        self.poll_shareware();
        self.poll_fmv_copy();
        if let Some(receive) = &self.check {
            match receive.try_recv() {
                Ok(report) => {
                    self.game_report = Some(report);
                    self.check = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => self.check = None,
            }
        }
        if let Some(child) = &mut self.child {
            if let Ok(Some(status)) = child.try_wait() {
                self.child = None;
                if status.success() {
                    self.notify(Level::Good, "The game has closed.");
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
                    let text = match reason {
                        Some(reason) => format!("The game stopped: {reason}"),
                        None => format!("The game stopped with {status}."),
                    };
                    self.notify(Level::Bad, &text);
                    if let Some(notice) = &mut self.notice {
                        notice.log = true;
                    }
                }
                // The game saves its own options; pick up what it changed.
                if let Some(config) = settings::load_config(&self.saves) {
                    self.config = config;
                }
            }
        }
        if self.child.is_none()
            && self.notice.as_ref().is_some_and(|notice| {
                notice.level == Level::Good && notice.since.elapsed() > NOTICE_TIME
            })
        {
            self.notice = None;
        }
    }

    /// The videos: the `FMVs` folder beside the launcher when it holds clips,
    /// else the game's own `DATA` folder.
    fn refresh_videos(&mut self) {
        self.videos = config::fmv_videos(&self.root, &self.launcher.game);
    }

    fn save_launcher(&mut self) {
        if let Err(error) = self.launcher.save(&self.saves) {
            self.notify(Level::Bad, &format!("Could not save launcher.cfg: {error}"));
        }
    }

    fn save_config(&mut self) {
        let result = std::fs::create_dir_all(&self.saves)
            .map_err(|e| e.to_string())
            .and_then(|()| settings::save_config(&self.saves, &self.config));
        if let Err(error) = result {
            self.notify(Level::Bad, &format!("Could not save config.cfg: {error}"));
        }
    }

    fn launch(&mut self) {
        if !self.game_ok() || self.busy_checking() || self.child.is_some() {
            return;
        }
        if self.config.display.graphics == Graphics::Modern {
            self.art.installed = ffed3d_assets::is_installed(&self.root);
            if !self.art.installed {
                // Modern is unavailable until FFED3D is installed.
                self.set_engine(Graphics::Classic);
            }
        }
        self.save_config();
        let Some(game) = config::game_executable() else {
            self.notify(Level::Bad, "ffe-rs was not found beside the launcher.");
            return;
        };
        let mut command = Command::new(game);
        command.arg("--root").arg(&self.root);
        command.arg("--game").arg(&self.launcher.game);
        command.arg("--start").arg(self.launcher.start.to_string());
        if let Some(videos) = self.videos.folder.as_ref().filter(|_| self.videos.found()) {
            command.arg("--videos").arg(videos);
        }
        command.arg("--intro").arg(self.launcher.intro.code());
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
        if self.debug {
            command.arg("--debug");
            if !self.launcher.debug_console {
                command.arg("--no-debug-console");
            }
            if self.launcher.debug_on && !self.launcher.debug_start.is_empty() {
                command.arg("--debug-start").arg(&self.launcher.debug_start);
            }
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
                self.notify(Level::Good, "The game is running.");
            }
            Err(error) => {
                self.notify(Level::Bad, &format!("Could not start the game: {error}"));
            }
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll();
        self.poll_pictures(ctx);
        if self.check.is_some()
            || self.child.is_some()
            || self.art.busy()
            || self.share.busy()
            || self.update.busy()
            || self.notice.is_some()
        {
            ctx.request_repaint_after(Duration::from_millis(200));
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
                let page = rect(309.0, 372.0, 1515.0, 946.0);
                match self.page {
                    Page::Play => self.play(ui, &rect),
                    Page::Settings => self.settings(ui, page),
                    Page::Debug => self.debug_screen(ui, page),
                    Page::About => self.about(ui, page),
                }
                self.footer(ui, &rect);
            });
        // One window at a time.
        if self.art.dialog == art_ui::Dialog::Closed {
            self.update_window(ctx);
        }
        self.art_dialog(ctx);
        self.share_dialog(ctx);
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
        let mut entries = vec![
            (Some(Page::Play), "Play", Icon::Play),
            (Some(Page::Settings), "Settings", Icon::Settings),
        ];
        if self.debug {
            entries.push((Some(Page::Debug), "Debug", Icon::Code));
        }
        entries.push((Some(Page::About), "About", Icon::Info));
        let mut entries: Vec<_> = entries
            .into_iter()
            .zip([388.0, 448.0, 508.0, 568.0])
            .map(|((page, label, icon), top)| (page, label, icon, top))
            .collect();
        // A link, not a page: pinned to the bottom of the panel.
        entries.push((None, "GitHub", Icon::Code, 877.0));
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
            painter.text(
                pos2(item.left() + 76.0, item.center().y),
                Align2::LEFT_CENTER,
                label,
                draw::font(SIDEBAR_LABEL_SIZE, draw::BOLD),
                CREAM,
            );
            widgets::focus_ring(&painter, &response, item, ITEM_RADIUS);
            // A dot on About while an update waits.
            if page == Some(Page::About) && self.update_waiting() {
                painter.circle_filled(pos2(item.right() - 18.0, item.center().y), 6.0, WARNING);
            }
            let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
            let response = if page.is_none() {
                response.on_hover_text(GITHUB_URL)
            } else {
                response
            };
            if response.clicked() {
                match page {
                    Some(page) => {
                        self.confirm_defaults = false;
                        self.listening = None;
                        self.page = page;
                    }
                    None => open_url(GITHUB_URL),
                }
            }
        }
    }

    fn footer(&mut self, ui: &mut egui::Ui, rect: &dyn Fn(f32, f32, f32, f32) -> Rect) {
        self.version_status(ui, rect(1060.0, 956.0, 1508.0, 1000.0));
        let mut right = 1050.0;
        // A download carrying on in the background.
        if self.art.job.is_some() && self.art.dialog == art_ui::Dialog::Closed {
            let area = rect(700.0, 960.0, right, 996.0);
            let label = self.art.progress_text();
            if ui.put(area, pill(&label, false)).clicked() {
                self.art.dialog = art_ui::Dialog::Progress;
            }
            right = 690.0;
        }
        let Some(notice) = &self.notice else {
            return;
        };
        let (level, text, log) = (notice.level, notice.text.clone(), notice.log);
        let (mut dismiss, mut open) = (false, false);
        ui.scope_builder(
            UiBuilder::new().max_rect(rect(330.0, 958.0, right, 998.0)),
            |ui| {
                ui.horizontal_centered(|ui| {
                    if level != Level::Good {
                        if log {
                            open = ui.add(pill("Open log", false)).clicked();
                        }
                        dismiss = ui.add(pill("Dismiss", false)).clicked();
                    }
                    ui.add(
                        egui::Label::new(widgets::text(
                            text,
                            19.0,
                            draw::ITALIC,
                            level_colour(level),
                        ))
                        .truncate(),
                    );
                });
            },
        );
        if open {
            open_folder(&self.saves.join(GAME_LOG));
        }
        if dismiss {
            self.notice = None;
        }
    }
}

/// What the control keys are, as the Settings row says it for each preset.
const CLASSIC_CONTROLS: &str = "The original's keys. Hold the right mouse button and drag to steer; \
Enter and right Shift raise and lower the speed; A and Z pitch, comma and full stop yaw, [ and ] roll.";
const MODERN_CONTROLS: &str = "W and S raise and lower the speed, the arrow keys pitch and yaw, \
Q and E roll. The mouse does not steer.";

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
