//! New releases in the launcher: the check, the offer (with the release
//! notes), the download's progress and the footer's version status.

use super::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::Arc;

/// Where the check for a newer GitHub release has got to.
pub enum UpdateState {
    /// Not looked yet (the check is off).
    Idle,
    Checking(Receiver<Result<update::Release, String>>),
    UpToDate,
    Available(update::Release),
    Installing(Installing),
    Failed(String),
}

pub enum Event {
    Progress(f32),
    Finished(Result<usize, String>),
}

pub struct Installing {
    receive: Receiver<Event>,
    release: update::Release,
    cancel: Arc<AtomicBool>,
    progress: f32,
}

impl UpdateState {
    pub fn busy(&self) -> bool {
        matches!(self, Self::Checking(_) | Self::Installing(_))
    }
}

/// The release notes as plain text: GitHub's Markdown marks removed.
pub fn plain_notes(notes: &str) -> String {
    let mut out = String::new();
    for line in notes.lines().take(200) {
        let line = line.trim_end();
        // A table's separator row.
        if !line.is_empty() && line.chars().all(|c| "|-: ".contains(c)) {
            continue;
        }
        let line = line.trim_start_matches('#').trim_start();
        let line = line.replace("**", "").replace('`', "");
        let line = if line.starts_with('|') {
            line.trim_matches('|')
                .split('|')
                .map(str::trim)
                .collect::<Vec<_>>()
                .join("  -  ")
        } else {
            line
        };
        out.push_str(&line);
        out.push('\n');
    }
    out.trim().to_owned()
}

