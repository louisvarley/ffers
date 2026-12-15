//! The modern graphics engine: a presentation layer kept apart from the original's renderer.
//!
//! The game draws every frame the original's way into the authoritative 320x200 logical frame
//! (`screen::Screen::logical_pixels`). Classic graphics show that frame as it is, scaled by
//! `display`. Modern graphics hand the same finished frame to this module, which draws it at
//! the window's resolution with its own techniques. Nothing here reads or writes game state,
//! the simulation, the RNG or the logical frame: switching between the two is a per-frame
//! choice of how to show pixels the game has already decided, so it can flip at any time
//! without a restart and without changing how the game plays. See `docs/notes/modern-graphics.md`.
//!
//! First technique: **edge-directed upscaling.** The frame is enlarged 4x with Scale2x applied
//! twice (the AdvMAME rules: a pixel's corner takes a neighbour's colour only where two
//! neighbours agree and the others do not), which turns the staircases of polygon edges,
//! lines, circles and the bitmap font into smooth diagonals while leaving flat areas and
//! one-pixel details exactly as they were: no new colours, no blur. The 4x image is then
//! resampled bilinearly into the window's fit rectangle (which also applies the DOS 4:3
//! correction smoothly instead of repeating every fifth row).
//!
//! Second technique: **replacement backdrops.** A higher-resolution image of a cabin backdrop
//! (the owner's `assets/Textures/CABIN<n>.png`, else FFED3D's)
//! replaces that cabin wherever the finished frame still shows the original cabin's pixels.
//! The engine recognises the cabin by comparing the frame with the original art, so text,
//! menus, models and the console drawn over it stay on top and the game is not consulted.
//!
//! Third technique: **a replacement font.** The screen records each glyph it draws (code,
//! position, colour, clip rows) and the pixels it overwrote ([`TextLayer`]). With a
//! higher-resolution atlas of the main font (`images/font/main.png` in `assets`, the
//! owner's upscale of the `export-images` atlas), the engine takes the original glyphs out of
//! the frame before upscaling it and draws each glyph still on screen from the atlas instead,
//! in its colour, at the window's resolution.
//!
//! Better still, **a real font** ([`TrueFont`]): a TrueType or OpenType file drawn at the
//! window's resolution, in place of the atlas. Each glyph keeps the original's place: its
//! capitals are the original's seven rows tall on the original's baseline, and the font is
//! condensed evenly so its letters take the original's advances on average, each centred in
//! its own. h⁻¹ and s⁻¹ are the letter and a small raised "-1", and the arrows are smooth
//! shapes; the game's box stays the original's.

use crate::display::{linear_row, mix, Rect};
use crate::indexed::{LOGICAL_HEIGHT, LOGICAL_WIDTH};
use std::io::Cursor;
use std::path::Path;

/// Which engine shows the frame.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Graphics {
    /// The original's pixels, scaled by the display options only. The default.
    #[default]
    Classic,
    /// The modern engine.
    Modern,
}

impl Graphics {
    pub fn key(self) -> &'static str {
        match self {
            Self::Classic => "classic",
            Self::Modern => "modern",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        match key {
            "classic" => Some(Self::Classic),
            "modern" => Some(Self::Modern),
            _ => None,
        }
    }

    /// The other engine.
    pub fn flipped(self) -> Self {
        match self {
            Self::Classic => Self::Modern,
            Self::Modern => Self::Classic,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Classic => "Classic graphics",
            Self::Modern => "Modern graphics",
        }
    }
}

/// How much the edge-directed pass enlarges the frame (Scale2x twice).
pub const UPSCALE: usize = 4;

/// Scale2x (AdvMAME2x): `source` is `width` by `height`; returns the image at twice the size.
/// Each pixel `P` becomes four, from its neighbours above (`A`), right (`B`), left (`C`) and
/// below (`D`); edges repeat the border pixel.
pub fn scale2x(source: &[u32], width: usize, height: usize) -> Vec<u32> {
    let mut out = vec![0u32; width * height * 4];
    let at = |x: usize, y: usize| source[y * width + x];
    let out_width = width * 2;
    for y in 0..height {
        for x in 0..width {
            let p = at(x, y);
            let a = at(x, y.saturating_sub(1));
            let b = at((x + 1).min(width - 1), y);
            let c = at(x.saturating_sub(1), y);
            let d = at(x, (y + 1).min(height - 1));
            let (mut e0, mut e1, mut e2, mut e3) = (p, p, p, p);
            if a != d && c != b {
                if c == a {
                    e0 = a;
                }
                if a == b {
                    e1 = b;
                }
                if c == d {
                    e2 = c;
                }
                if d == b {
                    e3 = d;
                }
            }
            let row = 2 * y * out_width + 2 * x;
            out[row] = e0;
            out[row + 1] = e1;
            out[row + out_width] = e2;
            out[row + out_width + 1] = e3;
        }
    }
    out
}

/// Logical rows a cabin backdrop covers; the console starts below them.
pub const CABIN_ROWS: usize = 158;
/// The console panel (primary bitmap 43, 320x43) is drawn at the first row below the cabin;
/// the frame shows 42 of its rows.
pub const PANEL_TOP: usize = CABIN_ROWS;
pub const PANEL_ROWS: usize = LOGICAL_HEIGHT - PANEL_TOP;
const PANEL_BITMAP_ROWS: usize = 43;
/// The largest replacement image side accepted.
const MAX_ART_SIDE: u32 = 8192;

/// A higher-resolution replacement for a full-width band of the frame: a cabin backdrop or
/// the console panel.
pub struct Backdrop {
    name: String,
    /// The first logical row the band covers.
    top: usize,
    /// The original art, as the game copies it into the frame (320 wide).
    original: Vec<u32>,
    /// Every fourth pixel whose colour differs from its right-hand neighbour: the
    /// art's detail, which a flat screen cannot match by chance.
    detail: Vec<u32>,
    art: Vec<u32>,
    art_size: (usize, usize),
    /// `art` reduced to the window's cabin rectangle, rebuilt when that changes.
    fitted: Vec<u32>,
    fitted_size: (usize, usize),
    fitted_id: u64,
}

impl Backdrop {
    /// `original` is the band's rows from `top` (320 wide, e.g. the 320x158 cabin); `art` any
    /// size, stretched over the same rectangle.
    pub fn new(
        name: &str,
        top: usize,
        original: Vec<u32>,
        art: Vec<u32>,
        art_size: (usize, usize),
    ) -> Option<Self> {
        let rows = original.len() / LOGICAL_WIDTH;
        (rows > 0
            && original.len() == LOGICAL_WIDTH * rows
            && top + rows <= LOGICAL_HEIGHT
            && art_size.0 > 0
            && art.len() == art_size.0 * art_size.1)
            .then(|| Self {
                name: name.to_owned(),
                top,
                detail: (0..original.len())
                    .filter(|&i| {
                        i % LOGICAL_WIDTH + 1 < LOGICAL_WIDTH && original[i] != original[i + 1]
                    })
                    .step_by(4)
                    .map(|i| i as u32)
                    .collect(),
                original,
                art,
                art_size,
                fitted: Vec::new(),
                fitted_size: (0, 0),
                fitted_id: 0,
            })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// The logical rows the band covers.
    fn rows(&self) -> usize {
        self.original.len() / LOGICAL_WIDTH
    }

    fn fit(&mut self, rect: Rect) -> std::ops::Range<usize> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT_ID: AtomicU64 = AtomicU64::new(1);
        let first = self.top * rect.height / LOGICAL_HEIGHT;
        let last = ((self.top + self.rows()) * rect.height)
            .div_ceil(LOGICAL_HEIGHT)
            .min(rect.height);
        let size = (rect.width, last - first);
        if size != self.fitted_size {
            self.fitted = resize_area(&self.art, self.art_size.0, self.art_size.1, size);
            self.fitted_size = size;
            self.fitted_id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        }
        first..last
    }

