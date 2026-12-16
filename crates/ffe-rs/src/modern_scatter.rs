//! Loose rocks and grass tufts on the open ground of a settlement (presentation
//! only, Modern only). Rocks are the scenery's own rock models, thinned for the
//! distance they are seen at and tinted to the world; plain stones and the grass
//! are generated here. Nothing is placed on what the town has built.
//!
//! Placement hangs off a fixed grid about each settlement's anchor, so a stone
//! stays where it is however the camera moves.

use crate::modern_zones::Cover as Ground;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use ffe_core::settlement::Climate;
use ffe_render::{MeshVertex, StaticMesh};

use crate::modern_world::pcg;
use crate::navigation::Patch;

/// The side of one square of ground, built and drawn as one mesh, metres.
pub const CELL: f64 = 80.0;
/// Squares nearer the eye than this are drawn, metres.
pub const REACH: f64 = 520.0;
/// Places tried along each side of a square.
const PLACES: i32 = 11;
/// The slot of the palette the generated pieces are tinted from.
pub const SLOT: u32 = crate::modern_props::PROP_SLOT;
/// Squares nearer than this show every stone, finely, metres.
pub const CLOSE: f64 = 170.0;
/// Stones under this radius are left out of the farther squares, metres.
const FAR_STONE: f32 = 0.7;
/// The palette colour the tints are measured against, and where it sits.
const WHITE: [f32; 3] = [206.0, 208.0, 204.0];
const WHITE_UV: [f32; 2] = [2.0 / 8.0 + 0.0625, 0.0625];

/// The squares already built, by settlement, square, nearness and ground revision.
#[derive(Default)]
pub struct Scatter {
    cells: HashMap<(usize, i32, i32, bool, u64), Option<Squares>>,
}

/// One square's meshes, and the colour map slot of each.
pub type Squares = Arc<Vec<(u32, Arc<StaticMesh>)>>;

/// A rock model's triangles, one unit in radius and standing on its origin.
type Triangles = Vec<[([f32; 3], [f32; 3], [f32; 2]); 3]>;

/// The installed rock models: each fine and coarse, and the mean colour of
/// their skin, which the tints are measured against.
struct Rocks {
    shapes: Vec<[Triangles; 2]>,
    mean: [f32; 3],
}

static ROCKS: OnceLock<Rocks> = OnceLock::new();

/// Read the scenery's rock models from `art`, if it has them.
pub fn install(art: &crate::art_source::ArtSource) {
    let Some((_, _, skin)) = art
        .read("Scenery/textures/rocks/albedo.png")
        .and_then(|png| crate::ffed3d::decode_png(&png).ok())
    else {
        return;
    };
    let mut sum = [0.0_f64; 3];
    let mut count = 0.0_f64;
    for pixel in skin.chunks_exact(4) {
        // The sheet's black surround is no part of any rock.
        if pixel[3] > 200 && pixel[..3].iter().any(|&c| c > 8) {
            for k in 0..3 {
                sum[k] += f64::from(pixel[k]);
            }
            count += 1.0;
        }
    }
    let shapes: Vec<_> = (1..=8)
        .filter_map(|index| {
            let bytes = art.scenery_mesh(&format!("Scenery/rock-{index}"))?;
            let model = ffe_convert::xfile::read(&bytes).ok()?;
            Some([thin(&model, 6.0)?, thin(&model, 3.2)?])
        })
        .collect();
    if count > 0.0 && !shapes.is_empty() {
        let _ = ROCKS.set(Rocks {
            shapes,
            mean: sum.map(|v| (v / count).max(1.0) as f32),
        });
    }
}

