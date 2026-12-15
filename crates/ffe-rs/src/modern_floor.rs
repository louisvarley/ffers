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
/// A texture slot that is always installed, for ground meshes that sample none.
pub(crate) fn plain_slot(climate: Climate, tier: Tier) -> u32 {
    slot(Surface::Paving, climate, tier)
}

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
    /// A surface within this range keeps its detailed model, in metres.
    pub(crate) const CLOSE: f64 = 200.0;
    /// Where the detailed shapes give way to the plain ones, metres.
    pub const DETAIL: f64 = 450.0;

    /// The two LOD meshes share a square, so they must use the same bound.
    pub(crate) fn at_square(self, range: f64) -> bool {
        let footprint = CHUNK * (0.5_f64).sqrt();
        self.at(range - (Self::CLOSE + footprint - Self::DETAIL).max(0.0))
    }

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
    /// up and north metres. Ground that does not move keeps its mesh, so it is
    /// not sent to the GPU again.
    pub fn raised(&self, height: impl Fn(f64, f64, f64) -> f64) -> Chunk {
        let mut moved = false;
        let mut bounds = [[f32::INFINITY; 3], [f32::NEG_INFINITY; 3]];
        let vertices: Vec<MeshVertex> = self
            .mesh
            .vertices
            .iter()
            .map(|vertex| {
                let mut vertex = *vertex;
                let [x, y, z] = vertex.position.map(f64::from);
                let raised = height(self.middle[0] + x, y, self.middle[1] + z) as f32;
                moved |= (raised - vertex.position[1]).abs() > 0.005;
                vertex.position[1] = raised;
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
            mesh: if moved {
                Arc::new(StaticMesh { vertices, bounds })
            } else {
                Arc::clone(&self.mesh)
            },
        }
    }
}

/// [`Chunk::raised`] for a whole town, shared among the processors: a port's
/// town has millions of points of ground, too many for one in one frame.
pub fn raise_all(chunks: &[Chunk], height: impl Fn(f64, f64, f64) -> f64 + Sync) -> Vec<Chunk> {
    let workers = std::thread::available_parallelism().map_or(1, usize::from);
    raise_on(workers, chunks, height)
}

/// [`raise_all`] on at most `workers` threads, to leave the rest to the frame.
pub fn raise_on(
    workers: usize,
    chunks: &[Chunk],
    height: impl Fn(f64, f64, f64) -> f64 + Sync,
) -> Vec<Chunk> {
    raise_with(workers, false, chunks, height)
}

/// [`raise_on`] for work done behind the frame: its threads run below normal priority.
pub fn raise_in_background(
    workers: usize,
    chunks: &[Chunk],
    height: impl Fn(f64, f64, f64) -> f64 + Sync,
) -> Vec<Chunk> {
    raise_with(workers, true, chunks, height)
}

fn raise_with(
    workers: usize,
    background: bool,
    chunks: &[Chunk],
    height: impl Fn(f64, f64, f64) -> f64 + Sync,
) -> Vec<Chunk> {
    let workers = workers.max(1);
    let share = chunks.len().div_ceil(workers).max(1);
    std::thread::scope(|scope| {
        let height = &height;
        let parts: Vec<_> = chunks
            .chunks(share)
            .map(|part| {
                scope.spawn(move || {
                    if background {
                        ffe_render::lower_thread_priority();
                    }
                    part.iter()
                        .map(|chunk| chunk.raised(height))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        parts
            .into_iter()
            .flat_map(|part| part.join().expect("lifting ground"))
            .collect()
    })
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
    /// Where the point lies on its paving, east and north of its middle, and the
    /// paving's half sizes: what the ground blown over its edges is measured by.
    /// A negative second half means a disc; all zero, no edges.
    edge: [f64; 4],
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
                canopy: corner.edge[0] as f32,
                terrain_y: corner.edge[1] as f32,
                relief: [corner.edge[2] as f32, corner.edge[3] as f32, 0.0],
            }
        }));
}

