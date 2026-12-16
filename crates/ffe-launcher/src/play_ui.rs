//! The Play page: pick Classic or Modern, see that the game's files are found,
//! and play.

use super::*;
use eframe::egui::epaint::RectShape;

/// What the big button does.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Primary {
    Running,
    Checking,
    /// The game files are being downloaded.
    Downloading,
    /// No game files yet: download them.
    ChooseGame,
    Launch,
}

/// The state of the launch button, from what is ready.
pub fn primary_action(running: bool, checking: bool, downloading: bool, game_ok: bool) -> Primary {
    if running {
        Primary::Running
    } else if checking {
        Primary::Checking
    } else if downloading {
        Primary::Downloading
    } else if !game_ok {
        Primary::ChooseGame
    } else {
        Primary::Launch
    }
}

impl App {
    fn primary(&self) -> Primary {
        primary_action(
            self.child.is_some(),
            self.busy_checking(),
            self.share.busy(),
            self.game_ok(),
        )
    }

    /// Modern is offered once its FFED3D art is installed.
    pub(super) fn modern_ready(&self) -> bool {
        self.game_ok() && self.art.installed
    }

    pub(super) fn play(&mut self, ui: &mut egui::Ui, rect: &dyn Fn(f32, f32, f32, f32) -> Rect) {
        let running = self.child.is_some();
        let classic_ok = self.game_ok();
        let modern_ok = self.modern_ready();
        ui.add_enabled_ui(!running, |ui| {
            self.mode_tile(
                ui,
                rect(309.0, 372.0, 906.0, 754.0),
                Graphics::Classic,
                classic_ok,
            );
            self.mode_tile(
                ui,
                rect(918.0, 372.0, 1515.0, 754.0),
                Graphics::Modern,
                modern_ok,
            );
        });
        self.launch_area(ui, rect(309.0, 844.0, 1515.0, 946.0));
    }

    /// One of the two games to pick: its picture, name and a few words. A tile
    /// that is not ready is greyed out and cannot be picked.
    fn mode_tile(&mut self, ui: &mut egui::Ui, card: Rect, mode: Graphics, enabled: bool) {
        let selected = self.config.display.graphics == mode;
        let modern = mode == Graphics::Modern;
        // The words under the picture belong to the choice too.
        let hit = Rect::from_min_max(card.min, pos2(card.max.x, card.max.y + 76.0));
        let response = ui.interact(hit, ui.id().with(("mode", modern)), Sense::click());
        let usable = enabled && ui.is_enabled();
        let hovered = response.hovered() && usable;
        let painter = ui.painter().clone();
        // A screenshot from the player's own game once there is one.
        let (name, shot, drawn) = if modern {
            ("Modern", &self.pictures.modern, &self.tiles.modern)
        } else {
            ("Classic", &self.pictures.classic, &self.tiles.classic)
        };
        let picture = shot.as_ref().unwrap_or(drawn);
        let radius = CornerRadius::same(18);
        let cropped = cover(picture.size(), card);
        painter.add(
            RectShape::filled(card, radius, Color32::WHITE).with_texture(picture.id(), cropped),
        );
        if !usable {
            painter.rect_filled(card, radius, Color32::from_black_alpha(190));
        } else if !selected && !hovered {
            painter.rect_filled(card, radius, Color32::from_black_alpha(120));
        }
        // The words sit in the sky at the top left, with a shadow under them.
        for (offset, colour) in [(2.0, Color32::BLACK), (0.0, CREAM)] {
            painter.text(
                pos2(card.left() + 24.0 + offset, card.top() + 38.0 + offset),
                Align2::LEFT_CENTER,
                name,
                draw::font(40.0, draw::BOLD),
                colour,
            );
        }
        let (words, colour) = if !enabled {
            let why = if modern {
                "Needs FFED3D: download it in Settings"
            } else {
                "Needs the game files: download them first"
            };
            (why.to_owned(), DIM)
        } else if !modern {
            ("The 1995 original".to_owned(), CREAM)
        } else {
            ("Enhanced Engine".to_owned(), CREAM)
        };
        for (offset, colour) in [(1.5, Color32::BLACK), (0.0, colour)] {
            widgets::line(
                &painter,
                pos2(card.left() + 24.0 + offset, card.top() + 74.0 + offset),
                &words,
                draw::font(20.0, draw::REGULAR),
                colour,
                card.width() - 48.0,
            );
        }
        let edge = if selected && usable {
            Stroke::new(4.0_f32, VERIFIED)
        } else if hovered {
            Stroke::new(3.0_f32, CYAN)
        } else {
            Stroke::new(1.5_f32, EDGE)
        };
        painter.rect_stroke(card, radius, edge, egui::StrokeKind::Inside);
        if selected && usable {
            let at = pos2(card.right() - 34.0, card.top() + 34.0);
            painter.circle_filled(at, 18.0, VERIFIED);
            let tick = Stroke::new(4.0_f32, Color32::from_rgb(10, 24, 6));
            painter.line_segment([at + vec2(-9.0, 0.0), at + vec2(-2.0, 7.0)], tick);
            painter.line_segment([at + vec2(-2.0, 7.0), at + vec2(10.0, -7.0)], tick);
        }
        widgets::focus_ring(&painter, &response, card, 18.0);
        explainer(&painter, card, modern, usable);
        response.widget_info(|| {
            egui::WidgetInfo::selected(egui::WidgetType::RadioButton, usable, selected, name)
        });
        if usable
            && response
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
        {
            self.set_engine(mode);
        }
    }

