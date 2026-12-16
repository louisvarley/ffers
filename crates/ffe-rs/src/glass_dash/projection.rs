//! The projection style for lists shown over the forward view.
//!
//! A [`Panel`] is the information alone: a title, a subtitle, rows and a
//! footer. [`draw`] puts it on the same sheet of light the station services
//! use ([`super::bulletin`]), and [`click`] resolves a logical point with the
//! very same layout. Every colour, size and measure lives in [`Style`], so the
//! look of every projected list changes here and not in the game.

use super::{
    console_top, design_point, projection_sheet, rgba, text_width, Align, Pen, Sink, ICE, VIS,
};
use crate::display::Rect;

/// Where a panel is projected.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Slot {
    /// The wide sheet over the left of the flight view.
    #[default]
    View,
}

impl Slot {
    /// The sheet's bounds in console-local design units.
    fn bounds(self, con: f32) -> Bounds {
        match self {
            Self::View => Bounds {
                left: 60.0,
                right: 760.0,
                top: 12.0 - con,
                bottom: VIS - 6.0,
            },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Bounds {
    left: f32,
    right: f32,
    top: f32,
    bottom: f32,
}

/// The mark at the left of a row.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Marker {
    #[default]
    Square,
    Dot,
    None,
}

/// What a row is, for its colour.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tone {
    #[default]
    Paper,
    Pale,
    Ice,
    Focus,
    Friendly,
    Hostile,
    Police,
}

impl Tone {
    fn colour(self, style: &Style) -> [f32; 3] {
        match self {
            Self::Paper => style.paper,
            Self::Pale => style.pale,
            Self::Ice => style.ice,
            Self::Focus => style.focus,
            Self::Friendly => style.friendly,
            Self::Hostile => style.hostile,
            Self::Police => style.police,
        }
    }
}

/// One row of a panel.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    pub marker: Marker,
    /// The main line.
    pub label: String,
    /// A smaller line under the label.
    pub detail: String,
    /// A right-aligned value (a range, a count).
    pub value: String,
    pub tone: Tone,
    pub selected: bool,
}

impl Row {
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            ..Self::default()
        }
    }
}

/// One projected panel.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Panel {
    pub slot: Slot,
    pub title: String,
    pub subtitle: String,
    pub rows: Vec<Row>,
    /// Shown instead of the rows when there are none.
    pub empty: String,
    /// The line under the list; empty leaves that space to the rows.
    pub footer: String,
}

/// The glass projection's palette and type sizes, in design units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Style {
    pub paper: [f32; 3],
    pub pale: [f32; 3],
    pub ice: [f32; 3],
    pub focus: [f32; 3],
    pub friendly: [f32; 3],
    pub hostile: [f32; 3],
    pub police: [f32; 3],
    pub title: f32,
    pub subtitle: f32,
    pub body: f32,
    pub detail: f32,
    pub value: f32,
    pub footer: f32,
    pub marker: f32,
}

impl Default for Style {
    /// The same palette as the services pages and the message hologram.
    fn default() -> Self {
        Self {
            paper: [223.0, 246.0, 255.0],
            pale: [198.0, 214.0, 230.0],
            ice: ICE,
            focus: [255.0, 207.0, 125.0],
            friendly: [88.0, 210.0, 122.0],
            hostile: [255.0, 106.0, 90.0],
            police: [126.0, 178.0, 255.0],
            title: 20.0,
            subtitle: 14.0,
            body: 16.0,
            detail: 12.0,
            value: 13.0,
            footer: 13.0,
            marker: 7.0,
        }
    }
}

/// The drawn layout, shared by [`draw`] and [`click`].
struct Layout {
    bounds: Bounds,
    list_top: f32,
    list_bottom: f32,
    step: f32,
}

impl Layout {
    fn new(con: f32, panel: &Panel) -> Self {
        let bounds = panel.slot.bounds(con);
        let list_top = bounds.top
            + if panel.subtitle.is_empty() {
                37.0
            } else {
                48.0
            };
        let list_bottom = if panel.footer.is_empty() {
            bounds.bottom - 6.0
        } else {
            bounds.bottom - 26.0
        };
        let step = if panel.rows.is_empty() {
            0.0
        } else {
            ((list_bottom - list_top) / panel.rows.len() as f32).clamp(14.0, 34.0)
        };
        Self {
            bounds,
            list_top,
            list_bottom,
            step,
        }
    }

