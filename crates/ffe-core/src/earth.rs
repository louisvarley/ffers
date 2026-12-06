//! The real Earth for Sol's Earth, when the game's "Accurate Earth" setting is on.
//!
//! The original draws Earth with the same random fractal as any rock planet, so
//! its land is brown and in no way like ours. With this on, the terrain engine
//! takes Earth's land and sea from a packed grid of the real coastlines and
//! heights (`assets/earth.bin`, made by `tools/earth/pack_earth.py` from Natural
//! Earth's public-domain land and the Terrarium elevation tiles; see
//! `docs/DATA_SOURCES.md`) and keeps its own noise for the detail below the grid.
//! No other planet is touched: the terrain engine asks only about Earth's seed.
//!
//! The grid is in the planet's own frame, a right-handed one with north along
//! +y and longitude 0 along +x (so longitude 90 degrees east is along -z).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

/// The seed of Sol's Earth (its object's `+0xa0`, as the system data sets it).
pub const EARTH_SEED: u32 = 0x0abc_1234;

static ENABLED: AtomicBool = AtomicBool::new(false);

/// Turn the real Earth on or off. A world setting: chosen before play.
pub fn set_enabled(on: bool) {
    ENABLED.store(on, Ordering::Relaxed);
}

pub fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

/// Whether the terrain of a planet with this seed is the real Earth's.
pub fn applies(seed: u32) -> bool {
    seed == EARTH_SEED && enabled()
}

/// The planet model the real Earth is made from, in place of the original's 129:
/// a wet world's, with its sea and land colours, haze and a radius near the real
/// one. The original's Earth has a rock world's sand and thick haze.
pub const MODEL: u16 = 128;

/// Sol's Earth starports and where they really are: the system's name for the
/// port, then latitude and longitude in degrees (east positive).
pub const CITIES: [(&str, f64, f64); 7] = [
    ("London", 51.5074, -0.1278),
    ("Paris", 48.8566, 2.3522),
    ("Tokyo", 35.6762, 139.6503),
    ("New York", 40.7128, -74.0060),
    ("New Moscow", 55.7558, 37.6173),
    ("New San Francisco", 37.7749, -122.4194),
    ("Sydney", -33.8688, 151.2093),
];

/// A 16-bit angle word (a full turn is 0x10000) of an angle in degrees.
pub fn angle_word(degrees: f64) -> u16 {
    ((degrees / 360.0 * 65_536.0).round() as i64 & 0xffff) as u16
}

/// How many more levels Classic cuts the real Earth into than the original would.
pub const EXTRA_LEVELS: i32 = 2;

const DATA: &[u8] = include_bytes!("../assets/earth.bin");
/// The height byte `q` is `sqrt(metres) * 255 / sqrt(TOP)`.
const TOP: f64 = 8900.0;
/// The sea's depth by its distance from the coast: a shelf, then the deep: metres
/// at the coast, and metres more for each kilometre out, to a limit of kilometres.
const SHELF: f64 = 60.0;
const SLOPE: f64 = 12.0;
const DEEP_KM: f64 = 400.0;
/// The distance grid's size: one cell is a third of a degree.
const COAST_W: usize = 1024;
const COAST_H: usize = 512;
const COAST_CELL_KM: f64 = 360.0 / COAST_W as f64 * 111.0;

/// The packed grids.
pub struct EarthMap {
    mask_width: usize,
    mask_height: usize,
    width: usize,
    height: usize,
    /// One bit per cell of the land mask, from the north, row by row.
    mask: Vec<u64>,
    /// The land heights, a byte per cell; 0 is sea.
    heights: Vec<u8>,
    /// Each coarse cell's distance to the nearest land, in cells (0 on land).
    coast: Vec<f32>,
    /// Each coarse cell's distance to the nearest sea, in cells (0 at sea).
    inland: Vec<f32>,
}

/// The map, decoded on first use.
pub fn map() -> &'static EarthMap {
    static MAP: OnceLock<EarthMap> = OnceLock::new();
    MAP.get_or_init(|| EarthMap::decode(DATA).expect("earth.bin is packed by tools/earth"))
}

