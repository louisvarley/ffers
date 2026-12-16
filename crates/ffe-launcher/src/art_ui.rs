//! The FFED3D art pack in the launcher: what is installed and where, asking
//! before the download, its progress (with cancel) and what happened.
//!
//! Nothing is downloaded until the player says so.

use super::ffed3d_assets::{self, InstallEvent};
use super::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::Arc;

/// A download or install under way. Dropping it (the launcher closing) stops it.
pub struct Job {
    receive: Receiver<InstallEvent>,
    cancel: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
    /// 0 to 1 of the download.
    pub progress: f32,
    pub phase: &'static str,
    downloading: bool,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub enum Dialog {
    Closed,
    /// Asking before anything is fetched.
    Confirm,
    Progress,
    Done,
    Failed(String),
}

pub struct Art {
    pub installed: bool,
    /// Files and bytes under `ffed3d`, counted in the background.
    pub contents: Option<(usize, u64)>,
    counting: Option<Receiver<(usize, u64)>>,
    pub job: Option<Job>,
    pub dialog: Dialog,
}

impl Art {
    pub fn new(root: &Path) -> Self {
        let mut art = Self {
            installed: false,
            contents: None,
            counting: None,
            job: None,
            dialog: Dialog::Closed,
        };
        art.refresh(root);
        art
    }

    /// Look again at what is on disk.
    pub fn refresh(&mut self, root: &Path) {
        self.installed = ffed3d_assets::is_installed(root);
        self.contents = None;
        self.counting = self.installed.then(|| {
            let (send, receive) = mpsc::channel();
            let folder = ffed3d_assets::folder(root);
            std::thread::spawn(move || {
                let _ = send.send(ffed3d_assets::measure(&folder));
            });
            receive
        });
    }

    pub fn busy(&self) -> bool {
        self.job.is_some() || self.counting.is_some()
    }

    /// "1,460 files, 736 MB", once counted.
    pub fn contents_text(&self) -> String {
        self.contents.map_or_else(
            || "counting files...".to_owned(),
            |(files, size)| format!("{files} files, {}", widgets::bytes(size)),
        )
    }

    /// "Downloading 412 MB of 1.05 GB (38%)" or the install phase.
    pub fn progress_text(&self) -> String {
        let Some(job) = &self.job else {
            return String::new();
        };
        if job.downloading {
            let total = ffed3d_assets::ARCHIVE_SIZE_BYTES;
            let have = (f64::from(job.progress) * total as f64) as u64;
            format!(
                "Downloading {} of {} ({:.0}%)",
                widgets::bytes(have),
                widgets::bytes(total),
                job.progress * 100.0
            )
        } else {
            job.phase.to_owned()
        }
    }
}

impl App {
    /// Ask whether to fetch the art, or show the download already running.
    pub(super) fn ask_for_art(&mut self) {
        self.art.dialog = if self.art.job.is_some() {
            Dialog::Progress
        } else {
            Dialog::Confirm
        };
    }

    pub(super) fn start_art_install(&mut self) {
        if self.art.job.is_some() {
            return;
        }
        let root = self.root.clone();
        let (send, receive) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        let handle = std::thread::spawn(move || {
            let outcome = ffed3d_assets::install(&root, send.clone(), &stop);
            let _ = send.send(InstallEvent::Finished(outcome));
        });
        self.art.job = Some(Job {
            receive,
            cancel,
            handle: Some(handle),
            progress: 0.0,
            phase: "Checking for a saved download...",
            downloading: false,
        });
        self.art.dialog = Dialog::Progress;
    }

