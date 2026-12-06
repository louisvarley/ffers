//! Modern only: the ground of a settlement or starport town. Its flat parts
//! (paving, tarmac, landing pads and fields) and its planned roads become
//! textured meshes, with textures generated here for the kind of world and the
//! technology of the place.

use ffe_core::planet::Tier;
use ffe_core::settlement::{Climate, Material, Part, Shape};
use ffe_core::town_plan::{Junction, Road, Route};
use ffe_render::{MeshVertex, StaticMesh};
use std::collections::BTreeMap;
use std::sync::Arc;

/// Colour map slots from here name a generated floor texture.
pub const FLOOR_SLOT: u32 = 1_000;

/// The kinds of ground, lowest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Surface {
    Field,
    Paving,
    Tarmac,
    Track,
    Road,
    Avenue,
    Approach,
    Junction,
    Pad,
}

impl Surface {
    const ALL: [Surface; 9] = [
        Surface::Field,
        Surface::Paving,
        Surface::Tarmac,
        Surface::Track,
        Surface::Road,
        Surface::Avenue,
        Surface::Approach,
        Surface::Junction,
        Surface::Pad,
    ];

    fn of_road(class: Road) -> Self {
        match class {
            Road::Track => Surface::Track,
            Road::Street => Surface::Road,
            Road::Avenue => Surface::Avenue,
            Road::Approach => Surface::Approach,
        }
    }

    fn of(material: Material) -> Option<Self> {
        Some(match material {
            Material::Field(_) => Surface::Field,
            Material::Concrete => Surface::Paving,
            Material::Asphalt => Surface::Road,
            Material::Tarmac => Surface::Tarmac,
            Material::Pad => Surface::Pad,
            _ => return None,
        })
    }

    /// Metres above the ground, so one kind lies on another.
    fn height(self) -> f64 {
        0.08 + 0.06 * self as u8 as f64
    }
}

const CLIMATES: [Climate; 4] = [
    Climate::Temperate,
    Climate::Hot,
    Climate::Frozen,
    Climate::Airless,
];

const TIERS: [Tier; 3] = [Tier::Frontier, Tier::Settled, Tier::Advanced];

/// The colour map slot of a surface's texture on this kind of world, built to
/// this level of technology.
fn slot(surface: Surface, climate: Climate, tier: Tier) -> u32 {
    let climate = CLIMATES.iter().position(|&c| c == climate).unwrap_or(0) as u32;
    FLOOR_SLOT + (climate * 3 + tier as u32) * 16 + surface as u32
}

/// A square with a detailed shape has a plain one too: which is drawn depends
/// on how far its middle is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Shown {
    Always,
    Near,
    Far,
}

impl Shown {
    /// Where the detailed shapes give way to the plain ones, metres.
    pub const DETAIL: f64 = 450.0;

    /// Whether this one is drawn `range` metres off.
    pub fn at(self, range: f64) -> bool {
        match self {
            Shown::Always => true,
            Shown::Near => range < Shown::DETAIL,
            Shown::Far => range >= Shown::DETAIL,
        }
    }
}

/// One square's worth of one surface.
#[derive(Debug)]
pub struct Chunk {
    /// Where the mesh's own origin lies, east and north metres.
    pub middle: [f64; 2],
    /// The farthest it is worth drawing, metres.
    pub far: f64,
    pub shown: Shown,
    /// The colour map slot of its texture.
    pub slot: u32,
    /// Vertices about `middle`: x east, y up, z north, metres.
    pub mesh: Arc<StaticMesh>,
}

impl Chunk {
    /// This ground with each point's height replaced by `height` of its east,
    /// up and north metres.
    pub fn raised(&self, height: impl Fn(f64, f64, f64) -> f64) -> Chunk {
        let mut bounds = [[f32::INFINITY; 3], [f32::NEG_INFINITY; 3]];
        let vertices: Vec<MeshVertex> = self
            .mesh
            .vertices
            .iter()
            .map(|vertex| {
                let mut vertex = *vertex;
                let [x, y, z] = vertex.position.map(f64::from);
                vertex.position[1] = height(self.middle[0] + x, y, self.middle[1] + z) as f32;
                for k in 0..3 {
                    bounds[0][k] = bounds[0][k].min(vertex.position[k]);
                    bounds[1][k] = bounds[1][k].max(vertex.position[k]);
                }
                vertex
            })
            .collect();
        Chunk {
            middle: self.middle,
            far: self.far,
            shown: self.shown,
            slot: self.slot,
            mesh: Arc::new(StaticMesh { vertices, bounds }),
        }
    }
}

