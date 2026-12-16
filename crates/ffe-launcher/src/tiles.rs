//! The Classic and Modern pictures on the Play page: one scene, a ship over a
//! planet, drawn two ways. The launcher computes both when it opens; they are
//! not game art.

use eframe::egui::{self, ColorImage, TextureHandle, TextureOptions};

/// The scene's size in canvas units, the size of a tile on the Play page.
const WIDTH: f32 = 597.0;
const HEIGHT: f32 = 250.0;

/// The chunky picture's pixels: about five canvas units each.
const CLASSIC: [usize; 2] = [120, 50];
const MODERN: [usize; 2] = [597, 250];

pub struct Tiles {
    pub classic: TextureHandle,
    pub modern: TextureHandle,
}

pub fn load(ctx: &egui::Context) -> Tiles {
    Tiles {
        classic: ctx.load_texture("classic-tile", classic(), TextureOptions::NEAREST),
        modern: ctx.load_texture("modern-tile", modern(), TextureOptions::LINEAR),
    }
}

type Rgb = [f32; 3];

fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let t = t.clamp(0.0, 1.0);
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

fn add(a: Rgb, b: Rgb, amount: f32) -> Rgb {
    std::array::from_fn(|i| a[i] + b[i] * amount)
}

fn hash(x: i32, y: i32, z: i32) -> f32 {
    let mut n = (x as u32)
        .wrapping_mul(374_761_393)
        .wrapping_add((y as u32).wrapping_mul(668_265_263))
        .wrapping_add((z as u32).wrapping_mul(2_147_483_647));
    n = (n ^ (n >> 13)).wrapping_mul(1_274_126_177);
    (n ^ (n >> 16)) as f32 / u32::MAX as f32
}

/// Smooth value noise.
fn noise(p: [f32; 3]) -> f32 {
    let cell = p.map(|v| v.floor() as i32);
    let t: [f32; 3] = std::array::from_fn(|i| {
        let f = p[i] - p[i].floor();
        f * f * (3.0 - 2.0 * f)
    });
    let corner = |x, y, z| hash(cell[0] + x, cell[1] + y, cell[2] + z);
    let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let face = |z| {
        lerp(
            lerp(corner(0, 0, z), corner(1, 0, z), t[0]),
            lerp(corner(0, 1, z), corner(1, 1, z), t[0]),
            t[1],
        )
    };
    lerp(face(0), face(1), t[2])
}

fn fbm(p: [f32; 3]) -> f32 {
    let mut total = 0.0;
    let mut weight = 0.5;
    let mut scale = 1.0;
    for _ in 0..4 {
        total += weight * noise(p.map(|v| v * scale));
        weight *= 0.5;
        scale *= 2.1;
    }
    total / 0.9375
}

const PLANET: [f32; 2] = [478.0, 300.0];
const RADIUS: f32 = 238.0;
const LIGHT: [f32; 3] = [-0.55, -0.62, 0.56];

const OCEAN: Rgb = [24.0, 70.0, 150.0];
const LAND: Rgb = [66.0, 126.0, 62.0];
const DESERT: Rgb = [166.0, 132.0, 78.0];
const AIR: Rgb = [90.0, 170.0, 255.0];

/// The ship's faces, back to front, with their colours: two engine pods, the
/// hull, a canopy and a stripe.
const SHIP: [([[f32; 2]; 3], Rgb); 10] = [
    (
        [[100.0, 40.0], [192.0, 44.0], [196.0, 58.0]],
        [128.0, 136.0, 152.0],
    ),
    (
        [[100.0, 40.0], [196.0, 58.0], [104.0, 56.0]],
        [92.0, 100.0, 118.0],
    ),
    (
        [[130.0, 150.0], [214.0, 128.0], [214.0, 142.0]],
        [104.0, 112.0, 130.0],
    ),
    (
        [[130.0, 150.0], [214.0, 142.0], [136.0, 168.0]],
        [70.0, 76.0, 94.0],
    ),
    (
        [[330.0, 52.0], [116.0, 58.0], [212.0, 94.0]],
        [198.0, 206.0, 216.0],
    ),
    (
        [[116.0, 58.0], [162.0, 106.0], [212.0, 94.0]],
        [142.0, 150.0, 166.0],
    ),
    (
        [[162.0, 106.0], [166.0, 152.0], [212.0, 94.0]],
        [84.0, 92.0, 110.0],
    ),
    (
        [[212.0, 94.0], [166.0, 152.0], [330.0, 52.0]],
        [118.0, 126.0, 144.0],
    ),
    (
        [[238.0, 66.0], [272.0, 63.0], [226.0, 80.0]],
        [34.0, 68.0, 112.0],
    ),
    (
        [[176.0, 112.0], [260.0, 76.0], [180.0, 124.0]],
        [206.0, 62.0, 40.0],
    ),
];
const ENGINES: [[f32; 2]; 2] = [[101.0, 48.0], [132.0, 159.0]];

