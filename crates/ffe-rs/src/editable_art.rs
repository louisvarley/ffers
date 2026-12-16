//! The art a player can repaint: PNGs under `assets/Interiors` and `assets/Dashboard`
//! that replace what the game paints for itself. A file that is missing or unreadable
//! leaves the game's own.

use crate::art_source::ArtSource;

pub(crate) struct Image {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

/// The PNG at `path` in the first of `sources` that has it.
pub(crate) fn read<'a>(
    sources: impl IntoIterator<Item = &'a ArtSource>,
    path: &str,
) -> Option<Image> {
    let (source, bytes) = sources
        .into_iter()
        .find_map(|source| Some((source, source.read(path)?)))?;
    match crate::ffed3d::decode_png(&bytes) {
        Ok((width, height, rgba)) if width > 0 && height > 0 => Some(Image {
            width: width as usize,
            height: height as usize,
            rgba,
        }),
        Ok(_) => {
            eprintln!("{}: the picture is empty", source.describe(path));
            None
        }
        Err(error) => {
            eprintln!("{}: {error}", source.describe(path));
            None
        }
    }
}

/// For each of `to` output texels along a side of `from`: the first input texel it
/// takes and the weight of that one and each after it. A triangle filter as wide as
/// the step, so shrinking averages and enlarging blends.
fn weights(from: usize, to: usize) -> Vec<(usize, Vec<f32>)> {
    let step = from as f32 / to as f32;
    let reach = step.max(1.0);
    (0..to)
        .map(|i| {
            let centre = (i as f32 + 0.5) * step - 0.5;
            let first = ((centre - reach).floor() as isize + 1).max(0) as usize;
            let last = (((centre + reach).ceil() as isize - 1).max(0) as usize).min(from - 1);
            let first = first.min(last);
            let mut weights: Vec<f32> = (first..=last)
                .map(|k| (1.0 - (k as f32 - centre).abs() / reach).max(0.0))
                .collect();
            let total: f32 = weights.iter().sum();
            if total > 0.0 {
                weights.iter_mut().for_each(|w| *w /= total);
            } else {
                weights[0] = 1.0;
            }
            (first, weights)
        })
        .collect()
}