    /// Whether the frame shows this art: at least a quarter of its detail pixels and
    /// their (different) right-hand neighbours are in the frame unchanged, which no flat
    /// screen can do. Returns the matching count.
    fn matches(&self, logical: &[u32]) -> Option<usize> {
        let shown = &logical[self.top * LOGICAL_WIDTH..];
        let count = self
            .detail
            .iter()
            .filter(|&&i| {
                let i = i as usize;
                shown[i] == self.original[i] && shown[i + 1] == self.original[i + 1]
            })
            .count();
        (!self.detail.is_empty() && count * 4 >= self.detail.len()).then_some(count)
    }
}

/// Average-area resize of `source` (`width` by `height`) to `size`: each target pixel is the
/// mean of the source pixels under it (at least one), so large art shrinks without aliasing.
pub fn resize_area(source: &[u32], width: usize, height: usize, size: (usize, usize)) -> Vec<u32> {
    let span = |index: usize, target: usize, source: usize| {
        let first = index * source / target;
        (
            first,
            ((index + 1) * source / target).max(first + 1).min(source),
        )
    };
    let columns: Vec<_> = (0..size.0).map(|x| span(x, size.0, width)).collect();
    let mut out = Vec::with_capacity(size.0 * size.1);
    for y in 0..size.1 {
        let (top, bottom) = span(y, size.1, height);
        for &(left, right) in &columns {
            let mut sum = [0u64; 3];
            for row in top..bottom {
                for pixel in &source[row * width + left..row * width + right] {
                    sum[0] += u64::from(pixel >> 16 & 0xff);
                    sum[1] += u64::from(pixel >> 8 & 0xff);
                    sum[2] += u64::from(pixel & 0xff);
                }
            }
            let count = ((bottom - top) * (right - left)) as u64;
            let channel = |total: u64| ((total + count / 2) / count) as u32;
            out.push(channel(sum[0]) << 16 | channel(sum[1]) << 8 | channel(sum[2]));
        }
    }
    out
}

/// Decode an 8-bit (or 16-bit, stripped) RGB, RGBA, grey or palette PNG as packed RGB, with
/// the alpha (255 when the image has none) in the top byte.
pub fn decode_art(png: &[u8]) -> Result<(Vec<u32>, (usize, usize)), String> {
    let mut decoder = png::Decoder::new(Cursor::new(png));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().map_err(|e| format!("PNG: {e}"))?;
    let (width, height) = (reader.info().width, reader.info().height);
    if width == 0 || height == 0 || width > MAX_ART_SIDE || height > MAX_ART_SIDE {
        return Err(format!(
            "{width}x{height} is outside 1..={MAX_ART_SIDE} per side"
        ));
    }
    let mut output = vec![0; reader.output_buffer_size()];
    let info = reader
        .next_frame(&mut output)
        .map_err(|e| format!("PNG pixels: {e}"))?;
    let channels = match info.color_type {
        png::ColorType::Grayscale => 1,
        png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Rgb => 3,
        png::ColorType::Rgba => 4,
        png::ColorType::Indexed => return Err("PNG palette did not expand".to_owned()),
    };
    let pixels = output[..info.buffer_size()]
        .chunks_exact(channels)
        .map(|p| {
            let (r, g, b) = if channels < 3 {
                (p[0], p[0], p[0])
            } else {
                (p[0], p[1], p[2])
            };
            let a = match channels {
                2 => p[1],
                4 => p[3],
                _ => 255,
            };
            u32::from(a) << 24 | u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b)
        })
        .collect();
    Ok((pixels, (width as usize, height as usize)))
}

/// One glyph the screen drew: its font code, pen position, advance, RGB colour, the rows it
/// was clipped to, and its pixels' entries in [`TextLayer::pixels`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextGlyph {
    pub code: u8,
    pub x: i32,
    pub y: i32,
    pub advance: u8,
    pub colour: u32,
    pub top: i32,
    pub bottom: i32,
    /// Empty for text submitted directly to the outline font.
    pub pixels: std::ops::Range<usize>,
}

/// The text the screen drew into the logical frame since the presenter last took it:
/// every glyph, and each pixel it wrote as (frame index, previous value, glyph value).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextLayer {
    pub glyphs: Vec<TextGlyph>,
    pub pixels: Vec<(u32, u32, u32)>,
    pub cockpit_font: bool,
    pub diagram: Vec<([i32; 4], ffe_render::ColourMap)>,
    pub projection: Vec<crate::glass_dash::ProjectionText>,
}

impl TextLayer {
    /// The most glyphs kept: a frame never draws this many, so frames drawn without being
    /// presented (captures) cannot grow it without bound.
    pub const LIMIT: usize = 4096;

    pub fn is_empty(&self) -> bool {
        self.glyphs.is_empty() && self.projection.is_empty() && self.diagram.is_empty()
    }
}

/// The main font's atlas cell: 16 glyphs a row, 10x11 cells with the 8x9 glyph at (1, 1)
/// (`ffe-tools export-images`).
const ATLAS_COLUMNS: usize = 16;
const ATLAS_CELL: [usize; 2] = [10, 11];
/// A glyph is redrawn when at least this share of its pixels is still in the frame.
const GLYPH_VISIBLE: f64 = 0.6;

/// A higher-resolution atlas of the main font (codes 32.., ARGB).
pub struct HdFont {
    atlas: Vec<u32>,
    size: (usize, usize),
    /// Atlas pixels per logical pixel.
    scale: f64,
}

impl HdFont {
    /// The atlas as `export-images` lays it out, at any uniform scale over 160 pixels wide.
    pub fn new(atlas: Vec<u32>, size: (usize, usize)) -> Option<Self> {
        let cells = ATLAS_COLUMNS * ATLAS_CELL[0];
        (size.0 > cells && atlas.len() == size.0 * size.1).then(|| Self {
            scale: size.0 as f64 / cells as f64,
            atlas,
            size,
        })
    }

    /// Coverage (0..=65536) of `code` at logical offset (`fx`, `fy`) from its cell's corner,
    /// bilinear: the alpha times the brightness, so a white-on-black or a transparent atlas
    /// both work.
    fn coverage(&self, code: u8, fx: f64, fy: f64) -> u32 {
        let index = usize::from(code.saturating_sub(32));
        let cell_x = (index % ATLAS_COLUMNS * ATLAS_CELL[0]) as f64;
        let cell_y = (index / ATLAS_COLUMNS * ATLAS_CELL[1]) as f64;
        let ax = (cell_x + fx) * self.scale - 0.5;
        let ay = (cell_y + fy) * self.scale - 0.5;
        let sample = |x: i64, y: i64| -> f64 {
            if x < 0 || y < 0 || x as usize >= self.size.0 || y as usize >= self.size.1 {
                return 0.0;
            }
            let p = self.atlas[y as usize * self.size.0 + x as usize];
            let alpha = f64::from(p >> 24) / 255.0;
            let bright = f64::from((p >> 16 & 0xff).max(p >> 8 & 0xff).max(p & 0xff)) / 255.0;
            alpha * bright
        };
        let (x0, y0) = (ax.floor(), ay.floor());
        let (tx, ty) = (ax - x0, ay - y0);
        let (x0, y0) = (x0 as i64, y0 as i64);
        let top = sample(x0, y0) * (1.0 - tx) + sample(x0 + 1, y0) * tx;
        let bottom = sample(x0, y0 + 1) * (1.0 - tx) + sample(x0 + 1, y0 + 1) * tx;
        ((top * (1.0 - ty) + bottom * ty) * 65536.0).round() as u32
    }
}

