//! The About page: what was checked, where everything is on disk, updates and
//! the source.

use super::*;
use update_ui::UpdateState;

impl App {
    pub(super) fn about(&mut self, ui: &mut egui::Ui, panel: Rect) {
        let inner = widgets::page_panel(ui, panel);
        ui.scope_builder(UiBuilder::new().max_rect(inner), |ui| {
            ui.label(widgets::text("About", 30.0, draw::BOLD, CREAM));
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.label(
                        "ffe-rs is a native Rust port of Frontier: First Encounters. It needs \
                         your own copy of the game and reads its content from those files.",
                    );
                    self.about_files(ui);
                    self.about_updates(ui);
                    section(ui, "Source code");
                    ui.horizontal(|ui| {
                        ui.label(GITHUB_URL);
                        if ui.add(pill("Open on GitHub", false)).clicked() {
                            open_url(GITHUB_URL);
                        }
                    });
                    section(ui, "Notes");
                    ui.label(
                        RichText::new(
                            "Never share the game files or recordings of copyrighted content. \
                             The launcher artwork is concept art, not original game assets.",
                        )
                        .color(DIM),
                    );
                });
        });
    }

    fn about_files(&mut self, ui: &mut egui::Ui) {
        section(ui, "Game files");
        report(ui, self.game_report.as_ref(), self.busy_checking());
        path_row(ui, "Game folder", &self.launcher.game, true);
        if let Some(folder) = &self.videos.folder {
            path_row(ui, "Videos", folder, true);
        }
        path_row(ui, "Saves", &self.saves, true);
        path_row(ui, "Recordings", &self.root.join("recordings"), true);
        let log = self.saves.join(GAME_LOG);
        if ui
            .add_enabled(log.is_file(), pill("Open last game log", false))
            .clicked()
        {
            open_folder(&log);
        }
    }

    fn about_updates(&mut self, ui: &mut egui::Ui) {
        section(ui, "Updates");
        let version = env!("CARGO_PKG_VERSION");
        let status = match &self.update {
            UpdateState::Idle => format!("You have v{version}."),
            UpdateState::Checking(_) => "Checking GitHub for a newer release...".to_owned(),
            UpdateState::UpToDate => format!("You have the latest release (v{version})."),
            UpdateState::Available(release) => {
                format!("{} is available (you have v{version}).", release.tag)
            }
            UpdateState::Installing(_) => "Installing the update...".to_owned(),
            UpdateState::Failed(error) => error.clone(),
        };
        ui.label(status);
        ui.horizontal(|ui| {
            if ui
                .add_enabled(!self.update.busy(), pill("Check for updates", false))
                .clicked()
            {
                self.check_for_update();
            }
            if let UpdateState::Available(release) = &self.update {
                let page = release.page.clone();
                if ui.add(pill("See the update...", false)).clicked() {
                    self.update_dialog = true;
                }
                if ui.add(pill("Release page", false)).clicked() {
                    open_url(&page);
                }
            }
        });
        let before = self.launcher.check_updates;
        option_row(
            ui,
            "Check for updates at start",
            "Asks GitHub for the latest release when the launcher opens. Nothing but the \
             request is sent.",
            |ui| {
                toggle(ui, &mut self.launcher.check_updates);
            },
        );
        if self.launcher.check_updates != before {
            self.save_launcher();
        }
    }
}

/// A named folder, with a button to open it once it exists.
pub(super) fn path_row(ui: &mut egui::Ui, name: &str, path: &Path, can_open: bool) {
    ui.horizontal(|ui| {
        ui.label(widgets::text(format!("{name}:"), 17.0, draw::BOLD, CREAM));
        ui.add(egui::Label::new(RichText::new(path.display().to_string()).color(DIM)).truncate());
        if can_open && path.is_dir() && ui.small_button("Open").clicked() {
            open_folder(path);
        }
    });
}

fn report(ui: &mut egui::Ui, report: Option<&Report>, busy: bool) {
    if busy {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(
                RichText::new("Checking the files (the first run also prepares the music)...")
                    .color(DIM),
            );
        });
        return;
    }
    let Some(report) = report else {
        ui.label(RichText::new("Not checked yet.").color(DIM));
        return;
    };
    ui.label(widgets::text(
        report.summary.clone(),
        19.0,
        draw::BOLD,
        level_colour(report.level),
    ));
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
            ui.label(&line.text);
        });
    }
}
