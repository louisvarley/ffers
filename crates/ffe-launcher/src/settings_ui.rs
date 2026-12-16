//! The Settings page: General, Display and Game options (Controls is
//! `controls_ui`). Only what affects the chosen graphics engine is shown.

use super::*;
use ffe_rs::display::DisplaySettings;
use ffe_rs::quality::{Detail, Dynamic, Msaa, Preset, Quality, Shadows, Taa, Textures};

/// The game options by what they are for: `prefs::OTHER_LABELS` index, name
/// and hover help. Index 8 ("Use filename extensions") has no effect in this
/// port and is not offered.
const FLYING: [(usize, &str); 4] = [
    (3, "Reverse left-right controls"),
    (4, "Reverse up-down controls"),
    (5, "Elite control method in space"),
    (2, "Lock external view to ship"),
];
const ON_SCREEN: [(usize, &str); 5] = [
    (0, "Space dust, clouds etc."),
    (1, "Background stars"),
    (6, "Targeting tunnels"),
    (7, "Targeting tunnels for ships too"),
    (9, "Play videos"),
];

/// The display choices put back to their defaults; the graphics engine, a
/// bigger choice made on its own, is kept.
fn display_defaults(current: DisplaySettings) -> DisplaySettings {
    let mut display = DisplaySettings {
        graphics: current.graphics,
        ..DisplaySettings::default()
    };
    if display.graphics == Graphics::Modern {
        display.render = RenderMode::Hardware;
    }
    display
}

/// Modern's cost choices: a preset, then each choice on its own so a slower card can give up the
/// dearest first. They are read when the game starts.
fn performance(ui: &mut egui::Ui, quality: &mut Quality) {
    section(ui, "Performance (modern only)");
    let mut preset = quality.preset_of();
    option_row(
        ui,
        "Preset",
        if preset == Preset::Custom {
            "Your own mix of the choices below. Pick a preset to start from one."
        } else {
            "Low suits an older card; High is the default; Ultra needs a strong one."
        },
        |ui| {
            choice(
                ui,
                &mut preset,
                &[
                    (Preset::Low, "Low"),
                    (Preset::Medium, "Medium"),
                    (Preset::High, "High"),
                    (Preset::Ultra, "Ultra"),
                ],
            );
        },
    );
    if preset != quality.preset_of() {
        *quality = Quality::preset(preset);
    }
    option_row(
        ui,
        "Edge smoothing (MSAA)",
        "Smooths jagged edges. One of the dearest choices: turn it down first.",
        |ui| {
            choice(
                ui,
                &mut quality.msaa,
                &[(Msaa::Off, "Off"), (Msaa::X2, "2x"), (Msaa::X4, "4x")],
            );
        },
    );
    option_row(
        ui,
        "Shadows",
        "The sun's shadows. Higher is sharper and costs more; Off draws none.",
        |ui| {
            choice(
                ui,
                &mut quality.shadows,
                &[
                    (Shadows::Off, "Off"),
                    (Shadows::Low, "Low"),
                    (Shadows::High, "High"),
                    (Shadows::Ultra, "Ultra"),
                ],
            );
        },
    );
    option_row(
        ui,
        "Picture detail",
        "Draws the 3-D view at this size, then fits it to the window: below 1x is cheaper and \
         softer, above 1x is sharper and costs a lot on a slow card.",
        |ui| {
            choice(
                ui,
                &mut quality.detail,
                &[
                    (Detail::Half, "0.5x"),
                    (Detail::ThreeQuarters, "0.75x"),
                    (Detail::Native, "Native"),
                    (Detail::Fine, "1.5x"),
                    (Detail::Finest, "2x"),
                ],
            );
        },
    );
    option_row(
        ui,
        "Texture quality",
        "The largest texture the city's buildings and ground use. Lower saves graphics memory \
         and speeds up a card that runs short of it.",
        |ui| {
            choice(
                ui,
                &mut quality.textures,
                &[
                    (Textures::Low, "512"),
                    (Textures::Medium, "1024"),
                    (Textures::High, "2048"),
                ],
            );
        },
    );
    option_row(
        ui,
        "Hold the frame rate",
        "Draws the 3-D view smaller when frames run late and larger again when there is time \
         to spare, so a slower card keeps a steady rate by softening the picture. Switches off \
         temporal smoothing while the picture is scaled.",
        |ui| {
            choice(
                ui,
                &mut quality.dynamic,
                &[
                    (Dynamic::Off, "Off"),
                    (Dynamic::Fps60, "60 fps"),
                    (Dynamic::Fps30, "30 fps"),
                ],
            );
        },
    );
    option_row(
        ui,
        "Temporal smoothing (TAA)",
        "Blends each frame over the last one, following the view's motion: edges and moving \
         ships stop shimmering. Needs MSAA and Native picture detail.",
        |ui| {
            choice(ui, &mut quality.taa, &[(Taa::Off, "Off"), (Taa::On, "On")]);
        },
    );
    option_row(
        ui,
        "Glow (bloom)",
        "Bright lights, fire and beams glow.",
        |ui| {
            toggle(ui, &mut quality.bloom);
        },
    );
    option_row(
        ui,
        "Building shading (occlusion)",
        "Darkens the foot of walls, courtyards and undersides, where the sky is shut out. \
         Worked out once when a building first appears: no cost per frame.",
        |ui| {
            toggle(ui, &mut quality.occlusion);
        },
    );
    option_row(
        ui,
        "Sky and city light",
        "Buildings and ships take the sky's light and a city's lamps, so they follow the \
         time of day. Cheap.",
        |ui| {
            toggle(ui, &mut quality.ambient_light);
        },
    );
}