/// The character a main-font code stands for, or `None` for the game's own symbols (h⁻¹ and
/// s⁻¹ for km/h and m/s, which the real font builds from a letter and "-1"; the four arrows,
/// drawn as shapes ([`arrow`]), and the box, which only the original draws).
/// The font is ASCII with European letters in some slots (the export's atlas shows them).
pub fn character(code: u8) -> Option<char> {
    Some(match code {
        36 => '$',
        38 => 'ö',
        60 => 'ñ',
        62 => 'è',
        91 | 147 => 'ü',
        93 => 'ß',
        94 => '°',
        96 => 'ä',
        130 => 'ç',
        131 => 'é',
        132 => 'ù',
        133 => 'î',
        134 => 'â',
        135 => 'ô',
        136 => 'ê',
        137 => 'û',
        138 => 'à',
        139 => 'ò',
        140 => '¿',
        141..=146 => char::from(b'A' + (code - 141)),
        64 => '©',
        123..=129 => return None,
        32..=122 => char::from(code),
        _ => return None,
    })
}

/// The main font's code for `letter`: the first code [`character`] maps it to.
pub fn code(letter: char) -> Option<u8> {
    (0..=u8::MAX).find(|&code| character(code) == Some(letter))
}

/// The text of an 8-bit string in the game's font encoding: each byte through
/// [`character`], and a byte with no character (an arrow, the box) kept as its
/// Latin-1 value so its original code survives.
pub fn text(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|&code| character(code).unwrap_or_else(|| char::from(code)))
        .collect()
}

/// The original's capitals stand on row 7 of the glyph and are seven rows tall; the real font's
/// are a little shorter, so its descenders and accents keep clear of the next line.
const BASELINE_ROW: f32 = 7.0;
const CAP_HEIGHT: f32 = 6.5;

/// A real font for the modern engine's text, fitted to the original's metrics.
pub struct TrueFont {
    font: fontdue::Font,
    /// Its capitals' height per pixel of font size.
    cap: f32,
    /// The original's mean advance over its letters and digits (logical pixels) per pixel of
    /// font size of this font's: how much it is condensed.
    condense: f32,
    /// Glyphs drawn so far, by character and size (in quarter pixels).
    glyphs: std::collections::HashMap<(char, u32), (fontdue::Metrics, Vec<u8>)>,
}

impl TrueFont {
    /// The font in `bytes`, fitted to the original font's `advances` (by code from 32).
    pub fn new(bytes: &[u8], advances: &[u8]) -> Result<Self, String> {
        let font = fontdue::Font::from_bytes(bytes, fontdue::FontSettings::default())
            .map_err(str::to_owned)?;
        let cap = font.metrics('H', 100.0).height as f32 / 100.0;
        if cap <= 0.0 {
            return Err("it has no capital H".to_owned());
        }
        let (mut original, mut own) = (0.0f32, 0.0f32);
        for code in (b'0'..=b'9').chain(b'A'..=b'Z').chain(b'a'..=b'z') {
            if let Some(&advance) = advances.get(usize::from(code - 32)) {
                original += f32::from(advance);
                own += font.metrics(char::from(code), 1.0).advance_width;
            }
        }
        if own <= 0.0 || original <= 0.0 {
            return Err("it has no letters".to_owned());
        }
        Ok(Self {
            font,
            cap,
            condense: original / own,
            glyphs: Default::default(),
        })
    }

    /// Whether the font draws `code`: its character, or for h⁻¹ and s⁻¹ the letter and "-1".
    fn draws(&self, code: u8) -> bool {
        let has = |c: char| c == ' ' || self.font.lookup_glyph_index(c) != 0;
        if arrow(code).is_some() {
            return true;
        }
        match unit(code) {
            Some(letter) => [letter, '-', '1'].into_iter().all(has),
            None => character(code).is_some_and(has),
        }
    }

    /// Draw `glyph` into `rect` of `target`: the original's baseline, capitals a little under
    /// the original's height, condensed to the original's widths and centred in the glyph's own
    /// advance, clipped to its rows. h⁻¹ and s⁻¹ are the letter and a small raised "-1".
    fn draw(
        &mut self,
        glyph: &TextGlyph,
        target: &mut [u32],
        width: usize,
        rect: Rect,
        layer: bool,
    ) {
        let sx = rect.width as f32 / LOGICAL_WIDTH as f32;
        let sy = rect.height as f32 / LOGICAL_HEIGHT as f32;
        let pen = rect.x as f32 + glyph.x as f32 * sx;
        if let Some(direction) = arrow(glyph.code) {
            draw_arrow(direction, glyph, target, width, rect, layer);
            return;
        }
        let mut put = |c: char, scale: f32, left: Option<f32>, raise: f32| {
            self.put(c, scale, left, raise, glyph, target, width, rect, layer)
        };
        if let Some(letter) = unit(glyph.code) {
            let after = put(letter, 1.0, Some(pen), 0.0);
            let after = put('-', 0.6, Some(after), CAP_HEIGHT * 0.55 * sy);
            put('1', 0.6, Some(after), CAP_HEIGHT * 0.55 * sy);
        } else if let Some(c) = character(glyph.code) {
            put(c, 1.0, None, 0.0);
        }
    }

    /// One character of `glyph`, `scale` times the text's size, `raise` window pixels above the
    /// baseline: from `left` (window pixels) or, without one, centred in the glyph's advance.
    /// Returns where the next character starts.
    #[allow(clippy::too_many_arguments)]
    fn put(
        &mut self,
        c: char,
        scale: f32,
        left: Option<f32>,
        raise: f32,
        glyph: &TextGlyph,
        target: &mut [u32],
        width: usize,
        rect: Rect,
        layer: bool,
    ) -> f32 {
        let sx = rect.width as f32 / LOGICAL_WIDTH as f32;
        let sy = rect.height as f32 / LOGICAL_HEIGHT as f32;
        let size = CAP_HEIGHT * sy / self.cap * scale;
        let key = (c, (size * 4.0).round() as u32);
        let (metrics, coverage) = self
            .glyphs
            .entry(key)
            .or_insert_with(|| self.font.rasterize(c, key.1 as f32 / 4.0));
        // Window pixels across per pixel of the drawn glyph (drawn at `size`).
        let across = self.condense * sx * scale / size;
        let pen = left.unwrap_or_else(|| {
            let room = f32::from(glyph.advance) * sx;
            rect.x as f32 + glyph.x as f32 * sx + (room - metrics.advance_width * across) * 0.5
        });
        let next = pen + metrics.advance_width * across;
        if metrics.width == 0 || metrics.height == 0 {
            return next;
        }
        let start = pen + metrics.xmin as f32 * across;
        let baseline = rect.y as f32 + (glyph.y as f32 + BASELINE_ROW) * sy - raise;
        let top = (baseline - (metrics.ymin as f32 + metrics.height as f32)).round() as i64;
        let clip_top = (rect.y as f32 + glyph.top.max(0) as f32 * sy).floor() as i64;
        let clip_bottom = (rect.y as f32 + glyph.bottom.min(200) as f32 * sy).ceil() as i64;
        let (x0, x1) = (
            start.floor() as i64,
            (start + metrics.width as f32 * across).ceil() as i64,
        );
        for row in 0..metrics.height {
            let y = top + row as i64;
            if y < clip_top.max(rect.y as i64)
                || y >= clip_bottom.min((rect.y + rect.height) as i64)
            {
                continue;
            }
            let line = &coverage[row * metrics.width..][..metrics.width];
            for x in x0.max(rect.x as i64)..x1.min((rect.x + rect.width) as i64) {
                // The drawn glyph's column under this pixel's centre, linearly between two.
                let u = (x as f32 + 0.5 - start) / across - 0.5;
                let k = u.floor();
                let t = u - k;
                let at = |k: f32| {
                    if k < 0.0 || k as usize >= metrics.width {
                        0.0
                    } else {
                        f32::from(line[k as usize])
                    }
                };
                let value = at(k) * (1.0 - t) + at(k + 1.0) * t;
                if value <= 0.0 {
                    continue;
                }
                if let Some(pixel) = target.get_mut(y as usize * width + x as usize) {
                    *pixel = crate::display::layer_mix(
                        *pixel,
                        glyph.colour,
                        (value * 257.0) as u32,
                        layer,
                    );
                }
            }
        }
        next
    }
}

