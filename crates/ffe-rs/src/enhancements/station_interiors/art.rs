//! The interiors' surfaces, painted by the game: plating, tread plate, brushed and cast
//! metal, and paint. Each is a pair of tiling maps: grey shading that the theme tints,
//! and relief with roughness for the lamps to catch.

use crate::art_source::ArtSource;
use ffe_render::ColourMap;
use std::sync::OnceLock;

const SIZE: usize = 512;
/// The grey that leaves a theme's colour as it is.
const MIDDLE: f32 = 140.0;

/// What a face is made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Material {
    /// Riveted wall plates.
    Plate,
    /// Tread plate underfoot.
    Deck,
    /// Brushed bare metal.
    Steel,
    /// Dark castings, chipped here and there.
    Cast,
    /// Smooth paint with a few scratches.
    Paint,
}

const ALL: [Material; 5] = [
    Material::Plate,
    Material::Deck,
    Material::Steel,
    Material::Cast,
    Material::Paint,
];

impl Material {
    pub fn index(self) -> u16 {
        self as u16
    }

    /// The side of one repeat, in the lift's units (millimetres).
    pub fn tile(self) -> f32 {
        match self {
            Self::Plate => 18_000.0,
            Self::Deck => 8_000.0,
            Self::Steel => 6_000.0,
            Self::Cast => 7_000.0,
            Self::Paint => 10_000.0,
        }
    }
}

/// Where the warning stripes and the lamp lens follow the materials' pairs of maps.
pub(super) const HAZARD: u16 = ALL.len() as u16 * 2;
pub(super) const LENS: u16 = HAZARD + 1;

/// The files of `assets/Interiors`: the door, then colour and relief for each material
/// in turn, as [`ALL`] lists them, then the warning stripes and the lamp lens.
const FILES: [&str; 13] = [
    "fixtures/door.png",
    "materials/plate/colour.png",
    "materials/plate/surface.png",
    "materials/deck/colour.png",
    "materials/deck/surface.png",
    "materials/steel/colour.png",
    "materials/steel/surface.png",
    "materials/cast/colour.png",
    "materials/cast/surface.png",
    "materials/paint/colour.png",
    "materials/paint/surface.png",
    "fixtures/hazard.png",
    "fixtures/lamp.png",
];
/// Marks the id of a map the owner has repainted.
const OWNED: u64 = 1 << 39;

/// The game's own door and surfaces, under the names of their files.
pub(crate) fn editable() -> impl Iterator<Item = (&'static str, ColourMap)> {
    let door = std::iter::once(crate::modern_door_art::door());
    FILES.into_iter().zip(door.chain(maps().iter().cloned()))
}

/// The door and then the surfaces, each from `assets/Interiors` where the owner has a
/// PNG for it.
pub(crate) fn with_owner_art(source: Option<&ArtSource>) -> Vec<ColourMap> {
    editable()
        .map(|(name, map)| {
            let path = format!("Interiors/{name}");
            let Some(image) = crate::editable_art::read(source, &path) else {
                return map;
            };
            // As fine as the owner made it, up to what the renderer keeps.
            let side = image
                .width
                .max(image.height)
                .next_power_of_two()
                .clamp(map.width as usize, ffe_render::LARGE_MAP_SIZE as usize);
            ColourMap {
                id: map.id | OWNED,
                width: side as u32,
                height: side as u32,
                rgba: image.resized(side, side).into(),
            }
        })
        .collect()
}

/// `map` as an interior surface: kept fine, and sampled only by interior faces.
/// Art marked large stays so, in the renderer's array of such art.
pub(crate) fn surface_map(map: &ColourMap) -> ColourMap {
    let fine = if map.id & ffe_render::LARGE_MAP == 0 {
        ffe_render::FINE_MAP
    } else {
        0
    };
    ColourMap {
        id: map.id | fine,
        ..map.clone()
    }
}

/// How many colour maps the surfaces take: a pair for each material, the stripes and
/// the lens.
#[cfg(test)]
const MAPS: usize = ALL.len() * 2 + 2;

/// The maps, made on first use: colour then relief for each material in turn, then the
/// warning stripes and the lamp lens.
pub(crate) fn maps() -> &'static [ColourMap] {
    static CACHE: OnceLock<Vec<ColourMap>> = OnceLock::new();
    CACHE.get_or_init(|| {
        ALL.into_iter()
            .flat_map(paint)
            .chain([hazard(), lens()])
            .collect()
    })
}