/// Thin a model by merging the corners that share a box `across` boxes to its
/// width, then size it to one unit of radius on its own base.
fn thin(model: &ffe_convert::xfile::Model, across: f32) -> Option<Triangles> {
    let mut low = [f32::INFINITY; 3];
    let mut high = [f32::NEG_INFINITY; 3];
    for point in model.triangles.iter().flat_map(|face| face.positions) {
        for k in 0..3 {
            low[k] = low[k].min(point[k]);
            high[k] = high[k].max(point[k]);
        }
    }
    let radius = 0.5 * (high[0] - low[0]).max(high[2] - low[2]);
    if !radius.is_finite() || radius <= 1.0e-5 {
        return None;
    }
    let step = 2.0 * radius / across;
    let key = |p: [f32; 3]| -> [i32; 3] {
        std::array::from_fn(|k| ((p[k] - low[k]) / step).floor() as i32)
    };
    let mut boxes: HashMap<[i32; 3], ([f32; 3], f32)> = HashMap::new();
    for point in model.triangles.iter().flat_map(|face| face.positions) {
        let entry = boxes.entry(key(point)).or_default();
        for k in 0..3 {
            entry.0[k] += point[k];
        }
        entry.1 += 1.0;
    }
    let centre = [0.5 * (low[0] + high[0]), low[1], 0.5 * (low[2] + high[2])];
    let place = |cell: [i32; 3]| -> [f32; 3] {
        let (sum, count) = boxes[&cell];
        std::array::from_fn(|k| (sum[k] / count - centre[k]) / radius)
    };
    let mut seen = std::collections::HashSet::new();
    let mut kept = Vec::new();
    let mut normals: HashMap<[i32; 3], [f32; 3]> = HashMap::new();
    for face in &model.triangles {
        let cells = face.positions.map(key);
        let mut sorted = cells;
        sorted.sort_unstable();
        if sorted[0] == sorted[1] || sorted[1] == sorted[2] || !seen.insert(sorted) {
            continue;
        }
        let points = cells.map(place);
        let normal = across_faces(points);
        for cell in cells {
            let sum = normals.entry(cell).or_default();
            for k in 0..3 {
                sum[k] += normal[k];
            }
        }
        kept.push((cells, points, face.uvs.unwrap_or([[0.5; 2]; 3])));
    }
    (!kept.is_empty()).then(|| {
        kept.into_iter()
            .map(|(cells, points, uvs)| {
                let flat = unit(across_faces(points));
                std::array::from_fn(|k| {
                    // Part facet, part rounded.
                    let round = unit(normals[&cells[k]]);
                    let normal = unit(std::array::from_fn(|i| flat[i] + round[i]));
                    (points[k], normal, uvs[k])
                })
            })
            .collect()
    })
}

/// A triangle's normal, pointing away from the middle of a rock that stands on
/// its origin, its length twice the area.
fn across_faces([a, b, c]: [[f32; 3]; 3]) -> [f32; 3] {
    let u: [f32; 3] = std::array::from_fn(|k| b[k] - a[k]);
    let v: [f32; 3] = std::array::from_fn(|k| c[k] - a[k]);
    let n = [
        u[1] * v[2] - u[2] * v[1],
        u[2] * v[0] - u[0] * v[2],
        u[0] * v[1] - u[1] * v[0],
    ];
    let out = n[0] * (a[0] + b[0] + c[0])
        + n[1] * (a[1] + b[1] + c[1] - 1.2)
        + n[2] * (a[2] + b[2] + c[2]);
    if out < 0.0 {
        n.map(|v| -v)
    } else {
        n
    }
}

fn unit(v: [f32; 3]) -> [f32; 3] {
    let size = v.iter().map(|c| c * c).sum::<f32>().sqrt().max(1.0e-9);
    v.map(|c| c / size)
}

/// One rock model at `at`, turned and sized, tinted to `tint`.
fn rock_model(
    out: &mut Vec<MeshVertex>,
    rocks: &Rocks,
    far: bool,
    at: [f32; 3],
    radius: f32,
    tint: [f32; 3],
    seed: &mut u32,
) {
    let pick = (roll(seed) * rocks.shapes.len() as f32) as usize;
    let shape = &rocks.shapes[pick.min(rocks.shapes.len() - 1)][usize::from(far)];
    let (sin, cos) = (roll(seed) * std::f32::consts::TAU).sin_cos();
    let squat = 0.65 + 0.5 * roll(seed);
    let shade = 0.85 + 0.35 * roll(seed);
    let colour: [f32; 4] = std::array::from_fn(|k| {
        if k < 3 {
            tint[k] * shade / rocks.mean[k]
        } else {
            1.0
        }
    });
    let turn = |p: [f32; 3]| [p[0] * cos - p[2] * sin, p[1], p[0] * sin + p[2] * cos];
    for face in shape {
        out.extend(face.iter().map(|&(position, normal, uv)| {
            let [x, y, z] = turn(position);
            let [nx, ny, nz] = turn(normal);
            MeshVertex {
                // Bedded a little into the ground.
                position: [
                    at[0] + x * radius,
                    at[1] + (y * squat - 0.12) * radius,
                    at[2] + z * radius,
                ],
                normal: unit([nx, ny / squat, nz]),
                colour,
                landscape: ffe_render::CITY_PROP,
                uv,
                canopy: 0.0,
                terrain_y: 0.0,
                relief: [0.0; 3],
            }
        }));
    }
}