/// The same ground with its world's loose cover blown over its edges: 1 snow,
/// 2 red dust, 3 soil, 4 grey grit.
pub fn drifted(chunks: Vec<Chunk>, cover: u8) -> Vec<Chunk> {
    chunks
        .into_iter()
        .map(|chunk| {
            let mut vertices = chunk.mesh.vertices.clone();
            for vertex in vertices.iter_mut().filter(|v| v.relief[0] > 0.0) {
                vertex.relief[2] = f32::from(cover);
            }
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

/// The plan of something standing that loose cover heaps up against.
#[derive(Clone, Copy, Debug)]
pub struct Footing {
    pub at: [f64; 2],
    /// Half its width and depth; for a round thing both are its radius.
    pub half: [f64; 2],
    /// The turn of its width from east towards north, radians.
    pub yaw: f64,
    pub round: bool,
}

impl Footing {
    /// The points round its wall, each with the way out from it.
    fn outline(&self, span: f64) -> Vec<([f64; 2], [f64; 2])> {
        let (sin, cos) = self.yaw.sin_cos();
        let place = |[x, z]: [f64; 2]| {
            [
                self.at[0] + x * cos - z * sin,
                self.at[1] + x * sin + z * cos,
            ]
        };
        let turned = |[x, z]: [f64; 2]| [x * cos - z * sin, x * sin + z * cos];
        let mut points = Vec::new();
        let [a, b] = self.half;
        if self.round {
            let count = ((std::f64::consts::TAU * a / span) as usize).clamp(10, 64);
            for k in 0..count {
                let angle = std::f64::consts::TAU * k as f64 / count as f64;
                let out = [angle.cos(), angle.sin()];
                points.push(([self.at[0] + out[0] * a, self.at[1] + out[1] * a], out));
            }
            return points;
        }
        // Along each side in turn, rounding the corner after it.
        let sides = [
            ([a, -b], [a, b], 0.0),
            ([a, b], [-a, b], 0.25),
            ([-a, b], [-a, -b], 0.5),
            ([-a, -b], [a, -b], 0.75),
        ];
        for (from, to, turn) in sides {
            let angle = std::f64::consts::TAU * turn;
            let out = turned([angle.cos(), angle.sin()]);
            let length = (to[0] - from[0]).hypot(to[1] - from[1]);
            let count = (length / span).ceil().max(1.0) as usize;
            for k in 0..=count {
                let t = k as f64 / count as f64;
                let at = [
                    from[0] + (to[0] - from[0]) * t,
                    from[1] + (to[1] - from[1]) * t,
                ];
                points.push((place(at), out));
            }
            let mid = angle + std::f64::consts::FRAC_PI_4;
            points.push((place(to), turned([mid.cos(), mid.sin()])));
        }
        points
    }
}

/// Whether `at` is under one of the glass `domes` (middle and radius).
pub fn indoors(domes: &[([f64; 2], f64)], at: [f64; 2]) -> bool {
    domes
        .iter()
        .any(|(middle, radius)| (at[0] - middle[0]).hypot(at[1] - middle[1]) < *radius)
}

/// One line out from a wall: each point's place, height and normal.
type Section = [([f64; 2], f64, [f64; 3]); RINGS];

/// Points across a bank, from the wall outwards.
const RINGS: usize = 5;

/// What a bank is made of and lies on.
pub struct Heaps<'a> {
    /// The kind of loose cover, as in [`drifted`].
    pub cover: u8,
    /// The colour of this world's level ground.
    pub colour: [f32; 3],
    /// The glass domes' middles and radii: nothing blows in under them.
    pub domes: &'a [([f64; 2], f64)],
}

/// Snow or dust heaped against the walls of what stands in it. Only the loose
/// covers bank up; the rest give nothing. `body` gives a point's place in the
/// planet's own frame (east, up, north metres), so the heap carries the same
/// pattern as the ground it lies on.
pub fn banks(
    footings: &[Footing],
    heaps: Heaps<'_>,
    climate: Climate,
    tier: Tier,
    ground: impl Fn([f64; 2]) -> Option<f64>,
    body: impl Fn([f64; 3]) -> [f64; 3],
) -> Vec<Chunk> {
    /// How far a bank stands over the ground, to clear the paving.
    const LIFT: f64 = 0.35;
    /// The ground's pattern repeats over this far.
    const PERIOD: f64 = 32_768.0;
    // How high each kind of cover heaps, how wide, and how finely it is drawn.
    let (height, spread, span) = match heaps.cover {
        1 => (2.1, 1.0, 3.2),
        2 => (0.8, 0.55, 4.5),
        4 => (0.5, 0.45, 4.5),
        5 => (1.0, 0.65, 4.5),
        _ => return Vec::new(),
    };
    let [r, g, b] = heaps.colour;
    let mut squares = std::collections::BTreeMap::<(i32, i32), Vec<MeshVertex>>::new();
    for footing in footings {
        let Some(under) = ground(footing.at) else {
            continue;
        };
        let square = footing.at.map(|v| (v / CHUNK).floor() as i32);
        let origin = square.map(|v| (f64::from(v) + 0.5) * CHUNK);
        let base = body([origin[0], 0.0, origin[1]]);
        let phase = base.map(|v| v.rem_euclid(PERIOD));
        // A rounded section round the wall: against it, over the shoulder and
        // down to long tongues trailed away on the flat.
        let outline = footing.outline(span);
        let walled: Vec<bool> = outline
            .iter()
            .map(|&(at, _)| !indoors(heaps.domes, at))
            .collect();
        let lines: Vec<Section> = outline
            .into_iter()
            .map(|(at, out)| {
                let heap = 0.55 + 0.9 * blotches(at, 9.0) + 0.35 * (blotches(at, 3.5) - 0.5);
                let tongue = blotches(at, 13.0);
                let run = spread * (3.6 + 2.4 * heap + 9.0 * tongue * tongue * tongue);
                let reach = [-0.3, 0.12 * run, 0.34 * run, 0.62 * run, run];
                let mut rise = [1.0, 0.86, 0.46, 0.15, 0.0].map(|v| LIFT + height * heap * v);
                // The far edge sinks into the ground, leaving no step to
                // throw a shadow.
                rise[RINGS - 1] = -0.25;
                std::array::from_fn(|k| {
                    let (a, b) = (k.saturating_sub(1), (k + 1).min(RINGS - 1));
                    // Its far edge is lit as the flat ground it runs into.
                    let slope = if k == RINGS - 1 {
                        0.0
                    } else {
                        (rise[a] - rise[b]) / (reach[b] - reach[a]).max(0.5)
                    };
                    let normal = [out[0] * slope, 1.0, out[1] * slope];
                    let length = (1.0 + slope * slope).sqrt();
                    let mut place = [at[0] + out[0] * reach[k], at[1] + out[1] * reach[k]];
                    // Where it would spread under a dome, it stops at the glass.
                    for (middle, radius) in heaps.domes {
                        let off = [place[0] - middle[0], place[1] - middle[1]];
                        let far = off[0].hypot(off[1]);
                        let rim = radius + 0.2;
                        if k > 0 && far < rim && far > 1.0e-6 {
                            place = [0, 1].map(|i| middle[i] + off[i] / far * rim);
                        }
                    }
                    (place, rise[k], normal.map(|v| v / length))
                })
            })
            .collect();
        let vertex = |(at, y, normal): ([f64; 2], f64, [f64; 3])| {
            let y = ground(at).unwrap_or(under) + y;
            let own = body([at[0], y, at[1]]);
            let wrapped: [f32; 3] = std::array::from_fn(|k| (phase[k] + own[k] - base[k]) as f32);
            MeshVertex {
                position: [
                    (at[0] - origin[0]) as f32,
                    y as f32,
                    (at[1] - origin[1]) as f32,
                ],
                normal: normal.map(|v| v as f32),
                colour: [r, g, b, 1.0],
                landscape: ffe_render::CITY_FLOOR,
                uv: [wrapped[0], wrapped[2]],
                canopy: 0.0,
                terrain_y: wrapped[1],
                relief: [1.0, -1.0, HEAPED],
            }
        };
        let vertices = squares.entry((square[0], square[1])).or_default();
        for k in 0..lines.len() {
            let next = (k + 1) % lines.len();
            if !walled[k] || !walled[next] {
                continue;
            }
            let (a, b) = (lines[k], lines[next]);
            for ring in 0..RINGS - 1 {
                let quad = [
                    vertex(a[ring]),
                    vertex(a[ring + 1]),
                    vertex(b[ring + 1]),
                    vertex(b[ring]),
                ];
                vertices.extend([quad[0], quad[1], quad[2], quad[0], quad[2], quad[3]]);
            }
        }
    }
    squares
        .into_iter()
        .filter(|(_, vertices)| !vertices.is_empty())
        .map(|((east, north), vertices)| {
            let mut bounds = [[f32::INFINITY; 3], [f32::NEG_INFINITY; 3]];
            for vertex in &vertices {
                for k in 0..3 {
                    bounds[0][k] = bounds[0][k].min(vertex.position[k]);
                    bounds[1][k] = bounds[1][k].max(vertex.position[k]);
                }
            }
            Chunk {
                middle: [east, north].map(|v| (f64::from(v) + 0.5) * CHUNK),
                far: 1_100.0,
                shown: Shown::Always,
                slot: slot(Surface::Paving, climate, tier),
                mesh: Arc::new(StaticMesh { vertices, bounds }),
            }
        })
        .collect()
}

/// The cover mark the shader reads as a heap, shaded as the ground is.
const HEAPED: f32 = 11.0;

/// The meshes of the flat parts among `parts`. `ground` gives the land's height
/// at a point (east, north metres), or `None` where nothing can be laid.
pub fn build<'a>(
    parts: impl Iterator<Item = &'a Part>,
    climate: Climate,
    tier: Tier,
    ground: impl Fn([f64; 2]) -> Option<f64>,
) -> Vec<Chunk> {
    build_with_offset(parts, climate, tier, ground, |surface, index| {
        // A hair apart, so two crossing pieces of one kind do not fight.
        surface.height() + 0.01 * (index % 4) as f64
    })
}

/// Port yards share the finished plane that their buildings stand on.
pub(crate) fn port_yards<'a>(
    parts: impl Iterator<Item = &'a Part>,
    climate: Climate,
    tier: Tier,
    height: f64,
) -> Vec<Chunk> {
    build_with_offset(parts, climate, tier, |_| Some(height), |_, _| 0.0)
}

