//! Modern graphics' loading screen, drawn at the window's own size.
//!
//! It is the launcher's artwork, so the two look alike: its logo, ship, planet
//! and ribbons. The picture is part of the program, so it is ready before any of
//! the game's art or the GPU renderer is. It is scaled once for each window size;
//! only the light under the status line moves.

use image::imageops;
use std::time::Instant;

const ART: &[u8] = include_bytes!("../../ffe-launcher/assets/background.jpg");
/// The launcher's cream and cyan.
const CREAM: [f32; 3] = [246.0, 245.0, 237.0];
const CYAN: [f32; 3] = [0.0, 169.0, 230.0];
/// What shows round the artwork in a window of another shape.
const SURROUND: [f32; 3] = [3.0, 8.0, 9.0];
const STATUS: &str = "LOADING";
/// The status line's middle and baseline, and its light, in the artwork.
const STATUS_AT: [f32; 2] = [768.0, 772.0];
const LIGHT_Y: f32 = 806.0;

/// The screen and the picture it last made.
#[derive(Default)]
pub struct LoadingScreen {
    size: (usize, usize),
    still: Vec<u32>,
    frame: Vec<u32>,
    started: Option<Instant>,
}

impl LoadingScreen {
    /// This moment's picture, `width * height` opaque `0xAARRGGBB` pixels.
    pub fn frame(&mut self, width: usize, height: usize) -> &[u32] {
        let seconds = self
            .started
            .get_or_insert_with(Instant::now)
            .elapsed()
            .as_secs_f32();
        self.at(width, height, seconds)
    }