    /// The top and bottom of row `index`.
    fn row(&self, index: usize) -> (f32, f32) {
        let top = self.list_top + index as f32 * self.step;
        (top, top + self.step - 2.0)
    }
}

/// Draw `panel` on its sheet. `pen`'s target must be the whole window layer.
pub(super) fn draw<S: Sink>(pen: &mut Pen<S>, panel: &Panel) {
    let style = Style::default();
    let layout = Layout::new(pen.con, panel);
    let Bounds {
        left,
        right,
        top,
        bottom,
    } = layout.bounds;
    if bottom <= top || right <= left {
        return;
    }
    projection_sheet(pen, left, right, top, bottom);
    if !panel.title.is_empty() {
        pen.text(
            left + 12.0,
            top + 15.0,
            &panel.title,
            style.title,
            style.ice,
            0.95,
            Align::Left,
        );
    }
    let rule = if panel.subtitle.is_empty() {
        top + 21.0
    } else {
        top + 24.0
    };
    pen.line((left + 10.0, rule), (right - 10.0, rule), 1.0, ICE, 0.38);
    if !panel.subtitle.is_empty() {
        pen.text(
            left + 12.0,
            top + 38.0,
            &panel.subtitle,
            style.subtitle,
            style.pale,
            0.9,
            Align::Left,
        );
    }
    if panel.rows.is_empty() && !panel.empty.is_empty() {
        pen.text(
            left + 24.0,
            layout.list_top + 24.0,
            &panel.empty,
            style.body,
            style.paper,
            0.9,
            Align::Left,
        );
    }
    for (index, row) in panel.rows.iter().enumerate() {
        let (start, end) = layout.row(index);
        if start >= layout.list_bottom {
            break;
        }
        draw_row(pen, &style, &layout, row, start, end);
    }
    if !panel.footer.is_empty() {
        pen.line(
            (left + 10.0, bottom - 22.0),
            (right - 10.0, bottom - 22.0),
            1.0,
            ICE,
            0.25,
        );
        pen.text(
            left + 12.0,
            bottom - 8.0,
            &panel.footer,
            style.footer,
            style.pale,
            0.9,
            Align::Left,
        );
    }
}

fn draw_row<S: Sink>(
    pen: &mut Pen<S>,
    style: &Style,
    layout: &Layout,
    row: &Row,
    start: f32,
    end: f32,
) {
    let height = end - start;
    if height <= 0.0 {
        return;
    }
    let (left, right) = (layout.bounds.left, layout.bounds.right);
    pen.rrect(left, start, right - 20.0 - left, height, 4.0, |_, _| {
        if row.selected {
            rgba([91.0, 63.0, 24.0], 0.69)
        } else {
            rgba([10.0, 52.0, 71.0], 0.42)
        }
    });
    let colour = row.tone.colour(style);
    let centre = (start + end) / 2.0;
    let marker = style.marker.min(height - 4.0).max(4.0);
    match row.marker {
        Marker::None => {}
        Marker::Dot => pen.disc(left + 12.0, centre, 1.7, colour, 0.95),
        Marker::Square => {
            let marker_top = centre - marker / 2.0;
            pen.rrect(left + 8.0, marker_top, marker, marker, 0.0, |_, _| {
                rgba(colour, 0.95)
            });
            if !row.selected {
                pen.rrect(
                    left + 9.5,
                    marker_top + 1.5,
                    marker - 3.0,
                    marker - 3.0,
                    0.0,
                    |_, _| rgba([10.0, 52.0, 71.0], 0.98),
                );
            }
        }
    }
    let size = (height - 6.0).clamp(10.0, 20.0);
    let text_left = left + 30.0;
    let mut value_left = right - 32.0;
    if !row.value.is_empty() {
        pen.text(
            right - 32.0,
            centre + style.value * 0.35,
            &row.value,
            style.value,
            style.pale,
            1.0,
            Align::Right,
        );
        value_left -= text_width(&row.value, style.value * pen.k) / pen.k + 8.0;
    }
    let room = (value_left - text_left).max(1.0);
    let label = fit_text(&row.label, size, room, pen.k);
    let baseline = if row.detail.is_empty() || height < 24.0 {
        centre + size * 0.35
    } else {
        centre - 1.0
    };
    pen.text(text_left, baseline, &label, size, colour, 1.0, Align::Left);
    if !row.detail.is_empty() && height >= 24.0 {
        let detail = fit_text(&row.detail, style.detail, room, pen.k);
        pen.text(
            text_left,
            end - 4.0,
            &detail,
            style.detail,
            style.pale,
            0.9,
            Align::Left,
        );
    }
}