/// A whole picture of `SIZE` square, each texel from its place across and down.
fn picture(number: u16, texel: impl Fn(f32, f32) -> [u8; 3]) -> ColourMap {
    let rgba: Vec<u8> = (0..SIZE * SIZE)
        .flat_map(|at| {
            let place = |v: usize| (v as f32 + 0.5) / SIZE as f32;
            let [r, g, b] = texel(place(at % SIZE), place(at / SIZE));
            [r, g, b, 255]
        })
        .collect();
    ColourMap {
        id: (14 << 40) | u64::from(number),
        width: SIZE as u32,
        height: SIZE as u32,
        rgba: rgba.into(),
    }
}

/// One repeat of the warning stripes: yellow and black, leaning to the right.
fn hazard() -> ColourMap {
    picture(HAZARD, |across, down| {
        // Where in its pair of stripes, with an edge two texels soft.
        let at = (across + down - 0.5).rem_euclid(1.0);
        let edge = 2.0 / SIZE as f32;
        let yellow = (at.min(0.5 - at) / edge + 0.5).clamp(0.0, 1.0);
        let mix = |dark: f32, lit: f32| ((dark + (lit - dark) * yellow) * 255.0).round() as u8;
        [mix(0.04, 0.78), mix(0.04, 0.55), mix(0.045, 0.08)]
    })
}

/// A lamp's lens, its length across the picture: bright down the middle behind fine ribs.
fn lens() -> ColourMap {
    picture(LENS, |across, down| {
        let from_middle = (down - 0.5).abs() * 2.0;
        let body = 1.0 - 0.55 * from_middle.powi(3);
        let rib = 0.93 + 0.07 * (across * std::f32::consts::TAU * 24.0).cos();
        let core = 0.10 * (1.0 - from_middle * 3.0).max(0.0);
        let grey = ((body * rib * 0.92 + core).min(1.0) * 255.0).round() as u8;
        [grey; 3]
    })
}

struct Sheet {
    height: Vec<f32>,
    shade: Vec<f32>,
    rough: Vec<f32>,
}

fn hash(x: u32, y: u32, seed: u32) -> f32 {
    let mut h = x
        .wrapping_mul(0x9e37_79b9)
        .wrapping_add(y.wrapping_mul(0x85eb_ca6b))
        .wrapping_add(seed.wrapping_mul(0xc2b2_ae35));
    h = (h ^ (h >> 16)).wrapping_mul(0x7feb_352d);
    h = (h ^ (h >> 15)).wrapping_mul(0x846c_a68b);
    ((h ^ (h >> 16)) >> 8) as f32 / 16_777_216.0
}

/// Smooth noise in [0, 1] that repeats with the sheet, `across` by `up` cells to it.
fn noise(x: usize, y: usize, [across, up]: [usize; 2], seed: u32) -> f32 {
    let at = [
        x as f32 * across as f32 / SIZE as f32,
        y as f32 * up as f32 / SIZE as f32,
    ];
    let cell = at.map(|v| v.floor() as usize);
    let t = [0, 1].map(|k| {
        let f = at[k] - cell[k] as f32;
        f * f * (3.0 - 2.0 * f)
    });
    let value = |i: usize, j: usize| {
        hash(
            ((cell[0] + i) % across) as u32,
            ((cell[1] + j) % up) as u32,
            seed,
        )
    };
    let low = value(0, 0) + (value(1, 0) - value(0, 0)) * t[0];
    let high = value(0, 1) + (value(1, 1) - value(0, 1)) * t[0];
    low + (high - low) * t[1]
}

/// Three octaves of [`noise`], starting `cells` to the sheet.
fn clouds(x: usize, y: usize, cells: usize, seed: u32) -> f32 {
    (0..3)
        .map(|k| noise(x, y, [cells << k; 2], seed + k as u32) * [0.57, 0.29, 0.14][k])
        .sum()
}

/// 1 inside `edge`, 0 past `edge + soft`.
fn within(distance: f32, edge: f32, soft: f32) -> f32 {
    (1.0 - (distance - edge) / soft).clamp(0.0, 1.0)
}

impl Sheet {
    fn new(rough: f32) -> Self {
        Self {
            height: vec![0.0; SIZE * SIZE],
            shade: vec![1.0; SIZE * SIZE],
            rough: vec![rough; SIZE * SIZE],
        }
    }