/// Ground is split into squares this wide, each lifted and culled by itself.
pub(crate) const CHUNK: f64 = 400.0;
/// The longest side of a piece of ground, so it can follow the land.
const STEP: f64 = 45.0;
/// Fields are wide open ground, where a long side shows the terrain through.
const FIELD_STEP: f64 = 14.0;
/// The width of ground one texture covers, metres.
const TILE: f64 = 16.0;

#[derive(Clone, Copy)]
struct Corner {
    at: [f64; 2],
    uv: [f64; 2],
}

/// Vertices gathered by kind and square, to be one mesh each.
type Squares = BTreeMap<(Surface, i32, i32), Vec<MeshVertex>>;

/// Smooth noise, 0 to 1, with features about `size` metres across.
fn blotches([x, z]: [f64; 2], size: f64) -> f64 {
    let [x, z] = [x / size, z / size];
    let (i, j) = (x.floor(), z.floor());
    let at = |di: f64, dj: f64| {
        let n = ((i + di) as i64 as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15)
            ^ ((j + dj) as i64 as u64).wrapping_mul(0xc2b2_ae3d_27d4_eb4f);
        (n.wrapping_mul(0x1656_67b1_9e37_79f9) >> 40) as f64 / (1u64 << 24) as f64
    };
    let ease = |t: f64| t * t * (3.0 - 2.0 * t);
    let (u, v) = (ease(x - i), ease(z - j));
    let near = at(0.0, 0.0) + (at(1.0, 0.0) - at(0.0, 0.0)) * u;
    let far = at(0.0, 1.0) + (at(1.0, 1.0) - at(0.0, 1.0)) * u;
    near + (far - near) * v
}

/// How worn open paving is at a place: stained and patched in broad areas, so
/// a wide apron does not read as one flat sheet. Roads keep their even colour.
fn wear(surface: Surface, at: [f64; 2]) -> f32 {
    match surface {
        Surface::Paving | Surface::Tarmac | Surface::Pad => {
            (0.84 + 0.20 * blotches(at, 120.0) + 0.12 * blotches(at, 37.0)) as f32
        }
        Surface::Field => (0.90 + 0.20 * blotches(at, 55.0)) as f32,
        _ => 1.0,
    }
}

fn push(
    squares: &mut Squares,
    surface: Surface,
    corners: [Corner; 3],
    height: f64,
    tint: [f32; 3],
    ground: &impl Fn([f64; 2]) -> Option<f64>,
) {
    let middle: [f64; 2] =
        std::array::from_fn(|k| corners.iter().map(|c| c.at[k]).sum::<f64>() / 3.0);
    let Some(under) = ground(middle) else {
        return;
    };
    let square = middle.map(|v| (v / CHUNK).floor() as i32);
    let origin = square.map(|v| (f64::from(v) + 0.5) * CHUNK);
    squares
        .entry((surface, square[0], square[1]))
        .or_default()
        .extend(corners.iter().map(|corner| {
            let y = ground(corner.at).unwrap_or(under) + height;
            let worn = wear(surface, corner.at);
            MeshVertex {
                position: [
                    (corner.at[0] - origin[0]) as f32,
                    y as f32,
                    (corner.at[1] - origin[1]) as f32,
                ],
                normal: [0.0, 1.0, 0.0],
                colour: [tint[0] * worn, tint[1] * worn, tint[2] * worn, 1.0],
                landscape: ffe_render::CITY_FLOOR,
                uv: corner.uv.map(|v| v as f32),
                canopy: 0.0,
                terrain_y: 0.0,
                relief: [0.0; 3],
            }
        }));
}

fn chunks(squares: Squares, climate: Climate, tier: Tier) -> Vec<Chunk> {
    squares
        .into_iter()
        .map(|((surface, east, north), vertices)| {
            let mut bounds = [[f32::INFINITY; 3], [f32::NEG_INFINITY; 3]];
            for vertex in &vertices {
                for k in 0..3 {
                    bounds[0][k] = bounds[0][k].min(vertex.position[k]);
                    bounds[1][k] = bounds[1][k].max(vertex.position[k]);
                }
            }
            Chunk {
                middle: [east, north].map(|v| (f64::from(v) + 0.5) * CHUNK),
                far: f64::INFINITY,
                shown: Shown::Always,
                slot: slot(surface, climate, tier),
                mesh: Arc::new(StaticMesh { vertices, bounds }),
            }
        })
        .collect()
}

