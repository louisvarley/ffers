//! The Modern engine's Escape menu: the original preference pages at native
//! resolution.
//!
//! The classic 320x158 page stays in [`crate::screen::Screen::draw_prefs`] for
//! Classic graphics. Here the same page model - [`crate::prefs::Prefs`]'s rows,
//! texts, commander line and hot areas - is drawn on the Modern presenter at
//! the window's resolution, keeping the original's geometry, two columns, red
//! and grey square icons, green commander line and red headings. What changes
//! is only the finish: crisp anti-aliased type, a deep field behind the page,
//! soft icon glow, hover and keyboard feedback, and the console strip where the
//! cockpit used to sit. No launcher-style cards or navigation rail.
//!
//! Drawing and picking share the layout: [`Menu::item_rects`] is used by both
//! [`draw`] and [`Menu::click`], in the original's 320x200 logical units, so a
//! hit box can never drift from what is on screen and the same coordinates the
//! classic page uses keep working.

use super::{ellipse_sdf, mix, rgba, text_width, Align, Frame, Pen, Rect, Sink};
use crate::prefs::{self, Action, Mark, Prefs};

/// Design width of the menu.
const W: f32 = 1280.0;
/// The original logical frame the page coordinates are in.
const PAGE_W: f32 = 320.0;
const PAGE_H: f32 = 200.0;
/// Where the original's upper view ends and its console begins.
const CONSOLE_Y: f32 = 158.0;

/// Type sizes in design units (the 1280-wide canvas).
const ROW_TEXT: f32 = 27.0;
const HEAD_TEXT: f32 = 25.0;
const MUSIC_TEXT: f32 = 19.0;
const NOTE_TEXT: f32 = 16.0;
const HINT_TEXT: f32 = 14.0;

const WHITE: [f32; 3] = [222.0, 226.0, 230.0];
const RED: [f32; 3] = [236.0, 72.0, 56.0];
const GREEN: [f32; 3] = [116.0, 220.0, 140.0];
const YELLOW: [f32; 3] = [255.0, 206.0, 96.0];
const GREY: [f32; 3] = [120.0, 126.0, 134.0];
const ICE: [f32; 3] = [127.0, 212.0, 255.0];
const AMBER: [f32; 3] = [255.0, 184.0, 92.0];

/// One preference row, ready to draw at its original position.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    /// Its index in [`Prefs::rows`], which is also [`Prefs::selected`]'s unit.
    pub index: usize,
    /// The original hot area's top-left (the icon, not the label).
    pub x: i32,
    pub y: i32,
    pub label: String,
    pub action: Action,
    pub mark: Mark,
    pub applied: bool,
    /// The original label colour: 15 white, 16 red, 17 green, 18 yellow.
    pub colour: u8,
}

/// One song of the original music pool.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Song {
    pub name: String,
    pub on: bool,
}

/// A snapshot of the Escape pages, drawn by the Modern engine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Menu {
    pub page: usize,
    pub selected: usize,
    pub keyboard: bool,
    pub naming: Option<String>,
    pub items: Vec<Item>,
    pub songs: Vec<Song>,
    /// The original page's headings, music list and footnotes.
    pub texts: Vec<prefs::Text>,
    /// The commander line, or the name being typed, with its colour.
    pub commander: Option<(i32, i32, String, u8)>,
    /// What the mouse is over, set from the presenter's pointer each frame.
    pub hover: Option<Hit>,
}

/// What a click lands on. Row hits carry the original action so the caller can
/// go straight through [`Prefs::apply`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Row {
        index: usize,
        action: Action,
    },
    Song(usize),
    /// The commander name box: the classic page's F213 entry.
    Rename,
}

impl Menu {
    pub fn of(prefs: &Prefs) -> Self {
        let items = prefs
            .rows()
            .into_iter()
            .enumerate()
            .map(|(index, row)| Item {
                index,
                x: row.x,
                y: row.y,
                label: row.label.to_owned(),
                action: row.action,
                mark: row.mark,
                applied: row.applied,
                colour: row.colour,
            })
            .collect();
        let songs = prefs::MUSIC
            .iter()
            .copied()
            .zip(prefs.songs)
            .map(|(name, on)| Song {
                name: name.to_owned(),
                on,
            })
            .collect();
        Self {
            page: prefs.page,
            selected: prefs.selected,
            keyboard: prefs.keyboard,
            naming: prefs.naming.clone(),
            items,
            songs,
            texts: prefs.texts(),
            commander: prefs.commander_line(),
            hover: None,
        }
    }