    fn launch_area(&mut self, ui: &mut egui::Ui, button: Rect) {
        let action = self.primary();
        let modern = self.config.display.graphics == Graphics::Modern && self.art.installed;
        let label = match action {
            Primary::Running => "GAME RUNNING",
            Primary::Checking => "CHECKING FILES...",
            Primary::Downloading => "DOWNLOADING GAME FILES",
            Primary::ChooseGame => "GET THE GAME FILES",
            Primary::Launch if modern => "PLAY MODERN",
            Primary::Launch => "PLAY CLASSIC",
        };
        let ready = !matches!(
            action,
            Primary::Running | Primary::Checking | Primary::Downloading
        );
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
            label,
            ready,
            response.hovered() && ready,
            response.is_pointer_button_down_on(),
        );
        widgets::focus_ring(ui.painter(), &response, button, 24.0);
        let clicked = ready
            && response
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked();
        if clicked {
            match action {
                Primary::Launch => self.launch(),
                Primary::ChooseGame => self.share.dialog = shareware_ui::Dialog::Confirm,
                Primary::Downloading => self.share.dialog = shareware_ui::Dialog::Progress,
                Primary::Running | Primary::Checking => {}
            }
        }
    }
}

/// What the choice means, under its picture: a bold line and two quiet ones.
fn explainer(painter: &egui::Painter, card: Rect, modern: bool, usable: bool) {
    let (lead, detail, hint) = if modern {
        (
            "The rebuilt engine",
            "FFED3D models and textures, glass cockpit, high-resolution planets.",
            "Hardware rendering only; needs the FFED3D art pack.",
        )
    } else {
        (
            "The 1995 original",
            "Original cockpit, planets and flight, drawn as the source does.",
            "Software or hardware rendering; no FFED3D art needed.",
        )
    };
    let bright = if usable { CREAM } else { DIM };
    let mut y = card.bottom() + 18.0;
    for (value, size, family, colour) in [
        (lead, 21.0, draw::BOLD, bright),
        (detail, 16.0, draw::REGULAR, bright),
        (hint, 16.0, draw::REGULAR, DIM),
    ] {
        widgets::line(
            painter,
            pos2(card.left() + 8.0, y),
            value,
            draw::font(size, family),
            colour,
            card.width() - 16.0,
        );
        y += size + 7.0;
    }
}

/// The part of a picture (as a fraction of its size) that fills `frame` without
/// stretching: the picture is centred and cropped on its longer side.
fn cover(size: [usize; 2], frame: Rect) -> Rect {
    let (width, height) = (size[0] as f32, size[1] as f32);
    let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    if width <= 0.0 || height <= 0.0 || frame.height() <= 0.0 {
        return whole;
    }
    let picture = width / height;
    let shape = frame.width() / frame.height();
    if picture > shape {
        let pad = (1.0 - shape / picture) / 2.0;
        Rect::from_min_max(pos2(pad, 0.0), pos2(1.0 - pad, 1.0))
    } else {
        let pad = (1.0 - picture / shape) / 2.0;
        Rect::from_min_max(pos2(0.0, pad), pos2(1.0, 1.0 - pad))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tile_crops_its_picture_instead_of_stretching_it() {
        let wide = Rect::from_min_max(pos2(0.0, 0.0), pos2(200.0, 100.0));
        // A square picture in a 2:1 frame keeps its middle half.
        let crop = cover([100, 100], wide);
        assert!((crop.left() - 0.0).abs() < 1e-6 && (crop.right() - 1.0).abs() < 1e-6);
        assert!((crop.top() - 0.25).abs() < 1e-6 && (crop.bottom() - 0.75).abs() < 1e-6);
        // A wide picture in a tall frame keeps a quarter of its width, in the middle.
        let tall = Rect::from_min_max(pos2(0.0, 0.0), pos2(100.0, 200.0));
        let crop = cover([200, 100], tall);
        assert!((crop.left() - 0.375).abs() < 1e-6 && (crop.right() - 0.625).abs() < 1e-6);
        // A picture of the frame's shape is shown whole.
        assert_eq!(
            cover([200, 100], wide),
            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0))
        );
    }

    #[test]
    fn the_launch_button_names_what_is_missing() {
        assert_eq!(
            primary_action(false, false, false, false),
            Primary::ChooseGame
        );
        assert_eq!(
            primary_action(false, false, true, false),
            Primary::Downloading
        );
        assert_eq!(primary_action(false, false, false, true), Primary::Launch);
        assert_eq!(primary_action(true, false, false, true), Primary::Running);
        assert_eq!(primary_action(false, true, false, true), Primary::Checking);
    }
}