    fn each(&mut self, mut paint: impl FnMut(usize, usize, &mut f32, &mut f32, &mut f32)) {
        for y in 0..SIZE {
            for x in 0..SIZE {
                let at = y * SIZE + x;
                paint(
                    x,
                    y,
                    &mut self.height[at],
                    &mut self.shade[at],
                    &mut self.rough[at],
                );
            }
        }
    }

    /// Thin bright scratches, lying mostly one way.
    fn scratches(&mut self, count: u32, seed: u32, bright: f32) {
        for k in 0..count {
            let r = |n: u32| hash(k, n, seed);
            let from = [r(0) * SIZE as f32, r(1) * SIZE as f32];
            let angle = (r(2) - 0.5) * 1.1 + 0.4;
            let length = 8.0 + 46.0 * r(3) * r(3);
            let (sin, cos) = angle.sin_cos();
            for step in 0..length as usize {
                let x = (from[0] + cos * step as f32) as usize % SIZE;
                let y = (from[1] + sin * step as f32) as usize % SIZE;
                let at = y * SIZE + x;
                let fade = 1.0 - (step as f32 / length * 2.0 - 1.0).abs();
                self.shade[at] *= 1.0 + bright * fade;
                self.rough[at] = (self.rough[at] - 0.2 * fade).max(0.12);
                self.height[at] -= 0.25 * fade;
            }
        }
    }

    /// A domed rivet or bolt head, wrapping round the sheet's edges.
    fn rivet(&mut self, [cx, cy]: [usize; 2], radius: usize) {
        let reach = radius as isize + 2;
        for dy in -reach..=reach {
            for dx in -reach..=reach {
                let x = (cx as isize + dx).rem_euclid(SIZE as isize) as usize;
                let y = (cy as isize + dy).rem_euclid(SIZE as isize) as usize;
                let at = y * SIZE + x;
                let away = (dx as f32).hypot(dy as f32) / radius as f32;
                if away < 1.0 {
                    self.height[at] += (1.0 - away * away).sqrt() * radius as f32 * 0.55;
                    self.shade[at] *= 1.14;
                    self.rough[at] = 0.34;
                } else if away < 1.5 {
                    // The grime a head gathers round itself.
                    self.shade[at] *= 0.78;
                }
            }
        }
    }

    fn finish(self, material: Material, relief: f32) -> [ColourMap; 2] {
        let mean = self.shade.iter().sum::<f32>() / self.shade.len() as f32;
        let byte = |v: f32| v.round().clamp(0.0, 255.0) as u8;
        let colour: Vec<u8> = self
            .shade
            .iter()
            .flat_map(|shade| {
                let grey = byte(shade / mean * MIDDLE);
                [grey, grey, grey, 255]
            })
            .collect();
        let height = &self.height;
        let surface: Vec<u8> = (0..SIZE * SIZE)
            .flat_map(|at| {
                let (x, y) = (at % SIZE, at / SIZE);
                let h = |x: usize, y: usize| height[(y % SIZE) * SIZE + x % SIZE];
                let lean = [
                    h(x + SIZE - 1, y) - h(x + 1, y),
                    h(x, y + SIZE - 1) - h(x, y + 1),
                ]
                .map(|slope| (slope * 0.5 * relief).clamp(-1.0, 1.0));
                [
                    byte(lean[0] * 127.0 + 128.0),
                    byte(lean[1] * 127.0 + 128.0),
                    byte(self.rough[at] * 255.0),
                    255,
                ]
            })
            .collect();
        [(0, colour), (1, surface)].map(|(half, rgba)| ColourMap {
            id: (14 << 40) | (u64::from(material.index()) * 2 + half),
            width: SIZE as u32,
            height: SIZE as u32,
            rgba: rgba.into(),
        })
    }
}

/// Distance round the repeating sheet from `v` to the nearest multiple of `every`,
/// counted from `offset`.
fn to_line(v: usize, offset: usize, every: usize) -> f32 {
    let r = (v + SIZE - offset) % every;
    r.min(every - r) as f32
}