    /// The commander name box, while the main page can start a rename
    /// (`DATA_004898`: 72,7-150,16).
    fn rename_rect(&self) -> Option<[f32; 4]> {
        (self.page == prefs::MAIN && self.naming.is_none()).then_some([66.0, 4.0, 156.0, 20.0])
    }

    /// Every row/song hit box, in the original's logical 320x200 units, shared
    /// by drawing and picking.
    fn item_rects(&self) -> Vec<(Hit, [f32; 4])> {
        let mut out: Vec<(Hit, [f32; 4])> = self
            .items
            .iter()
            .map(|item| {
                (
                    Hit::Row {
                        index: item.index,
                        action: item.action,
                    },
                    self.row_rect(item),
                )
            })
            .collect();
        if self.page == prefs::SOUND {
            for index in 0..self.songs.len() {
                let top = 9.0 * index as f32;
                out.push((
                    Hit::Song(index),
                    [144.0, (top - 1.0).max(0.0), 312.0, top + 8.0],
                ));
            }
        }
        out
    }

    /// The click box of a row: the 8x8 icon and its label, up to the next
    /// column (or the music pool on the sound page).
    fn row_rect(&self, item: &Item) -> [f32; 4] {
        let label = text_width(&item.label, 8.0);
        let mut next = self
            .items
            .iter()
            .map(|other| other.x)
            .filter(|&x| x > item.x + 8)
            .min()
            .unwrap_or(312);
        if self.page == prefs::SOUND && item.x < 144 {
            next = next.min(144);
        }
        let end = (item.x as f32 + 16.0 + label + 4.0).min((next - 2) as f32);
        [
            item.x as f32 - 1.0,
            item.y as f32 - 1.0,
            end,
            item.y as f32 + 9.0,
        ]
    }

    /// What a click at logical (`x`, `y`) lands on: the name box first, then
    /// the rows, as `FUNC_001440` scans the original hot-area lists.
    pub fn click(&self, x: i32, y: i32) -> Option<Hit> {
        let (px, py) = (x as f32, y as f32);
        if self.rename_rect().is_some_and(|rect| inside(rect, px, py)) {
            return Some(Hit::Rename);
        }
        self.item_rects()
            .into_iter()
            .find(|(_, rect)| inside(*rect, px, py))
            .map(|(hit, _)| hit)
    }
}

fn inside(rect: [f32; 4], x: f32, y: f32) -> bool {
    (rect[0]..=rect[2]).contains(&x) && (rect[1]..=rect[3]).contains(&y)
}

fn colour(code: u8) -> [f32; 3] {
    match code {
        16 => RED,
        17 => GREEN,
        18 => YELLOW,
        _ => WHITE,
    }
}

fn page_title(page: usize) -> &'static str {
    match page {
        prefs::MAIN => "Main Menu",
        prefs::GRAPHIC => "Graphic Detail",
        prefs::SOUND => "Sound Effects",
        prefs::OTHERS => "Other Options",
        prefs::MAPS => "Map Options",
        prefs::PORT => "Advanced Options",
        prefs::DISPLAY => "Display Options",
        prefs::DOCKING => "Docking Options",
        _ => "Preferences",
    }
}

// ---------------------------------------------------------------------------------------------
// Drawing.

/// Draw the Modern Escape menu over `rect` (`target` is the whole window buffer).
pub fn draw(target: &mut [u32], width: usize, rect: Rect, menu: &Menu, layer: bool) {
    if width == 0 || rect.width == 0 || rect.height == 0 {
        return;
    }
    backdrop(target, width, rect, layer);
    let mut frame = Frame {
        target,
        width,
        rect,
        layer,
    };
    let mut pen = Pen {
        sink: &mut frame,
        k: rect.width as f32 / W,
        con: 0.0,
        oy: 0.0,
    };
    sky(&mut pen);
    console_strip(&mut pen, menu);
    texts(&mut pen, menu);
    rows(&mut pen, menu);
    songs(&mut pen, menu);
    commander(&mut pen, menu);
}

