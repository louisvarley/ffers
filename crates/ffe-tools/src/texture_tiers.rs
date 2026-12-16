//! Smaller copies of the big textures under `assets/Props` and `assets/Cargo`.
//!
//! The GPU keeps city art at 2048 pixels at most (the large array) and everything else at 512,
//! so a 4096 source is only ever shown after being shrunk, and the game would otherwise decode
//! the full file and shrink it on every load. `ffe-tools texture-tiers` writes the shrunk copies
//! once, beside each source as `<name>_2048.png`, `<name>_1024.png` and `<name>_512.png`, and
//! lists the ones for a manifest's `maps` under `texture_tiers`. The game takes the smallest copy
//! that is still large enough for what it is building.
//!
//! It is deterministic and safe to rerun: a copy that exists and is newer than its source is left
//! alone, and a manifest tier that already exists is not touched. New models go through the same
//! command, so the copies are part of adding art.

use ffe_content::model_art::ObjectArt;
use image::{imageops::FilterType, DynamicImage, ImageFormat};
use std::path::{Path, PathBuf};

/// Sizes written, largest first. A source gets a copy for each tier below its longest edge.
pub const TIERS: [u32; 3] = [2048, 1024, 512];

pub struct Options {
    pub assets: PathBuf,
    pub dry_run: bool,
    /// Make the copies again even if they are up to date.
    pub force: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            assets: PathBuf::from("assets"),
            dry_run: false,
            force: false,
        }
    }
}

#[derive(Default, Debug, PartialEq)]
pub struct Report {
    pub sources: usize,
    pub written: usize,
    pub up_to_date: usize,
    pub manifests_changed: usize,
    pub unreadable: Vec<String>,
}

/// `name_2048.png` for `name.png` (or `.jpg`).
pub fn tier_name(file_name: &str, tier: u32) -> String {
    let stem = file_name
        .rsplit_once('.')
        .map_or(file_name, |(stem, _)| stem);
    format!("{stem}_{tier}.png")
}

/// Whether the file is one of this tool's own copies.
fn is_copy(stem: &str) -> bool {
    TIERS.iter().any(|tier| stem.ends_with(&format!("_{tier}")))
}

fn is_image(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg"))
}

fn walk(folder: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        if path.is_dir() {
            walk(&path, out);
        } else if is_image(&path) {
            out.push(path);
        }
    }
}

/// The picture shrunk to `tier` on its longest edge, as RGB or RGBA 8-bit (what the game reads).
fn shrink(picture: &DynamicImage, tier: u32) -> DynamicImage {
    let (width, height) = (picture.width(), picture.height());
    let longest = width.max(height);
    let size = |edge: u32| (u64::from(edge) * u64::from(tier) / u64::from(longest)).max(1) as u32;
    let (width, height) = (size(width), size(height));
    if picture.color().has_alpha() {
        DynamicImage::ImageRgba8(image::imageops::resize(
            &picture.to_rgba8(),
            width,
            height,
            FilterType::Lanczos3,
        ))
    } else {
        DynamicImage::ImageRgb8(image::imageops::resize(
            &picture.to_rgb8(),
            width,
            height,
            FilterType::Lanczos3,
        ))
    }
}

fn newer(source: &Path, copy: &Path) -> bool {
    match (
        source.metadata().and_then(|m| m.modified()),
        copy.metadata().and_then(|m| m.modified()),
    ) {
        (Ok(source), Ok(copy)) => copy >= source,
        _ => false,
    }
}

/// Make the copies of one source image. Returns the tiers that now exist.
fn make_copies(source: &Path, options: &Options, report: &mut Report) -> Vec<u32> {
    let Ok((width, height)) = image::image_dimensions(source) else {
        report.unreadable.push(source.display().to_string());
        return Vec::new();
    };
    let longest = width.max(height);
    let file = source.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let mut tiers = Vec::new();
    let mut picture = None;
    for tier in TIERS.into_iter().filter(|&tier| tier < longest) {
        let copy = source.with_file_name(tier_name(file, tier));
        if !options.force && newer(source, &copy) {
            report.up_to_date += 1;
            tiers.push(tier);
            continue;
        }
        if options.dry_run {
            report.written += 1;
            tiers.push(tier);
            continue;
        }
        if picture.is_none() {
            picture = image::open(source).ok();
        }
        let Some(full) = picture.as_ref() else {
            report.unreadable.push(source.display().to_string());
            return tiers;
        };
        if shrink(full, tier)
            .save_with_format(&copy, ImageFormat::Png)
            .is_ok()
        {
            report.written += 1;
            tiers.push(tier);
        } else {
            report.unreadable.push(copy.display().to_string());
        }
    }
    tiers
}

/// The manifest's folder for relative map paths: its library's, else its own.
fn map_root(assets: &Path, folder: &Path, art: &ObjectArt) -> PathBuf {
    art.library.as_ref().map_or_else(
        || folder.to_path_buf(),
        |name| assets.join("Props/_sources").join(name),
    )
}