/// The meshes of the flat parts among `parts`. `ground` gives the land's height
/// at a point (east, north metres), or `None` where nothing can be laid.
pub fn build<'a>(
    parts: impl Iterator<Item = &'a Part>,
    climate: Climate,
    tier: Tier,
    ground: impl Fn([f64; 2]) -> Option<f64>,
) -> Vec<Chunk> {
    let mut squares = Squares::new();
    for (index, part) in parts.enumerate() {
        if !matches!(part.shape, Shape::Flat | Shape::Disc) {
            continue;
        }
        let Some(surface) = Surface::of(part.material) else {
            continue;
        };
        // A hair apart, so two crossing pieces of one kind do not fight.
        let height = surface.height() + 0.01 * (index % 4) as f64;
        let tint = match part.material {
            Material::Field(kind) => [
                [1.0, 1.0, 1.0],
                [1.45, 1.28, 0.62],
                [1.12, 0.80, 0.62],
                [0.70, 0.96, 0.72],
            ][usize::from(kind) & 3],
            _ => [1.0; 3],
        };
        for corners in pieces(part, surface) {
            push(&mut squares, surface, corners, height, tint, &ground);
        }
    }
    chunks(squares, climate, tier)
}

/// The tint of a surface as dirty as `grime` (0 to 1).
fn soil(grime: f32) -> [f32; 3] {
    [1.0 - 0.22 * grime, 1.0 - 0.25 * grime, 1.0 - 0.29 * grime]
}

/// The same ground, as dirty as `grime`.
pub fn soiled(chunks: Vec<Chunk>, grime: f32) -> Vec<Chunk> {
    let tint = soil(grime);
    chunks
        .into_iter()
        .map(|chunk| {
            let vertices = chunk
                .mesh
                .vertices
                .iter()
                .map(|vertex| {
                    let mut vertex = *vertex;
                    for k in 0..3 {
                        vertex.colour[k] *= tint[k];
                    }
                    vertex
                })
                .collect();
            Chunk {
                mesh: Arc::new(StaticMesh {
                    vertices,
                    bounds: chunk.mesh.bounds,
                }),
                ..chunk
            }
        })
        .collect()
}

/// The meshes of a plan's roads: a ribbon along each, following the ground, and
/// a plain patch over each junction. `grime` (0 to 1) darkens them.
pub fn roads(
    routes: &[Route],
    junctions: &[Junction],
    climate: Climate,
    tier: Tier,
    grime: f32,
    ground: impl Fn([f64; 2]) -> Option<f64>,
) -> Vec<Chunk> {
    /// The longest length of ribbon between two samples of the ground.
    const SPAN: f64 = 12.0;
    let tint = soil(grime);
    let mut squares = Squares::new();
    for (index, route) in routes.iter().enumerate() {
        let surface = Surface::of_road(route.class);
        let half = route.class.width() * 0.5;
        // The line, with a point at least every span.
        let mut line: Vec<[f64; 2]> = Vec::new();
        for pair in route.points.windows(2) {
            let length = (pair[1][0] - pair[0][0]).hypot(pair[1][1] - pair[0][1]);
            let count = (length / SPAN).ceil().max(1.0) as usize;
            for i in 0..count {
                let t = i as f64 / count as f64;
                line.push(std::array::from_fn(|k| {
                    pair[0][k] + (pair[1][k] - pair[0][k]) * t
                }));
            }
        }
        line.extend(route.points.last().copied());
        if line.len() < 2 {
            continue;
        }
        let mut walked = 0.0;
        let edges: Vec<[Corner; 2]> = (0..line.len())
            .map(|i| {
                if i > 0 {
                    walked += (line[i][0] - line[i - 1][0]).hypot(line[i][1] - line[i - 1][1]);
                }
                let (a, b) = (line[i.saturating_sub(1)], line[(i + 1).min(line.len() - 1)]);
                let length = (b[0] - a[0]).hypot(b[1] - a[1]).max(1e-6);
                let left = [-(b[1] - a[1]) / length, (b[0] - a[0]) / length];
                [1.0, -1.0].map(|side| Corner {
                    at: [
                        line[i][0] + left[0] * half * side,
                        line[i][1] + left[1] * half * side,
                    ],
                    uv: [0.5 - 0.5 * side, walked / TILE],
                })
            })
            .collect();
        let height = surface.height() + 0.008 * (index % 5) as f64;
        for pair in edges.windows(2) {
            let ([a, b], [c, d]) = (pair[0], pair[1]);
            push(&mut squares, surface, [a, c, d], height, tint, &ground);
            push(&mut squares, surface, [a, d, b], height, tint, &ground);
        }
    }
    for (index, junction) in junctions.iter().enumerate() {
        let surface = if junction.class == Road::Track {
            Surface::Track
        } else {
            Surface::Junction
        };
        const SIDES: usize = 10;
        let radius = junction.class.width() * 0.56;
        let corner = |angle: f64, out: f64| {
            let at = [
                junction.at[0] + angle.cos() * out,
                junction.at[1] + angle.sin() * out,
            ];
            Corner {
                at,
                // The middle of a track's texture; a junction's repeats freely.
                uv: if surface == Surface::Track {
                    [0.5, (angle.sin() * out) / TILE]
                } else {
                    [at[0] / TILE, at[1] / TILE]
                },
            }
        };
        let height = Surface::Junction.height() + 0.006 * (index % 3) as f64;
        for side in 0..SIDES {
            let turn = |k: usize| std::f64::consts::TAU * k as f64 / SIDES as f64;
            let triangle = [
                corner(0.0, 0.0),
                corner(turn(side + 1), radius),
                corner(turn(side), radius),
            ];
            push(&mut squares, surface, triangle, height, tint, &ground);
        }
    }
    chunks(squares, climate, tier)
}