/// Where the original's arrow glyphs (125 to 128) point, as a unit vector on the
/// screen: left, right, down to the left and down to the right.
fn arrow(code: u8) -> Option<[f32; 2]> {
    const SLANT: f32 = std::f32::consts::FRAC_1_SQRT_2;
    match code {
        125 => Some([-1.0, 0.0]),
        126 => Some([1.0, 0.0]),
        127 => Some([-SLANT, SLANT]),
        128 => Some([SLANT, SLANT]),
        _ => None,
    }
}

/// An arrow glyph drawn at the window's resolution, as tall as the capitals beside it
/// and centred in the glyph's advance.
fn draw_arrow(
    [dx, dy]: [f32; 2],
    glyph: &TextGlyph,
    target: &mut [u32],
    width: usize,
    rect: Rect,
    layer: bool,
) {
    // The outline pointing right in a square of side one.
    const SHAPE: [[f32; 2]; 7] = [
        [-0.5, -0.17],
        [0.0, -0.17],
        [0.0, -0.45],
        [0.5, 0.0],
        [0.0, 0.45],
        [0.0, 0.17],
        [-0.5, 0.17],
    ];
    const SAMPLES: u32 = 4;
    let sx = rect.width as f32 / LOGICAL_WIDTH as f32;
    let sy = rect.height as f32 / LOGICAL_HEIGHT as f32;
    let size = CAP_HEIGHT * sy * 1.1;
    let centre = [
        rect.x as f32 + (glyph.x as f32 + f32::from(glyph.advance) * 0.5) * sx,
        rect.y as f32 + (glyph.y as f32 + BASELINE_ROW) * sy - CAP_HEIGHT * sy * 0.5,
    ];
    let clip_top = (rect.y as f32 + glyph.top.max(0) as f32 * sy).floor();
    let clip_bottom = (rect.y as f32 + glyph.bottom.min(200) as f32 * sy)
        .ceil()
        .min((rect.y + rect.height) as f32);
    let reach = size * 0.75;
    let across = (centre[0] - reach).max(rect.x as f32) as usize
        ..((centre[0] + reach).ceil() as usize).min(rect.x + rect.width);
    for y in (centre[1] - reach).max(clip_top) as usize
        ..(centre[1] + reach).min(clip_bottom).ceil() as usize
    {
        for x in across.clone() {
            let covered = (0..SAMPLES * SAMPLES)
                .filter(|i| {
                    let px = x as f32 + ((i % SAMPLES) as f32 + 0.5) / SAMPLES as f32 - centre[0];
                    let py = y as f32 + ((i / SAMPLES) as f32 + 0.5) / SAMPLES as f32 - centre[1];
                    // Turned back to the outline's own axes.
                    let p = [(px * dx + py * dy) / size, (py * dx - px * dy) / size];
                    let mut inside = false;
                    for k in 0..SHAPE.len() {
                        let (a, b) = (SHAPE[k], SHAPE[(k + 1) % SHAPE.len()]);
                        if (a[1] > p[1]) != (b[1] > p[1])
                            && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0]
                        {
                            inside = !inside;
                        }
                    }
                    inside
                })
                .count() as u32;
            if covered == 0 {
                continue;
            }
            if let Some(pixel) = target.get_mut(y * width + x) {
                let coverage = covered * 65536 / (SAMPLES * SAMPLES);
                *pixel = crate::display::layer_mix(*pixel, glyph.colour, coverage, layer);
            }
        }
    }
}

/// The letter of the original's h⁻¹ (123) and s⁻¹ (124) unit glyphs.
fn unit(code: u8) -> Option<char> {
    match code {
        123 => Some('h'),
        124 => Some('s'),
        _ => None,
    }
}

/// The common fonts the modern engine can draw the HUD text with, by display name and Windows
/// file name. Agency FB is the default; the launcher offers the rest. The owner's `assets/fonts`
/// always win over these.
pub const FONTS: &[(&str, &str)] = &[
    ("Agency FB", "AGENCYR.TTF"),
    ("Bahnschrift", "bahnschrift.ttf"),
    ("Eras", "ERASMD.TTF"),
    ("Consolas", "consola.ttf"),
    ("Cascadia Mono", "CascadiaMono.ttf"),
    ("Gill Sans", "GIL_____.TTF"),
    ("Franklin Gothic", "FRADM.TTF"),
    ("OCR A", "OCRAEXT.TTF"),
    ("Segoe UI", "segoeui.ttf"),
];

/// The [`FONTS`] entry whose display name matches (any letter case), or `None`.
pub fn font_by_name(name: &str) -> Option<&'static str> {
    FONTS
        .iter()
        .find(|(label, _)| label.eq_ignore_ascii_case(name))
        .map(|(_, file)| *file)
}

/// Where the modern engine looks for a real font: the first TrueType or OpenType file in the
/// owner's `assets/fonts`, then the common fonts ([`FONTS`]) with the chosen one (`font`, its
/// Windows file name) first, else Agency FB.
pub fn font_candidates(art: &Path, font: Option<&str>) -> Vec<std::path::PathBuf> {
    let mut own: Vec<std::path::PathBuf> = std::fs::read_dir(art.join("fonts"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "ttf" | "otf"))
        })
        .collect();
    own.sort();
    let windows = std::env::var_os("WINDIR")
        .map_or_else(|| std::path::PathBuf::from(r"C:\Windows"), Into::into)
        .join("Fonts");
    let mut common: Vec<&str> = FONTS.iter().map(|(_, file)| *file).collect();
    if let Some(chosen) = font {
        if let Some(index) = common
            .iter()
            .position(|file| file.eq_ignore_ascii_case(chosen))
        {
            let picked = common.remove(index);
            common.insert(0, picked);
        }
    }
    for file in common {
        own.push(windows.join(file));
    }
    own
}

/// The modern engine's working buffers, kept between frames.
#[derive(Default)]
pub struct ModernRenderer {
    upscaled: Vec<u32>,
    backdrops: Vec<Backdrop>,
    mask: Vec<u8>,
    font: Option<HdFont>,
    /// A real font, drawn in place of the atlas for the characters it has.
    true_font: Option<TrueFont>,
    cockpit_font: Option<TrueFont>,
    /// This frame's text ([`Self::set_text`]) and the glyphs the frame still shows.
    text: TextLayer,
    shown: Vec<usize>,
    /// The frame with the shown glyphs taken out, when there are any.
    clean: Vec<u32>,
}

impl ModernRenderer {
    pub fn new() -> Self {
        Self::default()
    }