    pub(super) fn poll_art(&mut self) {
        if let Some(receive) = &self.art.counting {
            match receive.try_recv() {
                Ok(contents) => {
                    self.art.contents = Some(contents);
                    self.art.counting = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => self.art.counting = None,
            }
        }
        let Some(job) = &mut self.art.job else {
            return;
        };
        let outcome = loop {
            match job.receive.try_recv() {
                Ok(InstallEvent::Downloading(value)) => {
                    job.progress = value.clamp(0.0, 1.0);
                    job.downloading = true;
                }
                Ok(InstallEvent::Extracting) => {
                    job.progress = 1.0;
                    job.downloading = false;
                    job.phase = "Unpacking models and textures...";
                }
                Ok(InstallEvent::Installing) => {
                    job.downloading = false;
                    job.phase = "Copying the art into place...";
                }
                Ok(InstallEvent::Finished(outcome)) => break outcome,
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => {
                    break Err("The download stopped unexpectedly.".to_owned())
                }
            }
        };
        let cancelled = job.cancel.load(Ordering::Relaxed);
        self.art.job = None;
        self.art.refresh(&self.root);
        match outcome {
            Ok(_) => self.art.dialog = Dialog::Done,
            Err(_) if cancelled => {
                self.art.dialog = Dialog::Closed;
                self.notify(
                    Level::Warning,
                    "Download cancelled. What was fetched is kept and will resume.",
                );
            }
            Err(error) => self.art.dialog = Dialog::Failed(error),
        }
    }

    pub(super) fn art_dialog(&mut self, ctx: &egui::Context) {
        match self.art.dialog.clone() {
            Dialog::Closed => {}
            Dialog::Confirm => self.art_confirm(ctx),
            Dialog::Progress => self.art_progress(ctx),
            Dialog::Done => self.art_done(ctx),
            Dialog::Failed(error) => self.art_failed(ctx, &error),
        }
    }

    fn art_confirm(&mut self, ctx: &egui::Context) {
        let archive = ffed3d_assets::has_archive(&self.root);
        let partial = ffed3d_assets::partial_bytes(&self.root);
        let total = ffed3d_assets::ARCHIVE_SIZE_BYTES;
        let folder = ffed3d_assets::folder(&self.root);
        let (mut go, mut classic, mut cancel) = (false, false, false);
        let close = widgets::popup(ctx, "art_confirm", "Get the Modern art pack", 560.0, |ui| {
            ui.label(
                "FFERS needs FFED3D for its modern engine ship models, modern music and full motion videos. Do you want to download this now?",
            );
            ui.add_space(10.0);
            let download = if archive {
                "Already downloaded: only unpacking is needed.".to_owned()
            } else if let Some(have) = partial {
                format!(
                    "Resume: {} of {} already fetched.",
                    widgets::bytes(have.min(total)),
                    widgets::bytes(total)
                )
            } else {
                format!("Download: {} from SourceForge.", widgets::bytes(total))
            };
            for (heading, value) in [
                ("Size", download),
                (
                    "Disk space",
                    "About 2 GB once installed (the download is kept for repairs), \
                         plus 1 GB while unpacking."
                        .to_owned(),
                ),
                ("Installed to", folder.display().to_string()),
            ] {
                ui.label(widgets::text(heading, 17.0, draw::BOLD, CYAN));
                ui.label(value);
                ui.add_space(4.0);
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                let label = if archive {
                    "Install now"
                } else if partial.is_some() {
                    "Resume download"
                } else {
                    "Download and install"
                };
                go = ui.add(widgets::primary(label)).clicked();
                classic = ui.add(pill("Use Classic instead", false)).clicked();
                cancel = ui.add(pill("Not now", false)).clicked();
            });
        });
        if go {
            self.start_art_install();
        } else if classic {
            self.set_engine(Graphics::Classic);
            self.art.dialog = Dialog::Closed;
        } else if cancel || close {
            self.art.dialog = Dialog::Closed;
        }
    }

    fn art_progress(&mut self, ctx: &egui::Context) {
        let Some(job) = &self.art.job else {
            self.art.dialog = Dialog::Closed;
            return;
        };
        let (progress, downloading, stop) = (job.progress, job.downloading, job.cancel.clone());
        let stopping = stop.load(Ordering::Relaxed);
        let status = self.art.progress_text();
        let (mut hide, mut cancel) = (false, false);
        let close = widgets::popup(
            ctx,
            "art_progress",
            "Installing the art pack",
            520.0,
            |ui| {
                ui.label(if stopping { "Cancelling..." } else { &status });
                ui.add_space(6.0);
                let mut bar = egui::ProgressBar::new(progress)
                    .desired_width(ui.available_width())
                    .fill(OLIVE);
                if !downloading {
                    bar = bar.animate(true);
                }
                ui.add(bar);
                ui.add_space(8.0);
                ui.label(
                    RichText::new(
                        "You can carry on using the launcher; the footer shows the progress. \
                         Closing the launcher pauses the download and it resumes next time.",
                    )
                    .color(DIM),
                );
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
            self.art.dialog = Dialog::Closed;
        }
    }

    fn art_done(&mut self, ctx: &egui::Context) {
        let folder = ffed3d_assets::folder(&self.root);
        let contents = self.art.contents_text();
        let can_play = self.game_ok() && self.child.is_none();
        let (mut play, mut open, mut done) = (false, false, false);
        let close = widgets::popup(ctx, "art_done", "Art pack installed", 520.0, |ui| {
            ui.label(widgets::text(
                "Modern is ready.",
                20.0,
                draw::BOLD,
                VERIFIED,
            ));
            ui.add_space(8.0);
            ui.label(format!("Installed {contents} in:"));
            ui.label(RichText::new(folder.display().to_string()).color(CYAN));
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                play = ui
                    .add_enabled(can_play, widgets::primary("Play now"))
                    .clicked();
                open = ui.add(pill("Show the folder", false)).clicked();
                done = ui.add(pill("Close", false)).clicked();
            });
        });
        if open {
            open_folder(&folder);
        }
        if play {
            self.art.dialog = Dialog::Closed;
            self.set_engine(Graphics::Modern);
            self.launch();
        } else if done || close {
            self.art.dialog = Dialog::Closed;
        }
    }

    fn art_failed(&mut self, ctx: &egui::Context, error: &str) {
        let root = self.root.display().to_string();
        let (mut retry, mut done) = (false, false);
        let close = widgets::popup(
            ctx,
            "art_failed",
            "The art pack was not installed",
            560.0,
            |ui| {
                ui.label(RichText::new(error).color(FAILED));
                ui.add_space(8.0);
                ui.label(format!(
                    "Anything already downloaded is kept in {root}, so trying again carries on \
                     from there. Classic works without it."
                ));
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    retry = ui.add(widgets::primary("Try again")).clicked();
                    done = ui.add(pill("Close", false)).clicked();
                });
            },
        );
        if retry {
            self.start_art_install();
        } else if done || close {
            self.art.dialog = Dialog::Closed;
        }
    }
}