/// The text to append to a manifest so its `maps` have `texture_tiers` for each tier that exists.
fn manifest_additions(art: &ObjectArt, root: &Path) -> String {
    let mut out = String::new();
    for tier in TIERS {
        // A tier the manifest already names is the author's to keep.
        if art.texture_tiers.contains_key(&tier.to_string()) {
            continue;
        }
        let mut lines = String::new();
        for (role, path) in &art.maps {
            let (directory, file) = path.rsplit_once('/').unwrap_or(("", path));
            let copy = tier_name(file, tier);
            let relative = if directory.is_empty() {
                copy.clone()
            } else {
                format!("{directory}/{copy}")
            };
            if root.join(&relative).is_file() {
                lines.push_str(&format!("{role} = \"{relative}\"\n"));
            }
        }
        if !lines.is_empty() {
            out.push_str(&format!("\n[texture_tiers.{tier}]\n{lines}"));
        }
    }
    out
}

/// Make the copies for every large texture under Props and Cargo, then update manifests.
pub fn run(options: &Options) -> Result<Report, String> {
    let mut report = Report::default();
    let mut images = Vec::new();
    for group in ["Props", "Cargo"] {
        walk(&options.assets.join(group), &mut images);
    }
    images.sort();
    for source in images {
        let stem = source.file_stem().and_then(|s| s.to_str()).unwrap_or("");
        if is_copy(stem) {
            continue;
        }
        report.sources += 1;
        make_copies(&source, options, &mut report);
    }
    // Manifests, after the copies exist (a dry run adds nothing, as the files are not there).
    for group in ["Props", "Cargo"] {
        let Ok(entries) = std::fs::read_dir(options.assets.join(group)) else {
            continue;
        };
        for entry in entries.filter_map(Result::ok) {
            let folder = entry.path();
            let manifest = folder.join("model.toml");
            let Ok(bytes) = std::fs::read(&manifest) else {
                continue;
            };
            let Ok(art) = ObjectArt::read(&bytes) else {
                continue;
            };
            let root = map_root(&options.assets, &folder, &art);
            let additions = manifest_additions(&art, &root);
            if additions.is_empty() {
                continue;
            }
            report.manifests_changed += 1;
            if options.dry_run {
                continue;
            }
            let mut text = String::from_utf8_lossy(&bytes).into_owned();
            let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
            if !text.ends_with('\n') {
                text.push_str(newline);
            }
            text.push_str(&additions.replace('\n', newline));
            // The result must still be a valid manifest, or nothing is written.
            ObjectArt::read(text.as_bytes())
                .map_err(|error| format!("{}: {error}", manifest.display()))?;
            std::fs::write(&manifest, text)
                .map_err(|error| format!("{}: {error}", manifest.display()))?;
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(side: u32, alpha: bool) -> DynamicImage {
        if alpha {
            DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
                side,
                side / 2,
                image::Rgba([200, 100, 50, 255]),
            ))
        } else {
            DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
                side,
                side,
                image::Rgb([200, 100, 50]),
            ))
        }
    }

    #[test]
    fn names_follow_the_source() {
        assert_eq!(tier_name("wall.png", 2048), "wall_2048.png");
        assert_eq!(tier_name("wall.JPG", 512), "wall_512.png");
        assert!(is_copy("wall_1024") && !is_copy("wall_4096") && !is_copy("wall"));
    }

    #[test]
    fn shrinking_keeps_the_shape_and_the_alpha() {
        let small = shrink(&picture(4096, true), 1024);
        assert_eq!((small.width(), small.height()), (1024, 512));
        assert!(small.color().has_alpha());
        assert!(!shrink(&picture(2048, false), 512).color().has_alpha());
    }

    #[test]
    fn copies_and_manifest_tiers_are_made_once() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("Props/slab");
        std::fs::create_dir_all(&folder).unwrap();
        picture(4096, false).save(folder.join("base.png")).unwrap();
        picture(512, false).save(folder.join("small.png")).unwrap();
        std::fs::write(folder.join("mesh.obj"), "v 0 0 0\n").unwrap();
        std::fs::write(
            folder.join("model.toml"),
            "mesh = \"mesh.obj\"\n[maps]\nalbedo = \"base.png\"\n",
        )
        .unwrap();
        let options = Options {
            assets: dir.path().to_path_buf(),
            ..Options::default()
        };
        let report = run(&options).unwrap();
        assert_eq!(report.sources, 2);
        assert_eq!(report.written, 3, "{report:?}");
        for tier in TIERS {
            assert!(folder.join(format!("base_{tier}.png")).is_file());
        }
        // A source already at or below a tier gets no copy for it.
        assert!(!folder.join("small_512.png").exists());
        assert_eq!(report.manifests_changed, 1);
        let manifest = std::fs::read_to_string(folder.join("model.toml")).unwrap();
        let art = ObjectArt::read(manifest.as_bytes()).unwrap();
        assert_eq!(art.texture_tiers["512"]["albedo"], "base_512.png");
        assert_eq!(art.texture_tiers["2048"]["albedo"], "base_2048.png");
        // Again: nothing to do.
        let again = run(&options).unwrap();
        assert_eq!(
            (again.written, again.up_to_date, again.manifests_changed),
            (0, 3, 0)
        );
        assert_eq!(
            std::fs::read_to_string(folder.join("model.toml")).unwrap(),
            manifest
        );
    }
}
