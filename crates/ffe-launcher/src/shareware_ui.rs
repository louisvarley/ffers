//! The first-run game download and the game files' ticks. Nothing is fetched
//! until the player says so. Classic needs the game files; Modern also needs
//! the FFED3D art. The FMVs are optional and come from the CD-ROM.

use super::config;
use super::ffed3d_assets;
use super::shareware::{self, Event};
use super::*;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::Arc;

/// Clips on the CD-ROM's `DATA` folder: the complete FMV set.
pub const FMV_CLIPS: usize = 323;

/// A download under way. Dropping it (the launcher closing) stops it.
pub struct Job {
    receive: Receiver<Msg>,
    cancel: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
    progress: f32,
    packing: bool,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

enum Msg {
    Progress(Event),
    Done(Result<PathBuf, String>),
}

#[derive(Clone, PartialEq, Eq)]
pub enum Dialog {
    Closed,
    /// Asking before anything is fetched.
    Confirm,
    Progress,
    /// The shareware is in place: the next steps (FMVs and FFED3D).
    Next,
    Failed(String),
}

pub struct Share {
    pub dialog: Dialog,
    job: Option<Job>,
    /// The FMV copy from the FFED3D archive, when it is running.
    fmv_copy: Option<Receiver<Result<usize, String>>>,
}

impl Share {
    pub fn new(needs_game: bool) -> Self {
        Self {
            dialog: if needs_game {
                Dialog::Confirm
            } else {
                Dialog::Closed
            },
            job: None,
            fmv_copy: None,
        }
    }

    pub fn busy(&self) -> bool {
        self.job.is_some() || self.fmv_copy.is_some()
    }
}

impl App {
    /// Whether the shareware's game pack is in place.
    pub(super) fn game_pack_present(&self) -> bool {
        self.root.join(ffe_tools::BIN_FILE).is_file()
    }

    /// Whether the FMV folder holds the whole CD set.
    pub(super) fn fmv_count(&self) -> usize {
        ffe_rs::fmv::count_avi(&self.root.join(ffe_rs::fmv::FOLDER))
    }