impl Image {
    /// The picture at `width` by `height`, its colours weighed by their cover.
    /// At its own size it is passed through untouched.
    pub fn resized(&self, width: usize, height: usize) -> Vec<u8> {
        if (width, height) == (self.width, self.height) {
            return self.rgba.clone();
        }
        let (across, down) = (weights(self.width, width), weights(self.height, height));
        // Premultiplied, across each row first.
        let mut wide = vec![[0.0f32; 4]; width * self.height];
        for (y, row) in wide.chunks_exact_mut(width.max(1)).enumerate() {
            for (out, (first, weights)) in row.iter_mut().zip(&across) {
                for (k, weight) in weights.iter().enumerate() {
                    let at = (y * self.width + first + k) * 4;
                    let texel = &self.rgba[at..at + 4];
                    let cover = f32::from(texel[3]) / 255.0;
                    for c in 0..3 {
                        out[c] += f32::from(texel[c]) * cover * weight;
                    }
                    out[3] += cover * weight;
                }
            }
        }
        let mut rgba = Vec::with_capacity(width * height * 4);
        for (first, weights) in &down {
            for x in 0..width {
                let mut sum = [0.0f32; 4];
                for (k, weight) in weights.iter().enumerate() {
                    let texel = wide[(first + k) * width + x];
                    for c in 0..4 {
                        sum[c] += texel[c] * weight;
                    }
                }
                let byte = |v: f32| v.round().clamp(0.0, 255.0) as u8;
                for c in 0..3 {
                    rgba.push(if sum[3] > 0.0 {
                        byte(sum[c] / sum[3])
                    } else {
                        0
                    });
                }
                rgba.push(byte(sum[3] * 255.0));
            }
        }
        rgba
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resizing_keeps_flat_colour_and_ignores_what_is_clear() {
        // Opaque red beside clear green: the green must not bleed in.
        let image = Image {
            width: 4,
            height: 1,
            rgba: [[200, 0, 0, 255], [0, 250, 0, 0]].repeat(2).concat(),
        };
        let small = image.resized(2, 1);
        for texel in small.chunks_exact(4) {
            assert_eq!(&texel[..3], [200, 0, 0]);
            assert!(texel[3] > 60 && texel[3] < 195, "{}", texel[3]);
        }
        let flat = Image {
            width: 3,
            height: 3,
            rgba: [90, 100, 110, 255].repeat(9),
        };
        assert_eq!(flat.resized(7, 5), [90, 100, 110, 255].repeat(35));
        assert_eq!(flat.resized(3, 3), flat.rgba);
    }

    /// Writes every texture the station interiors are using now, the owner's own where
    /// there are any, into `FFE_EXPORT_DIR`, leaving any file already there. The bought
    /// models' textures are included where `FFE_ART_ROOT` has them:
    /// `FFE_ART_ROOT=. FFE_EXPORT_DIR=../ffers-art-source/new/interiors cargo test --release -p ffe-rs
    /// --lib export_interior_textures -- --ignored --nocapture` (full paths).
    #[test]
    #[ignore = "writes into FFE_EXPORT_DIR"]
    fn export_interior_textures() {
        use crate::enhancements::station_interiors::{art, cargo::Cargo};
        let root = std::path::PathBuf::from(std::env::var_os("FFE_ART_ROOT").unwrap());
        let into = std::path::PathBuf::from(std::env::var_os("FFE_EXPORT_DIR").unwrap());
        std::fs::create_dir_all(&into).unwrap();
        let source = crate::art_source::ArtSource::open(&root).0;
        let write = |name: &str, map: &ffe_render::ColourMap| {
            let path = into.join(format!("{name}.png"));
            if path.exists() {
                println!("kept {}", path.display());
                return;
            }
            let file = std::fs::File::create(&path).unwrap();
            let mut encoder = png::Encoder::new(file, map.width, map.height);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder
                .write_header()
                .unwrap()
                .write_image_data(&map.rgba[..])
                .unwrap();
            println!("wrote {} {}x{}", path.display(), map.width, map.height);
        };
        let used = art::with_owner_art(source.as_ref());
        for ((name, _), map) in art::editable().zip(&used) {
            write(name, map);
        }
        if let Some(cargo) = source.as_ref().and_then(Cargo::load) {
            let cargo = cargo.unwrap();
            for (name, map) in cargo.editable() {
                write(&name, map);
            }
        }
    }

    /// Writes the game's own art as PNGs to repaint, leaving any file already there:
    /// `FFE_EXPORT_DIR=assets cargo test -p ffe-rs --lib export_editable_art -- --ignored`.
    #[test]
    #[ignore = "writes into FFE_EXPORT_DIR"]
    fn export_editable_art() {
        let root = std::path::PathBuf::from(std::env::var("FFE_EXPORT_DIR").unwrap());
        // A relative folder is the repository's, not the crate's.
        let root = if root.is_relative() {
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../..")
                .join(root)
        } else {
            root
        };
        let write = |path: &str, width: usize, height: usize, rgba: &[u8]| {
            let path = root.join(path);
            if path.exists() {
                println!("kept {}", path.display());
                return;
            }
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            let file = std::fs::File::create(&path).unwrap();
            let mut encoder = png::Encoder::new(file, width as u32, height as u32);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder
                .write_header()
                .unwrap()
                .write_image_data(rgba)
                .unwrap();
            println!("wrote {}", path.display());
        };
        use crate::enhancements::station_interiors::art;
        for (name, map) in art::editable() {
            let (width, height) = (map.width as usize, map.height as usize);
            write(&format!("Interiors/{name}"), width, height, &map.rgba[..]);
        }
        for (name, width, height, rgba) in crate::glass_dash::editable() {
            write(&format!("Dashboard/glass/{name}.png"), width, height, &rgba);
        }
    }
}