fn plate() -> Sheet {
    let mut sheet = Sheet::new(0.65);
    const HIGH: usize = SIZE / 2;
    const WIDE: usize = SIZE / 2;
    sheet.each(|x, y, height, shade, rough| {
        let row = y / HIGH;
        let offset = row * WIDE / 2;
        let across = to_line(x, offset, WIDE);
        let up = to_line(y, 0, HIGH);
        let seam = across.min(up);
        // Which plate this is, so each has its own tone.
        let column = ((x + SIZE - offset) % SIZE) / WIDE;
        let tone = 0.90 + 0.20 * hash(column as u32, row as u32, 11);
        let groove = within(seam, 1.5, 1.5);
        // A rolled edge on each plate beside the groove.
        *height = ((seam - 2.0) / 6.0).clamp(0.0, 1.0) * 2.6 - groove * 1.6;
        let dirt = clouds(x, y, 6, 3);
        // Runs of dirt hang below the upper seam of each plate.
        let run = noise(x, y, [96, 3], 29) * (1.0 - (y % HIGH) as f32 / HIGH as f32);
        *shade = tone * (1.06 - 0.26 * dirt - 0.20 * (run - 0.25).max(0.0));
        *shade *= 1.0 - 0.55 * groove;
        *shade *= 1.0 + 0.10 * within(seam, 5.0, 3.0) * (1.0 - groove);
        *shade *= 0.97 + 0.06 * noise(x, y, [256, 256], 5);
        *rough = 0.51 + 0.27 * dirt + 0.12 * groove;
        *height += noise(x, y, [64, 64], 7) * 0.35;
    });
    // Rivets along both sides of every seam.
    for row in 0..2 {
        let offset = row * WIDE / 2;
        for plate in 0..2 {
            let left = offset + plate * WIDE;
            let top = row * HIGH;
            for k in 0..6 {
                let along = 22 + k * (WIDE - 44) / 5;
                sheet.rivet([(left + along) % SIZE, top + 15], 4);
                sheet.rivet([(left + along) % SIZE, top + HIGH - 15], 4);
            }
            for k in 1..5 {
                let down = 15 + k * (HIGH - 30) / 5;
                sheet.rivet([(left + 15) % SIZE, top + down], 4);
                sheet.rivet([(left + WIDE - 15) % SIZE, top + down], 4);
            }
        }
    }
    sheet.scratches(130, 41, 0.18);
    sheet
}

fn deck() -> Sheet {
    let mut sheet = Sheet::new(0.55);
    // An eight-metre repeat makes these grips 25 cm apart on the deck.
    const CELL: usize = 16;
    sheet.each(|x, y, height, shade, rough| {
        let (i, j) = (x / CELL, y / CELL);
        let local = [x, y].map(|v| (v % CELL) as f32 - CELL as f32 / 2.0 + 0.5);
        // Raised bars, turned one way and the other like a chequer board.
        let turn = if (i + j) % 2 == 0 { 1.0 } else { -1.0 };
        let along = (local[0] + local[1] * turn) * std::f32::consts::FRAC_1_SQRT_2;
        let aside = (local[0] - local[1] * turn) * std::f32::consts::FRAC_1_SQRT_2;
        let away = (along.abs() - 4.0).max(0.0).hypot(aside);
        let bar = within(away, 1.0, 1.5);
        let seam = to_line(x, 0, SIZE / 2).min(to_line(y, 0, SIZE / 2));
        let groove = within(seam, 1.5, 1.5);
        let wear = clouds(x, y, 4, 17);
        let stain = (clouds(x, y, 9, 23) - 0.58).max(0.0) * 2.5;
        *height = bar * 1.4 - groove * 2.0 + noise(x, y, [128, 128], 19) * 0.4;
        *shade = (0.82 + 0.18 * bar * (0.5 + wear) + 0.20 * wear)
            * (1.0 - 0.55 * groove)
            * (1.0 - 0.40 * stain.min(1.0))
            * (0.95 + 0.10 * noise(x, y, [200, 200], 21));
        // Boots polish the bars; oil makes its own gloss.
        *rough = 0.68 - 0.30 * bar * wear - 0.23 * stain.min(1.0);
    });
    for x in [14, SIZE / 2 - 14, SIZE / 2 + 14, SIZE - 14] {
        for y in [14, SIZE / 2 - 14, SIZE / 2 + 14, SIZE - 14] {
            sheet.rivet([x, y], 5);
        }
    }
    sheet.scratches(160, 43, 0.26);
    sheet
}