    /// Load `cabin<n>.png` replacements from `dir` for the game's original `cabins` (320x158
    /// each). Images still at the original size are skipped. Returns one line per file used
    /// or rejected.
    pub fn load_cabins(
        &mut self,
        sources: &[&crate::art_source::ArtSource],
        cabins: &[Vec<u32>],
    ) -> Vec<String> {
        let mut report = Vec::new();
        for (index, original) in cabins.iter().enumerate() {
            // `Textures/CABIN<n>.png` from the first source that has it: the owner's
            // replacement, then FFED3D's.
            let path = format!("Textures/CABIN{index}.png");
            let Some((source, bytes)) = sources
                .iter()
                .find_map(|source| source.read(&path).map(|bytes| (source, bytes)))
            else {
                continue;
            };
            let path = source.describe(&path);
            let name = format!("cabin{index}");
            match decode_art(&bytes) {
                Ok((_, (320, 158))) => {}
                Ok((art, size)) => match Backdrop::new(&name, 0, original.clone(), art, size) {
                    Some(backdrop) => {
                        report.push(format!(
                            "Modern graphics: {name} replaced by {}x{} art from {path}",
                            size.0, size.1,
                        ));
                        self.backdrops.retain(|other| other.name != name);
                        self.backdrops.push(backdrop);
                    }
                    None => report.push(format!(
                        "Modern graphics: {name}: the game's cabin is not 320x158"
                    )),
                },
                Err(error) => report.push(format!("Modern graphics: {path}: {error}")),
            }
        }
        report
    }

    /// Load a replacement for the console panel (primary bitmap 43) from `path`; `original`
    /// is the 320x42 of it the frame shows ([`crate::screen::Screen::panel_pixels`]). Art
    /// still at the original 320x43 is skipped; larger art covers the whole bitmap, so the
    /// part for its last row, below the frame, is cut off. Says what was used or rejected.
    pub fn load_panel(
        &mut self,
        source: &crate::art_source::ArtSource,
        original: Vec<u32>,
    ) -> Option<String> {
        // FFED3D's name for bitmap 43.
        let path = source.first(&["Textures/tex43.png"])?;
        let bytes = source.read(path)?;
        let path = source.describe(path);
        let (mut art, size) = match decode_art(&bytes) {
            Ok(decoded) => decoded,
            Err(error) => return Some(format!("Modern graphics: {path}: {error}")),
        };
        if size == (LOGICAL_WIDTH, PANEL_BITMAP_ROWS) {
            return None;
        }
        let rows = ((size.1 * PANEL_ROWS + PANEL_BITMAP_ROWS / 2) / PANEL_BITMAP_ROWS).max(1);
        art.truncate(size.0 * rows);
        let name = "console panel";
        let Some(backdrop) = Backdrop::new(name, PANEL_TOP, original, art, (size.0, rows)) else {
            return Some(format!(
                "Modern graphics: {name}: the game's panel is not 320x{PANEL_ROWS}"
            ));
        };
        self.backdrops.retain(|other| other.name != name);
        self.backdrops.push(backdrop);
        Some(format!(
            "Modern graphics: {name} replaced by {}x{} art from {path}",
            size.0, size.1,
        ))
    }

    pub fn backdrops(&self) -> &[Backdrop] {
        &self.backdrops
    }

    /// Load the replacement font atlas from `path`, when it is larger than the original.
    pub fn load_font(&mut self, source: &crate::art_source::ArtSource) -> Option<String> {
        let path = "images/font/main.png";
        let bytes = source.read(path)?;
        let path = source.describe(path);
        let (atlas, size) = match decode_art(&bytes) {
            Ok(decoded) => decoded,
            Err(error) => return Some(format!("Modern graphics: {path}: {error}")),
        };
        self.font = Some(HdFont::new(atlas, size)?);
        Some(format!(
            "Modern graphics: main font from {}x{} art at {path}",
            size.0, size.1,
        ))
    }

    /// Load the first real font of [`font_candidates`] that reads, fitted to the original
    /// font's `advances` (by code from 32): the owner's `assets/fonts`, then the chosen font
    /// (`font`, a [`FONTS`] Windows file name; Agency FB without one), then the rest. Says which,
    /// or why none.
    pub fn load_true_font(&mut self, art: &Path, advances: &[u8], font: Option<&str>) -> String {
        self.cockpit_font = TrueFont::new(epaint_default_fonts::UBUNTU_LIGHT, advances).ok();
        let mut problems = Vec::new();
        for path in font_candidates(art, font) {
            let Ok(bytes) = std::fs::read(&path) else {
                continue;
            };
            match TrueFont::new(&bytes, advances) {
                Ok(font) => {
                    self.true_font = Some(font);
                    return format!("Modern graphics: text in {}", path.display());
                }
                Err(error) => problems.push(format!("{}: {error}", path.display())),
            }
        }
        format!("Modern graphics: no real font ({})", problems.join("; "))
    }

    /// The text the screen drew this frame ([`crate::screen::Screen::take_text`]).
    pub fn set_text(&mut self, text: TextLayer) {
        self.text = text;
    }

    /// The frame the upscaler and the GPU pass see: the logical frame with the glyphs the
    /// replacement font redraws taken out, or the logical frame itself.
    pub fn frame<'a>(&'a self, logical: &'a [u32]) -> &'a [u32] {
        if self.shown.is_empty() {
            logical
        } else {
            &self.clean
        }
    }

    /// Decide which recorded glyphs the frame still shows and take them out of a copy.
    pub(crate) fn prepare_text(&mut self, logical: &[u32]) {
        self.shown.clear();
        if self.text.cockpit_font && self.cockpit_font.is_none() {
            self.cockpit_font = TrueFont::new(epaint_default_fonts::UBUNTU_LIGHT, &[5; 96]).ok();
        }
        let outline = if self.text.cockpit_font {
            self.cockpit_font.as_ref().or(self.true_font.as_ref())
        } else {
            self.true_font.as_ref()
        };
        if (self.font.is_none() && outline.is_none()) || self.text.is_empty() {
            return;
        }
        let text = &self.text;
        for (index, glyph) in text.glyphs.iter().enumerate() {
            if glyph.pixels.is_empty() {
                if outline.is_some_and(|font| font.draws(glyph.code)) {
                    self.shown.push(index);
                }
                continue;
            }
            if !outline.is_some_and(|font| font.draws(glyph.code)) && self.font.is_none() {
                continue;
            }
            let pixels = &text.pixels[glyph.pixels.clone()];
            let still = pixels
                .iter()
                .filter(|(at, _, new)| logical.get(*at as usize) == Some(new))
                .count();
            if !pixels.is_empty() && still as f64 >= GLYPH_VISIBLE * pixels.len() as f64 {
                self.shown.push(index);
            }
        }
        if self.shown.is_empty() {
            return;
        }
        self.clean.clear();
        self.clean.extend_from_slice(logical);
        // Later glyphs over earlier ones: undo in reverse drawing order.
        for &index in self.shown.iter().rev() {
            let glyph = &text.glyphs[index];
            for &(at, old, new) in text.pixels[glyph.pixels.clone()].iter().rev() {
                if let Some(pixel) = self.clean.get_mut(at as usize) {
                    if *pixel == new {
                        *pixel = old;
                    }
                }
            }
        }
    }

    /// Draw the shown glyphs over `target` (the real font where it has them, else the
    /// atlas), then forget the text.
    pub fn finish(&mut self, target: &mut [u32], width: usize, rect: Rect) {
        self.finish_text(target, width, rect, false);
    }

