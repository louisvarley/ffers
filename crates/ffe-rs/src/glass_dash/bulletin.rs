//! Station services projected into the forward view.

use super::{console_top, design_point, rgba, text_width, Align, Pen, Rect, Sink, ICE, PALE};
use crate::station::{wrap_words, DockView, Hot, Screen};
use std::sync::Arc;

pub const fn visible(screen: Screen) -> usize {
    match screen {
        Screen::Market | Screen::Upgrades | Screen::Repairs | Screen::Ships => 13,
        _ => 6,
    }
}
// The 120-pixel caller starts at logical x=1 and its glow extends 8 pixels.
const LEFT: f32 = 528.0;
const RIGHT: f32 = 1256.0;
const LIST: f32 = LEFT + 12.0;
const PAPER: [f32; 3] = [223.0, 246.0, 255.0];
const FOCUS: [f32; 3] = [255.0, 207.0, 125.0];
const BACK: (f32, f32) = (LIST, LIST + 85.0);
const EARLIER: (f32, f32) = (RIGHT - 245.0, RIGHT - 134.0);
const MORE: (f32, f32) = (RIGHT - 125.0, RIGHT - 20.0);
const PRIMARY: (f32, f32) = (RIGHT - 200.0, RIGHT - 118.0);
const SECONDARY: (f32, f32) = (RIGHT - 108.0, RIGHT - 30.0);
const MARKET_COLUMNS: [(f32, &str); 4] = [
    (815.0, "Price / t"),
    (878.0, "Stock"),
    (940.0, "Held"),
    (1034.0, "Avg / t"),
];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Board {
    pub view: DockView,
    pub port: String,
    pub transmission: String,
    /// The laser mounting picker replaces the price list.
    pub mounting: bool,
    pub preview: Option<Preview>,
    pub issue: Option<Issue>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Preview {
    pub wire: Option<Arc<crate::glass_wire::Wire>>,
    pub spin: u32,
    pub specifications: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Issue {
    pub text: String,
    pub earlier: bool,
    pub more: bool,
}

#[derive(Clone, Copy)]
struct Layout {
    top: f32,
    bottom: f32,
}

impl Layout {
    fn new(con: f32) -> Self {
        // The shell starts at y=68 near the middle. Leave clear space above
        // it even on wide viewports, where the dashboard consumes more height.
        let bottom = super::VIS - 6.0;
        let top = 12.0 - con;
        Self { top, bottom }
    }

    fn y(self, fraction: f32) -> f32 {
        self.top + fraction * (self.bottom - self.top)
    }

    fn row(self, board: &Board, index: usize) -> (f32, f32) {
        let first = if board.dialogue() { 0.37 } else { 0.165 };
        let step = (0.89 - first) / visible(board.view.screen) as f32;
        let start = first + index as f32 * step;
        (self.y(start), self.y(start + step - 0.003))
    }
}

pub fn click(rect: Rect, board: &Board, x: i32, y: i32) -> Option<Hot> {
    if rect.width == 0 || rect.height == 0 {
        return None;
    }
    let layout = Layout::new(console_top(rect));
    let (x, y) = design_point(rect, x, y);
    let view = &board.view;
    let (earlier, more) = board.page_controls();
    let inside = |(left, right)| (left..right).contains(&x);
    if (layout.y(0.90)..layout.y(0.99)).contains(&y) {
        return match x {
            _ if view.screen != Screen::Services && inside(BACK) => Some(Hot::Back),
            _ if earlier && inside(EARLIER) => Some(Hot::Up),
            _ if more && inside(MORE) => Some(Hot::More),
            _ => None,
        };
    }
    if board.issue.is_some() || !(LIST..RIGHT - 20.0).contains(&x) {
        return None;
    }
    view.rows
        .iter()
        .take(visible(view.screen))
        .enumerate()
        .find_map(|(i, entry)| {
            let (top, bottom) = layout.row(board, i);
            if !(top..bottom).contains(&y) {
                return None;
            }
            let row = view.scroll + i;
            let actions = board.actions(row, entry);
            if actions[0].is_some() {
                for (bounds, action) in [PRIMARY, SECONDARY].into_iter().zip(actions) {
                    if inside(bounds) {
                        return action.map(|(hot, _)| hot);
                    }
                }
            }
            Some(Hot::Row(row))
        })
}

impl Board {
    fn dialogue(&self) -> bool {
        matches!(
            self.view.screen,
            Screen::Reply | Screen::Briefing | Screen::Script | Screen::Police | Screen::Comms
        ) && !self.transmission.trim().is_empty()
    }

    fn page_controls(&self) -> (bool, bool) {
        self.issue.as_ref().map_or_else(
            || {
                (
                    self.view.scroll > 0,
                    self.view.scroll + self.view.rows.len().min(visible(self.view.screen))
                        < self.view.total,
                )
            },
            |issue| (issue.earlier, issue.more),
        )
    }

    fn actions(
        &self,
        row: usize,
        entry: &crate::station::DockRow,
    ) -> [Option<(Hot, &'static str)>; 2] {
        match self.view.screen {
            Screen::Market => [
                Some((Hot::Market { buy: true, row }, "Buy")),
                Some((Hot::Market { buy: false, row }, "Sell")),
            ],
            Screen::Upgrades if !self.mounting => [
                Some((Hot::Outfit { remove: false, row }, "Fit")),
                entry
                    .fitted
                    .then_some((Hot::Outfit { remove: true, row }, "Remove")),
            ],
            Screen::Ships => [
                Some((Hot::Ship { view: false, row }, "Buy")),
                self.preview
                    .is_none()
                    .then_some((Hot::Ship { view: true, row }, "View")),
            ],
            _ => [None, None],
        }
    }
}

pub(super) fn draw<S: Sink>(pen: &mut Pen<S>, board: &Board) {
    let layout = Layout::new(pen.con);
    let Layout { top, bottom } = layout;
    if bottom <= top {
        return;
    }
    let view = &board.view;
    let (title, list) = match view.screen {
        Screen::Bulletin => ("Bulletin Board", "Station adverts"),
        Screen::Military => ("Military Missions", "Available assignments"),
        Screen::Reply => ("Contact Advertiser", "Suggested responses"),
        Screen::Briefing if view.title == "Video Link" => ("Video Link", "Suggested responses"),
        Screen::Briefing => ("Mission Briefing", "Suggested responses"),
        Screen::Script => (view.title.as_str(), "Suggested responses"),
        Screen::Services => ("Station Services", "Choose a service"),
        Screen::Shipyard => ("Shipyard", "Choose a service"),
        Screen::Market => ("Stockmarket", "Commodity"),
        Screen::Upgrades if board.mounting => ("Select Mounting", "Available mounts"),
        Screen::Upgrades => ("Upgrades", "Equipment"),
        Screen::Repairs => ("Repairs and Servicing", "Workshop"),
        Screen::Ships if board.preview.is_some() => ("Ship Preview", "Hull specifications"),
        Screen::Ships => ("New and Reconditioned Ships", "Ship stock"),
        Screen::Police => ("Contact Local Police", "Suggested responses"),
        Screen::Journal if board.issue.is_some() => (view.title.as_str(), "Current issue"),
        Screen::Journal => ("Ship Library Archives", "Journals and flight records"),
        Screen::Comms => ("Communications", "Received messages"),
    };
    let title = if title.trim().is_empty() {
        "Station Contact"
    } else {
        title
    };

    super::projection_sheet(pen, LEFT, RIGHT, top, bottom);
    for y in [0.113, 0.895] {
        pen.line(
            (LIST, layout.y(y)),
            (RIGHT - 20.0, layout.y(y)),
            1.0,
            ICE,
            0.38,
        );
    }
    draw_paragraph(
        pen,
        LIST,
        layout.y(0.012),
        RIGHT - LIST - 24.0,
        layout.y(0.066) - layout.y(0.012),
        &format!("{} / {title}", board.port),
        23.0,
        PAPER,
    );

    if matches!(
        view.screen,
        Screen::Services
            | Screen::Market
            | Screen::Shipyard
            | Screen::Upgrades
            | Screen::Repairs
            | Screen::Ships
            | Screen::Bulletin
            | Screen::Military
    ) {
        let status = &view.status;
        let mut readouts = format!(
            "Credits {}     Cargo {} / {} t",
            crate::trade::credits(status.cash),
            status.cargo_used,
            status.cargo_capacity
        );
        if view.screen != Screen::Market {
            readouts.push_str(&format!(
                "     Cabins {} / {}",
                status.cabins_used, status.cabins_total
            ));
        }
        draw_paragraph(
            pen,
            LIST,
            layout.y(0.067),
            RIGHT - LIST - 24.0,
            layout.y(0.109) - layout.y(0.067),
            &readouts,
            15.0,
            PALE,
        );
    }
    if board.dialogue() {
        draw_paragraph(
            pen,
            LIST,
            layout.y(0.125),
            RIGHT - LIST - 24.0,
            layout.y(0.328) - layout.y(0.125),
            &board.transmission,
            19.0,
            PAPER,
        );
    }

    draw_text(
        pen,
        LIST,
        layout.y(if board.dialogue() { 0.354 } else { 0.15 }),
        list,
        15.0,
        ICE,
    );
    let visible = view.rows.len().min(visible(view.screen));
    if view.screen == Screen::Market && visible > 0 {
        for (x, label) in
            MARKET_COLUMNS
                .into_iter()
                .take(if view.rows.iter().any(|row| row.detail.is_some()) {
                    4
                } else {
                    3
                })
        {
            pen.text(x, layout.y(0.15), label, 15.0, ICE, 1.0, Align::Right);
        }
    }
    if let Some(issue) = &board.issue {
        draw_paragraph(
            pen,
            LIST,
            layout.y(0.15),
            RIGHT - LIST - 25.0,
            layout.y(0.82) - layout.y(0.15),
            &issue.text,
            19.0,
            PAPER,
        );
    } else if visible == 0 {
        let empty = match view.screen {
            Screen::Bulletin => "No adverts at this station.",
            Screen::Military => "No assignments available.",
            Screen::Market => "No commodities available.",
            Screen::Upgrades => "No equipment available.",
            Screen::Repairs => "No servicing available.",
            Screen::Ships => "No ships available.",
            Screen::Comms => "No messages received.",
            Screen::Journal => "No journals or flight records available.",
            _ => "No responses available.",
        };
        draw_text(pen, LIST, layout.y(0.26), empty, 20.0, PAPER);
    }
    for (i, row) in view.rows.iter().take(visible).enumerate() {
        let (start, end) = layout.row(board, i);
        let row_text_size = (end - start - 2.0).clamp(9.0, 16.0);
        let selected = view.scroll + i == view.selected;
        let accent = if selected { FOCUS } else { ICE };
        pen.rrect(
            LIST,
            start,
            RIGHT - 20.0 - LIST,
            end - start,
            4.0,
            |_, _| {
                if selected {
                    rgba([91.0, 63.0, 24.0], 0.69)
                } else {
                    rgba([10.0, 52.0, 71.0], 0.42)
                }
            },
        );
        let square = (end - start - 4.0).clamp(6.0, 12.0);
        let square_top = (start + end - square) / 2.0;
        pen.rrect(LIST + 8.0, square_top, square, square, 0.0, |_, _| {
            rgba(accent, 0.95)
        });
        if !selected {
            pen.rrect(
                LIST + 9.5,
                square_top + 1.5,
                square - 3.0,
                square - 3.0,
                0.0,
                |_, _| rgba([10.0, 52.0, 71.0], 0.98),
            );
        }
        let actions = board.actions(view.scroll + i, row);
        let name_left = LIST + 30.0;
        let width = if actions[0].is_some() {
            PRIMARY.0 - name_left - 12.0
        } else {
            RIGHT - name_left - 32.0
        };
        let market = view.screen == Screen::Market;
        let table = self::visible(view.screen) == 13;
        let detail = if market {
            String::new()
        } else {
            row_summary(view.screen, row)
        };
        let body_height = end - start - 6.0;
        let name_height = if detail.is_empty() || table {
            body_height
        } else {
            body_height * 0.56
        };
        draw_paragraph(
            pen,
            name_left,
            start + 3.0,
            if market {
                MARKET_COLUMNS[0].0 - name_left - 68.0
            } else if table && !detail.is_empty() {
                width * 0.53
            } else {
                width
            },
            name_height,
            &row.main,
            if table { row_text_size } else { 21.0 },
            if selected { FOCUS } else { PAPER },
        );
        if market {
            let values = row
                .columns
                .iter()
                .map(|(_, value, _)| value.as_str())
                .chain(
                    row.detail
                        .as_deref()
                        .map(|detail| detail.strip_prefix("Avg ").unwrap_or(detail)),
                );
            for ((x, _), value) in MARKET_COLUMNS.into_iter().zip(values) {
                pen.text(
                    x,
                    (start + end) / 2.0 + row_text_size * 0.35,
                    value,
                    row_text_size,
                    PALE,
                    1.0,
                    Align::Right,
                );
            }
        }
        if !detail.is_empty() {
            draw_paragraph(
                pen,
                if table {
                    name_left + width * 0.55
                } else {
                    name_left
                },
                if table {
                    start + 3.0
                } else {
                    start + 3.0 + name_height
                },
                if table { width * 0.45 } else { width },
                if table {
                    body_height
                } else {
                    body_height - name_height
                },
                &detail,
                15.0,
                PALE,
            );
        }
        for ((left, right), action) in [PRIMARY, SECONDARY].into_iter().zip(actions) {
            if let Some((_, label)) = action {
                draw_control(pen, (left, right), (start + 2.0, end - 2.0), label);
            }
        }
    }
    if let Some(preview) = &board.preview {
        let mut spec_left = LIST + 10.0;
        if let Some(wire) = &preview.wire {
            spec_left += 185.0;
            let (sin, cos) = (preview.spin as f32 / 65_536.0 * 0.8).sin_cos();
            let radius = ((layout.y(0.84) - layout.y(0.36)) / 2.0).min(78.0);
            super::draw_wire(pen, wire, ICE, 1.0, |[x, y, z]| {
                let depth = z * cos - x * sin;
                (
                    LIST + 90.0 + radius * (x * cos + z * sin),
                    layout.y(0.60) + radius * (0.32 * depth - 0.94 * y),
                    0.5 + depth * 0.5,
                )
            });
        }
        draw_paragraph(
            pen,
            spec_left,
            layout.y(0.30),
            RIGHT - spec_left - 28.0,
            layout.y(0.88) - layout.y(0.30),
            &preview.specifications,
            17.0,
            PAPER,
        );
    }

    let footer = layout.y(0.953);
    if view.screen != Screen::Services {
        draw_button(pen, layout, BACK, "< Back");
    }
    if visible > 0 && view.screen != Screen::Services {
        let range = format!(
            "{}–{} of {}",
            view.scroll + 1,
            view.scroll + visible,
            view.total
        );
        draw_text(pen, BACK.1 + 13.0, footer, &range, 14.0, PALE);
    }
    if !board.dialogue() && !board.transmission.trim().is_empty() {
        let left = if view.screen == Screen::Services {
            LIST
        } else {
            BACK.1 + 98.0
        };
        draw_paragraph(
            pen,
            left,
            layout.y(0.90),
            EARLIER.0 - left - 8.0,
            layout.y(0.99) - layout.y(0.90),
            &board.transmission,
            15.0,
            PAPER,
        );
    }
    let (earlier, more) = board.page_controls();
    if earlier {
        draw_button(pen, layout, EARLIER, "< Earlier");
    }
    if more {
        draw_button(pen, layout, MORE, "More >");
    }
}

fn row_summary(screen: Screen, row: &crate::station::DockRow) -> String {
    use crate::station::*;
    row.columns
        .iter()
        .map(|(column, text, _)| {
            let label = match (screen, *column) {
                (Screen::Market, MARKET_PRICE_X) => "Price",
                (Screen::Market, MARKET_STOCK_X) => "Stock",
                (Screen::Market, MARKET_CARGO_X) => "Held",
                (Screen::Upgrades, UPGRADE_PRICE_X) => "Fit",
                (Screen::Upgrades, UPGRADE_REMOVAL_X) => "Remove",
                (Screen::Upgrades, UPGRADE_MASS_X) => "Mass",
                (Screen::Ships, SHIP_COST_X) | (Screen::Repairs, REPAIR_COST_X) => "Cost",
                (Screen::Ships, SHIP_EXCHANGE_X) => "Exchange",
                (Screen::Ships, SHIP_CAPACITY_X) => "Cargo",
                _ => "",
            };
            if label.is_empty() {
                text.clone()
            } else {
                format!("{label} {text}")
            }
        })
        .chain(
            row.detail
                .iter()
                .map(|detail| detail.trim_matches(['(', ')']).to_owned()),
        )
        .collect::<Vec<_>>()
        .join("  ·  ")
}

fn draw_button<S: Sink>(pen: &mut Pen<S>, layout: Layout, (left, right): (f32, f32), text: &str) {
    draw_control(pen, (left, right), (layout.y(0.90), layout.y(0.99)), text);
}

fn draw_control<S: Sink>(
    pen: &mut Pen<S>,
    (left, right): (f32, f32),
    (top, bottom): (f32, f32),
    text: &str,
) {
    pen.rrect(left, top, right - left, bottom - top, 4.0, |_, _| {
        rgba([19.0, 72.0, 93.0], 0.72)
    });
    let size = ((bottom - top) * 0.85).clamp(9.0, 17.0);
    pen.text(
        (left + right) / 2.0,
        (top + bottom) / 2.0 + size * 0.35,
        text,
        size,
        ICE,
        1.0,
        Align::Centre,
    );
}

fn draw_text<S: Sink>(pen: &mut Pen<S>, x: f32, y: f32, text: &str, size: f32, ink: [f32; 3]) {
    pen.text(x, y, text, size, ink, 1.0, Align::Left);
}

#[allow(clippy::too_many_arguments)]
fn draw_paragraph<S: Sink>(
    pen: &mut Pen<S>,
    x: f32,
    top: f32,
    width: f32,
    height: f32,
    text: &str,
    mut size: f32,
    ink: [f32; 3],
) {
    let lines = loop {
        let measure = |s: &str| (text_width(s, size * pen.k) / pen.k).ceil() as usize;
        let lines: Vec<_> = text
            .lines()
            .flat_map(|line| {
                if line.trim().is_empty() {
                    vec![String::new()]
                } else {
                    wrap_words(line, width as i32, measure)
                }
            })
            .collect();
        if size * 1.16 * lines.len() as f32 <= height
            && lines.iter().all(|line| measure(line) <= width as usize)
        {
            break lines;
        }
        size *= 0.87;
        if size < 1.0 {
            return;
        }
    };
    let lead = size * 1.16;
    let first = top + (height - lead * lines.len() as f32) / 2.0 + size;
    for (i, line) in lines.iter().enumerate() {
        draw_text(pen, x, first + i as f32 * lead, line, size, ink);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glass_dash::{Frame, DESIGN_W, VIS};
    use crate::station::DockRow;

    #[test]
    fn bulletin_rows_and_controls_share_the_projection_bounds() {
        for height in [960, 800, 720, 549] {
            let rect = Rect {
                width: 1280,
                height,
                ..Rect::default()
            };
            let con = console_top(rect);
            let layout = Layout::new(con);
            let logical = |x: f32, y: f32| {
                (
                    (x * 320.0 / DESIGN_W) as i32,
                    ((y + con) * 200.0 / height as f32) as i32,
                )
            };
            let mut board = Board {
                view: DockView {
                    screen: Screen::Reply,
                    scroll: 3,
                    total: 12,
                    rows: vec![DockRow::default(); visible(Screen::Reply)],
                    ..Default::default()
                },
                ..Default::default()
            };
            let (start, end) = layout.row(&board, 1);
            let (x, y) = logical(RIGHT - 40.0, (start + end) / 2.0);
            assert_eq!(click(rect, &board, x, y), Some(Hot::Row(4)));
            let mut short = board.clone();
            short.view.rows.truncate(1);
            assert_eq!(click(rect, &short, x, y), None);
            let footer = layout.y(0.92);
            for ((left, right), action) in
                [(BACK, Hot::Back), (EARLIER, Hot::Up), (MORE, Hot::More)]
            {
                let (x, y) = logical((left + right) / 2.0, footer);
                assert_eq!(click(rect, &board, x, y), Some(action));
                if action != Hot::Back {
                    let mut first = board.clone();
                    first.view.scroll = 0;
                    first.view.total = visible(Screen::Reply);
                    assert_eq!(click(rect, &first, x, y), None);
                }
            }
            let (x, y) = logical(RIGHT - 40.0, VIS + 5.0);
            assert_eq!(click(rect, &board, x, y), None);

            board.view.screen = Screen::Market;
            board.view.total = 29;
            board
                .view
                .rows
                .resize(visible(Screen::Market), DockRow::default());
            let (market_top, market_bottom) = layout.row(&board, 12);
            for ((left, right), buy) in [(PRIMARY, true), (SECONDARY, false)] {
                let (x, y) = logical((left + right) / 2.0, (market_top + market_bottom) / 2.0);
                assert_eq!(
                    click(rect, &board, x, y),
                    Some(Hot::Market { buy, row: 15 })
                );
            }
            board.view.screen = Screen::Services;
            board.view.scroll = 0;
            board.view.total = crate::station::MODERN_SERVICES.len();
            for (index, page) in [(4, Screen::Comms), (5, Screen::Journal)] {
                let (top, bottom) = layout.row(&board, index);
                let (x, y) = logical(LIST + 150.0, (top + bottom) / 2.0);
                assert_eq!(click(rect, &board, x, y), Some(Hot::Row(index)));
                assert_eq!(
                    crate::station::MODERN_SERVICES[index].action,
                    crate::station::Action::Open(page)
                );
            }
            board.view.screen = Screen::Upgrades;
            board.view.scroll = 3;
            let (start, end) = layout.row(&board, 1);
            let (x, y) = logical((SECONDARY.0 + SECONDARY.1) / 2.0, (start + end) / 2.0);
            assert_eq!(click(rect, &board, x, y), None);
            board.view.rows[1].fitted = true;
            assert_eq!(
                click(rect, &board, x, y),
                Some(Hot::Outfit {
                    remove: true,
                    row: 4
                })
            );

            let mut pixels = vec![0u32; rect.width * height];
            let mut frame = Frame {
                target: &mut pixels,
                width: rect.width,
                rect,
                layer: false,
            };
            let mut pen = Pen {
                sink: &mut frame,
                k: 1.0,
                con,
                oy: 0.0,
            };
            draw(
                &mut pen,
                &Board {
                    view: DockView {
                        screen: Screen::Reply,
                        rows: vec![
                            DockRow {
                                main: "I can carry your cargo. How much room will it take?".into(),
                                ..DockRow::default()
                            };
                            visible(Screen::Reply)
                        ],
                        total: visible(Screen::Reply) + 1,
                        ..DockView::default()
                    },
                    port: "London Spaceport".into(),
                    transmission: "I need urgent delivery to the next system.".repeat(8),
                    ..Default::default()
                },
            );
            let safe_row = (con + VIS - 4.0) as usize;
            assert!(pixels[..safe_row * rect.width].iter().any(|&p| p != 0));
            assert!(pixels[safe_row * rect.width..].iter().all(|&p| p == 0));
            assert!(pixels
                .chunks_exact(rect.width)
                .all(|row| row[..516].iter().all(|&p| p == 0)));
        }
    }
}