/// The frame as a deep blue-black field, written a row at a time.
fn backdrop(target: &mut [u32], width: usize, rect: Rect, layer: bool) {
    let alpha = if layer { 0xff00_0000 } else { 0 };
    for y in 0..rect.height {
        let v = y as f32 / rect.height.max(1) as f32;
        let base = mix([4.0, 6.0, 11.0], [8.0, 12.0, 20.0], (v * 1.6).min(1.0));
        let warm = ((v - 0.82) / 0.18).clamp(0.0, 1.0);
        let colour = mix(base, [17.0, 12.0, 8.0], warm * 0.5);
        let [r, g, b] = colour.map(|c| c.clamp(0.0, 255.0) as u32);
        target[(rect.y + y) * width + rect.x..][..rect.width]
            .fill((r << 16) | (g << 8) | b | alpha);
    }
}

fn height<S: Sink>(pen: &Pen<S>) -> f32 {
    pen.sink.size().1 as f32 / pen.k
}

/// A logical page coordinate on the design canvas.
fn lx(x: f32) -> f32 {
    x / PAGE_W * W
}

fn ly(y: f32, height: f32) -> f32 {
    y / PAGE_H * height
}

/// A stable pseudo-random value in 0..1 for star `i`.
fn noise(i: u32) -> f32 {
    let mut x = i.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
    x = ((x >> ((x >> 28) + 4)) ^ x).wrapping_mul(277_803_737);
    ((x >> 22) ^ x) as f32 / u32::MAX as f32
}

/// Stars, two soft nebulae and faint scan lines: the modern finish on the
/// original's plain dark screen.
fn sky<S: Sink>(pen: &mut Pen<S>) {
    let h = height(pen);
    for (cx, cy, rx, ry, tint) in [
        (0.80, 0.28, 0.34, 0.30, [44.0, 76.0, 128.0]),
        (0.18, 0.80, 0.30, 0.26, [96.0, 52.0, 26.0]),
    ] {
        let (cx, cy, rx, ry) = (cx * W, cy * h, rx * W, ry * h);
        let sdf = ellipse_sdf(cx, cy, rx, ry);
        pen.shape(
            [cx - rx, cy - ry, cx + rx, cy + ry],
            sdf,
            move |x, y| {
                let d = (((x - cx) / rx).powi(2) + ((y - cy) / ry).powi(2)).sqrt();
                rgba(tint, (1.0 - d).clamp(0.0, 1.0) * 0.09)
            },
            None,
        );
    }
    for i in 0..150u32 {
        let brightness = noise(i * 3 + 2);
        if brightness < 0.45 {
            continue;
        }
        let x = noise(i * 3) * W;
        let y = noise(i * 3 + 1) * h;
        let tint = mix(
            [170.0, 196.0, 224.0],
            [255.0, 206.0, 150.0],
            noise(i * 3 + 1),
        );
        pen.disc(
            x,
            y,
            0.35 + brightness * 0.9,
            tint,
            0.05 + brightness * 0.16,
        );
    }
    let mut row = 0.0;
    while row < h {
        pen.line((0.0, row), (W, row), 1.0, [0.0, 0.0, 0.0], 0.05);
        row += 6.0;
    }
}

/// The strip where the original console sat: page name, controls and status.
fn console_strip<S: Sink>(pen: &mut Pen<S>, menu: &Menu) {
    let h = height(pen);
    let top = ly(CONSOLE_Y, h);
    pen.rrect(0.0, top, W, h - top, 0.0, |_, y| {
        let t = ((y - top) / (h - top).max(1.0)).clamp(0.0, 1.0);
        rgba(mix([6.0, 9.0, 14.0], [13.0, 13.0, 15.0], t), 0.94)
    });
    pen.line((0.0, top), (W, top), 1.2, [96.0, 116.0, 138.0], 0.35);
    pen.line((0.0, top + 1.5), (W, top + 1.5), 0.8, [0.0, 0.0, 0.0], 0.4);
    let baseline = top + 22.0;
    pen.text(lx(10.0), baseline, "ESC", 12.0, AMBER, 0.9, Align::Left);
    pen.text(
        lx(34.0),
        baseline,
        "preferences",
        HINT_TEXT,
        GREY,
        0.9,
        Align::Left,
    );
    pen.text(
        W / 2.0,
        baseline,
        "Arrows move  ·  Enter selects  ·  Backspace goes back  ·  Esc returns",
        HINT_TEXT,
        GREY,
        0.75,
        Align::Centre,
    );
    pen.text(
        W - lx(10.0),
        baseline,
        page_title(menu.page),
        HINT_TEXT,
        ICE,
        0.65,
        Align::Right,
    );
    if menu.naming.is_some() {
        pen.text(
            W / 2.0,
            top + 42.0,
            "Type the commander's name  ·  Enter accepts  ·  Esc cancels  ·  seven letters",
            HINT_TEXT,
            YELLOW,
            0.9,
            Align::Centre,
        );
    }
}