/// How far down the ship sits, leaving the top left for the tile's words.
const DROP: f32 = 70.0;

fn inside(p: [f32; 2], t: &[[f32; 2]; 3]) -> bool {
    let side =
        |a: [f32; 2], b: [f32; 2]| (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]);
    let s = [side(t[0], t[1]), side(t[1], t[2]), side(t[2], t[0])];
    s.iter().all(|&v| v >= 0.0) || s.iter().all(|&v| v <= 0.0)
}

/// The planet's surface normal at `p`, and how far `p` is from its centre.
fn sphere(p: [f32; 2]) -> (Option<[f32; 3]>, f32) {
    let x = (p[0] - PLANET[0]) / RADIUS;
    let y = (p[1] - PLANET[1]) / RADIUS;
    let squared = x * x + y * y;
    let normal = (squared < 1.0).then(|| [x, y, (1.0 - squared).sqrt()]);
    (normal, squared.sqrt() * RADIUS)
}

fn lit(normal: [f32; 3]) -> f32 {
    (0..3).map(|i| normal[i] * LIGHT[i]).sum::<f32>().max(0.0)
}

fn ground(normal: [f32; 3]) -> Rgb {
    let at = normal.map(|v| v * 2.7 + 11.3);
    if fbm(at) > 0.52 {
        mix(LAND, DESERT, (fbm(at.map(|v| v * 2.0)) - 0.45) * 5.0)
    } else {
        OCEAN
    }
}

/// The smooth picture at `p`.
fn smooth(p: [f32; 2]) -> Rgb {
    let high = p[1] / HEIGHT;
    let mut colour = mix([4.0, 7.0, 20.0], [12.0, 18.0, 42.0], high);
    let haze = fbm([p[0] / 120.0, p[1] / 90.0, 3.0]);
    colour = add(colour, [60.0, 30.0, 90.0], (haze - 0.5).max(0.0) * 1.2);
    // Stars: one soft point in a few of the cells.
    let cell = [(p[0] / 14.0).floor() as i32, (p[1] / 14.0).floor() as i32];
    if hash(cell[0], cell[1], 1) < 0.22 {
        let star = [
            (cell[0] as f32 + 0.2 + 0.6 * hash(cell[0], cell[1], 2)) * 14.0,
            (cell[1] as f32 + 0.2 + 0.6 * hash(cell[0], cell[1], 3)) * 14.0,
        ];
        let distance = (p[0] - star[0]).hypot(p[1] - star[1]);
        let bright = 0.3 + 0.7 * hash(cell[0], cell[1], 4);
        colour = add(
            colour,
            [210.0, 225.0, 255.0],
            bright * (-distance * 1.6).exp(),
        );
    }
    let (normal, distance) = sphere(p);
    if let Some(normal) = normal {
        let day = lit(normal);
        let mut surface = ground(normal);
        let cloud = fbm(normal.map(|v| v * 4.6 + 4.0));
        surface = mix(surface, [235.0, 240.0, 248.0], (cloud - 0.52) * 4.5);
        colour = surface.map(|v| v * (0.07 + 1.12 * day));
        let rim = (1.0 - normal[2]).powi(3);
        colour = add(colour, AIR, rim * (0.25 + day));
    } else {
        let glow = (-(distance - RADIUS) / 11.0).exp();
        let towards = [(p[0] - PLANET[0]) / distance, (p[1] - PLANET[1]) / distance];
        let day = (towards[0] * LIGHT[0] + towards[1] * LIGHT[1]).max(0.0);
        colour = add(colour, AIR, glow * (0.15 + 0.8 * day));
    }
    // Each engine's trail, behind the ship.
    let p = [p[0], p[1] - DROP];
    let from = ENGINES.map(|engine| [p[0] - engine[0], p[1] - engine[1]]);
    for from in from {
        let along = -0.97 * from[0] + 0.23 * from[1];
        let across = (0.23 * from[0] + 0.97 * from[1]).abs();
        if along > -6.0 {
            let width = 4.0 + along.max(0.0) * 0.05;
            let trail = (-across / width).exp() * (-along.max(0.0) / 55.0).exp();
            colour = add(colour, [80.0, 200.0, 255.0], trail);
        }
    }
    for (face, base) in &SHIP {
        if inside(p, face) {
            let shine = 0.78 + 0.42 * ((p[0] - 96.0) / 234.0);
            colour = base.map(|v| v * shine);
        }
    }
    for from in from {
        let heat = (-(from[0].hypot(from[1])) / 5.0).exp();
        colour = add(colour, [190.0, 240.0, 255.0], heat * 1.3);
    }
    colour
}