impl App {
    /// Ask GitHub, in the background, whether a newer release exists.
    pub(super) fn check_for_update(&mut self) {
        if self.update.busy() {
            return;
        }
        let (send, receive) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = send.send(update::fetch_latest());
        });
        self.update = UpdateState::Checking(receive);
    }

    /// Whether this copy can replace itself with `release`.
    pub(super) fn can_install(&self, release: &update::Release) -> bool {
        update::can_install(&self.install_dir) && release.asset_url.is_some()
    }

    /// Download and install `release`; [`Self::poll_update`] then restarts the launcher.
    fn install_update(&mut self, release: update::Release) {
        if self.child.is_some() {
            self.notify(Level::Warning, "Close the game before updating.");
            return;
        }
        if self.art.job.is_some() {
            self.notify(
                Level::Warning,
                "Let the art download finish (or cancel it) before updating.",
            );
            return;
        }
        let (send, receive) = mpsc::channel();
        let install = self.install_dir.clone();
        let job = release.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        std::thread::spawn(move || {
            let progress = send.clone();
            let outcome = update::download_and_install(
                &job,
                &install,
                move |value| {
                    let _ = progress.send(Event::Progress(value));
                },
                &stop,
            );
            let _ = send.send(Event::Finished(outcome));
        });
        self.update_error = None;
        self.update_dialog = true;
        self.update = UpdateState::Installing(Installing {
            receive,
            release,
            cancel,
            progress: 0.0,
        });
    }

    pub(super) fn poll_update(&mut self) {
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
            UpdateState::Installing(mut job) => loop {
                match job.receive.try_recv() {
                    Ok(Event::Progress(value)) => job.progress = value,
                    Ok(Event::Finished(Ok(_))) => {
                        // The new launcher is in place: start it and leave.
                        if let Some(exe) = update::relaunch_path(&self.install_dir) {
                            if Command::new(exe).spawn().is_ok() {
                                std::process::exit(0);
                            }
                        }
                        self.update_dialog = false;
                        self.notify(
                            Level::Good,
                            &format!("Updated to {}. Restart the launcher.", job.release.tag),
                        );
                        break UpdateState::UpToDate;
                    }
                    Ok(Event::Finished(Err(error))) => {
                        if job.cancel.load(Ordering::Relaxed) {
                            self.update_dialog = false;
                        } else {
                            self.update_error = Some(error);
                        }
                        break UpdateState::Available(job.release);
                    }
                    Err(mpsc::TryRecvError::Empty) => break UpdateState::Installing(job),
                    Err(mpsc::TryRecvError::Disconnected) => {
                        self.update_error = Some("The update stopped unexpectedly.".to_owned());
                        break UpdateState::Available(job.release);
                    }
                }
            },
            other => other,
        };
    }

    /// A newer release the player has not chosen to skip.
    pub(super) fn update_waiting(&self) -> bool {
        matches!(&self.update, UpdateState::Available(release)
            if release.tag != self.launcher.skipped_update)
    }

    /// The offer of a new version, and its download.
    pub(super) fn update_window(&mut self, ctx: &egui::Context) {
        if !self.update_dialog {
            return;
        }
        match &self.update {
            UpdateState::Installing(job) => {
                let (tag, progress, stop) =
                    (job.release.tag.clone(), job.progress, job.cancel.clone());
                let size = job.release.asset_size;
                let stopping = stop.load(Ordering::Relaxed);
                let mut cancel = false;
                widgets::popup(
                    ctx,
                    "update_progress",
                    &format!("Updating to {tag}"),
                    480.0,
                    |ui| {
                        let downloading = progress < 1.0;
                        ui.label(if stopping {
                            "Cancelling...".to_owned()
                        } else if downloading {
                            match size {
                                Some(size) => format!(
                                    "Downloading {} ({:.0}%)",
                                    widgets::bytes(size),
                                    progress * 100.0
                                ),
                                None => format!("Downloading ({:.0}%)", progress * 100.0),
                            }
                        } else {
                            "Checking and installing...".to_owned()
                        });
                        ui.add_space(6.0);
                        ui.add(
                            egui::ProgressBar::new(progress)
                                .desired_width(ui.available_width())
                                .fill(OLIVE),
                        );
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new("The launcher restarts by itself when it is done.")
                                .color(DIM),
                        );
                        ui.add_space(12.0);
                        cancel = ui
                            .add_enabled(downloading && !stopping, pill("Cancel", false))
                            .clicked();
                    },
                );
                if cancel {
                    stop.store(true, Ordering::Relaxed);
                }
            }
            UpdateState::Available(release) => {
                let release = release.clone();
                let installs = self.can_install(&release);
                let error = self.update_error.clone();
                let notes = plain_notes(&release.notes);
                let (mut now, mut later, mut skip) = (false, false, false);
                let close = widgets::popup(
                    ctx,
                    "update_offer",
                    &format!("{} is available", release.tag),
                    600.0,
                    |ui| {
                        let size = release
                            .asset_size
                            .filter(|_| installs)
                            .map(|size| format!("  Download: {}.", widgets::bytes(size)))
                            .unwrap_or_default();
                        ui.label(
                            RichText::new(format!(
                                "You have v{}.{size}",
                                env!("CARGO_PKG_VERSION")
                            ))
                            .color(DIM),
                        );
                        if !notes.is_empty() {
                            ui.add_space(8.0);
                            ui.label(widgets::text("What's in it", 17.0, draw::BOLD, CYAN));
                            egui::Frame::new()
                                .fill(Color32::from_rgb(4, 12, 10))
                                .corner_radius(8)
                                .inner_margin(10)
                                .show(ui, |ui| {
                                    egui::ScrollArea::vertical()
                                        .max_height(220.0)
                                        .auto_shrink([false, true])
                                        .show(ui, |ui| ui.label(&notes));
                                });
                        }
                        ui.add_space(8.0);
                        ui.label(if installs {
                            "Your game files, saves and settings are not touched. The launcher \
                             restarts when it is done."
                        } else {
                            "This copy cannot update itself (it was not installed from a \
                             release package): get the new version from its page."
                        });
                        if let Some(error) = &error {
                            ui.add_space(6.0);
                            ui.label(RichText::new(error).color(FAILED));
                        }
                        ui.add_space(14.0);
                        ui.horizontal(|ui| {
                            let label = if !installs {
                                "Open download page"
                            } else if error.is_some() {
                                "Try again"
                            } else {
                                "Update now"
                            };
                            now = ui.add(widgets::primary(label)).clicked();
                            later = ui.add(pill("Later", false)).clicked();
                            skip = ui
                                .add(pill("Skip this version", false))
                                .on_hover_text("Do not offer this version again.")
                                .clicked();
                        });
                    },
                );
                if now {
                    if installs {
                        self.install_update(release);
                    } else {
                        open_url(&release.page);
                        self.update_dialog = false;
                    }
                } else if skip {
                    self.launcher.skipped_update = release.tag;
                    self.save_launcher();
                    self.update_dialog = false;
                } else if later || close {
                    self.update_dialog = false;
                    self.update_error = None;
                }
            }
            _ => self.update_dialog = false,
        }
    }

    /// The footer's right end: the version and where updates stand.
    pub(super) fn version_status(&mut self, ui: &mut egui::Ui, area: Rect) {
        ui.scope_builder(UiBuilder::new().max_rect(area), |ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                match &self.update {
                    UpdateState::Available(release) => {
                        let button = if release.tag == self.launcher.skipped_update {
                            pill(&format!("{} skipped", release.tag), false)
                        } else {
                            widgets::primary(&format!("Update available: {}", release.tag))
                        };
                        if ui.add(button).clicked() {
                            self.update_dialog = true;
                        }
                    }
                    UpdateState::Installing(_) => {
                        if ui.add(pill("Updating...", false)).clicked() {
                            self.update_dialog = true;
                        }
                    }
                    UpdateState::Checking(_) => {
                        ui.label(widgets::text(
                            "Checking for updates...",
                            17.0,
                            draw::REGULAR,
                            DIM,
                        ));
                    }
                    UpdateState::UpToDate => {
                        ui.label(widgets::text("Up to date", 17.0, draw::REGULAR, VERIFIED));
                    }
                    UpdateState::Failed(error) => {
                        let error = error.clone();
                        if ui
                            .add(pill("Update check failed - retry", false))
                            .on_hover_text(error)
                            .clicked()
                        {
                            self.check_for_update();
                        }
                    }
                    UpdateState::Idle => {
                        if ui.add(pill("Check for updates", false)).clicked() {
                            self.check_for_update();
                        }
                    }
                }
                ui.label(widgets::text(
                    format!("v{}", env!("CARGO_PKG_VERSION")),
                    19.0,
                    draw::ITALIC,
                    CREAM,
                ));
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_notes_lose_their_markdown_marks() {
        let notes = "## ffe-rs 1.0\n\n**No game data.**\n| A | B |\n|---|---|\n| x | `y.zip` |\n";
        assert_eq!(
            plain_notes(notes),
            "ffe-rs 1.0\n\nNo game data.\nA  -  B\nx  -  y.zip"
        );
    }
}