fn build_with_offset<'a>(
    parts: impl Iterator<Item = &'a Part>,
    climate: Climate,
    tier: Tier,
    ground: impl Fn([f64; 2]) -> Option<f64>,
    offset: impl Fn(Surface, usize) -> f64,
) -> Vec<Chunk> {
    let mut squares = Squares::new();
    for (index, part) in parts.enumerate() {
        if !matches!(part.shape, Shape::Flat | Shape::Disc) {
            continue;
        }
        let Some(surface) = Surface::of(part.material) else {
            continue;
        };
        let height = offset(surface, index);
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
    const SPAN: f64 = 6.0;
    // The retained terrain triangulates its own samples. Leave room for that
    // interpolation between the road's samples, particularly at grazing angles.
    const ROAD_CLEARANCE: f64 = 0.30;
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
                    // Only its sides have edges: its ends meet other roads.
                    edge: if surface == Surface::Track {
                        [0.0; 4]
                    } else {
                        [side * half, walked, half, 10_000.0]
                    },
                })
            })
            .collect();
        let height = surface.height() + ROAD_CLEARANCE + 0.008 * (index % 5) as f64;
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
                edge: [0.0; 4],
            }
        };
        let height = Surface::Junction.height() + ROAD_CLEARANCE + 0.006 * (index % 3) as f64;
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