/// Text with a one-unit dark drop shadow, as the original draws it.
#[allow(clippy::too_many_arguments)]
fn ink<S: Sink>(
    pen: &mut Pen<S>,
    x: f32,
    y: f32,
    content: &str,
    size: f32,
    rgb: [f32; 3],
    alpha: f32,
) {
    let h = height(pen);
    let (px, py) = (lx(x), ly(y, h) + size * 0.78);
    pen.text(
        px + 1.0,
        py + 1.0,
        content,
        size,
        [0.0, 0.0, 0.0],
        alpha * 0.8,
        Align::Left,
    );
    pen.text(px, py, content, size, rgb, alpha, Align::Left);
}

/// The page's own texts: headings, the music list and footnotes.
fn texts<S: Sink>(pen: &mut Pen<S>, menu: &Menu) {
    for text in &menu.texts {
        let music = prefs::MUSIC.contains(&text.text);
        let size = if music {
            MUSIC_TEXT
        } else if text.y >= 140 {
            NOTE_TEXT
        } else {
            HEAD_TEXT
        };
        let alpha = if text.colour == 8 { 0.45 } else { 0.92 };
        ink(
            pen,
            text.x as f32,
            text.y as f32,
            text.text,
            size,
            colour(text.colour),
            alpha,
        );
    }
}

fn rows<S: Sink>(pen: &mut Pen<S>, menu: &Menu) {
    for item in &menu.items {
        let selected = menu.selected == item.index;
        let hovered = matches!(menu.hover, Some(Hit::Row { index, .. }) if index == item.index);
        let on = match item.mark {
            Mark::Action => true,
            Mark::Radio(on) | Mark::Toggle(on) => on,
        };
        let alpha = if item.applied { 1.0 } else { 0.42 };
        let base = colour(item.colour);
        let tint = if hovered {
            mix(base, [255.0, 255.0, 255.0], 0.30)
        } else if selected {
            mix(base, AMBER, 0.25)
        } else {
            base
        };
        icon(pen, item.x as f32, item.y as f32, on, alpha);
        ink(
            pen,
            item.x as f32 + 16.0,
            item.y as f32,
            &item.label,
            ROW_TEXT,
            tint,
            alpha,
        );
        if selected && menu.keyboard {
            let h = height(pen);
            pen.disc(
                lx(item.x as f32 - 8.0),
                ly(item.y as f32 + 5.0, h),
                4.0,
                AMBER,
                0.95,
            );
        }
    }
}

/// The original's 0x2c/0x2d square: a lit red chip when on, a grey one when off.
fn icon<S: Sink>(pen: &mut Pen<S>, x: f32, y: f32, on: bool, alpha: f32) {
    let h = height(pen);
    let (left, top) = (lx(x), ly(y, h));
    let size = 22.0;
    if on {
        pen.rrect(
            left - 2.0,
            top - 2.0,
            size + 4.0,
            size + 4.0,
            4.0,
            |_, _| rgba(RED, 0.16 * alpha),
        );
    }
    pen.rrect(left, top, size, size, 2.0, |_, _| {
        rgba(if on { RED } else { GREY }, alpha)
    });
    pen.rrect(
        left + 3.0,
        top + 3.0,
        size - 6.0,
        size - 6.0,
        1.0,
        |_, _| {
            rgba(
                if on {
                    [92.0, 20.0, 16.0]
                } else {
                    [26.0, 30.0, 34.0]
                },
                alpha,
            )
        },
    );
    let glint = if on {
        [255.0, 170.0, 150.0]
    } else {
        [150.0, 158.0, 166.0]
    };
    pen.line(
        (left + 4.0, top + 4.0),
        (left + size - 4.0, top + 4.0),
        1.0,
        glint,
        alpha * 0.55,
    );
}