    fn at(&mut self, width: usize, height: usize, seconds: f32) -> &[u32] {
        if self.size != (width, height) {
            self.size = (width, height);
            self.still = still(width, height);
        }
        self.frame.clone_from(&self.still);
        progress(&mut self.frame, width, height, seconds);
        &self.frame
    }
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn pack(colour: [f32; 3]) -> u32 {
    let [r, g, b] = colour.map(|v| v.clamp(0.0, 255.0) as u32);
    0xff00_0000 | (r << 16) | (g << 8) | b
}

fn unpack(pixel: u32) -> [f32; 3] {
    [16, 8, 0].map(|shift| ((pixel >> shift) & 0xff) as f32)
}

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

/// Where the artwork lands in a window: a point of it is at
/// `left + x * across`, `top + y * down`.
#[derive(Clone, Copy)]
struct Layout {
    left: f32,
    top: f32,
    across: f32,
    down: f32,
}

/// The artwork's own size.
const SIZE: [f32; 2] = [1536.0, 1024.0];

/// Fill the window where its shape allows: give a tenth of stretch, then crop a
/// little (more of the foot than of the head), and leave a surround only on
/// shapes far from the artwork's.
fn layout(width: usize, height: usize) -> Layout {
    let (width, height) = (width as f32, height as f32);
    let stretch = (width / height * SIZE[1] / SIZE[0]).clamp(0.95, 1.1);
    let wide = width / (SIZE[0] * stretch);
    let tall = height / SIZE[1];
    let down = wide.max(tall).min(wide.min(tall) * 1.14);
    let across = down * stretch;
    let spare = [width - SIZE[0] * across, height - SIZE[1] * down];
    Layout {
        // Cropped sides lose more of the right, so the logo stays clear.
        left: spare[0] * if spare[0] < 0.0 { 0.3 } else { 0.5 },
        top: spare[1] * 0.35,
        across,
        down,
    }
}

/// The launcher's bold face, or any the system has.
fn font() -> Option<fontdue::Font> {
    let read =
        |bytes: &[u8]| fontdue::Font::from_bytes(bytes, fontdue::FontSettings::default()).ok();
    let windows = std::env::var_os("WINDIR")
        .map_or_else(|| std::path::PathBuf::from(r"C:\Windows"), Into::into)
        .join("Fonts");
    std::iter::once("segoeuib.ttf")
        .chain(crate::modern::FONTS.iter().map(|(_, file)| *file))
        .filter_map(|file| std::fs::read(windows.join(file)).ok())
        .find_map(|bytes| read(&bytes))
        .or_else(|| read(epaint_default_fonts::UBUNTU_LIGHT))
}

/// "LOADING", spaced out in the launcher's cream.
fn status(frame: &mut [u32], width: usize, height: usize) {
    let Some(font) = font() else { return };
    let layout = layout(width, height);
    let size = (30.0 * layout.down).max(12.0);
    let spacing = 0.42 * size;
    let total: f32 = STATUS
        .chars()
        .map(|c| font.metrics(c, size).advance_width + spacing)
        .sum();
    let mut pen = layout.left + STATUS_AT[0] * layout.across - (total - spacing) * 0.5;
    let baseline = (layout.top + STATUS_AT[1] * layout.down).round() as i32;
    for c in STATUS.chars() {
        let (metrics, bitmap) = font.rasterize(c, size);
        let left = (pen + metrics.xmin as f32).round() as i32;
        let top = baseline - metrics.ymin - metrics.height as i32;
        for (index, &value) in bitmap.iter().enumerate() {
            let x = left + (index % metrics.width.max(1)) as i32;
            let y = top + (index / metrics.width.max(1)) as i32;
            if x >= 0 && y >= 0 && (x as usize) < width && (y as usize) < height {
                let at = y as usize * width + x as usize;
                let alpha = f32::from(value) / 255.0;
                frame[at] = pack(mix(unpack(frame[at]), CREAM, alpha));
            }
        }
        pen += metrics.advance_width + spacing;
    }
}

fn still(width: usize, height: usize) -> Vec<u32> {
    let mut frame = vec![pack(SURROUND); width * height];
    let Ok(art) = image::load_from_memory_with_format(ART, image::ImageFormat::Jpeg) else {
        status(&mut frame, width, height);
        return frame;
    };
    let art = art.to_rgb8();
    let layout = layout(width, height);
    let wide = ((SIZE[0] * layout.across).round() as u32).max(1);
    let tall = ((SIZE[1] * layout.down).round() as u32).max(1);
    let art = imageops::resize(&art, wide, tall, imageops::FilterType::CatmullRom);
    let (left, top) = (layout.left.round() as i64, layout.top.round() as i64);
    // An edge that stops short of the window's fades into the surround.
    let fade = |at: u32, long: u32, start: i64, room: usize| {
        let reach = long as f32 * 0.08;
        let mut weight = 1.0;
        if start > 0 {
            weight *= smooth(at as f32 / reach);
        }
        if start + i64::from(long) < room as i64 {
            weight *= smooth((long - 1 - at) as f32 / reach);
        }
        weight
    };
    for (index, pixel) in frame.iter_mut().enumerate() {
        let x = (index % width) as i64 - left;
        let y = (index / width) as i64 - top;
        if x < 0 || y < 0 || x >= i64::from(wide) || y >= i64::from(tall) {
            continue;
        }
        let (x, y) = (x as u32, y as u32);
        let weight = fade(x, wide, left, width) * fade(y, tall, top, height);
        *pixel = pack(mix(SURROUND, art.get_pixel(x, y).0.map(f32::from), weight));
    }
    status(&mut frame, width, height);
    frame
}

/// The track under the status line, with a light running along it.
fn progress(frame: &mut [u32], width: usize, height: usize, seconds: f32) {
    let layout = layout(width, height);
    let long = (320.0 * layout.across).max(120.0).min(width as f32);
    let thick = ((4.0 * layout.down).round() as usize).max(2);
    let left = (layout.left + STATUS_AT[0] * layout.across - long * 0.5).max(0.0);
    let top = (layout.top + LIGHT_Y * layout.down).max(0.0) as usize;
    let head = (seconds * 0.55 + 0.5).fract() * 1.5 - 0.25;
    for y in top..(top + thick).min(height) {
        for x in left as usize..((left + long) as usize).min(width) {
            let along = (x as f32 - left) / long;
            let light = (-((along - head) / 0.13).powi(2)).exp();
            // The ends of the track fade into the picture.
            let ends = smooth(along.min(1.0 - along) * 8.0);
            let alpha = ends * (0.28 + 0.72 * light);
            let tone = mix(CYAN, CREAM, light * light);
            frame[y * width + x] = pack(mix(unpack(frame[y * width + x]), tone, alpha));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_fills_any_window_with_the_logo_and_only_the_light_moves() {
        let mut screen = LoadingScreen::default();
        for (width, height) in [(960, 540), (640, 480), (400, 700)] {
            let first = screen.at(width, height, 0.0).to_vec();
            assert_eq!(first.len(), width * height);
            assert!(first.iter().all(|pixel| pixel >> 24 == 0xff));
            // The logo's white lettering is all inside the window.
            let layout = layout(width, height);
            let x = |art: f32| (layout.left + art * layout.across) as usize;
            let y = |art: f32| (layout.top + art * layout.down) as usize;
            assert!(x(95.0) < width && x(700.0) < width);
            let white = (y(120.0)..y(235.0))
                .flat_map(|row| (x(95.0)..x(700.0)).map(move |column| row * width + column))
                .filter(|&at| unpack(first[at]).iter().all(|&v| v > 190.0))
                .count();
            let area = (x(700.0) - x(95.0)) * (y(235.0) - y(120.0));
            assert!(white * 5 > area, "{width}x{height}: {white} of {area}");
            let later = screen.at(width, height, 0.6).to_vec();
            let rows: Vec<usize> = (0..first.len())
                .filter(|&i| first[i] != later[i])
                .map(|i| i / width)
                .collect();
            let (low, high) = (rows.iter().min(), rows.iter().max());
            assert!(low.is_some_and(|&row| row >= y(LIGHT_Y)));
            assert!(high.is_some_and(|&row| row <= y(LIGHT_Y + 12.0)));
        }
        assert!(screen.at(1, 1, 0.0).len() == 1);
    }

    /// `FFE_LOADING_SHOT=DIR` writes the screen at common sizes to look at.
    #[test]
    fn pictures_for_the_eye() {
        let Some(dir) = std::env::var_os("FFE_LOADING_SHOT") else {
            return;
        };
        let dir = std::path::PathBuf::from(dir);
        for (width, height) in [(1920, 1080), (1280, 960), (3440, 1440)] {
            let mut screen = LoadingScreen::default();
            let started = Instant::now();
            let frame = screen.at(width, height, 0.0);
            eprintln!("{width}x{height} in {:?}", started.elapsed());
            let mut bytes = format!("P6\n{width} {height}\n255\n").into_bytes();
            for pixel in frame {
                bytes.extend_from_slice(&pixel.to_be_bytes()[1..]);
            }
            std::fs::write(dir.join(format!("loading-{width}x{height}.ppm")), bytes).unwrap();
        }
    }
}