/// What lies loose on a settlement's ground.
#[derive(Clone, Copy)]
struct Cover {
    stone: [f32; 3],
    tuft: [f32; 3],
    /// The shares of places holding a stone and a tuft.
    stones: f32,
    tufts: f32,
}

fn cover(patch: &Patch) -> Cover {
    let of = |stone, tuft, stones, tufts| Cover {
        stone,
        tuft,
        stones,
        tufts,
    };
    let soil = match patch.climate {
        Climate::Hot => of([104.0, 84.0, 62.0], [106.0, 104.0, 50.0], 0.16, 0.36),
        _ => of([92.0, 88.0, 76.0], [84.0, 100.0, 44.0], 0.06, 0.55),
    };
    match patch.cover {
        Ground::Soil => soil,
        Ground::Snow => of([188.0, 202.0, 218.0], [0.0; 3], 0.16, 0.0),
        Ground::RedDust => of([80.0, 50.0, 38.0], [0.0; 3], 0.70, 0.0),
        Ground::Grit => of([84.0, 83.0, 82.0], [0.0; 3], 0.50, 0.0),
        Ground::Sand => of([128.0, 102.0, 66.0], [134.0, 118.0, 64.0], 0.24, 0.08),
        Ground::Sulphur => of([112.0, 96.0, 56.0], [0.0; 3], 0.45, 0.0),
        Ground::Stain => of([64.0, 58.0, 48.0], [88.0, 82.0, 52.0], 0.30, 0.06),
    }
}

/// The fine grain of natural ground, repeating without a seam: clods and grit
/// with no lines or blocks in it, since it tiles every few tens of metres. Its
/// mean is mid grey, so it leaves the ground's own colour.
pub(crate) fn ground_grain() -> ffe_render::ColourMap {
    const SIDE: u32 = 512;
    // Cell sizes in texels, each dividing the side, and their weights.
    const OCTAVES: [(u32, f32); 5] = [(64, 9.0), (16, 11.0), (8, 10.0), (4, 9.0), (2, 8.0)];
    let value = |x: u32, y: u32, cell: u32| {
        (pcg(pcg(x ^ cell.wrapping_mul(0x85eb_ca6b)) ^ y) >> 8) as f32 / 16_777_216.0 - 0.5
    };
    let mut rgba = Vec::with_capacity((SIDE * SIDE * 4) as usize);
    for y in 0..SIDE {
        for x in 0..SIDE {
            let sum: f32 = OCTAVES
                .iter()
                .map(|&(cell, weight)| {
                    let across = SIDE / cell;
                    let (i, j) = (x / cell, y / cell);
                    let [u, v] = [x % cell, y % cell].map(|t| {
                        let t = t as f32 / cell as f32;
                        t * t * (3.0 - 2.0 * t)
                    });
                    let at = |a: u32, b: u32| value(a % across, b % across, cell);
                    let near = at(i, j) + (at(i + 1, j) - at(i, j)) * u;
                    let far = at(i, j + 1) + (at(i + 1, j + 1) - at(i, j + 1)) * u;
                    (near + (far - near) * v) * weight
                })
                .sum();
            let grey = (128.0 + sum * 2.0).clamp(0.0, 255.0) as u8;
            rgba.extend([grey, grey, grey, 255]);
        }
    }
    ffe_render::ColourMap {
        id: 90 << 40,
        width: SIDE,
        height: SIDE,
        rgba: rgba.into(),
    }
}

/// A repeatable number from 0 to 1.
fn roll(seed: &mut u32) -> f32 {
    *seed = pcg(*seed);
    (*seed >> 8) as f32 / 16_777_216.0
}