/// The music pool's small square and hover strip.
fn songs<S: Sink>(pen: &mut Pen<S>, menu: &Menu) {
    if menu.page != prefs::SOUND {
        return;
    }
    let h = height(pen);
    for (index, song) in menu.songs.iter().enumerate() {
        let top = 9.0 * index as f32;
        if menu.hover == Some(Hit::Song(index)) {
            pen.rrect(
                lx(144.0),
                ly(top - 1.0, h),
                lx(312.0) - lx(144.0),
                ly(9.0, h),
                2.0,
                |_, _| rgba([20.0, 44.0, 60.0], 0.55),
            );
        }
        let side = 7.0;
        pen.rrect(lx(150.0), ly(top + 1.0, h), side, side, 1.0, |_, _| {
            if song.on {
                rgba(RED, 0.95)
            } else {
                rgba(GREY, 0.55)
            }
        });
    }
}

fn commander<S: Sink>(pen: &mut Pen<S>, menu: &Menu) {
    let Some((x, y, line, colour)) = &menu.commander else {
        return;
    };
    ink(
        pen,
        *x as f32,
        *y as f32,
        line,
        ROW_TEXT,
        self::colour(*colour),
        1.0,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::display::Rect;
    use crate::prefs::{Prefs, MAIN, SOUND};

    fn pages() -> Vec<Menu> {
        let mut prefs = Prefs {
            open: true,
            ..Prefs::default()
        };
        (0..crate::prefs::PAGES)
            .map(|page| {
                prefs.page = page;
                prefs.selected = 1;
                prefs.keyboard = true;
                Menu::of(&prefs)
            })
            .collect()
    }

    fn centre(rect: [f32; 4]) -> (i32, i32) {
        (
            ((rect[0] + rect[2]) / 2.0) as i32,
            ((rect[1] + rect[3]) / 2.0) as i32,
        )
    }

    #[test]
    fn every_drawn_row_is_picked_where_it_is_drawn() {
        for menu in pages() {
            for (hit, rect) in menu.item_rects() {
                let (x, y) = centre(rect);
                assert_eq!(menu.click(x, y), Some(hit), "page {}", menu.page);
            }
        }
    }

    #[test]
    fn the_commander_name_box_renames_on_the_main_page() {
        let menu = pages()[0].clone();
        let (x, y) = centre(menu.rename_rect().unwrap());
        assert_eq!(menu.click(x, y), Some(Hit::Rename));
        let other = &pages()[1];
        assert!(other.rename_rect().is_none());
        // While typing, the box is the entry's, not a rename target.
        let prefs = Prefs {
            naming: Some("Ro".to_owned()),
            ..Prefs::default()
        };
        assert!(Menu::of(&prefs).rename_rect().is_none());
    }

    #[test]
    fn the_original_main_rows_survive_in_order() {
        let menu = pages()[0].clone();
        let labels: Vec<_> = menu.items.iter().map(|item| item.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "Graphic Detail",
                "Sound Effects",
                "Others",
                "Maps",
                "Advanced Options",
                "Quit",
                "Load",
                "Save",
                "Delete",
                "Return to Game",
                "New Game",
            ]
        );
        assert_eq!(menu.items[0].action, Action::Page(prefs::GRAPHIC));
        assert_eq!(menu.items[5].action, Action::Quit);
        assert_eq!(menu.items[6].action, Action::Load);
        assert_eq!(menu.items[7].action, Action::Save);
    }

    #[test]
    fn the_sound_page_keeps_the_music_pool_pickable() {
        let prefs = Prefs {
            open: true,
            page: SOUND,
            ..Prefs::default()
        };
        let menu = Menu::of(&prefs);
        assert_eq!(menu.songs.len(), prefs::MUSIC.len());
        for index in [0usize, 7, 15] {
            let rect = menu
                .item_rects()
                .into_iter()
                .find_map(|(hit, rect)| (hit == Hit::Song(index)).then_some(rect))
                .unwrap();
            let (x, y) = centre(rect);
            assert_eq!(menu.click(x, y), Some(Hit::Song(index)));
        }
        let main = menu.items.last().unwrap();
        assert_eq!(main.action, Action::Page(MAIN));
    }

    #[test]
    fn the_controls_never_overlap_and_stay_in_frame() {
        for menu in pages() {
            let mut rects: Vec<[f32; 4]> =
                menu.item_rects().iter().map(|(_, rect)| *rect).collect();
            if let Some(rename) = menu.rename_rect() {
                rects.push(rename);
            }
            for rect in &rects {
                assert!(
                    rect[0] >= 0.0 && rect[1] >= 0.0 && rect[2] <= 320.0 && rect[3] <= 200.0,
                    "page {}: {rect:?} leaves the frame",
                    menu.page
                );
            }
            for (index, a) in rects.iter().enumerate() {
                for b in &rects[index + 1..] {
                    let overlap = a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3];
                    assert!(!overlap, "page {}: {a:?} overlaps {b:?}", menu.page);
                }
            }
        }
    }

    #[test]
    fn every_page_draws_at_common_window_shapes() {
        for menu in pages() {
            for (width, height) in [
                (1280usize, 960usize),
                (1920, 1080),
                (1920, 1200),
                (2560, 1080),
            ] {
                let mut pixels = vec![0u32; width * height];
                draw(
                    &mut pixels,
                    width,
                    Rect {
                        x: 0,
                        y: 0,
                        width,
                        height,
                    },
                    &menu,
                    false,
                );
                assert!(
                    pixels.iter().filter(|pixel| **pixel != 0).count() > width * height / 2,
                    "page {} at {width}x{height}",
                    menu.page
                );
            }
        }
    }

    #[test]
    fn every_row_has_visible_ink() {
        let (width, height) = (1280usize, 960usize);
        for menu in pages() {
            let mut pixels = vec![0u32; width * height];
            draw(
                &mut pixels,
                width,
                Rect {
                    x: 0,
                    y: 0,
                    width,
                    height,
                },
                &menu,
                false,
            );
            let has_ink = |rect: [f32; 4]| {
                let (x0, y0) = (
                    (rect[0] / 320.0 * 1280.0) as usize,
                    (rect[1] / 200.0 * 960.0) as usize,
                );
                let (x1, y1) = (
                    (rect[2] / 320.0 * 1280.0) as usize,
                    (rect[3] / 200.0 * 960.0) as usize,
                );
                (y0..y1.min(height)).any(|y| {
                    (x0..x1.min(width)).any(|x| {
                        let pixel = pixels[y * width + x];
                        ((pixel >> 16) & 0xff)
                            .max((pixel >> 8) & 0xff)
                            .max(pixel & 0xff)
                            > 90
                    })
                })
            };
            for (hit, rect) in menu.item_rects() {
                assert!(has_ink(rect), "page {}: {hit:?} draws nothing", menu.page);
            }
        }
    }

    #[test]
    fn hovering_a_row_lights_it_up() {
        let mut menu = pages()[0].clone();
        let (hit, rect) = menu
            .item_rects()
            .into_iter()
            .find(|(hit, _)| !matches!(hit, Hit::Row { index, .. } if *index == menu.selected))
            .unwrap();
        let (x, y) = centre(rect);
        assert_eq!(menu.click(x, y), Some(hit));
        let render = |menu: &Menu| {
            let mut pixels = vec![0u32; 1280 * 960];
            draw(
                &mut pixels,
                1280,
                Rect {
                    x: 0,
                    y: 0,
                    width: 1280,
                    height: 960,
                },
                menu,
                false,
            );
            pixels
        };
        let plain = render(&menu);
        menu.hover = Some(hit);
        let lit = render(&menu);
        let (x0, y0) = (
            (rect[0] / 320.0 * 1280.0) as usize,
            (rect[1] / 200.0 * 960.0) as usize,
        );
        let (x1, y1) = (
            (rect[2] / 320.0 * 1280.0) as usize,
            (rect[3] / 200.0 * 960.0) as usize,
        );
        let changed = (y0..y1)
            .flat_map(|row| (x0..x1).map(move |column| row * 1280 + column))
            .filter(|at| plain[*at] != lit[*at])
            .count();
        assert!(changed > 0, "the hovered row draws the same");
    }

    #[test]
    fn a_click_outside_every_control_does_nothing() {
        let menu = pages()[0].clone();
        assert_eq!(menu.click(300, 195), None);
        assert_eq!(menu.click(0, 0), None);
    }
}