/// A flat part as triangles short enough to follow the ground, with their texture places.
fn pieces(part: &Part, surface: Surface) -> Vec<[Corner; 3]> {
    let [width, _, depth] = part.size;
    let step = if surface == Surface::Field {
        FIELD_STEP
    } else {
        STEP
    };
    let (sin, cos) = part.yaw.sin_cos();
    let corner = |x: f64, z: f64| {
        let uv = match surface {
            // Across the road, then along it.
            Surface::Road if width >= depth => [z / depth + 0.5, x / TILE],
            Surface::Road => [x / width + 0.5, z / TILE],
            Surface::Pad => [x / width + 0.5, z / depth + 0.5],
            _ => [x / TILE, z / TILE],
        };
        Corner {
            at: [
                part.at[0] + x * cos - z * sin,
                part.at[1] + x * sin + z * cos,
            ],
            uv,
        }
    };
    let mut out = Vec::new();
    if part.shape == Shape::Disc {
        const SIDES: usize = 24;
        let radius = width * 0.5;
        let rings = (radius / step).ceil().max(1.0) as usize;
        let point = |ring: usize, side: usize| {
            let angle = std::f64::consts::TAU * side as f64 / SIDES as f64;
            let out = radius * ring as f64 / rings as f64;
            corner(out * angle.cos(), out * angle.sin())
        };
        for side in 0..SIDES {
            out.push([point(0, 0), point(1, side + 1), point(1, side)]);
            for ring in 1..rings {
                let (a, b) = (point(ring, side), point(ring, side + 1));
                let (c, d) = (point(ring + 1, side), point(ring + 1, side + 1));
                out.push([a, b, d]);
                out.push([a, d, c]);
            }
        }
    } else {
        let across = (width / step).ceil().max(1.0) as usize;
        let along = (depth / step).ceil().max(1.0) as usize;
        let point = |i: usize, j: usize| {
            corner(
                width * (i as f64 / across as f64 - 0.5),
                depth * (j as f64 / along as f64 - 0.5),
            )
        };
        for i in 0..across {
            for j in 0..along {
                let (a, b) = (point(i, j), point(i + 1, j));
                let (c, d) = (point(i, j + 1), point(i + 1, j + 1));
                out.push([a, c, d]);
                out.push([a, d, b]);
            }
        }
    }
    out
}

/// A generated texture's side in texels.
const SIDE: usize = 512;
/// A lamp painted into a texture: the shader lights this colour after dark.
const LAMP: [f32; 3] = [255.0, 200.0, 60.0];
/// The cool guide lights of high technology, lit the same way.
const GUIDE: [f32; 3] = [60.0, 205.0, 255.0];

/// A kind of world's colours.
struct Style {
    paving: [f32; 3],
    road: [f32; 3],
    line: [f32; 3],
    tarmac: [f32; 3],
    pad: [f32; 3],
    mark: [f32; 3],
    field: [f32; 3],
    /// Metal decking rather than laid stone and asphalt.
    deck: bool,
    snow: f32,
}