impl App {
    pub(super) fn settings(&mut self, ui: &mut egui::Ui, panel: Rect) {
        let inner = widgets::page_panel(ui, panel);
        let running = self.child.is_some();
        let before = self.config.clone();
        ui.scope_builder(UiBuilder::new().max_rect(inner), |ui| {
            ui.horizontal(|ui| {
                ui.label(widgets::text("Settings", 30.0, draw::BOLD, CREAM));
                ui.add_space(20.0);
                for (tab, label) in [
                    (Tab::General, "General"),
                    (Tab::Display, "Display"),
                    (Tab::Game, "Game options"),
                    (Tab::Controls, "Controls"),
                ] {
                    if ui.add(pill(label, self.tab == tab)).clicked() {
                        self.tab = tab;
                        self.confirm_defaults = false;
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_enabled_ui(!running, |ui| self.defaults_button(ui));
                });
            });
            ui.add_space(2.0);
            ui.label(
                RichText::new(if running {
                    "The game is running: it saves its own options when it closes."
                } else {
                    "Changes are saved as you make them."
                })
                .color(if running { WARNING } else { DIM }),
            )
            .on_hover_text("saves/config.cfg, the file the in-game options pages also use.");
            ui.add_space(4.0);
            egui::ScrollArea::vertical()
                .id_salt(("settings", self.tab as u8))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.add_enabled_ui(!running, |ui| match self.tab {
                        Tab::General => self.general_tab(ui),
                        Tab::Display => self.display_tab(ui),
                        Tab::Game => self.game_tab(ui),
                        Tab::Controls => self.controls_tab(ui),
                    });
                });
        });
        if self.config != before {
            self.save_config();
        }
    }

    /// "Restore defaults" for the tab or page shown, asked twice.
    pub(super) fn defaults_button(&mut self, ui: &mut egui::Ui) {
        if !self.confirm_defaults {
            if ui.add(pill("Restore defaults", false)).clicked() {
                self.confirm_defaults = true;
            }
            return;
        }
        if ui.add(pill("No", false)).clicked() {
            self.confirm_defaults = false;
        }
        if ui.add(pill("Yes, restore", true)).clicked() {
            self.confirm_defaults = false;
            if self.page == Page::Debug {
                self.launcher.debug_start.clear();
                self.launcher.debug_on = false;
                self.launcher.debug_console = true;
                self.save_launcher();
                return;
            }
            let defaults = Config::default();
            match self.tab {
                Tab::General => {
                    let defaults = config::Launcher::defaults(&self.root);
                    self.launcher.start = defaults.start;
                    self.launcher.intro = defaults.intro;
                    self.save_launcher();
                }
                Tab::Display => {
                    self.config.display = display_defaults(self.config.display);
                    self.config.fullscreen = defaults.fullscreen;
                }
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
        ui.label(RichText::new("Restore these settings?").color(WARNING));
    }

    /// How a game starts, and the optional art and videos.
    fn general_tab(&mut self, ui: &mut egui::Ui) {
        let before = self.launcher.clone();
        section(ui, "Starting a game");
        let mut start = config::STARTS
            .iter()
            .position(|(code, _, _)| *code == self.launcher.start)
            .unwrap_or(0);
        let labels: Vec<String> = config::STARTS
            .iter()
            .map(|(_, name, _)| (*name).to_owned())
            .collect();
        option_row(ui, "New game starts at", config::STARTS[start].2, |ui| {
            widgets::combo(ui, "start-location", 320.0, &mut start, &labels);
        });
        self.launcher.start = config::STARTS[start].0;
        let about = match self.launcher.intro {
            IntroChoice::FirstEncounters => "The original game's own intro.",
            IntroChoice::Frontier if self.root.join("frontier-intro.bin").is_file() => {
                "The Frontier: Elite II intro, from the copy beside the game. \
                 No Elite II needed."
            }
            IntroChoice::Frontier => {
                "Our own staging of the Frontier intro, with First Encounters ships. \
                 No Elite II needed."
            }
            IntroChoice::None => "Straight to the game.",
        };
        option_row(ui, "Intro", about, |ui| {
            choice(
                ui,
                &mut self.launcher.intro,
                &[
                    (IntroChoice::FirstEncounters, "First Encounters"),
                    (IntroChoice::Frontier, "Frontier"),
                    (IntroChoice::None, "None"),
                ],
            );
        });
        if self.launcher != before {
            self.save_launcher();
        }

        self.files_status(ui);
    }

    fn display_tab(&mut self, ui: &mut egui::Ui) {
        section(ui, "Window");
        option_row(
            ui,
            "Full screen",
            "A borderless full-screen window. Alt+Enter switches while playing.",
            |ui| {
                toggle(ui, &mut self.config.fullscreen);
            },
        );
        let full = self.config.fullscreen;
        let display = &mut self.config.display;
        option_row(
            ui,
            "Window size",
            if full {
                "Not used in full screen."
            } else {
                "The size the window opens at."
            },
            |ui| {
                ui.add_enabled_ui(!full, |ui| {
                    let labels: Vec<String> = (1..=prefs::WINDOW_SCALE_LABELS.len() as u32)
                        .map(|scale| {
                            let (width, height) =
                                DisplaySettings { scale, ..*display }.window_size();
                            format!("{width} x {height}")
                        })
                        .collect();
                    let mut index = display.scale.max(1) as usize - 1;
                    if widgets::combo(ui, "scale", 220.0, &mut index, &labels) {
                        display.scale = index as u32 + 1;
                    }
                });
            },
        );
        option_row(
            ui,
            "Picture shape",
            "4:3 as on a monitor of 1995, or the wider 16:10.",
            |ui| {
                choice(
                    ui,
                    &mut display.aspect,
                    &[(PixelAspect::Dos43, "4:3"), (PixelAspect::Wide, "16:10")],
                );
            },
        );
        option_row(
            ui,
            "Picture size",
            "Fill the window, or only whole multiples of the original size (leaves borders).",
            |ui| {
                choice(
                    ui,
                    &mut display.fit,
                    &[
                        (FitMode::FillWindow, "Fill window"),
                        (FitMode::PixelPerfect, "Whole multiples"),
                    ],
                );
            },
        );

        // Performance applies to Modern only; it is greyed out in Classic.
        let modern = display.graphics == Graphics::Modern;
        ui.add_enabled_ui(modern, |ui| performance(ui, &mut display.quality));
        if modern {
            ui.add_space(10.0);
            ui.label(
                RichText::new(
                    "Rendering mode, video filters and scanlines apply to Classic only; your choices for them are kept.",
                )
                .color(DIM),
            );
            return;
        }
        section(ui, "Classic picture");
        option_row(
            ui,
            "Rendering",
            "Hardware uses the graphics card: smooth at 4K and adds more filters. \
             Software uses the processor.",
            |ui| {
                choice(
                    ui,
                    &mut display.render,
                    &[
                        (RenderMode::Software, "Software"),
                        (RenderMode::Hardware, "Hardware"),
                    ],
                );
            },
        );
        option_row(
            ui,
            "Scanlines",
            if display.render == RenderMode::Hardware {
                "A CRT monitor's look: dark lines, phosphor mask and a light vignette."
            } else {
                "Dark lines between the picture's rows, like the original's monitor."
            },
            |ui| {
                toggle(ui, &mut display.scanlines);
            },
        );
        // A filter only Hardware has gives way to Crisp when the mode goes back to Software.
        if !display.filter.available(display.render) {
            display.filter = Filter::Nearest;
        }
        ui.label(widgets::text("Video filter", 19.0, draw::BOLD, CREAM));
        if display.render == RenderMode::Software {
            ui.label(RichText::new("Choose Hardware rendering for more filters.").color(DIM));
        }
        filter_list(ui, &mut display.filter, display.render);
    }

    fn game_tab(&mut self, ui: &mut egui::Ui) {
        let others = &mut self.config.others;
        section(ui, "Flying and views");
        option_grid(ui, "flying", others, &FLYING);
        section(ui, "On screen");
        option_grid(ui, "on-screen", others, &ON_SCREEN);
        section(ui, "Galaxy map");
        let maps: Vec<(usize, &str)> = prefs::MAP_LABELS.iter().copied().enumerate().collect();
        option_grid(ui, "maps", &mut self.config.maps, &maps);
    }
}

/// Switches for the listed entries of `values`, two to a row.
fn option_grid(ui: &mut egui::Ui, id: &str, values: &mut [bool], items: &[(usize, &str)]) {
    egui::Grid::new(id)
        .num_columns(2)
        .min_col_width(400.0)
        .spacing([40.0, 10.0])
        .show(ui, |ui| {
            for (i, (index, label)) in items.iter().enumerate() {
                ui.horizontal(|ui| {
                    if let Some(value) = values.get_mut(*index) {
                        toggle(ui, value);
                        if ui
                            .add(
                                egui::Label::new(RichText::new(*label).color(CREAM))
                                    .selectable(false)
                                    .sense(Sense::click()),
                            )
                            .clicked()
                        {
                            *value = !*value;
                        }
                    }
                });
                if i % 2 == 1 {
                    ui.end_row();
                }
            }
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
        "Smooth scaling; shows only when the size is not a whole multiple.",
    ),
    (
        Filter::XbrzX2,
        "xBRZ 2x",
        "Smooths the edges of the pixel art.",
    ),
    (
        Filter::Scale2x,
        "Scale2x",
        "A fast doubling that keeps edges sharper than xBRZ.",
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
            ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::click());
        let painter = ui.painter();
        if selected || response.hovered() {
            painter.rect_filled(
                rect,
                CornerRadius::same(8),
                Color32::from_rgba_unmultiplied(113, 128, 0, if selected { 70 } else { 35 }),
            );
        }
        widgets::focus_ring(painter, &response, rect, 8.0);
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
            draw::font(17.0, draw::REGULAR),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_option_that_does_something_is_offered_once() {
        let mut listed: Vec<usize> = FLYING.iter().chain(&ON_SCREEN).map(|(i, _)| *i).collect();
        listed.sort_unstable();
        assert_eq!(listed, [0, 1, 2, 3, 4, 5, 6, 7, 9]);
        assert_eq!(prefs::OTHER_LABELS.len(), 10);
    }

    #[test]
    fn display_defaults_keep_the_graphics_engine() {
        let current = DisplaySettings {
            graphics: Graphics::Modern,
            scale: 2,
            ..DisplaySettings::default()
        };
        let restored = display_defaults(current);
        assert_eq!(restored.graphics, Graphics::Modern);
        assert_eq!(restored.render, RenderMode::Hardware);
        assert_eq!(restored.scale, DisplaySettings::default().scale);
    }
}