    pub(crate) fn finish_text(
        &mut self,
        target: &mut [u32],
        width: usize,
        rect: Rect,
        layer: bool,
    ) {
        let text = std::mem::take(&mut self.text);
        let shown = std::mem::take(&mut self.shown);
        if rect.width == 0 || rect.height == 0 {
            return;
        }
        // Keep the diagram layout in logical coordinates and sample the PNG at display resolution.
        for ([x, y, w, h], art) in &text.diagram {
            let scale_x = rect.width as f64 / LOGICAL_WIDTH as f64;
            let scale_y = rect.height as f64 / LOGICAL_HEIGHT as f64;
            let left = (f64::from(*x) * scale_x).round() as isize;
            let top = (f64::from(*y) * scale_y).round() as isize;
            let right = (f64::from(x + w) * scale_x).round() as isize;
            let bottom = (f64::from(y + h) * scale_y).round() as isize;
            for dy in top.max(0)..bottom.min(rect.height as isize) {
                let sy = ((dy - top) * art.height as isize / (bottom - top)) as usize;
                for dx in left.max(0)..right.min(rect.width as isize) {
                    let sx = ((dx - left) * art.width as isize / (right - left)) as usize;
                    let i = 4 * (sy * art.width as usize + sx);
                    let colour =
                        u32::from_be_bytes([0, art.rgba[i], art.rgba[i + 1], art.rgba[i + 2]]);
                    let pixel = &mut target[(rect.y + dy as usize) * width + rect.x + dx as usize];
                    *pixel = crate::display::layer_mix(
                        *pixel,
                        colour,
                        u32::from(art.rgba[i + 3]) * 65536 / 255,
                        layer,
                    );
                }
            }
        }
        crate::glass_dash::draw_projection_text(&text.projection, target, width, rect, layer);
        let sx = rect.width as f64 / LOGICAL_WIDTH as f64;
        let sy = rect.height as f64 / LOGICAL_HEIGHT as f64;
        let mut outline = if text.cockpit_font {
            self.cockpit_font.as_mut().or(self.true_font.as_mut())
        } else {
            self.true_font.as_mut()
        };
        for index in shown {
            let glyph = &text.glyphs[index];
            if let Some(font) = outline.as_deref_mut().filter(|font| font.draws(glyph.code)) {
                font.draw(glyph, target, width, rect, layer);
                continue;
            }
            let Some(font) = self.font.as_ref() else {
                continue;
            };
            // The atlas cell's corner is one logical pixel up and left of the pen.
            let (cx, cy) = (f64::from(glyph.x - 1), f64::from(glyph.y - 1));
            let top = f64::from(glyph.top.max(glyph.y - 1).max(0));
            let bottom = f64::from(
                glyph
                    .bottom
                    .min(glyph.y - 1 + ATLAS_CELL[1] as i32)
                    .min(200),
            );
            let left = cx.max(0.0);
            let right = (cx + ATLAS_CELL[0] as f64).min(LOGICAL_WIDTH as f64);
            if bottom <= top || right <= left {
                continue;
            }
            let x0 = (left * sx).floor() as usize;
            let x1 = ((right * sx).ceil() as usize).min(rect.width);
            let y0 = (top * sy).floor() as usize;
            let y1 = ((bottom * sy).ceil() as usize).min(rect.height);
            for dy in y0..y1 {
                let fy = (dy as f64 + 0.5) / sy;
                if fy < top || fy >= bottom {
                    continue;
                }
                let row = (rect.y + dy) * width + rect.x;
                for dx in x0..x1 {
                    let fx = (dx as f64 + 0.5) / sx;
                    let coverage = font.coverage(glyph.code, fx - cx, fy - cy).min(65536);
                    if coverage == 0 {
                        continue;
                    }
                    if let Some(pixel) = target.get_mut(row + dx) {
                        *pixel = crate::display::layer_mix(*pixel, glyph.colour, coverage, layer);
                    }
                }
            }
        }
    }