fn varint(data: &[u8], at: &mut usize) -> Option<usize> {
    let mut value = 0usize;
    let mut shift = 0;
    loop {
        let byte = *data.get(*at)?;
        *at += 1;
        value |= usize::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Some(value);
        }
        shift += 7;
        if shift > 28 {
            return None;
        }
    }
}

impl EarthMap {
    fn decode(data: &[u8]) -> Option<Self> {
        if data.get(..4)? != b"EAR1" {
            return None;
        }
        let word = |at: usize| {
            Some(usize::from(u16::from_le_bytes(
                data.get(at..at + 2)?.try_into().ok()?,
            )))
        };
        let (mask_width, mask_height, width, height) = (word(4)?, word(6)?, word(8)?, word(10)?);
        let dword =
            |at: usize| Some(u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?) as usize);
        let mask_len = dword(12)?;
        let mask_data = data.get(16..16 + mask_len)?;
        let mut mask = vec![0u64; (mask_width * mask_height).div_ceil(64)];
        let mut at = 0;
        for row in 0..mask_height {
            let mut x = 0;
            let mut land = false;
            while x < mask_width {
                let run = varint(mask_data, &mut at)?;
                if land {
                    for cell in x..(x + run).min(mask_width) {
                        let bit = row * mask_width + cell;
                        mask[bit / 64] |= 1 << (bit % 64);
                    }
                }
                x += run;
                land = !land;
            }
        }
        let start = 16 + mask_len;
        let height_len = dword(start)?;
        let height_data = data.get(start + 4..start + 4 + height_len)?;
        let mut heights = Vec::with_capacity(width * height);
        let mut at = 0;
        while at < height_data.len() {
            let byte = height_data[at];
            at += 1;
            if byte == 0 {
                let run = varint(height_data, &mut at)?;
                heights.resize(heights.len() + run, 0);
            } else {
                heights.push(byte);
            }
        }
        if heights.len() != width * height {
            return None;
        }
        let mut earth = Self {
            mask_width,
            mask_height,
            width,
            height,
            mask,
            heights,
            coast: Vec::new(),
            inland: Vec::new(),
        };
        earth.coast = earth.coast_distances(true);
        earth.inland = earth.coast_distances(false);
        Some(earth)
    }

    /// A chamfer distance from land (or from sea) over a coarse grid, wrapping at
    /// the date line.
    fn coast_distances(&self, from_land: bool) -> Vec<f32> {
        let (w, h) = (COAST_W, COAST_H);
        let (fx, fy) = (self.mask_width / w, self.mask_height / h);
        let mut grid = vec![f32::INFINITY; w * h];
        for y in 0..h {
            for x in 0..w {
                let land = (0..fy).any(|dy| {
                    (0..fx).any(|dx| {
                        let bit = (y * fy + dy) * self.mask_width + x * fx + dx;
                        self.mask[bit / 64] >> (bit % 64) & 1 != 0
                    })
                });
                if land == from_land {
                    grid[y * w + x] = 0.0;
                }
            }
        }
        const DIAGONAL: f32 = std::f32::consts::SQRT_2;
        for _ in 0..2 {
            for y in 0..h {
                for x in 0..w {
                    let mut best = grid[y * w + x];
                    for (dx, dy, cost) in [
                        (-1i32, 0i32, 1.0),
                        (0, -1, 1.0),
                        (-1, -1, DIAGONAL),
                        (1, -1, DIAGONAL),
                    ] {
                        let ny = y as i32 + dy;
                        if ny < 0 {
                            continue;
                        }
                        let nx = (x as i32 + dx).rem_euclid(w as i32) as usize;
                        best = best.min(grid[ny as usize * w + nx] + cost);
                    }
                    grid[y * w + x] = best;
                }
            }
            for y in (0..h).rev() {
                for x in (0..w).rev() {
                    let mut best = grid[y * w + x];
                    for (dx, dy, cost) in [
                        (1i32, 0i32, 1.0),
                        (0, 1, 1.0),
                        (1, 1, DIAGONAL),
                        (-1, 1, DIAGONAL),
                    ] {
                        let ny = y as i32 + dy;
                        if ny >= h as i32 {
                            continue;
                        }
                        let nx = (x as i32 + dx).rem_euclid(w as i32) as usize;
                        best = best.min(grid[ny as usize * w + nx] + cost);
                    }
                    grid[y * w + x] = best;
                }
            }
        }
        grid
    }

    /// A distance grid's value at a point, in kilometres, blended between cells.
    fn grid_km(grid: &[f32], lat: f64, lon: f64) -> f64 {
        let fx = (lon + 180.0) / 360.0 * COAST_W as f64 - 0.5;
        let fy = ((90.0 - lat) / 180.0 * COAST_H as f64 - 0.5).clamp(0.0, COAST_H as f64 - 1.0);
        let (x0, y0) = (fx.floor(), fy.floor());
        let (tx, ty) = (fx - x0, fy - y0);
        let at = |x: f64, y: f64| {
            let x = (x as i64).rem_euclid(COAST_W as i64) as usize;
            f64::from(grid[(y as usize).min(COAST_H - 1) * COAST_W + x])
        };
        let top = at(x0, y0) * (1.0 - tx) + at(x0 + 1.0, y0) * tx;
        let bottom = at(x0, y0 + 1.0) * (1.0 - tx) + at(x0 + 1.0, y0 + 1.0) * tx;
        (top * (1.0 - ty) + bottom * ty) * COAST_CELL_KM
    }

    /// The sea's depth in metres at a point: shallow by the coast, deeper out.
    fn depth(&self, lat: f64, lon: f64) -> f64 {
        let km = Self::grid_km(&self.coast, lat, lon);
        SHELF + km.min(DEEP_KM) * SLOPE
    }

    /// Latitude and longitude in degrees of a direction in the planet's frame.
    pub fn lat_lon(direction: [f64; 3]) -> (f64, f64) {
        let length = direction
            .iter()
            .map(|v| v * v)
            .sum::<f64>()
            .sqrt()
            .max(1e-300);
        let lat = (direction[1] / length).clamp(-1.0, 1.0).asin().to_degrees();
        let lon = (-direction[2]).atan2(direction[0]).to_degrees();
        (lat, lon)
    }

    /// The unit direction of a latitude and longitude in degrees.
    pub fn direction(lat: f64, lon: f64) -> [f64; 3] {
        let (lat, lon) = (lat.to_radians(), lon.to_radians());
        [lat.cos() * lon.cos(), lat.sin(), -lat.cos() * lon.sin()]
    }

    fn cell(&self, lat: f64, lon: f64, width: usize, height: usize) -> (usize, usize) {
        let x = ((lon + 180.0) / 360.0 * width as f64).floor() as i64;
        let y = ((90.0 - lat) / 180.0 * height as f64).floor() as i64;
        (
            x.rem_euclid(width as i64) as usize,
            y.clamp(0, height as i64 - 1) as usize,
        )
    }

    /// Whether the point is land.
    pub fn is_land(&self, lat: f64, lon: f64) -> bool {
        let (x, y) = self.cell(lat, lon, self.mask_width, self.mask_height);
        let bit = y * self.mask_width + x;
        self.mask[bit / 64] >> (bit % 64) & 1 != 0
    }

    fn land_metres(&self, lat: f64, lon: f64) -> f64 {
        let fx = (lon + 180.0) / 360.0 * self.width as f64 - 0.5;
        let fy =
            ((90.0 - lat) / 180.0 * self.height as f64 - 0.5).clamp(0.0, self.height as f64 - 1.0);
        let (x0, y0) = (fx.floor(), fy.floor());
        let (tx, ty) = (fx - x0, fy - y0);
        let at = |x: f64, y: f64| {
            let x = (x as i64).rem_euclid(self.width as i64) as usize;
            let y = (y as usize).min(self.height - 1);
            let q = f64::from(self.heights[y * self.width + x]);
            (q * TOP.sqrt() / 255.0).powi(2)
        };
        let top = at(x0, y0) * (1.0 - tx) + at(x0 + 1.0, y0) * tx;
        let bottom = at(x0, y0 + 1.0) * (1.0 - tx) + at(x0 + 1.0, y0 + 1.0) * tx;
        top * (1.0 - ty) + bottom * ty
    }

    /// Whether the cell at the point and its eight neighbours (about 10 km each way)
    /// are all land.
    fn inland(&self, lat: f64, lon: f64) -> bool {
        let step = 180.0 / self.mask_height as f64;
        (-1..=1).all(|dy| {
            (-1..=1).all(|dx| self.is_land(lat + f64::from(dy) * step, lon + f64::from(dx) * step))
        })
    }

    /// What the surface looks like from far above: the sea shaded by its depth, ice
    /// at the poles and on high ground, desert inland in the dry belts, else forest
    /// or rock by height. Presentation only; Modern paints its orbital globe with it.
    pub fn colour(&self, direction: [f64; 3]) -> [u8; 3] {
        let (lat, lon) = Self::lat_lon(direction);
        let mix = |a: [f64; 3], b: [f64; 3], t: f64| -> [f64; 3] {
            std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t.clamp(0.0, 1.0))
        };
        let rgb = if self.is_land(lat, lon) {
            let metres = self.land_metres(lat, lon);
            let inland = Self::grid_km(&self.inland, lat, lon);
            let north = lat.abs();
            let mut c = if north < 15.0 {
                [0.10, 0.34, 0.13]
            } else if north < 50.0 {
                [0.25, 0.42, 0.19]
            } else {
                [0.19, 0.32, 0.22]
            };
            // The dry belts: far from the sea, in the subtropics (and the cold desert).
            let dry = if (12.0..=40.0).contains(&north) {
                (inland / 700.0 - 0.45).clamp(0.0, 1.0)
            } else {
                0.0
            };
            c = mix(c, [0.74, 0.62, 0.40], dry);
            c = mix(c, [0.45, 0.40, 0.35], (metres - 1500.0) / 2000.0);
            let snow = ((north - 62.0) / 6.0).max((metres - 3800.0) / 1200.0);
            mix(c, [0.93, 0.95, 0.97], snow)
        } else {
            let depth = self.depth(lat, lon);
            mix([0.14, 0.50, 0.62], [0.02, 0.08, 0.26], depth / 3000.0)
        };
        rgb.map(|v| (v * 255.0).round() as u8)
    }

    /// The nearest point to a city that is surely land, with ground to put a
    /// starport on: the city's own where it is, else the closest within 2 degrees.
    pub fn nearest_inland(&self, lat: f64, lon: f64) -> (f64, f64) {
        if self.inland(lat, lon) {
            return (lat, lon);
        }
        let step = 180.0 / self.mask_height as f64;
        let mut best: Option<(f64, f64, f64)> = None;
        for dy in -23..=23 {
            for dx in -23..=23 {
                let (la, lo) = (lat + f64::from(dy) * step, lon + f64::from(dx) * step);
                if !(-85.0..=85.0).contains(&la) || !self.inland(la, lo) {
                    continue;
                }
                let away = f64::from(dy * dy + dx * dx);
                if best.is_none_or(|b| away < b.0) {
                    best = Some((away, la, lo));
                }
            }
        }
        best.map_or((lat, lon), |(_, la, lo)| (la, lo))
    }

    /// The height above the sea in metres at a direction in the planet's frame:
    /// at least one metre on land, and the sea's depth below zero at sea.
    pub fn elevation(&self, direction: [f64; 3]) -> f64 {
        let (lat, lon) = Self::lat_lon(direction);
        if self.is_land(lat, lon) {
            self.land_metres(lat, lon).max(1.0)
        } else {
            -self.depth(lat, lon)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(lat: f64, lon: f64) -> f64 {
        map().elevation(EarthMap::direction(lat, lon))
    }

    #[test]
    fn the_grid_holds_the_continents_and_the_seas() {
        let earth = map();
        for (name, lat, lon, land) in [
            ("London", 51.5, -0.1, true),
            ("Paris", 48.86, 2.35, true),
            ("New York", 40.71, -74.0, true),
            ("Tokyo", 35.68, 139.7, true),
            ("Moscow", 55.75, 37.6, true),
            ("Sacramento", 38.58, -121.49, true),
            ("Sydney", -33.87, 151.2, true),
            ("Cairo", 30.04, 31.24, true),
            ("Mid Atlantic", 30.0, -40.0, false),
            ("Mid Pacific", 0.0, -140.0, false),
            ("Indian Ocean", -30.0, 80.0, false),
            ("Caspian Sea", 42.0, 50.5, false),
            ("Antarctica", -80.0, 0.0, true),
            ("North Sea", 56.0, 3.0, false),
        ] {
            assert_eq!(earth.is_land(lat, lon), land, "{name}");
        }
    }

    #[test]
    fn mountains_stand_where_they_do() {
        assert!(at(27.99, 86.93) > 5_500.0, "Everest {}", at(27.99, 86.93));
        assert!(at(-32.65, -70.0) > 3_000.0, "Aconcagua");
        assert!(at(51.5, -0.1) < 200.0, "London");
        assert!(at(52.4, 4.9) < 50.0, "Amsterdam");
        assert!(at(30.0, -40.0) < 0.0);
        // The sea is deeper the further it is from land.
        assert!(
            at(56.0, 3.0) > at(30.0, -40.0),
            "North Sea against the Atlantic"
        );
        assert!(
            at(30.0, -40.0) < -1_500.0,
            "mid Atlantic {}",
            at(30.0, -40.0)
        );
        assert!(at(51.0, 1.5) > -600.0, "the Channel {}", at(51.0, 1.5));
    }

    #[test]
    fn the_globe_is_blue_at_sea_and_green_in_europe() {
        let earth = map();
        let [r, _, b] = earth.colour(EarthMap::direction(0.0, -140.0));
        assert!(b > r * 2, "Pacific {r} {b}");
        let [r, g, b] = earth.colour(EarthMap::direction(48.0, 8.0));
        assert!(g > r && g > b, "Germany {r} {g} {b}");
        let [r, g, b] = earth.colour(EarthMap::direction(23.0, 12.0));
        assert!(r > b && g > b, "Sahara {r} {g} {b}");
        let [r, _, b] = earth.colour(EarthMap::direction(-85.0, 0.0));
        assert!(r > 200 && b > 200, "Antarctica");
    }

    #[test]
    fn each_city_is_on_ground_near_where_it_is() {
        let earth = map();
        for (name, lat, lon) in CITIES {
            let (a, b) = earth.nearest_inland(lat, lon);
            assert!(earth.is_land(a, b), "{name}");
            // The kilometres moved: 111 per degree of latitude, less of longitude.
            let km = (((a - lat) * 111.0).powi(2)
                + ((b - lon) * 111.0 * lat.to_radians().cos()).powi(2))
            .sqrt();
            assert!(km < 60.0, "{name} moved {km} km");
        }
        assert_eq!(angle_word(90.0), 0x4000);
        assert_eq!(angle_word(-90.0), 0xc000);
        assert_eq!(angle_word(180.0), 0x8000);
    }

    #[test]
    fn a_direction_and_its_coordinates_agree() {
        for (lat, lon) in [
            (0.0, 0.0),
            (51.5, -0.1),
            (-33.9, 151.2),
            (89.0, 120.0),
            (10.0, 179.5),
        ] {
            let (a, b) = EarthMap::lat_lon(EarthMap::direction(lat, lon));
            assert!(
                (a - lat).abs() < 1e-9 && (b - lon).abs() < 1e-9,
                "{lat} {lon}: {a} {b}"
            );
        }
        // Longitude 90 east is along -z, so the frame is right-handed with +y north.
        let east = EarthMap::direction(0.0, 90.0);
        assert!(east[2] < -0.999);
    }

    #[test]
    fn off_unless_asked_and_only_for_earth() {
        assert!(!applies(EARTH_SEED));
        set_enabled(true);
        assert!(applies(EARTH_SEED));
        assert!(!applies(0x1234_5678));
        set_enabled(false);
    }
}