fn steel() -> Sheet {
    let mut sheet = Sheet::new(0.30);
    sheet.each(|x, y, height, shade, rough| {
        let fine = noise(x, y, [6, 220], 31);
        let broad = noise(x, y, [3, 28], 33);
        let blot = clouds(x, y, 5, 35);
        *height = fine * 1.15 + broad * 0.62;
        *shade = 0.80 + 0.16 * fine + 0.20 * broad + 0.14 * blot;
        *rough = 0.25 + 0.18 * blot + 0.12 * broad;
    });
    sheet.scratches(60, 47, 0.22);
    sheet
}

fn cast() -> Sheet {
    let mut sheet = Sheet::new(0.60);
    sheet.each(|x, y, height, shade, rough| {
        let grain = noise(x, y, [180, 180], 51);
        let lump = clouds(x, y, 32, 53);
        let dirt = clouds(x, y, 5, 55);
        // Where the paint has gone, bare metal shows.
        let chip = ((clouds(x, y, 24, 57) - 0.76) * 9.0).clamp(0.0, 1.0);
        *height = grain * 0.5 + lump * 1.1 - chip * 0.7;
        *shade = (0.96 + 0.06 * grain + 0.04 * lump - 0.14 * dirt) * (1.0 + 0.18 * chip);
        *rough = 0.58 + 0.20 * dirt - 0.08 * chip;
    });
    sheet.scratches(70, 59, 0.22);
    sheet
}

fn painted() -> Sheet {
    let mut sheet = Sheet::new(0.40);
    sheet.each(|x, y, height, shade, rough| {
        let peel = noise(x, y, [96, 96], 61);
        let blot = clouds(x, y, 4, 63);
        let dirt = (clouds(x, y, 7, 65) - 0.58).max(0.0);
        *height = peel * 0.48;
        *shade = 0.95 + 0.10 * blot + 0.03 * peel - 0.26 * dirt;
        *rough = 0.58 + 0.18 * blot + 0.24 * dirt;
    });
    sheet.scratches(65, 67, 0.11);
    sheet
}

fn paint(material: Material) -> [ColourMap; 2] {
    let (sheet, relief) = match material {
        Material::Plate => (plate(), 0.55),
        Material::Deck => (deck(), 0.60),
        Material::Steel => (steel(), 0.25),
        Material::Cast => (cast(), 0.35),
        Material::Paint => (painted(), 0.30),
    };
    sheet.finish(material, relief)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_owners_pictures_replace_only_what_they_name() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(folder.path().join("Interiors/materials/deck")).unwrap();
        let path = folder.path().join("Interiors/materials/deck/colour.png");
        let mut encoder = png::Encoder::new(std::fs::File::create(path).unwrap(), 2, 2);
        encoder.set_color(png::ColorType::Rgb);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&[200, 40, 20].repeat(4)).unwrap();
        drop(writer);
        let source = ArtSource::Folder(folder.path().to_path_buf());
        let plain = with_owner_art(None);
        let painted = with_owner_art(Some(&source));
        assert_eq!(painted.len(), FILES.len());
        assert_eq!(painted.len(), MAPS + 1);
        for (index, (own, new)) in plain.iter().zip(&painted).enumerate() {
            assert_eq!((own.width, own.height), (new.width, new.height));
            if FILES[index] == "materials/deck/colour.png" {
                assert_ne!(own.id, new.id);
                assert_eq!(&new.rgba[..4], [200, 40, 20, 255]);
            } else {
                assert_eq!(own.id, new.id);
                assert!(own.rgba == new.rgba);
            }
        }
    }

    #[test]
    fn every_surface_keeps_the_theme_colour_and_tiles() {
        let maps = maps();
        assert_eq!(maps.len(), MAPS);
        for pair in maps[..ALL.len() * 2].chunks_exact(2) {
            let grey: Vec<f32> = pair[0]
                .rgba
                .chunks_exact(4)
                .map(|texel| f32::from(texel[0]))
                .collect();
            let mean = grey.iter().sum::<f32>() / grey.len() as f32;
            assert!((mean - MIDDLE).abs() < 3.0, "{mean}");
            // The step across the wrap is no bigger than the steps within.
            let step = |a: usize, b: usize| {
                (0..SIZE)
                    .map(|y| (grey[y * SIZE + a] - grey[y * SIZE + b]).abs())
                    .sum::<f32>()
                    / SIZE as f32
            };
            let widest = (0..SIZE - 1).map(|x| step(x, x + 1)).fold(0.0, f32::max);
            assert!(step(SIZE - 1, 0) <= widest);
        }
    }
}