fn style(climate: Climate) -> Style {
    match climate {
        Climate::Temperate => Style {
            paving: [112.0, 113.0, 110.0],
            road: [56.0, 57.0, 61.0],
            line: [196.0, 192.0, 168.0],
            tarmac: [78.0, 80.0, 84.0],
            pad: [74.0, 77.0, 84.0],
            mark: [210.0, 168.0, 44.0],
            field: [84.0, 116.0, 56.0],
            deck: false,
            snow: 0.0,
        },
        Climate::Hot => Style {
            paving: [128.0, 114.0, 96.0],
            road: [66.0, 60.0, 56.0],
            line: [206.0, 186.0, 140.0],
            tarmac: [94.0, 84.0, 74.0],
            pad: [90.0, 82.0, 74.0],
            mark: [218.0, 118.0, 40.0],
            field: [146.0, 122.0, 72.0],
            deck: false,
            snow: 0.0,
        },
        Climate::Frozen => Style {
            paving: [158.0, 168.0, 180.0],
            road: [58.0, 66.0, 78.0],
            line: [186.0, 198.0, 214.0],
            tarmac: [104.0, 114.0, 128.0],
            pad: [80.0, 90.0, 106.0],
            mark: [222.0, 134.0, 52.0],
            field: [178.0, 190.0, 200.0],
            deck: false,
            snow: 0.5,
        },
        Climate::Airless => Style {
            paving: [96.0, 98.0, 104.0],
            road: [66.0, 68.0, 76.0],
            line: [214.0, 128.0, 46.0],
            tarmac: [80.0, 82.0, 90.0],
            pad: [64.0, 66.0, 74.0],
            mark: [222.0, 128.0, 44.0],
            field: [112.0, 108.0, 102.0],
            deck: true,
            snow: 0.0,
        },
    }
}

/// 0..1 from a texel or cell.
fn hash(x: usize, y: usize, seed: usize) -> f32 {
    let mut h = (x as u32)
        .wrapping_mul(0x8da6_b343)
        .wrapping_add((y as u32).wrapping_mul(0xd816_3841))
        .wrapping_add((seed as u32).wrapping_mul(0xcb1a_b31f));
    h ^= h >> 13;
    h = h.wrapping_mul(0x5bd1_e995);
    h ^= h >> 15;
    (h & 0xffff) as f32 / 65_535.0
}

/// Smooth noise that repeats across the texture, `cells` to a side.
fn noise(x: usize, y: usize, cells: usize, seed: usize) -> f32 {
    let step = SIDE / cells;
    let (cx, cy) = (x / step, y / step);
    let fade = |t: f32| t * t * (3.0 - 2.0 * t);
    let (fx, fy) = (
        fade((x % step) as f32 / step as f32),
        fade((y % step) as f32 / step as f32),
    );
    let at = |i: usize, j: usize| hash((cx + i) % cells, (cy + j) % cells, seed);
    let low = at(0, 0) + (at(1, 0) - at(0, 0)) * fx;
    let high = at(0, 1) + (at(1, 1) - at(0, 1)) * fx;
    low + (high - low) * fy
}

fn shade(colour: [f32; 3], k: f32) -> [f32; 3] {
    colour.map(|v| v * k)
}

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t.clamp(0.0, 1.0))
}

/// Slabs or plates `side` texels wide: their joints, bevels and rivets.
fn panels(colour: [f32; 3], x: usize, y: usize, side: usize, deck: bool) -> [f32; 3] {
    let (px, py) = (x % side, y % side);
    let tone = 0.88 + 0.24 * hash(x / side, y / side, side);
    let mut out = shade(colour, tone);
    if px < 3 || py < 3 {
        return shade(out, 0.66);
    }
    if deck {
        // A lit upper edge, a shadowed lower one, rivets at the corners.
        if px < 7 || py < 7 {
            out = shade(out, 1.16);
        } else if px >= side - 5 || py >= side - 5 {
            out = shade(out, 0.82);
        }
        let near = |v: usize| (12..17).contains(&v) || (side - 15..side - 10).contains(&v);
        if near(px) && near(py) {
            out = shade(out, 1.4);
        }
    }
    out
}