fn triangle(
    out: &mut Vec<MeshVertex>,
    points: [[f32; 3]; 3],
    inside: [f32; 3],
    tint: [f32; 3],
    shade: f32,
) {
    let [a, b, c] = points;
    let u: [f32; 3] = std::array::from_fn(|k| b[k] - a[k]);
    let v: [f32; 3] = std::array::from_fn(|k| c[k] - a[k]);
    let mut n = [
        u[1] * v[2] - u[2] * v[1],
        u[2] * v[0] - u[0] * v[2],
        u[0] * v[1] - u[1] * v[0],
    ];
    let out_of: f32 = (0..3)
        .map(|k| n[k] * ((a[k] + b[k] + c[k]) / 3.0 - inside[k]))
        .sum();
    let size = n.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-9);
    let side = if out_of < 0.0 { -size } else { size };
    n = n.map(|v| v / side);
    let colour: [f32; 4] = std::array::from_fn(|k| {
        if k < 3 {
            tint[k] * shade / WHITE[k]
        } else {
            1.0
        }
    });
    out.extend(points.map(|position| MeshVertex {
        position,
        normal: n,
        colour,
        landscape: ffe_render::CITY_PROP,
        uv: WHITE_UV,
        canopy: 0.0,
        terrain_y: 0.0,
        relief: [0.0; 3],
    }));
}

/// A squat, uneven stone: a knocked-about foot and shoulder under a low cap.
fn stone(out: &mut Vec<MeshVertex>, at: [f32; 3], radius: f32, tint: [f32; 3], seed: &mut u32) {
    const SIDES: usize = 5;
    let turn = roll(seed) * std::f32::consts::TAU;
    let ring = |share: f32, high: f32, seed: &mut u32| -> [[f32; 3]; SIDES] {
        std::array::from_fn(|k| {
            let angle = turn + k as f32 * std::f32::consts::TAU / SIDES as f32;
            let reach = radius * share * (0.7 + 0.6 * roll(seed));
            [
                at[0] + angle.cos() * reach,
                at[1] + radius * high * (0.6 + 0.8 * roll(seed)),
                at[2] + angle.sin() * reach,
            ]
        })
    };
    let foot = ring(1.0, 0.0, seed);
    let shoulder = ring(0.72, 0.34, seed);
    let top = [at[0], at[1] + radius * (0.42 + 0.3 * roll(seed)), at[2]];
    let shade = 0.82 + 0.36 * roll(seed);
    for k in 0..SIDES {
        let n = (k + 1) % SIDES;
        triangle(out, [foot[k], foot[n], shoulder[n]], at, tint, shade);
        triangle(out, [foot[k], shoulder[n], shoulder[k]], at, tint, shade);
        triangle(out, [shoulder[k], shoulder[n], top], at, tint, shade);
    }
}

/// A clump of three leaning blades of grass.
fn tuft(out: &mut Vec<MeshVertex>, at: [f32; 3], height: f32, tint: [f32; 3], seed: &mut u32) {
    let turn = roll(seed) * std::f32::consts::TAU;
    let shade = 0.8 + 0.45 * roll(seed);
    for k in 0..3 {
        let angle = turn + k as f32 * std::f32::consts::TAU / 3.0;
        let (sin, cos) = angle.sin_cos();
        let foot = [
            at[0] + cos * height * 0.35,
            at[1],
            at[2] + sin * height * 0.35,
        ];
        let half = height * 0.28;
        let tip = [
            foot[0] + cos * height * 0.45,
            at[1] + height * (0.7 + 0.5 * roll(seed)),
            foot[2] + sin * height * 0.45,
        ];
        let blade = [
            [foot[0] - sin * half, foot[1], foot[2] + cos * half],
            [foot[0] + sin * half, foot[1], foot[2] - cos * half],
            tip,
        ];
        // Lit like the ground under it, whichever way the blade leans.
        let first = out.len();
        triangle(out, blade, at, tint, shade);
        for vertex in &mut out[first..] {
            vertex.normal = [0.0, 1.0, 0.0];
        }
    }
}