    /// Draw semantic modern UI labels at the output resolution, without copying any
    /// classic dashboard pixels. The same chosen font is used as the flight HUD.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn overlay_text(
        &mut self,
        text: &str,
        position: (i32, i32),
        colour: u32,
        target: &mut [u32],
        width: usize,
        rect: Rect,
        layer: bool,
    ) {
        self.text = TextLayer::default();
        self.shown.clear();
        for (index, code) in text.bytes().enumerate() {
            self.text.glyphs.push(TextGlyph {
                code,
                x: position.0 + index as i32 * 4,
                y: position.1,
                advance: 4,
                colour,
                top: position.1 - 1,
                bottom: position.1 + 8,
                pixels: 0..0,
            });
            self.shown.push(index);
        }
        self.finish_text(target, width, rect, layer);
    }

    /// The edge-directed 4x image of a 320x200 logical frame (1280 by 800).
    pub fn upscale(&mut self, logical: &[u32]) -> &[u32] {
        let twice = scale2x(logical, LOGICAL_WIDTH, LOGICAL_HEIGHT);
        self.upscaled = scale2x(&twice, LOGICAL_WIDTH * 2, LOGICAL_HEIGHT * 2);
        &self.upscaled
    }

    /// Draw the logical frame into `rect` of `target` (a `width`-pixel-wide window buffer).
    /// With a replacement font the frame's glyphs are left out; [`Self::finish`] draws them
    /// after any later pass (the presenter's GPU pass sees [`Self::frame`]).
    pub fn render(&mut self, logical: &[u32], target: &mut [u32], width: usize, rect: Rect) {
        if logical.len() < LOGICAL_WIDTH * LOGICAL_HEIGHT || rect.width == 0 || rect.height == 0 {
            return;
        }
        self.prepare_text(logical);
        let clean = std::mem::take(&mut self.clean);
        let logical = if self.shown.is_empty() {
            logical
        } else {
            &clean
        };
        self.upscale(logical);
        crate::display::resample_linear(
            &self.upscaled,
            LOGICAL_WIDTH * UPSCALE,
            LOGICAL_HEIGHT * UPSCALE,
            target,
            width,
            rect,
        );
        // The cabin above, the console panel below.
        for band in [0, PANEL_TOP] {
            self.draw_backdrop(band, logical, target, width, rect);
        }
        self.clean = clean;
    }

    #[cfg(windows)]
    #[allow(clippy::type_complexity)]
    pub(crate) fn live_backdrop(
        &mut self,
        band: usize,
        logical: &[u32],
        rect: Rect,
    ) -> Option<(u64, std::ops::Range<usize>, &[u32], &[u32])> {
        let backdrop = Self::matching_backdrop(&mut self.backdrops, band, logical)?;
        let rows = backdrop.fit(rect);
        Some((
            backdrop.fitted_id,
            rows,
            &backdrop.original,
            &backdrop.fitted,
        ))
    }

    fn matching_backdrop<'a>(
        backdrops: &'a mut [Backdrop],
        band: usize,
        logical: &[u32],
    ) -> Option<&'a mut Backdrop> {
        backdrops
            .iter_mut()
            .filter(|backdrop| backdrop.top == band)
            .filter_map(|backdrop| Some((backdrop.matches(logical)?, backdrop)))
            .max_by_key(|(count, _)| *count)
            .map(|(_, backdrop)| backdrop)
    }

    /// Where the frame shows replaced art in the band starting at logical row `band`, blend
    /// the art over the upscaled frame. The art is recognised when at least a quarter of its
    /// detail is still visible; the mask is sampled bilinearly in the frame's own coordinates,
    /// so the art meets the text and shapes drawn over it with the same smooth edge the
    /// upscaled frame has.
    fn draw_backdrop(
        &mut self,
        band: usize,
        logical: &[u32],
        target: &mut [u32],
        width: usize,
        rect: Rect,
    ) {
        let Some(backdrop) = Self::matching_backdrop(&mut self.backdrops, band, logical) else {
            return;
        };
        let first_row = band * LOGICAL_WIDTH;
        let rows = backdrop.fit(rect);
        let fitted = &backdrop.fitted;
        let band_rows = backdrop.rows();
        self.mask.clear();
        self.mask.extend(
            logical[first_row..][..LOGICAL_WIDTH * band_rows]
                .iter()
                .zip(&backdrop.original)
                .map(|(shown, art)| u8::from(shown == art)),
        );
        let first = rows.start;
        let last = rows.end;
        let columns: Vec<_> = (0..rect.width)
            .map(|dx| linear_row(dx, rect.width, LOGICAL_WIDTH))
            .collect();
        let shown = &self.mask;
        let mask = |x: usize, y: usize| {
            if (band..band + band_rows).contains(&y) {
                u32::from(shown[(y - band) * LOGICAL_WIDTH + x]) << 16
            } else {
                0
            }
        };
        let lerp = |a: u32, b: u32, weight: u32| {
            ((u64::from(a) * u64::from(65536 - weight) + u64::from(b) * u64::from(weight)) >> 16)
                as u32
        };
        for dy in first..last {
            let (y0, y1, fy) = linear_row(dy, rect.height, LOGICAL_HEIGHT);
            let row = (rect.y + dy) * width + rect.x;
            let Some(destination) = target.get_mut(row..row + rect.width) else {
                continue;
            };
            let art = &fitted[(dy - first) * rect.width..][..rect.width];
            for ((pixel, &(x0, x1, fx)), &replacement) in
                destination.iter_mut().zip(&columns).zip(art)
            {
                let top = lerp(mask(x0, y0), mask(x1, y0), fx);
                let bottom = lerp(mask(x0, y1), mask(x1, y1), fx);
                let alpha = lerp(top, bottom, fy);
                if alpha > 0 {
                    *pixel = mix(*pixel, replacement, alpha);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_arrow_glyphs_are_drawn_smoothly() {
        let rect = Rect {
            x: 0,
            y: 0,
            width: LOGICAL_WIDTH * 6,
            height: LOGICAL_HEIGHT * 6,
        };
        for code in 125..=128 {
            let glyph = TextGlyph {
                code,
                x: 20,
                y: 20,
                advance: 8,
                colour: 0x00ff_ffff,
                top: 0,
                bottom: 200,
                pixels: 0..0,
            };
            let mut target = vec![0u32; rect.width * rect.height];
            draw_arrow(
                arrow(code).unwrap(),
                &glyph,
                &mut target,
                rect.width,
                rect,
                false,
            );
            let solid = target.iter().filter(|p| **p == 0x00ff_ffff).count();
            let soft = target
                .iter()
                .filter(|p| **p != 0 && **p != 0x00ff_ffff)
                .count();
            assert!(solid > 200 && soft > 20, "{code}: {solid} {soft}");
        }
    }

    #[test]
    fn flat_areas_and_single_pixels_are_unchanged() {
        // A flat image stays flat; a lone pixel becomes a 2x2 block (no neighbours agree).
        let mut image = vec![1u32; 9];
        image[4] = 7;
        let out = scale2x(&image, 3, 3);
        assert_eq!(out.len(), 36);
        let at = |x: usize, y: usize| out[y * 6 + x];
        for (x, y) in [(2, 2), (3, 2), (2, 3), (3, 3)] {
            assert_eq!(at(x, y), 7);
        }
        assert_eq!(out.iter().filter(|p| **p == 7).count(), 4);
    }

    #[test]
    fn a_staircase_becomes_a_diagonal() {
        // A diagonal step:
        //   1 0
        //   0 0   the top-left pixel's bottom-right corner stays 1, the zeros next to it fill
        // corners where their own neighbours agree, cutting the step diagonally.
        let image = [
            1, 1, 0, //
            1, 0, 0, //
            0, 0, 0,
        ];
        let out = scale2x(&image, 3, 3);
        let at = |x: usize, y: usize| out[y * 6 + x];
        // The centre pixel (0) has its top-left corner taken by the 1s above and left.
        assert_eq!(at(2, 2), 1);
        assert_eq!(at(3, 2), 0);
        assert_eq!(at(2, 3), 0);
        // No colour is invented.
        assert!(out.iter().all(|p| *p == 0 || *p == 1));
    }

    #[test]
    fn area_resize_averages_and_enlarges() {
        let image = [0x000000, 0xff0000, 0x00ff00, 0x0000ff];
        assert_eq!(resize_area(&image, 2, 2, (1, 1)), vec![0x404040]);
        assert_eq!(
            resize_area(&image, 2, 2, (4, 4))[..4],
            [0, 0, 0xff0000, 0xff0000]
        );
    }

    #[test]
    fn a_replaced_cabin_shows_its_art_except_where_the_game_drew_over_it() {
        // Art with detail: alternate columns of two dark greys.
        let original: Vec<u32> = (0..LOGICAL_WIDTH * CABIN_ROWS)
            .map(|i| if i % 2 == 0 { 0x101010 } else { 0x111111 })
            .collect();
        let art = vec![0xabcdef; 640 * 316];
        let mut renderer = ModernRenderer::new();
        renderer
            .backdrops
            .push(Backdrop::new("cabin0", 0, original.clone(), art, (640, 316)).unwrap());
        let mut logical = vec![0x202020; LOGICAL_WIDTH * LOGICAL_HEIGHT];
        logical[..LOGICAL_WIDTH * CABIN_ROWS].copy_from_slice(&original);
        // A block of "text" over the cabin.
        for y in 40..60 {
            logical[y * LOGICAL_WIDTH + 100..y * LOGICAL_WIDTH + 140].fill(0xffffff);
        }
        let rect = Rect {
            x: 0,
            y: 0,
            width: 1280,
            height: 800,
        };
        let mut target = vec![0; 1280 * 800];
        renderer.render(&logical, &mut target, 1280, rect);
        // Inside the cabin (away from the bilinear edge of the alternating art).
        assert_eq!(target[10 * 1280 + 10] & 0xffffff, 0xabcdef);
        assert_eq!(target[200 * 1280 + 480], 0xffffff);
        assert_eq!(target[780 * 1280 + 10], 0x202020);

        // A frame that does not show the cabin is left alone, even a flat one in
        // one of the cabin's own colours.
        for flat in [0x303030, 0x101010] {
            let other = vec![flat; LOGICAL_WIDTH * LOGICAL_HEIGHT];
            renderer.render(&other, &mut target, 1280, rect);
            assert_eq!(target[10 * 1280 + 10], flat);
        }
    }

    #[test]
    fn a_replaced_panel_shows_below_the_view_and_not_under_the_scanner() {
        // A panel with detail below a flat view, a "scanner" drawn over part of it.
        let original: Vec<u32> = (0..LOGICAL_WIDTH * PANEL_ROWS)
            .map(|i| if i % 2 == 0 { 0x101010 } else { 0x111111 })
            .collect();
        let mut renderer = ModernRenderer::new();
        renderer.backdrops.push(
            Backdrop::new(
                "console panel",
                PANEL_TOP,
                original.clone(),
                vec![0xabcdef; 640 * 84],
                (640, 84),
            )
            .unwrap(),
        );
        let mut logical = vec![0x202020; LOGICAL_WIDTH * LOGICAL_HEIGHT];
        logical[PANEL_TOP * LOGICAL_WIDTH..].copy_from_slice(&original);
        for y in 170..190 {
            logical[y * LOGICAL_WIDTH + 100..y * LOGICAL_WIDTH + 140].fill(0xffffff);
        }
        let rect = Rect {
            x: 0,
            y: 0,
            width: 1280,
            height: 800,
        };
        let mut target = vec![0; 1280 * 800];
        renderer.render(&logical, &mut target, 1280, rect);
        assert_eq!(target[790 * 1280 + 10] & 0xffffff, 0xabcdef);
        assert_eq!(target[720 * 1280 + 480], 0xffffff);
        // The view above is not touched.
        assert_eq!(target[100 * 1280 + 10], 0x202020);
    }

    #[test]
    fn the_main_font_codes_are_ascii_with_european_letters_and_game_symbols() {
        assert_eq!(character(b'A'), Some('A'));
        assert_eq!(character(b'z'), Some('z'));
        assert_eq!(character(b'0'), Some('0'));
        assert_eq!(character(38), Some('ö'));
        assert_eq!(character(93), Some('ß'));
        assert_eq!(character(131), Some('é'));
        assert_eq!(character(141), Some('A'));
        // h⁻¹, s⁻¹, the arrows and the box are the game's own.
        for code in 123..=129 {
            assert_eq!(character(code), None, "code {code}");
        }
        assert_eq!(
            (unit(123), unit(124), unit(125)),
            (Some('h'), Some('s'), None)
        );
    }

    #[test]
    fn the_font_codes_round_trip_and_8_bit_text_decodes_to_unicode() {
        for byte in 0..=u8::MAX {
            if let Some(letter) = character(byte) {
                assert_eq!(
                    character(code(letter).unwrap()),
                    Some(letter),
                    "byte {byte}"
                );
            }
        }
        assert_eq!(code('é'), Some(131));
        assert_eq!(text(b"du Pr\x83s"), "du Prés");
        // A code with no character (an arrow slot) keeps its original byte.
        assert_eq!(text(&[0x7b]), "{");
    }

    /// With a real font on this machine (Windows' Bahnschrift or Segoe UI), a glyph is drawn in
    /// its colour inside the original's place: its advance across, its rows down, clipped to
    /// its clip rows. Skipped where neither font is installed.
    #[test]
    fn a_real_font_draws_each_glyph_in_the_originals_place() {
        let Some(bytes) = font_candidates(Path::new("no-such-export"), None)
            .iter()
            .find_map(|path| std::fs::read(path).ok())
        else {
            eprintln!("no real font installed; skipped");
            return;
        };
        let advances = vec![5u8; 116];
        let mut font = TrueFont::new(&bytes, &advances).unwrap();
        assert!(font.draws(b'H') && font.draws(123) && font.draws(125) && !font.draws(129));
        let rect = Rect {
            x: 0,
            y: 0,
            width: 1280,
            height: 800,
        };
        let mut glyph = TextGlyph {
            code: b'H',
            x: 100,
            y: 50,
            advance: 5,
            colour: 0xff0000,
            top: 0,
            bottom: 200,
            pixels: 0..0,
        };
        let mut target = vec![0u32; 1280 * 800];
        font.draw(&glyph, &mut target, 1280, rect, false);
        let painted: Vec<(usize, usize)> = (0..1280 * 800)
            .filter(|&i| target[i] != 0)
            .map(|i| (i % 1280, i / 1280))
            .collect();
        assert!(!painted.is_empty());
        // 4 window pixels a logical pixel: the advance is x 400..420, the rows y 200..228
        // (seven rows of capitals over the baseline at row 7).
        assert!(painted
            .iter()
            .all(|&(x, y)| (398..422).contains(&x) && (200..229).contains(&y)));
        assert!(painted
            .iter()
            .any(|&(x, y)| target[y * 1280 + x] == 0xff0000));
        // Clipped to rows 50..52: only the glyph's top two rows' worth shows.
        glyph.bottom = 52;
        target.fill(0);
        font.draw(&glyph, &mut target, 1280, rect, false);
        assert!((0..1280 * 800).all(|i| target[i] == 0 || i / 1280 < 208));
    }

    #[test]
    fn diagram_preserves_detail_inside_one_logical_pixel() {
        let mut renderer = ModernRenderer::new();
        renderer.set_text(TextLayer {
            diagram: vec![(
                [1, 1, 1, 1],
                ffe_render::ColourMap {
                    width: 2,
                    height: 1,
                    rgba: vec![255, 0, 0, 255, 0, 255, 0, 255].into(),
                    ..Default::default()
                },
            )],
            ..Default::default()
        });
        let mut target = vec![0; 640 * 400];
        renderer.finish_text(
            &mut target,
            640,
            Rect {
                x: 0,
                y: 0,
                width: 640,
                height: 400,
            },
            true,
        );
        assert_eq!(&target[1282..1284], &[0xffff0000, 0xff00ff00]);
    }

    #[test]
    fn a_replacement_font_redraws_glyphs_and_removes_the_originals() {
        // A 2x atlas whose every cell is solid white.
        let atlas = vec![0xffff_ffff; 320 * 176];
        let mut renderer = ModernRenderer::new();
        renderer.font = HdFont::new(atlas, (320, 176));
        assert!(renderer.font.is_some());
        let mut logical = vec![0x000000; LOGICAL_WIDTH * LOGICAL_HEIGHT];
        // One glyph pixel at (100, 50), drawn in red over black.
        logical[50 * LOGICAL_WIDTH + 100] = 0xff0000;
        renderer.set_text(TextLayer {
            glyphs: vec![TextGlyph {
                code: b'A',
                x: 100,
                y: 50,
                advance: 5,
                colour: 0xff0000,
                top: 0,
                bottom: 200,
                pixels: 0..1,
            }],
            pixels: vec![((50 * LOGICAL_WIDTH + 100) as u32, 0x000000, 0xff0000)],
            cockpit_font: false,
            diagram: Vec::new(),
            projection: Vec::new(),
        });
        let rect = Rect {
            x: 0,
            y: 0,
            width: 1280,
            height: 800,
        };
        let mut target = vec![0; 1280 * 800];
        renderer.render(&logical, &mut target, 1280, rect);
        // The upscaler saw the frame without the glyph.
        assert_eq!(renderer.frame(&logical)[50 * LOGICAL_WIDTH + 100], 0);
        renderer.finish(&mut target, 1280, rect);
        // The atlas cell covers the glyph's 10x11 cell from (99, 49) in red.
        assert_eq!(target[(52 * 4) * 1280 + 103 * 4], 0xff0000);
        // Outside the cell stays black.
        assert_eq!(target[(70 * 4) * 1280 + 103 * 4], 0);
    }

    #[test]
    fn the_mode_parses_and_flips() {
        assert_eq!(Graphics::default(), Graphics::Classic);
        assert_eq!(Graphics::from_key("modern"), Some(Graphics::Modern));
        assert_eq!(Graphics::from_key("fancy"), None);
        assert_eq!(Graphics::Classic.flipped(), Graphics::Modern);
        assert_eq!(Graphics::Modern.key(), "modern");
    }

    #[test]
    fn the_fonts_put_the_chosen_one_first_and_agency_fb_by_default() {
        let names = |font| {
            font_candidates(Path::new("no-such-export"), font)
                .iter()
                .map(|path| {
                    path.file_name()
                        .unwrap()
                        .to_string_lossy()
                        .to_ascii_lowercase()
                })
                .collect::<Vec<String>>()
        };
        // Agency FB is the default.
        assert_eq!(names(None)[0], "agencyr.ttf");
        // A chosen font moves to the front.
        let chosen = names(Some("bahnschrift.ttf"));
        assert_eq!(chosen[0], "bahnschrift.ttf");
        assert!(chosen.contains(&"agencyr.ttf".to_owned()));
        // Display names resolve to their Windows file name.
        assert_eq!(font_by_name("agency fb"), Some("AGENCYR.TTF"));
        assert_eq!(font_by_name("Eras"), Some("ERASMD.TTF"));
        assert_eq!(font_by_name("nonsense"), None);
    }
}