/// A road's texel, across `x` and along `y`: `Ok` for a light, left as it is,
/// `Err` for a surface still to be grained and weathered.
fn road_texel(
    surface: Surface,
    style: &Style,
    tier: Tier,
    x: usize,
    y: usize,
) -> Result<[f32; 3], [f32; 3]> {
    let u = x as f32 / SIDE as f32;
    let edge = u.min(1.0 - u);
    let middle = (u - 0.5).abs();
    // Two worn wheel tracks.
    let worn = ((u - 0.5).abs() - 0.22).abs() < 0.07;
    if surface == Surface::Track {
        // Earth or gravel with ruts and a rough edge.
        let earth = mix(style.field, [138.0, 116.0, 92.0], 0.7);
        let earth = mix(earth, style.road, 0.15);
        let loose = 0.8 + 0.4 * noise(x, y, 64, 21);
        let rut = if worn { 0.72 } else { 1.0 };
        let rim = if edge < 0.1 + 0.08 * noise(x, y, 32, 22) {
            0.82
        } else {
            1.0
        };
        return Err(shade(earth, loose * rut * rim));
    }
    if surface == Surface::Junction {
        let base = if tier == Tier::Advanced {
            shade(style.road, 0.86)
        } else {
            style.road
        };
        return Err(shade(base, 0.92 + 0.16 * noise(x, y, 32, 23)));
    }
    match tier {
        // Patched, unmarked surfacing with a gravel shoulder.
        Tier::Frontier => {
            if edge < 0.07 {
                Err(mix(style.road, [140.0, 126.0, 104.0], 0.7))
            } else {
                let patch = if noise(x, y, 8, 24) > 0.64 { 1.2 } else { 1.0 };
                Err(shade(style.road, patch * if worn { 0.86 } else { 1.04 }))
            }
        }
        // Kerbs, lane lines and a broken or double middle line.
        Tier::Settled => {
            if edge < 0.045 {
                Err(shade(style.paving, if y % 64 < 3 { 0.7 } else { 1.12 }))
            } else if surface != Surface::Road && (0.065..0.085).contains(&edge) {
                Err(style.line)
            } else if surface == Surface::Approach && (0.1..0.14).contains(&edge) {
                // The approach's hazard border.
                Err(if (x + y) % 96 < 48 {
                    style.mark
                } else {
                    shade(style.road, 0.8)
                })
            } else if surface == Surface::Road && middle < 0.012 && y < SIDE / 2 {
                Err(style.line)
            } else if surface != Surface::Road && (0.012..0.026).contains(&middle) {
                Err(style.mark)
            } else if surface != Surface::Road
                && ((u - 0.27).abs() < 0.008 || (u - 0.73).abs() < 0.008)
                && y % 256 < 110
            {
                Err(style.line)
            } else {
                Err(shade(style.road, if worn { 0.9 } else { 1.0 }))
            }
        }
        // Smooth composite with raised light kerbs, recessed edge lights and
        // fine lane markings.
        Tier::Advanced => {
            let deck = shade(mix(style.road, [58.0, 66.0, 80.0], 0.55), 1.0);
            let guide = if surface == Surface::Road {
                LAMP
            } else {
                GUIDE
            };
            if edge < 0.035 {
                Err(shade(style.paving, 1.22))
            } else if (0.045..0.07).contains(&edge) && y % 128 < 44 {
                Ok(guide)
            } else if (0.04..0.08).contains(&edge) {
                Err(shade(deck, 0.6))
            } else if surface == Surface::Approach && middle < 0.012 && y % 256 < 90 {
                Ok(GUIDE)
            } else if surface == Surface::Approach
                && ((u - 0.5).abs() * 0.8 + ((y % 256) as f32 / SIDE as f32 - 0.2)).abs() < 0.014
                && middle < 0.2
            {
                // Chevrons pointing the way in.
                Err(style.mark)
            } else if surface != Surface::Road && (0.014..0.022).contains(&middle) {
                Err([150.0, 190.0, 215.0])
            } else if surface == Surface::Road && middle < 0.008 && y % 256 < 90 {
                Err([170.0, 182.0, 196.0])
            } else if y % 256 < 3 {
                Err(shade(deck, 0.78))
            } else {
                Err(deck)
            }
        }
    }
}