/// One square's stones and tufts about its middle, x east, y up, z north. `held`
/// says whether the ground east and north of the anchor is built on, and
/// `height` gives the ground there, `None` over water.
fn build(
    patch: &Patch,
    [i, j]: [i32; 2],
    far: bool,
    held: &dyn Fn([f64; 2]) -> bool,
    height: &dyn Fn([f64; 2]) -> Option<f64>,
) -> Option<Squares> {
    let cover = cover(patch);
    let mut seed = pcg(patch.origin[0].to_bits() as u32 ^ pcg(i as u32 ^ pcg(j as u32)));
    // Stones and grass gather in drifts, thick in some squares and thin in others.
    let drift = 0.35 + 1.3 * roll(&mut seed);
    let spacing = CELL / f64::from(PLACES);
    let middle = [i, j].map(|v| (f64::from(v) + 0.5) * CELL);
    let mut vertices = Vec::new();
    let mut modelled = Vec::new();
    for a in 0..PLACES {
        for b in 0..PLACES {
            let place = [a, b].map(|v| (f64::from(v) + f64::from(roll(&mut seed))) * spacing);
            let at = [
                middle[0] - CELL * 0.5 + place[0],
                middle[1] - CELL * 0.5 + place[1],
            ];
            let kind = roll(&mut seed);
            let size = roll(&mut seed);
            let rock = kind < cover.stones * drift;
            if !rock && kind > (cover.stones + cover.tufts) * drift {
                continue;
            }
            let radius = if rock {
                0.5 + 1.8 * size * size * size
            } else {
                0.5 + 0.6 * size
            };
            // Each place draws on its own stream, so a stone left out far off
            // does not move its neighbours.
            let mut own = pcg(seed);
            if far && rock && radius < FAR_STONE {
                continue;
            }
            let clear = f64::from(radius) + 0.4;
            let corners = [[0.0, 0.0], [1.0, 0.0], [-1.0, 0.0], [0.0, 1.0], [0.0, -1.0]];
            if corners
                .iter()
                .any(|c| held([at[0] + c[0] * clear, at[1] + c[1] * clear]))
            {
                continue;
            }
            let Some(y) = height(at) else {
                continue;
            };
            let local = [
                (at[0] - middle[0]) as f32,
                y as f32 - 0.05,
                (at[1] - middle[1]) as f32,
            ];
            match ROCKS.get() {
                Some(rocks) if rock => rock_model(
                    &mut modelled,
                    rocks,
                    far,
                    local,
                    radius,
                    cover.stone,
                    &mut own,
                ),
                _ if rock => stone(&mut vertices, local, radius, cover.stone, &mut own),
                _ => tuft(&mut vertices, local, radius, cover.tuft, &mut own),
            }
        }
    }
    let meshes: Vec<_> = [(SLOT, vertices), (crate::modern_props::ROCK_SLOT, modelled)]
        .into_iter()
        .filter(|(_, vertices)| !vertices.is_empty())
        .map(|(slot, vertices)| (slot, bounded(vertices)))
        .collect();
    (!meshes.is_empty()).then(|| Arc::new(meshes))
}

fn bounded(vertices: Vec<MeshVertex>) -> Arc<StaticMesh> {
    let mut bounds = [[f32::INFINITY; 3], [f32::NEG_INFINITY; 3]];
    for vertex in &vertices {
        for k in 0..3 {
            bounds[0][k] = bounds[0][k].min(vertex.position[k]);
            bounds[1][k] = bounds[1][k].max(vertex.position[k]);
        }
    }
    Arc::new(StaticMesh { vertices, bounds })
}

impl Scatter {
    /// Drop the squares of settlements no longer drawn.
    pub fn keep(&mut self, patches: &[Patch]) {
        let held: std::collections::HashSet<usize> = patches
            .iter()
            .map(|patch| Arc::as_ptr(&patch.taken) as usize)
            .collect();
        self.cells.retain(|key, _| held.contains(&key.0));
    }

    /// The square `[i, j]` of `patch`, built when first asked for, `far` when
    /// the eye is beyond [`CLOSE`] of it. `revision` changes when the ground
    /// under the settlement moves.
    pub fn cell(
        &mut self,
        patch: &Patch,
        [i, j]: [i32; 2],
        far: bool,
        revision: u64,
        held: &dyn Fn([f64; 2]) -> bool,
        height: &dyn Fn([f64; 2]) -> Option<f64>,
    ) -> Option<Squares> {
        self.cells
            .entry((Arc::as_ptr(&patch.taken) as usize, i, j, far, revision))
            .or_insert_with(|| build(patch, [i, j], far, held, height))
            .clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scenery_rocks_thin_to_a_unit_stone() {
        let bytes = std::fs::read(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../assets/Scenery/rock-1/model.x"),
        )
        .unwrap();
        let model = ffe_convert::xfile::read(&bytes).unwrap();
        let (fine, coarse) = (thin(&model, 6.0).unwrap(), thin(&model, 3.2).unwrap());
        assert!(!coarse.is_empty());
        assert!(coarse.len() < fine.len() && fine.len() < model.triangles.len());
        for (position, normal, _) in fine.iter().flatten() {
            assert!(position[0].abs() <= 1.01 && position[2].abs() <= 1.01);
            assert!(position[1] >= -0.01);
            let length = normal.iter().map(|v| v * v).sum::<f32>();
            assert!((length - 1.0).abs() < 1.0e-3);
        }
    }
}