/// The chunky picture at `p`: flat faces, four shades of daylight, dithered.
fn flat(p: [f32; 2], cell: [usize; 2]) -> Rgb {
    const BAYER: [[f32; 2]; 2] = [[-0.375, 0.125], [0.375, -0.125]];
    let dither = BAYER[cell[1] % 2][cell[0] % 2];
    let mut colour = [0.0, 0.0, 17.0];
    if hash(cell[0] as i32, cell[1] as i32, 9) < 0.018 {
        colour = [204.0, 204.0, 221.0];
    }
    if let (Some(normal), _) = sphere(p) {
        let step = ((lit(normal) * 4.0 + dither).round() / 4.0).clamp(0.0, 1.0);
        colour = ground(normal).map(|v| v * (0.18 + 0.95 * step));
    }
    let p = [p[0], p[1] - DROP];
    for (face, base) in &SHIP {
        if inside(p, face) {
            colour = *base;
        }
    }
    for engine in ENGINES {
        if (p[0] - engine[0]).abs() + (p[1] - engine[1]).abs() < 11.0 {
            colour = [85.0, 238.0, 255.0];
        }
    }
    // Twelve-bit colour.
    colour.map(|v| (v / 17.0).round().clamp(0.0, 15.0) * 17.0)
}

fn image(size: [usize; 2], mut colour: impl FnMut(usize, usize) -> Rgb) -> ColorImage {
    let mut pixels = Vec::with_capacity(size[0] * size[1]);
    for y in 0..size[1] {
        for x in 0..size[0] {
            let c = colour(x, y).map(|v| v.clamp(0.0, 255.0) as u8);
            pixels.push(egui::Color32::from_rgb(c[0], c[1], c[2]));
        }
    }
    ColorImage { size, pixels }
}

fn classic() -> ColorImage {
    image(CLASSIC, |x, y| {
        let p = [
            (x as f32 + 0.5) * WIDTH / CLASSIC[0] as f32,
            (y as f32 + 0.5) * HEIGHT / CLASSIC[1] as f32,
        ];
        flat(p, [x, y])
    })
}

fn modern() -> ColorImage {
    image(MODERN, |x, y| {
        // Four samples a pixel smooth the edges.
        let mut total = [0.0; 3];
        for (dx, dy) in [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)] {
            let p = [
                (x as f32 + dx) * WIDTH / MODERN[0] as f32,
                (y as f32 + dy) * HEIGHT / MODERN[1] as f32,
            ];
            total = add(total, smooth(p).map(|v| v.min(255.0)), 0.25);
        }
        total
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn the_classic_picture_is_chunky_and_the_modern_one_smooth() {
        let (old, new) = (classic(), modern());
        assert_eq!(old.size, CLASSIC);
        assert_eq!(new.size, MODERN);
        assert!(old
            .pixels
            .iter()
            .all(|p| p.r() % 17 == 0 && p.g() % 17 == 0 && p.b() % 17 == 0));
        let colours =
            |image: &ColorImage| image.pixels.iter().copied().collect::<HashSet<_>>().len();
        assert!(colours(&old) < 200, "{}", colours(&old));
        assert!(colours(&new) > 2000, "{}", colours(&new));
    }
}