/// `text` cut to `width` design units at `size` (an ellipsis marks the cut).
fn fit_text(text: &str, size: f32, width: f32, k: f32) -> String {
    let measure = |text: &str| text_width(text, size * k) / k;
    if measure(text) <= width {
        return text.to_owned();
    }
    let mut out: String = text.chars().collect();
    while !out.is_empty() && measure(&format!("{out}…")) > width {
        out.pop();
    }
    out.push('…');
    out
}

/// The row of `panel` under the logical point (`x`, `y`) in the picture `rect`.
pub fn click(rect: Rect, panel: &Panel, x: i32, y: i32) -> Option<usize> {
    if rect.width == 0 || rect.height == 0 || panel.rows.is_empty() {
        return None;
    }
    let layout = Layout::new(console_top(rect), panel);
    let (x, y) = design_point(rect, x, y);
    if !(layout.bounds.left..layout.bounds.right).contains(&x) {
        return None;
    }
    (0..panel.rows.len()).find(|index| {
        let (start, end) = layout.row(*index);
        start < layout.list_bottom && (start..end).contains(&y)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn panel(rows: usize) -> Panel {
        Panel {
            title: "Local Ships".into(),
            subtitle: "In range".into(),
            rows: (0..rows).map(|i| Row::new(format!("Ship {i}"))).collect(),
            footer: "Click a ship to target it".into(),
            ..Panel::default()
        }
    }

    /// The logical point at a design-space (x, y) on the 4:3 frame, the
    /// inverse of `design_point`.
    fn logical(rect: Rect, x: f32, y: f32) -> (i32, i32) {
        let k = rect.width as f32 / 1280.0;
        let con = console_top(rect);
        let lx = x * 320.0 / 1280.0 - 0.5;
        let ly = (y + con) * 200.0 / (rect.height as f32 / k) - 0.5;
        (lx as i32, ly as i32)
    }

    #[test]
    fn every_drawn_row_is_clickable_at_its_own_place() {
        let rect = Rect {
            x: 0,
            y: 0,
            width: 1280,
            height: 960,
        };
        let panel = panel(6);
        let layout = Layout::new(console_top(rect), &panel);
        for index in 0..panel.rows.len() {
            let (start, end) = layout.row(index);
            let (x, y) = logical(
                rect,
                (layout.bounds.left + layout.bounds.right) / 2.0,
                (start + end) / 2.0,
            );
            assert_eq!(click(rect, &panel, x, y), Some(index), "row {index}");
        }
        // Above the list and past its right edge nothing is picked.
        let (x, y) = logical(rect, 700.0, layout.list_top - 3.0);
        assert_eq!(click(rect, &panel, x, y), None);
        let (x, y) = logical(rect, layout.bounds.right + 2.0, layout.row(0).0 + 2.0);
        assert_eq!(click(rect, &panel, x, y), None);
    }

    #[test]
    fn an_empty_panel_has_no_rows_to_pick() {
        let rect = Rect {
            x: 0,
            y: 0,
            width: 1280,
            height: 960,
        };
        assert_eq!(click(rect, &panel(0), 200, 40), None);
    }

    #[test]
    fn long_labels_are_cut_to_their_room() {
        let text = "A very long ship name that cannot fit the row";
        let cut = fit_text(text, 16.0, 100.0, 1.0);
        assert!(cut.ends_with('…'));
        assert!(text_width(&cut, 16.0) <= 100.0 + 1.0);
        assert_eq!(fit_text("Short", 16.0, 100.0, 1.0), "Short");
    }
}