/// The pool of light under each lamp that stands: `(place, tall)` in east and
/// north metres. Sodium amber, or the soft white of high technology; it shows
/// only after dark.
pub fn lamplight(
    lamps: impl Iterator<Item = ([f64; 2], bool)>,
    climate: Climate,
    tier: Tier,
    ground: impl Fn([f64; 2]) -> Option<f64>,
) -> Vec<Chunk> {
    /// How far above the ground a pool lies: clear of every kind of paving.
    const LIFT: f64 = 0.66;
    let light = if tier == Tier::Advanced {
        [0.74, 0.70, 0.62]
    } else {
        [0.80, 0.52, 0.22]
    };
    let mut squares = std::collections::BTreeMap::<(i32, i32), Vec<MeshVertex>>::new();
    for (at, tall) in lamps {
        let Some(under) = ground(at) else {
            continue;
        };
        let radius = if tall { 17.0 } else { 13.0 };
        let square = at.map(|v| (v / CHUNK).floor() as i32);
        let origin = square.map(|v| (f64::from(v) + 0.5) * CHUNK);
        let corner = |i: i32, j: i32| {
            let uv = [f64::from(i - 1), f64::from(j - 1)];
            let place = [at[0] + uv[0] * radius, at[1] + uv[1] * radius];
            MeshVertex {
                position: [
                    (place[0] - origin[0]) as f32,
                    (ground(place).unwrap_or(under) + LIFT) as f32,
                    (place[1] - origin[1]) as f32,
                ],
                normal: [0.0, 1.0, 0.0],
                colour: [light[0], light[1], light[2], 1.0],
                landscape: ffe_render::CITY_POOL,
                uv: uv.map(|v| v as f32),
                canopy: 0.0,
                terrain_y: 0.0,
                relief: [0.0; 3],
            }
        };
        let vertices = squares.entry((square[0], square[1])).or_default();
        // Two squares each way, so the pool bends with the ground.
        for (i, j) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            let (a, b) = (corner(i, j), corner(i + 1, j));
            let (c, d) = (corner(i, j + 1), corner(i + 1, j + 1));
            vertices.extend([a, c, d, a, d, b]);
        }
    }
    squares
        .into_iter()
        .map(|((east, north), vertices)| {
            let mut bounds = [[f32::INFINITY; 3], [f32::NEG_INFINITY; 3]];
            for vertex in &vertices {
                for k in 0..3 {
                    bounds[0][k] = bounds[0][k].min(vertex.position[k]);
                    bounds[1][k] = bounds[1][k].max(vertex.position[k]);
                }
            }
            Chunk {
                middle: [east, north].map(|v| (f64::from(v) + 0.5) * CHUNK),
                far: 5_000.0,
                shown: Shown::Always,
                // Never sampled; a slot that is always installed.
                slot: slot(Surface::Paving, climate, tier),
                mesh: Arc::new(StaticMesh { vertices, bounds }),
            }
        })
        .collect()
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
        let edge = match surface {
            Surface::Field | Surface::Track => [0.0; 4],
            _ if part.shape == Shape::Disc => [x, z, width * 0.5, -1.0],
            _ => [x, z, width * 0.5, depth * 0.5],
        };
        Corner {
            at: [
                part.at[0] + x * cos - z * sin,
                part.at[1] + x * sin + z * cos,
            ],
            uv,
            edge,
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
    /// Rime or blown dust settling on the stone, 0..1, and its colour.
    cover: f32,
    cover_tint: [f32; 3],
    /// Hairline cracks in old paving, 0..1.
    cracks: f32,
    /// How polished the stone is, 0..1.
    polish: f32,
    /// Oil and soot stains, 0..1.
    grime: f32,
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
            cover: 0.0,
            cover_tint: [180.0, 180.0, 176.0],
            cracks: 0.0,
            polish: 0.0,
            grime: 0.12,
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
            cover: 0.55,
            cover_tint: [188.0, 162.0, 120.0],
            cracks: 0.08,
            polish: 0.0,
            grime: 0.16,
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
            cover: 0.60,
            cover_tint: [208.0, 218.0, 228.0],
            cracks: 0.05,
            polish: 0.0,
            grime: 0.06,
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
            cover: 0.28,
            cover_tint: [150.0, 145.0, 138.0],
            cracks: 0.10,
            polish: 0.0,
            grime: 0.12,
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

/// A world's weathering on its stone: rime or dust lying in drifts, cracks
/// wandering through old paving, grime in the hollows and the polish of a
/// high-technology finish.
fn weathered(colour: [f32; 3], style: &Style, tier: Tier, x: usize, y: usize) -> [f32; 3] {
    let cracks = match tier {
        Tier::Frontier => style.cracks + 0.35,
        _ => style.cracks,
    };
    let polish = match tier {
        Tier::Advanced => 0.55,
        _ => style.polish,
    };
    let grime = match tier {
        Tier::Advanced => style.grime * 0.4,
        _ => style.grime,
    };
    let mut out = colour;
    if style.cover > 0.0 {
        let drift = noise(x, y, 6, 61) * 0.6 + noise(x, y, 23, 62) * 0.4;
        let lying = ((drift - 0.42) / 0.30).clamp(0.0, 1.0);
        out = mix(out, style.cover_tint, style.cover * lying * 0.6);
    }
    if cracks > 0.0 {
        let wander = (noise(x, y, 4, 63) - 0.5) * 26.0;
        let row = (y as f32 + wander).max(0.0) as usize;
        let fold = (noise(x, row, 48, 64) - 0.5).abs();
        if fold < 0.015 {
            out = shade(out, 1.0 - cracks.min(1.0) * 0.55);
        }
    }
    out = shade(out, 1.0 - grime * noise(x, y, 12, 65) * 0.5);
    mix(out, shade(out, 1.10), polish)
}

/// Slabs or plates `side` texels wide: their joints, bevels and rivets.
fn panels(colour: [f32; 3], x: usize, y: usize, side: usize, deck: bool) -> [f32; 3] {
    let (px, py) = (x % side, y % side);
    // Slabs differ only a little: the texture repeats, and a strong one would
    // show as a pattern.
    let tone = 0.96 + 0.08 * hash(x / side, y / side, side);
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
    let blotch = 0.95 + 0.1 * noise(x, y, 8, 2);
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
    if matches!(surface, Surface::Paving | Surface::Pad) {
        out = weathered(out, style, tier, x, y);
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

    #[test]
    fn a_close_corner_keeps_its_square_detailed() {
        let corner = CHUNK * (0.5_f64).sqrt();
        let just_inside = Shown::CLOSE + corner - 1.0;
        let just_outside = Shown::CLOSE + corner + 1.0;
        assert!(Shown::Near.at_square(just_inside));
        assert!(!Shown::Far.at_square(just_inside));
        assert!(Shown::Far.at_square(just_outside));
        assert!(!Shown::Near.at_square(just_outside));
    }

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
                assert!((0.5..0.9).contains(&above), "{above}");
            }
        }
    }

    #[test]
    fn ground_lifted_together_matches_one_by_one_and_still_ground_keeps_its_mesh() {
        let lamps = (0..60).map(|k| ([f64::from(k) * 450.0, 0.0], false));
        let chunks = lamplight(lamps, Climate::Temperate, Tier::Settled, |_| Some(2.0));
        assert!(chunks.len() > 20);
        let lift = |x: f64, y: f64, _: f64| if x < 9_000.0 { y + x * 0.001 } else { y };
        let together = raise_all(&chunks, lift);
        for (chunk, raised) in chunks.iter().zip(&together) {
            assert_eq!(raised.middle, chunk.middle);
            assert_eq!(raised.mesh.vertices, chunk.raised(lift).mesh.vertices);
        }
        let shared = |k: usize| Arc::ptr_eq(&chunks[k].mesh, &together[k].mesh);
        assert!(!shared(1) && shared(chunks.len() - 1));
    }

    #[test]
    fn each_world_weathers_its_stone_its_own_way() {
        let mean = |climate: Climate| {
            let style = style(climate);
            let mut sum = [0.0; 3];
            for y in 0..64 {
                for x in 0..64 {
                    let texel = weathered([100.0; 3], &style, Tier::Settled, x * 8, y * 8);
                    for k in 0..3 {
                        sum[k] += texel[k];
                    }
                }
            }
            sum.map(|v| v / (64.0 * 64.0))
        };
        let frozen = mean(Climate::Frozen);
        let hot = mean(Climate::Hot);
        // Rime lies pale and blue; desert dust warm.
        assert!(frozen[2] > frozen[0], "{frozen:?}");
        assert!(hot[0] > hot[2], "{hot:?}");
        // High technology polishes its stone; a frontier's is older and darker.
        let paving = |tier: Tier| {
            let style = style(Climate::Temperate);
            let mut sum = 0.0;
            for y in 0..64 {
                for x in 0..64 {
                    sum += weathered([100.0; 3], &style, tier, x * 8, y * 8)[0];
                }
            }
            sum / (64.0 * 64.0)
        };
        assert!(paving(Tier::Advanced) > paving(Tier::Settled));
        assert!(paving(Tier::Frontier) < paving(Tier::Settled));
    }
}