    /// Copy the FMVs out of the FFED3D archive on a thread (it is hundreds of MB).
    pub(super) fn start_fmv_copy(&mut self) {
        if self.share.fmv_copy.is_some() {
            return;
        }
        let root = self.root.clone();
        let (send, receive) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = send.send(ffed3d_assets::copy_fmvs(&root));
        });
        self.share.fmv_copy = Some(receive);
    }

    pub(super) fn poll_fmv_copy(&mut self) {
        let Some(receive) = &self.share.fmv_copy else {
            return;
        };
        match receive.try_recv() {
            Ok(Ok(copied)) => {
                self.share.fmv_copy = None;
                self.refresh_videos();
                self.notify(
                    Level::Good,
                    &format!("Copied {copied} FMV files from the FFED3D archive."),
                );
            }
            Ok(Err(error)) => {
                self.share.fmv_copy = None;
                self.notify(Level::Bad, &error);
            }
            Err(mpsc::TryRecvError::Empty) => {}
            Err(mpsc::TryRecvError::Disconnected) => self.share.fmv_copy = None,
        }
    }

    pub(super) fn start_shareware(&mut self) {
        if self.share.job.is_some() {
            return;
        }
        let root = self.root.clone();
        let (send, receive) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        let progress_send = send.clone();
        let handle = std::thread::spawn(move || {
            let outcome = shareware::install(
                &root,
                move |event| {
                    let _ = progress_send.send(Msg::Progress(event));
                },
                &stop,
            );
            let _ = send.send(Msg::Done(outcome));
        });
        self.share.job = Some(Job {
            receive,
            cancel,
            handle: Some(handle),
            progress: 0.0,
            packing: false,
        });
        self.share.dialog = Dialog::Progress;
    }

    pub(super) fn poll_shareware(&mut self) {
        let Some(job) = &mut self.share.job else {
            return;
        };
        let outcome = loop {
            match job.receive.try_recv() {
                Ok(Msg::Progress(Event::Downloading(value))) => {
                    job.progress = value.clamp(0.0, 1.0);
                }
                Ok(Msg::Progress(Event::Packing)) => job.packing = true,
                Ok(Msg::Done(outcome)) => break outcome,
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => {
                    break Err("The download stopped unexpectedly.".to_owned())
                }
            }
        };
        let cancelled = job.cancel.load(Ordering::Relaxed);
        self.share.job = None;
        match outcome {
            Ok(pack) => {
                if let Err(error) = config::invalidate_music(&self.root, &self.launcher.game, &pack)
                {
                    self.share.dialog = Dialog::Failed(error);
                    return;
                }
                if self.launcher.game != pack {
                    self.drop_pictures();
                }
                self.launcher.game = pack;
                self.refresh_videos();
                self.save_launcher();
                self.game_report = None;
                self.start_check();
                self.share.dialog = Dialog::Next;
            }
            Err(_) if cancelled => {
                self.share.dialog = Dialog::Closed;
                self.notify(
                    Level::Warning,
                    "Download cancelled. Classic needs the game files; download them again \
                     from the Play page.",
                );
            }
            Err(error) => self.share.dialog = Dialog::Failed(error),
        }
    }

    pub(super) fn share_dialog(&mut self, ctx: &egui::Context) {
        match self.share.dialog.clone() {
            Dialog::Closed => {}
            Dialog::Confirm => self.share_confirm(ctx),
            Dialog::Progress => self.share_progress(ctx),
            Dialog::Next => self.share_next(ctx),
            Dialog::Failed(error) => self.share_failed(ctx, &error),
        }
    }

    fn share_confirm(&mut self, ctx: &egui::Context) {
        let (mut go, mut later) = (false, false);
        let close = widgets::popup(
            ctx,
            "share_confirm",
            "Download the game files",
            560.0,
            |ui| {
                ui.label(
                    "FFERS needs the shareware version of First Encounters to play. Do you want to download this now?",
                );
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    go = ui.add(widgets::primary("Download")).clicked();
                    later = ui.add(pill("Not now", false)).clicked();
                });
            },
        );
        if go {
            self.start_shareware();
        } else if later || close {
            self.share.dialog = Dialog::Closed;
        }
    }

    fn share_progress(&mut self, ctx: &egui::Context) {
        let Some(job) = &self.share.job else {
            self.share.dialog = Dialog::Closed;
            return;
        };
        let (progress, packing, stop) = (job.progress, job.packing, job.cancel.clone());
        let stopping = stop.load(Ordering::Relaxed);
        let status = if stopping {
            "Cancelling...".to_owned()
        } else if packing {
            "Packing the game files into game.bin...".to_owned()
        } else {
            format!("Downloading {:.0}%", progress * 100.0)
        };
        let (mut cancel, mut hide) = (false, false);
        let close = widgets::popup(
            ctx,
            "share_progress",
            "Downloading the game files",
            520.0,
            |ui| {
                ui.label(&status);
                ui.add_space(6.0);
                let mut bar = egui::ProgressBar::new(progress)
                    .desired_width(ui.available_width())
                    .fill(OLIVE);
                if packing {
                    bar = bar.animate(true);
                }
                ui.add(bar);
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    hide = ui.add(widgets::primary("Continue in background")).clicked();
                    cancel = ui.add_enabled(!stopping, pill("Cancel", false)).clicked();
                });
            },
        );
        if cancel {
            stop.store(true, Ordering::Relaxed);
        } else if hide || close {
            self.share.dialog = Dialog::Closed;
        }
    }

    /// After the shareware: what the FMVs are and what Modern needs.
    fn share_next(&mut self, ctx: &egui::Context) {
        let (mut get_art, mut later) = (false, false);
        let close = widgets::popup(ctx, "share_next", "Game files installed", 600.0, |ui| {
            ui.label(widgets::text("Videos (FMVs)", 17.0, draw::BOLD, CYAN));
            ui.label(format!(
                "The game's videos come from the CD-ROM. Copy its {FMV_CLIPS} AVI files into \
                     an FMVs folder beside the launcher, and the Game files tab in Settings \
                     shows a tick when they are all there. Without them the game runs with no \
                     videos."
            ));
            ui.add_space(10.0);
            ui.label(widgets::text("Modern graphics", 17.0, draw::BOLD, CYAN));
            ui.label(
                "Modern needs the FFED3D art (about 1.1 GB to download, 2 GB installed). \
                     Choose Download FFED3D to fetch it now. If you choose Not now, Modern \
                     stays unavailable until you download it from Settings.",
            );
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                get_art = ui.add(widgets::primary("Download FFED3D")).clicked();
                later = ui.add(pill("Not now", false)).clicked();
            });
        });
        if get_art {
            self.share.dialog = Dialog::Closed;
            self.ask_for_art();
        } else if later || close {
            self.share.dialog = Dialog::Closed;
        }
    }

    fn share_failed(&mut self, ctx: &egui::Context, error: &str) {
        let (mut retry, mut done) = (false, false);
        let close = widgets::popup(
            ctx,
            "share_failed",
            "The game files were not downloaded",
            560.0,
            |ui| {
                ui.label(RichText::new(error).color(FAILED));
                ui.add_space(8.0);
                ui.label(
                    "Anything already downloaded is kept, so trying again carries on from \
                     there.",
                );
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    retry = ui.add(widgets::primary("Try again")).clicked();
                    done = ui.add(pill("Close", false)).clicked();
                });
            },
        );
        if retry {
            self.start_shareware();
        } else if done || close {
            self.share.dialog = Dialog::Closed;
        }
    }

    /// The Settings page's Game files section: a green tick for each part
    /// that is in place, and a way to fetch the ones that are not.
    pub(super) fn files_status(&mut self, ui: &mut egui::Ui) {
        widgets::section(ui, "Game files");
        let pack = self.game_pack_present();
        let art = self.art.installed;
        let fmvs = self.fmv_count();
        let fmvs_ok = fmvs >= FMV_CLIPS;

        widgets::option_row(
            ui,
            "First Encounters (shareware)",
            if pack {
                "Packed in game.bin beside the launcher."
            } else {
                "Not downloaded. Classic and Modern need it."
            },
            |ui| {
                if pack {
                    tick(ui);
                } else if self.share.busy() {
                    ui.label(RichText::new("Downloading").color(CYAN));
                } else if ui.add(pill("Download...", false)).clicked() {
                    self.share.dialog = Dialog::Confirm;
                }
            },
        );
        widgets::option_row(
            ui,
            "FFED3D art (Modern)",
            if art {
                "Installed beside the launcher."
            } else {
                "Not installed. Modern needs it."
            },
            |ui| {
                if art {
                    tick(ui);
                } else if self.art.job.is_some() {
                    ui.label(RichText::new(self.art.progress_text()).color(CYAN));
                } else if ui.add(pill("Get FFED3D...", false)).clicked() {
                    self.ask_for_art();
                }
            },
        );
        widgets::option_row(
            ui,
            "First Encounters FMVs (videos)",
            &format!(
                "{fmvs} of {FMV_CLIPS} AVI files in FMVs. Copy them from the CD-ROM's DATA \
                 folder into FMVs beside the launcher."
            ),
            |ui| {
                if fmvs_ok {
                    tick(ui);
                } else if self.share.fmv_copy.is_some() {
                    ui.label(RichText::new("Copying...").color(CYAN));
                } else {
                    ui.label(RichText::new(format!("{fmvs} of {FMV_CLIPS}")).color(DIM));
                    let archive = self.root.join(ffed3d_assets::ARCHIVE_NAME).is_file();
                    if archive && ui.add(pill("Copy from FFED3D...", false)).clicked() {
                        self.start_fmv_copy();
                    }
                }
            },
        );
    }
}

/// A green tick, drawn as an icon so it does not depend on the font.
fn tick(ui: &mut egui::Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(26.0, 26.0), egui::Sense::hover());
    draw::icon(ui.painter(), Icon::Verified, rect, VERIFIED);
}
