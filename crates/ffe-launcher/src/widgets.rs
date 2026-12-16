//! The launcher's shared controls: headings, option rows, pills, switches,
//! panels and pop-up windows.

use super::draw::{self, CREAM, CYAN, DIM, OLIVE, VERIFIED};
use super::Level;
use eframe::egui::{
    self, pos2, vec2, Color32, CornerRadius, FontId, Painter, Pos2, Rect, RichText, Sense, Stroke,
};

pub const WARNING: Color32 = Color32::from_rgb(240, 190, 70);
pub const FAILED: Color32 = Color32::from_rgb(255, 96, 80);
/// The thin edge of panels and quiet controls.
pub const EDGE: Color32 = Color32::from_rgb(215, 222, 210);

pub fn level_colour(level: Level) -> Color32 {
    match level {
        Level::Good => VERIFIED,
        Level::Warning => WARNING,
        Level::Bad => FAILED,
    }
}

/// A size in the units Windows shows: `1.05 GB`, `68 MB`.
pub fn bytes(count: u64) -> String {
    const MB: f64 = 1024.0 * 1024.0;
    let mb = count as f64 / MB;
    if mb >= 1000.0 {
        format!("{:.2} GB", mb / 1024.0)
    } else {
        format!("{mb:.0} MB")
    }
}

pub fn text(value: impl Into<String>, size: f32, family: &str, colour: Color32) -> RichText {
    RichText::new(value)
        .font(draw::font(size, family))
        .color(colour)
}

pub fn section(ui: &mut egui::Ui, title: &str) {
    ui.add_space(12.0);
    ui.label(text(title.to_uppercase(), 16.0, draw::BOLD, CYAN).extra_letter_spacing(1.5));
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, 0.0, Color32::from_rgba_unmultiplied(0, 169, 230, 90));
    ui.add_space(2.0);
}

pub fn option_row(
    ui: &mut egui::Ui,
    title: &str,
    about: &str,
    control: impl FnOnce(&mut egui::Ui),
) {
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.set_width((ui.available_width() - 440.0).max(300.0));
            ui.label(text(title, 19.0, draw::BOLD, CREAM));
            ui.label(RichText::new(about).color(DIM));
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), control);
    });
    ui.add_space(6.0);
}

/// The frame of the launcher's pop-up windows.
pub fn popup_frame(ctx: &egui::Context) -> egui::Frame {
    egui::Frame::popup(&ctx.style()).inner_margin(egui::Margin::same(24))
}

/// A pop-up window with a title. `true` when Escape or a click outside asks to close it.
pub fn popup(
    ctx: &egui::Context,
    id: &str,
    title: &str,
    width: f32,
    add: impl FnOnce(&mut egui::Ui),
) -> bool {
    egui::Modal::new(egui::Id::new(id))
        .frame(popup_frame(ctx))
        .show(ctx, |ui| {
            ui.set_width(width);
            ui.label(text(title, 26.0, draw::BOLD, CREAM));
            ui.add_space(10.0);
            add(ui);
        })
        .should_close()
}

pub fn pill(label: &str, selected: bool) -> egui::Button<'static> {
    let family = if selected { draw::BOLD } else { draw::REGULAR };
    egui::Button::new(text(label, 17.0, family, CREAM))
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

/// The one action a pop-up window is there for.
pub fn primary(label: &str) -> egui::Button<'static> {
    egui::Button::new(text(label, 19.0, draw::BOLD, CREAM))
        .fill(OLIVE)
        .stroke(Stroke::new(1.5_f32, CREAM))
        .corner_radius(CornerRadius::same(8))
        .min_size(vec2(150.0, 38.0))
}

/// Pills for a right-to-left row (added in reverse so they read left to right).
pub fn choice<T: PartialEq + Copy>(ui: &mut egui::Ui, value: &mut T, options: &[(T, &str)]) {
    for (option, label) in options.iter().rev() {
        if ui.add(pill(label, *value == *option)).clicked() {
            *value = *option;
        }
    }
}

pub fn combo(
    ui: &mut egui::Ui,
    id: &str,
    width: f32,
    index: &mut usize,
    labels: &[String],
) -> bool {
    let before = *index;
    *index = (*index).min(labels.len().saturating_sub(1));
    egui::ComboBox::from_id_salt(id)
        .width(width)
        .selected_text(labels.get(*index).cloned().unwrap_or_default())
        .show_ui(ui, |ui| {
            for (i, label) in labels.iter().enumerate() {
                ui.selectable_value(index, i, label);
            }
        });
    *index != before
}

/// The outline a custom control shows while the keyboard is on it.
pub fn focus_ring(painter: &Painter, response: &egui::Response, rect: Rect, radius: f32) {
    if response.has_focus() {
        painter.rect_stroke(
            rect.expand(2.0),
            radius,
            Stroke::new(2.5_f32, CYAN),
            egui::StrokeKind::Outside,
        );
    }
}

/// An on/off switch drawn into `rect`.
pub fn switch(ui: &egui::Ui, rect: Rect, response: &egui::Response, on: bool) {
    let t = ui.ctx().animate_bool_responsive(response.id, on);
    let off = Color32::from_rgb(30, 44, 38);
    let painter = ui.painter();
    painter.rect(
        rect,
        CornerRadius::same(13),
        off.lerp_to_gamma(OLIVE, t),
        Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(215, 222, 210, 120)),
        egui::StrokeKind::Inside,
    );
    let x = egui::lerp(rect.left() + 13.0..=rect.right() - 13.0, t);
    let knob = if ui.is_enabled() { CREAM } else { DIM };
    painter.circle_filled(pos2(x, rect.center().y), 9.5, knob);
    focus_ring(painter, response, rect, 13.0);
}

pub const SWITCH: egui::Vec2 = vec2(52.0, 26.0);

pub fn toggle(ui: &mut egui::Ui, on: &mut bool) -> bool {
    let (rect, mut response) = ui.allocate_exact_size(SWITCH, Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    switch(ui, rect, &response, *on);
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .changed()
}

/// One line of painted text, cut with an ellipsis at `width`. `at` is its
/// left-centre. Returns the width drawn.
pub fn line(
    painter: &Painter,
    at: Pos2,
    value: &str,
    font: FontId,
    colour: Color32,
    width: f32,
) -> f32 {
    let mut job = egui::text::LayoutJob::simple_singleline(value.to_owned(), font, colour);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(0.0));
    let galley = painter.layout_job(job);
    let size = galley.size();
    painter.galley(pos2(at.x, at.y - size.y / 2.0), galley, colour);
    size.x
}

/// The dark panel a page is drawn on; returns the room inside it.
pub fn page_panel(ui: &egui::Ui, panel: Rect) -> Rect {
    draw::rounded_panel(
        ui.painter(),
        panel,
        16.0,
        Color32::from_rgba_unmultiplied(7, 18, 15, 238),
        Stroke::new(1.5_f32, EDGE),
    );
    panel.shrink2(vec2(30.0, 20.0))
}

#[cfg(test)]
mod tests {
    #[test]
    fn sizes_read_like_the_file_manager() {
        assert_eq!(super::bytes(71_790_863), "68 MB");
        assert_eq!(super::bytes(1_128_944_113), "1.05 GB");
    }
}
