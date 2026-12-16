//! The two pictures on the launcher's Play page: a ship, a station and a
//! hyperspace cloud, posed with the built-in intro's pieces and drawn by Classic and by Modern from the player's own files.
//!
//! `ffe-rs --launcher-pictures OUT --game DIR [--ffed3d DIR]` writes
//! `classic.png` and `modern.png` (`modern-preview.png` without the art pack)
//! into OUT and exits. No window opens. The pictures are made on the player's
//! machine and are never shipped.

use crate::display::Rect;
use crate::indexed::{LOGICAL_HEIGHT, LOGICAL_WIDTH};
use crate::model_viewer::ModelViewer;
use crate::modern3d::Gpu3d;
use crate::screen::{Flyby, Screen};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const FLAG: &str = "--launcher-pictures";

/// The rows of the 200-line frame a picture keeps: the view above the console,
/// cut to the shape of a launcher tile.
const TOP: usize = 22;
const ROWS: usize = 134;
/// Modern draws at this many times the original's size.
const SCALE: usize = 3;

/// Make the pictures if `args` asks for them; `None` for any other start.
pub fn answer<I>(args: I) -> Option<Result<(), String>>
where
    I: IntoIterator<Item = OsString>,
{
    let mut args = args.into_iter();
    if args.next()? != FLAG {
        return None;
    }
    Some(parse(args).and_then(|(out, game, art)| render(&game, art.as_deref(), &out)))
}

type Request = (PathBuf, PathBuf, Option<PathBuf>);

fn parse(mut args: impl Iterator<Item = OsString>) -> Result<Request, String> {
    let out = args.next().ok_or("--launcher-pictures needs a folder")?;
    let (mut game, mut art) = (None, None);
    while let Some(flag) = args.next() {
        let slot = if flag == "--game" {
            &mut game
        } else if flag == "--ffed3d" {
            &mut art
        } else {
            return Err(format!("Unknown argument {}", flag.to_string_lossy()));
        };
        *slot = Some(PathBuf::from(args.next().ok_or("A folder is missing")?));
    }
    Ok((out.into(), game.ok_or("--game is required")?, art))
}

fn render(game: &Path, art: Option<&Path>, out: &Path) -> Result<(), String> {
    ffe_core::earth::set_enabled(true);
    let bytes = ffe_tools::cache::build_bytes(game).map_err(|error| error.to_string())?;
    let cache = Arc::new(ffe_content::read(&bytes)?);
    std::fs::create_dir_all(out).map_err(|error| error.to_string())?;
    let viewer = ModelViewer::new(&cache)?;

    let mut screen = Screen::new(&cache)?;
    let intro = Flyby::new(cache.clone())?;
    screen.draw_flyby_still(&intro, Some(&viewer), false)?;
    let frame = &screen.logical_pixels()[..LOGICAL_WIDTH * LOGICAL_HEIGHT];
    write(
        &out.join("classic.png"),
        LOGICAL_WIDTH,
        &frame[TOP * LOGICAL_WIDTH..(TOP + ROWS) * LOGICAL_WIDTH],
    )?;

    let mut gpu = Gpu3d::new();
    let art = art.is_some_and(|art| gpu.set_ffed3d_dir(art));
    let name = if art {
        "modern.png"
    } else {
        "modern-preview.png"
    };
    let mut screen = Screen::new(&cache)?;
    let intro = Flyby::new(cache.clone())?;
    screen.enable_streamed_terrain(cache.clone());
    screen.capture = true;
    screen.draw_flyby_still(&intro, Some(&viewer), art)?;
    let world = screen.world().ok_or("Modern had nothing to draw")?;
    let (width, height) = (LOGICAL_WIDTH * SCALE, LOGICAL_HEIGHT * SCALE);
    let mut pixels = vec![0; width * height];
    let all = Rect {
        x: 0,
        y: 0,
        width,
        height,
    };
    let frame = &screen.logical_pixels()[..LOGICAL_WIDTH * LOGICAL_HEIGHT];
    gpu.render(frame, world, &mut pixels, width, all)?;
    write(
        &out.join(name),
        width,
        &pixels[TOP * SCALE * width..(TOP + ROWS) * SCALE * width],
    )
}

/// A PNG of `0x00RRGGBB` pixels, put in place only once it is complete.
fn write(path: &Path, width: usize, pixels: &[u32]) -> Result<(), String> {
    let rgb: Vec<u8> = pixels
        .iter()
        .flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8])
        .collect();
    let partial = path.with_extension("part");
    let file = std::fs::File::create(&partial).map_err(|error| error.to_string())?;
    let mut encoder = png::Encoder::new(file, width as u32, (pixels.len() / width) as u32);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .and_then(|mut writer| writer.write_image_data(&rgb))
        .map_err(|error| error.to_string())?;
    std::fs::rename(&partial, path).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<OsString> {
        list.iter().map(OsString::from).collect()
    }

    #[test]
    fn only_its_own_flag_is_answered() {
        assert!(answer(args(&["--game", "x"])).is_none());
        assert!(answer(args(&[])).is_none());
        assert!(answer(args(&[FLAG])).is_some_and(|result| result.is_err()));
        assert!(answer(args(&[FLAG, "out"])).is_some_and(|result| result.is_err()));
    }
}