fn texel(surface: Surface, style: &Style, tier: Tier, x: usize, y: usize) -> [f32; 3] {
    let grain = 0.93 + 0.14 * hash(x, y, 1);
    let blotch = 0.9 + 0.2 * noise(x, y, 8, 2);
    let (u, v) = (x as f32 / SIDE as f32, y as f32 / SIDE as f32);
    let mut out = match surface {
        Surface::Paving => panels(style.paving, x, y, 128, style.deck),
        Surface::Tarmac => {
            let base = panels(style.tarmac, x, y, 256, style.deck);
            // Oil and tyre stains.
            shade(
                base,
                1.0 - 0.25 * (noise(x, y, 16, 5) - 0.62).max(0.0) * 2.6,
            )
        }
        Surface::Track
        | Surface::Road
        | Surface::Avenue
        | Surface::Approach
        | Surface::Junction => match road_texel(surface, style, tier, x, y) {
            Ok(lit) => return lit,
            Err(colour) => colour,
        },
        Surface::Pad => {
            let centre = (u - 0.5).hypot(v - 0.5);
            let edge = u.min(1.0 - u).min(v).min(1.0 - v);
            let upright = ((u - 0.5).abs() - 0.085).abs() < 0.022 && (v - 0.5).abs() < 0.13;
            let bar = (u - 0.5).abs() < 0.085 && (v - 0.5).abs() < 0.022;
            let corner = [0.12, 0.88]
                .iter()
                .any(|a| [0.12, 0.88].iter().any(|b| (u - a).hypot(v - b) < 0.018));
            let angle = (v - 0.5).atan2(u - 0.5);
            let spoke = (angle * 8.0 / std::f32::consts::TAU).fract().abs();
            let around = (centre - 0.40).abs() < 0.012 && spoke.min(1.0 - spoke) < 0.06;
            if corner || around {
                return LAMP;
            } else if (0.025..0.06).contains(&edge) {
                // Hazard stripes round the edge.
                if (x + y) % 64 < 32 {
                    style.mark
                } else {
                    shade(style.pad, 0.55)
                }
            } else if upright || bar {
                [206.0, 208.0, 212.0]
            } else if (centre - 0.31).abs() < 0.018 {
                style.mark
            } else if centre < 0.31 {
                shade(style.pad, 0.86)
            } else {
                panels(style.pad, x, y, 64, style.deck)
            }
        }
        Surface::Field => {
            let row = (x % 64) as f32 / 64.0;
            let furrow = if row < 0.28 { 0.72 } else { 1.0 };
            shade(style.field, furrow * (0.82 + 0.36 * noise(x, y, 32, 7)))
        }
    };
    out = shade(out, grain * blotch);
    // Drifts lie on everything but the swept roads.
    let road = matches!(
        surface,
        Surface::Road | Surface::Avenue | Surface::Approach | Surface::Junction
    );
    if style.snow > 0.0 && !road {
        let drift = (noise(x, y, 4, 11) * 0.7 + noise(x, y, 32, 12) * 0.3 - 0.52) * 5.0;
        out = mix(out, [224.0, 230.0, 238.0], drift.min(style.snow * 1.6));
    }
    out
}

/// The generated texture a floor slot names. Its alpha is how strongly street
/// lamps pool their light on it after dark.
pub fn texture(slot: u32) -> ffe_render::ColourMap {
    let index = slot.saturating_sub(FLOOR_SLOT);
    let kind = (index / 16) as usize % (CLIMATES.len() * TIERS.len());
    let climate = CLIMATES[kind / TIERS.len()];
    let tier = TIERS[kind % TIERS.len()];
    let surface = Surface::ALL[(index % 16) as usize % Surface::ALL.len()];
    let style = style(climate);
    let pools: u8 = match (surface, tier) {
        (Surface::Field | Surface::Track, _) => 0,
        (_, Tier::Frontier) => 40,
        (Surface::Paving, _) => 150,
        _ => 255,
    };
    let mut rgba = Vec::with_capacity(SIDE * SIDE * 4);
    for y in 0..SIDE {
        for x in 0..SIDE {
            let rgb = texel(surface, &style, tier, x, y);
            rgba.extend(rgb.map(|v| v.clamp(0.0, 255.0) as u8));
            // The upload multiplies colour by alpha, so alpha stays in the
            // upper half; the shader divides it out again.
            rgba.push(128 + pools / 2);
        }
    }
    ffe_render::ColourMap {
        id: (17 << 40) | u64::from(slot),
        width: SIDE as u32,
        height: SIDE as u32,
        rgba: rgba.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(material: Material, shape: Shape, size: [f64; 2], yaw: f64) -> Part {
        Part {
            shape,
            material,
            at: [10.0, 20.0],
            size: [size[0], 0.2, size[1]],
            yaw,
        }
    }

    #[test]
    fn ground_follows_the_land_in_short_pieces() {
        let parts = [flat(Material::Asphalt, Shape::Flat, [300.0, 12.0], 0.3)];
        let chunks = build(parts.iter(), Climate::Hot, Tier::Settled, |at| {
            Some(at[0] * 0.1)
        });
        assert!(!chunks.is_empty());
        let mut triangles = 0;
        for chunk in &chunks {
            assert_eq!(chunk.slot, slot(Surface::Road, Climate::Hot, Tier::Settled));
            for vertex in &chunk.mesh.vertices {
                let east = chunk.middle[0] + f64::from(vertex.position[0]);
                let above = f64::from(vertex.position[1]) - east * 0.1;
                assert!((0.3..0.36).contains(&above), "{above}");
                // Across the road from one edge to the other.
                assert!((-0.001..=1.001).contains(&vertex.uv[0]));
            }
            triangles += chunk.mesh.vertices.len() / 3;
        }
        assert_eq!(triangles, 7 * 2);
        assert!(build(parts.iter(), Climate::Hot, Tier::Settled, |_| None).is_empty());
    }

    #[test]
    fn a_disc_and_a_pad_cover_their_own_ground() {
        let parts = [
            flat(Material::Concrete, Shape::Disc, [200.0, 200.0], 0.0),
            flat(Material::Pad, Shape::Flat, [60.0, 60.0], 1.0),
            flat(Material::Metal, Shape::Flat, [60.0, 60.0], 0.0),
        ];
        let chunks = build(parts.iter(), Climate::Airless, Tier::Settled, |_| Some(0.0));
        let area = |wanted: Surface| -> f64 {
            chunks
                .iter()
                .filter(|chunk| chunk.slot == slot(wanted, Climate::Airless, Tier::Settled))
                .flat_map(|chunk| chunk.mesh.vertices.chunks_exact(3))
                .map(|t| {
                    let [a, b, c] = [0, 1, 2].map(|k| t[k].position);
                    f64::from(((b[0] - a[0]) * (c[2] - a[2]) - (c[0] - a[0]) * (b[2] - a[2])).abs())
                        * 0.5
                })
                .sum()
        };
        assert!((area(Surface::Paving) / (std::f64::consts::PI * 10_000.0) - 1.0).abs() < 0.02);
        assert!((area(Surface::Pad) - 3_600.0).abs() < 1.0);
    }

    #[test]
    fn every_surface_has_its_own_texture_on_every_kind_of_world() {
        let mut seen = Vec::new();
        for climate in CLIMATES {
            for surface in Surface::ALL {
                let map = texture(slot(surface, climate, Tier::Settled));
                assert_eq!(map.rgba.len(), SIDE * SIDE * 4);
                assert!(!seen.contains(&map.rgba), "{climate:?} {surface:?}");
                seen.push(map.rgba);
            }
        }
        // A dirt track is never lit; an advanced road carries its own lights.
        let alpha = |surface, tier| texture(slot(surface, Climate::Hot, tier)).rgba[3];
        assert_eq!(alpha(Surface::Track, Tier::Advanced), 128);
        assert_eq!(alpha(Surface::Road, Tier::Advanced), 255);
        let lit = texture(slot(Surface::Avenue, Climate::Hot, Tier::Advanced));
        assert!(lit.rgba.chunks_exact(4).any(|p| p[..3] == [60, 205, 255]));
    }

    #[test]
    fn roads_follow_the_land_and_cap_their_junctions() {
        let routes = [Route {
            class: Road::Avenue,
            points: vec![[0.0, 0.0], [100.0, 0.0]],
        }];
        let junctions = [Junction {
            at: [100.0, 0.0],
            class: Road::Avenue,
        }];
        let chunks = roads(
            &routes,
            &junctions,
            Climate::Temperate,
            Tier::Settled,
            0.0,
            |at| Some(at[0] * 0.05),
        );
        assert!(chunks.len() >= 2);
        for chunk in &chunks {
            for vertex in &chunk.mesh.vertices {
                let east = chunk.middle[0] + f64::from(vertex.position[0]);
                let above = f64::from(vertex.position[1]) - east * 0.05;
                assert!((0.2..0.6).contains(&above), "{above}");
            }
        }
    }
}
