//! Part placement and procedural geometry for Modern facilities.

use crate::modern3d::Replacement;
use ffe_core::settlement::Part;
use ffe_render::{FaceTexture, MeshInstance, Triangle};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

pub(crate) const ENTRANCE: u32 = 227;
pub(crate) const ARM: u32 = 238;
const POSTER: u32 = 235;
pub(crate) const GLASS_DOME: u32 = 387;
/// The original's glass biodome, kept when a model viewer is built, so that the
/// domes of a settlement are made like those of a starport.
pub(crate) static SHELL_TEMPLATE: std::sync::OnceLock<Arc<GlassDome>> = std::sync::OnceLock::new();
/// The original's Eiffel Tower. Its layouts put one at some ports, by the port's
/// seed (New York and Olympus Village in Sol); Modern puts it at Paris instead.
const EIFFEL_TOWER: u32 = 260;
/// Where it stands at Paris: open ground south of the port's hall, port units.
const EIFFEL_AT_PARIS: [f32; 3] = [0.0, 0.0, -3_200_000.0];
const IDENTITY: [[f32; 3]; 3] = [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];
const PAD_HALF_SIZE: [f32; 2] = [75_000.0, 72_000.0];
const FOUNDATION_RANGE: [f64; 2] = [-4_000.0, 40_000.0];
const FOUNDATION_COLOUR: [f32; 3] = [0.24, 0.25, 0.26];

#[cfg(test)]
pub(crate) fn foundation_face(face: &Triangle) -> bool {
    face.colours[0][..3] == FOUNDATION_COLOUR
        && face
            .texture
            .is_some_and(|texture| texture.map == u32::MAX && texture.field == [0.0; 3])
}

#[derive(Clone, Debug, PartialEq)]
pub enum Geometry {
    Orbital {
        radius: f32,
        front: f32,
    },
    Surface {
        pads: Vec<[f32; 3]>,
        seed: u32,
        structures: Vec<(usize, [[f32; 3]; 2])>,
        dome: Option<Arc<GlassDome>>,
        plinths: Vec<Plinth>,
    },
    Lift,
}

/// A part something else stands on, as the original shapes it: drawn where no
/// replacement art does, so what is on top does not hang in the air.
#[derive(Clone, Debug, PartialEq)]
pub struct Plinth {
    /// The root is 0, a child its index plus one.
    owner: usize,
    /// Its raised faces, in its own units.
    faces: Vec<[[f32; 3]; 4]>,
}

const PLINTH_COLOUR: [f32; 3] = [0.30, 0.30, 0.31];

/// The raised faces of a model: its quads and straight-edged polygons that leave
/// the ground, each once and turned to face outward.
fn raised_faces(model: &crate::model_viewer::ViewerModel) -> Vec<[[f32; 3]; 4]> {
    use ffe_core::model::{evaluate, VertexContext};
    use ffe_core::model_polygon::Segment;
    let Ok(program) = ffe_core::model_commands::decode(model.commands(), model.vertex_count) else {
        return Vec::new();
    };
    let Ok(vertices) = evaluate(
        model.vertex_records(),
        model.vertex_count,
        &VertexContext {
            scale: model.scale,
            ..VertexContext::default()
        },
    ) else {
        return Vec::new();
    };
    let at = |index: u8| {
        vertices
            .get(usize::from(index))
            .map(|v| v.map(|c| c as f32))
    };
    let mut quads: Vec<Vec<u8>> = program
        .faces
        .iter()
        .map(|face| face.vertices.to_vec())
        .collect();
    // A polygon's first outline, as a fan of quads.
    for polygon in &program.polygons {
        let mut outline = Vec::new();
        for segment in &polygon.segments {
            match segment {
                Segment::LineStart { start, end } if outline.is_empty() => {
                    outline.extend([*start, *end]);
                }
                Segment::Line { vertex } => outline.push(*vertex),
                _ => break,
            }
        }
        for k in (1..outline.len().saturating_sub(1)).step_by(2) {
            let next = outline[(k + 2).min(outline.len() - 1)];
            quads.push(vec![outline[0], outline[k], outline[k + 1], next]);
        }
    }
    let Some([low, high]) = model.bounds() else {
        return Vec::new();
    };
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for quad in quads {
        let mut key = quad.clone();
        key.sort_unstable();
        key.dedup();
        let [Some(a), Some(b), Some(c), Some(d)] = [0, 1, 2, 3].map(|k| at(quad[k])) else {
            continue;
        };
        let corners = [a, b, c, d];
        if key.len() < 3 || corners.iter().all(|p| p[1] < 1_000.0) || !seen.insert(key) {
            continue;
        }
        let edge = |k: usize| std::array::from_fn::<_, 3, _>(|i| corners[k][i] - corners[0][i]);
        let (u, v) = (edge(1), edge(2));
        let normal: [f32; 3] = std::array::from_fn(|i| {
            u[(i + 1) % 3] * v[(i + 2) % 3] - u[(i + 2) % 3] * v[(i + 1) % 3]
        });
        let middle = [(low[0] + high[0]) / 2.0, 0.0, (low[2] + high[2]) / 2.0];
        let outward: f32 = (0..3)
            .map(|i| normal[i] * (corners.iter().map(|p| p[i]).sum::<f32>() / 4.0 - middle[i]))
            .sum();
        out.push(if outward < 0.0 { [a, d, c, b] } else { corners });
    }
    out
}

/// The parts of a port's layout that others stand on top of.
pub(crate) fn surface_plinths(
    root: Replacement,
    parts: &[Replacement],
    viewer: &crate::model_viewer::ModelViewer,
) -> Vec<Plinth> {
    let length = |v: [f32; 3]| v.iter().map(|c| c * c).sum::<f32>().sqrt().max(1.0e-9);
    // Where each part stands in the port's own frame.
    let local: Vec<[f32; 3]> = parts
        .iter()
        .map(|part| {
            std::array::from_fn(|axis| {
                let row = root.rows[axis];
                (0..3)
                    .map(|k| row[k] * (part.origin[k] - root.origin[k]))
                    .sum::<f32>()
                    / length(row).powi(2)
            })
        })
        .collect();
    let mut found = BTreeSet::new();
    for (index, above) in local.iter().enumerate() {
        if above[1] < 10_000.0 || parts[index].model == POSTER {
            continue;
        }
        for (under, below) in local.iter().enumerate() {
            let aside = [0, 2].map(|k| (above[k] - below[k]).abs());
            if under == index || below[1] >= above[1] || aside.iter().any(|&d| d > 2_500_000.0) {
                continue;
            }
            let part = parts[under];
            let Some([low, high]) = viewer.find(part.model).and_then(|model| model.bounds()) else {
                continue;
            };
            let scale = length(part.rows[1]) / length(root.rows[1]);
            let reach = [low[0], high[0], low[2], high[2]]
                .into_iter()
                .fold(0.0_f32, |most, v| most.max(v.abs()))
                * scale;
            if (below[1] + high[1] * scale - above[1]).abs() < 3_000.0
                && aside.iter().all(|&d| d <= reach)
            {
                found.insert(under);
            }
        }
    }
    found
        .into_iter()
        .filter_map(|under| {
            let faces = raised_faces(viewer.find(parts[under].model)?);
            (!faces.is_empty()).then_some(Plinth {
                owner: under + 1,
                faces,
            })
        })
        .collect()
}

/// The original dome's strut network and the triangular panes it encloses.
#[derive(Debug, PartialEq)]
pub struct GlassDome {
    pub(crate) edges: BTreeSet<[[i32; 3]; 2]>,
    pub(crate) panes: Vec<[[i32; 3]; 3]>,
    pub(crate) bounds: [[i32; 3]; 2],
}

impl GlassDome {
    pub(crate) fn from_model(model: &crate::model_viewer::ViewerModel) -> Option<Self> {
        use ffe_core::model::{evaluate, VertexContext};
        let program =
            ffe_core::model_commands::decode(model.commands(), model.vertex_count).ok()?;
        let vertices = evaluate(
            model.vertex_records(),
            model.vertex_count,
            &VertexContext {
                scale: model.scale,
                ..VertexContext::default()
            },
        )
        .ok()?;
        let edges = program
            .lines
            .iter()
            .filter_map(|line| {
                let [a, b] = line.vertices.map(usize::from);
                let mut edge = [*vertices.get(a)?, *vertices.get(b)?];
                edge.sort_unstable();
                (edge[0] != edge[1]).then_some(edge)
            })
            .collect();
        let dome = Self::from_edges(edges);
        (!dome.panes.is_empty()).then_some(dome)
    }

    pub(crate) fn from_edges(edges: BTreeSet<[[i32; 3]; 2]>) -> Self {
        let mut links = BTreeMap::<_, Vec<_>>::new();
        for &[a, b] in &edges {
            links.entry(a).or_default().push(b);
        }
        let mut panes = Vec::new();
        for (a, neighbours) in links {
            for (index, &b) in neighbours.iter().enumerate() {
                for &c in &neighbours[index + 1..] {
                    if edges.contains(&[b, c]) {
                        panes.push([a, b, c]);
                    }
                }
            }
        }
        let bounds =
            edges
                .iter()
                .flatten()
                .fold([[i32::MAX; 3], [i32::MIN; 3]], |[low, high], p| {
                    [
                        std::array::from_fn(|k| low[k].min(p[k])),
                        std::array::from_fn(|k| high[k].max(p[k])),
                    ]
                });
        Self {
            edges,
            panes,
            bounds,
        }
    }
}

fn turn(root: Replacement, p: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|k| (0..3).map(|axis| p[axis] * root.rows[axis][k]).sum::<f32>())
}

pub(crate) fn point(root: Replacement, p: [f32; 3]) -> [f32; 3] {
    let offset = turn(root, p);
    std::array::from_fn(|k| root.origin[k] + offset[k])
}

fn part(root: Replacement, model: u32, offset: [f32; 3], rows: [[f32; 3]; 3]) -> Replacement {
    Replacement {
        model,
        origin: point(root, offset),
        rows: rows.map(|row| turn(root, row)),
        ..root
    }
}

pub(crate) fn parts(root: Replacement, cos: f32, sin: f32, front: f32) -> Vec<Replacement> {
    let entrance = match root.model {
        72..=75 | 77 | 78 => 0x18000 as f32,
        76 => 0x16000 as f32,
        80 => 0x12000 as f32,
        _ => front - 98_000.0,
    };
    let mut parts = vec![part(root, ENTRANCE, [0.0, 0.0, entrance], IDENTITY)];
    let arm_count = match root.model {
        74 => 4,
        77 => 2,
        _ => 0,
    };
    let span = 0x4e000 as f32;
    let arms = [
        (
            [0.0, -span, 0.0],
            [[cos, 0.0, sin], [0.0, -1.0, 0.0], [sin, 0.0, -cos]],
        ),
        (
            [0.0, span, 0.0],
            [[cos, 0.0, -sin], [0.0, 1.0, 0.0], [sin, 0.0, cos]],
        ),
        (
            [span, 0.0, 0.0],
            [[0.0, sin, cos], [1.0, 0.0, 0.0], [0.0, -cos, sin]],
        ),
        (
            [-span, 0.0, 0.0],
            [[0.0, -sin, cos], [-1.0, 0.0, 0.0], [0.0, cos, sin]],
        ),
    ];
    parts.extend(
        arms.into_iter()
            .take(arm_count)
            .map(|(offset, rows)| part(root, ARM, offset, rows)),
    );
    parts
}

/// Where the parts of a port's town stand, metres along the port's own x and z
/// axes: its own ground, which nothing else is built on.
pub(crate) fn surface_stands(
    viewer: &crate::model_viewer::ModelViewer,
    model: u32,
    seed: u32,
) -> Vec<[f64; 2]> {
    let mut pieces: Vec<_> = viewer
        .surface_layout(model, seed)
        .iter()
        .map(|child| crate::modern_town::Piece {
            model: u32::from(child.model),
            at: child.position.map(|v| v as f32),
            rows: IDENTITY,
            word: child.animation_word,
        })
        .collect();
    crate::modern_town::grow(&mut pieces, seed);
    pieces
        .iter()
        .map(|piece| [piece.at[0], piece.at[2]].map(|v| f64::from(v) / 1000.0))
        // Countryside pieces far off do not widen the town.
        .filter(|at| at.iter().all(|v| v.abs() < 3_000.0))
        .collect()
}

pub(crate) fn surface_parts(
    root: Replacement,
    viewer: &crate::model_viewer::ModelViewer,
    seed: u32,
    enclosed: bool,
    town: bool,
    eiffel: bool,
) -> (Vec<Replacement>, Vec<Part>) {
    let layout = viewer.surface_layout(root.model, seed);
    let mut pieces: Vec<_> = layout
        .iter()
        .map(|child| {
            let scale = 2.0_f32.powi(child.scale_delta) / 2_147_483_648.0;
            crate::modern_town::Piece {
                model: u32::from(child.model),
                at: child.position.map(|v| v as f32),
                rows: std::array::from_fn(|r| {
                    std::array::from_fn(|k| child.matrix[3 * r + k] as f32 * scale)
                }),
                word: child.animation_word,
            }
        })
        .collect();
    place_eiffel_tower(&mut pieces, eiffel);
    let mut ground = Vec::new();
    if town {
        crate::modern_town::grow(&mut pieces, seed);
        // The ground is generated; the flat tiles stay only to be levelled.
        ground = crate::modern_town::floors(&pieces, |model| viewer.find(model)?.bounds());
        for piece in &mut pieces {
            if crate::modern_town::is_floor(piece.model) {
                piece.model = crate::modern_town::PAVED;
            }
        }
    }
    let mut parts: Vec<_> = pieces
        .into_iter()
        .map(|piece| Replacement {
            animation_word: piece.word,
            ..part(root, piece.model, piece.at, piece.rows)
        })
        .collect();
    if enclosed && parts.is_empty() {
        parts.push(part(root, ENTRANCE, [0.0, 24_000.0, 0.0], IDENTITY));
    }
    (parts, ground)
}

/// Takes the Eiffel Tower out of a port's layout, and stands it at this port if
/// `here`. The original's tower has no collision shape, so nothing solid is left
/// behind.
fn place_eiffel_tower(pieces: &mut Vec<crate::modern_town::Piece>, here: bool) {
    pieces.retain(|piece| piece.model != EIFFEL_TOWER);
    if here {
        pieces.push(crate::modern_town::Piece {
            model: EIFFEL_TOWER,
            at: EIFFEL_AT_PARIS,
            rows: IDENTITY,
            word: 0,
        });
    }
}

pub(crate) fn above_ground_structure(model: u32) -> bool {
    matches!(
        model,
        29 | 89 | 246 | 251 | 254 | 260..=266 | 268 | 269 | 271 | 272 | 286 | 291
            | 293..=300 | 302 | 365 | 366 | 368..=374 | 376..=381 | 389..=414 | 419..=427
    )
}

pub(crate) fn foundation_model(model: u32) -> bool {
    above_ground_structure(model) && !matches!(model, 29 | 89)
}

/// Indexed terrain in the same view units as the port. Rays stay in tile
/// coordinates, where the index buffer and rebased vertices agree.
pub(crate) struct FoundationGround<'a> {
    tiles: Vec<FoundationTile<'a>>,
    /// Which terrain tiles lie round the ports: it changes when their detail does.
    signature: u64,
    /// How many depths found on other tiles may still be redone this frame.
    refreshes: std::cell::Cell<usize>,
}

/// Depths redone in a frame after the ground changes, so a city never redoes them all at once.
const REFRESHES: usize = 12;

/// How far from a port's origin a terrain tile can lie under one of its buildings.
const PORT_REACH: f64 = 300_000.0;

/// Foundation depths already found. Finding one tests rays against every triangle under the
/// building, far too slow for a city of hundreds every frame, and the ground does not move
/// against the port. A depth is kept, and after the tiles round the port change it is redone
/// when its turn comes, the old one standing in until then.
#[derive(Default)]
pub(crate) struct FoundationCache {
    depths: std::collections::HashMap<(u32, u32, [i32; 3]), Depths>,
}

/// The tiles' signature the depths were found on, and the four corners' depths.
type Depths = (u64, Option<[f32; 4]>);

struct FoundationTile<'a> {
    mesh: &'a MeshInstance,
    inverse: [[f64; 3]; 3],
    origin: [f64; 3],
}

impl<'a> FoundationGround<'a> {
    pub(crate) fn new(world: &'a crate::modern3d::World) -> Self {
        let tiles = world
            .terrain_meshes
            .iter()
            .flat_map(|(batch, meshes)| {
                let scale = world
                    .terrain_scales
                    .iter()
                    .find(|(index, _)| index == batch)
                    .map_or(0.0, |(_, scale)| f64::from(*scale));
                meshes.iter().filter_map(move |mesh| {
                    mesh.indices?;
                    let rows = std::array::from_fn(|i| {
                        std::array::from_fn(|j| f64::from(mesh.rows[j][i]) * scale)
                    });
                    Some(FoundationTile {
                        mesh,
                        inverse: crate::model_viewer::invert(rows)?,
                        origin: mesh.origin.map(|v| f64::from(v) * scale),
                    })
                })
            })
            .collect();
        let ports: Vec<[f64; 3]> = world
            .batch_models
            .iter()
            .flatten()
            .filter(|root| root.facility)
            .map(|root| root.origin.map(f64::from))
            .collect();
        let signature = world
            .terrain_meshes
            .iter()
            .flat_map(|(batch, meshes)| {
                let scale = world
                    .terrain_scales
                    .iter()
                    .find(|(index, _)| index == batch)
                    .map_or(0.0, |(_, scale)| *scale);
                meshes.iter().map(move |mesh| (mesh, scale))
            })
            .filter(|(mesh, scale)| {
                let [low, high] = mesh.mesh.bounds;
                let centre = mesh.point(std::array::from_fn(|k| (low[k] + high[k]) * 0.5));
                let radius: f64 = (0..3)
                    .map(|k| {
                        let size = mesh.rows[k]
                            .iter()
                            .map(|v| f64::from(*v).powi(2))
                            .sum::<f64>();
                        size.sqrt() * f64::from((high[k] - low[k]) * scale.abs()) * 0.5
                    })
                    .sum();
                ports.iter().any(|port| {
                    let apart: f64 = (0..3)
                        .map(|k| (f64::from(centre[k] * scale) - port[k]).powi(2))
                        .sum();
                    apart.sqrt() - radius < PORT_REACH
                })
            })
            // The same tiles in any order give the same value.
            .fold(0u64, |sum, (mesh, _)| {
                let id = std::sync::Arc::as_ptr(&mesh.mesh) as usize as u64;
                sum.wrapping_add(id.wrapping_mul(0x9e37_79b9_7f4a_7c15).rotate_left(23) | 1)
            });
        Self {
            tiles,
            signature,
            refreshes: std::cell::Cell::new(REFRESHES),
        }
    }

    fn height(&self, top: [f32; 3], down: [f32; 3]) -> Option<f32> {
        self.tiles
            .iter()
            .filter_map(|tile| {
                let transform = |p: [f64; 3]| {
                    tile.inverse
                        .map(|row| row.into_iter().zip(p).map(|(a, b)| a * b).sum::<f64>())
                };
                let origin = transform(std::array::from_fn(|k| f64::from(top[k]) - tile.origin[k]));
                let direction = transform(down.map(f64::from));
                let [low, high] = tile.mesh.mesh.bounds;
                if (0..3).any(|k| {
                    let [a, b] = FOUNDATION_RANGE.map(|t| origin[k] + direction[k] * t);
                    a.max(b) < f64::from(low[k]) - 0.01 || a.min(b) > f64::from(high[k]) + 0.01
                }) {
                    return None;
                }
                tile.mesh
                    .indices?
                    .chunks_exact(3)
                    .filter_map(|face| {
                        let vertices = [face[0], face[1], face[2]]
                            .map(|i| &tile.mesh.mesh.vertices[usize::from(i)]);
                        if vertices.iter().all(|vertex| vertex.colour[3] <= 0.0) {
                            return None;
                        }
                        let points =
                            vertices.map(|vertex| tile.mesh.vertex_position(vertex).map(f64::from));
                        crate::modern_terrain::ray_triangle(origin, direction, points)
                            .filter(|&t| (FOUNDATION_RANGE[0]..=FOUNDATION_RANGE[1]).contains(&t))
                    })
                    .min_by(f64::total_cmp)
            })
            .min_by(f64::total_cmp)
            .map(|t| t as f32)
    }
}

/// Skirt the base of an existing building to the terrain at its footprint.
/// The layout pose and landing areas stay under the original game's control.
pub(crate) fn draw_foundation(
    root: Replacement,
    building: Replacement,
    [low, high]: [[f32; 3]; 2],
    pads: &[[f32; 3]],
    ground: &FoundationGround<'_>,
    cache: &mut FoundationCache,
    triangles: &mut Vec<Triangle>,
) {
    let length = |v: [f32; 3]| v.iter().map(|p| p * p).sum::<f32>().sqrt();
    let dot = |a: [f32; 3], b: [f32; 3]| (0..3).map(|k| a[k] * b[k]).sum::<f32>();
    let down = root.rows[1].map(|v| -v / length(root.rows[1]).max(1.0e-5));
    let up = building.rows[1];
    if dot(up, down) > -0.9 * length(up) {
        return;
    }
    let span = [0, 2].map(|k| (high[k] - low[k]) * length(building.rows[k]));
    if span
        .iter()
        .any(|&width| !(2_000.0..=250_000.0).contains(&width))
    {
        return;
    }
    let top = std::array::from_fn::<_, 4, _>(|i| {
        let [x, z] = [[0.04, 0.04], [0.04, 0.96], [0.96, 0.96], [0.96, 0.04]][i];
        point(
            building,
            [
                low[0] + (high[0] - low[0]) * x,
                low[1] + 350.0 / length(up).max(1.0e-5),
                low[2] + (high[2] - low[2]) * z,
            ],
        )
    });
    if pads.iter().any(|pad| {
        [0, 2].into_iter().zip(PAD_HALF_SIZE).all(|(k, half)| {
            let coordinates =
                top.map(|p| dot(root.rows[k], std::array::from_fn(|i| p[i] - pad[i])));
            let clearance = half + 3_000.0;
            coordinates.iter().any(|&v| v < clearance)
                && coordinates.iter().any(|&v| v > -clearance)
        })
    }) {
        return;
    }
    // Where the building stands in the port's own frame, coarse enough that the camera's
    // fixed-point rounding does not move it.
    let offset = std::array::from_fn::<_, 3, _>(|k| building.origin[k] - root.origin[k]);
    let place = std::array::from_fn(|k| {
        (dot(root.rows[k], offset) / length(root.rows[k]).max(1.0e-5) / 512.0).round() as i32
    });
    let find = || {
        let [Some(a), Some(b), Some(c), Some(d)] = top.map(|p| ground.height(p, down)) else {
            return None;
        };
        Some([a, b, c, d])
    };
    let key = (root.model, building.model, place);
    let found = match cache.depths.get(&key) {
        // A missing depth is looked for again as soon as the ground changes.
        Some(&(signature, found))
            if signature == ground.signature
                || (found.is_some() && ground.refreshes.get() == 0) =>
        {
            found
        }
        known => {
            if known.is_some() {
                ground
                    .refreshes
                    .set(ground.refreshes.get().saturating_sub(1));
            }
            let found = find();
            cache.depths.insert(key, (ground.signature, found));
            found
        }
    };
    let Some(heights) = found else {
        return;
    };
    if heights.iter().all(|&height| height <= 700.0) {
        return;
    }
    let base = std::array::from_fn::<_, 4, _>(|i| {
        std::array::from_fn(|k| top[i][k] + down[k] * (heights[i] + 450.0).max(20.0))
    });
    let mut mesh = Mesh {
        pose: Replacement {
            origin: [0.0; 3],
            rows: IDENTITY,
            ..building
        },
        faces: triangles,
    };
    for i in 0..4 {
        let next = (i + 1) % 4;
        mesh.quad(
            [top[next], top[i], base[i], base[next]],
            FOUNDATION_COLOUR,
            Some(FaceTexture::pavement([[0.0; 2]; 3])),
        );
    }
}

/// The original's tile of many separate towers. FFED3D has no art for it, and one
/// stand-in box round them all is a slab 800 m wide, so Modern draws nothing there.
const TOWER_TILE: u32 = 272;

pub(crate) fn surface_structures(
    root: Replacement,
    parts: &[Replacement],
    viewer: &crate::model_viewer::ModelViewer,
) -> Vec<(usize, [[f32; 3]; 2])> {
    std::iter::once(&root)
        .chain(parts)
        .enumerate()
        .filter_map(|(owner, part)| {
            if !above_ground_structure(part.model) || part.model == TOWER_TILE {
                return None;
            }
            let [low, high] = viewer.find(part.model)?.bounds()?;
            (high[1] > 1_000.0 && (0..3).all(|axis| high[axis] - low[axis] > 500.0))
                .then_some((owner, [low, high]))
        })
        .collect()
}

pub(crate) fn lift_parts(root: Replacement, starport: bool, seed: u32) -> Vec<Replacement> {
    use ffe_core::lift::{BAY, CAGE, INTERIOR};
    let mut parts = Vec::new();
    if root.model == CAGE {
        parts.push(part(root, INTERIOR, [0.; 3], IDENTITY));
        if !starport {
            parts.push(part(root, ENTRANCE, [0., 0., 229_376.], IDENTITY));
        }
    }
    let mut poster = |offset, rows| {
        let mut placement = part(root, POSTER, offset, rows);
        placement.animation_word = (crate::modern_world::pcg(seed) & 15) as u16;
        parts.push(placement);
    };
    if root.model == BAY {
        for side in [-1., 1.] {
            poster(
                [side * 19_456., 17_408., 99_328.],
                [[0., 1., 0.], [1., 0., 0.], [0., 0., -1.]],
            );
            poster(
                [side * 59_392., 17_408., 0.],
                [[0., 1., 0.], [0., 0., -side], [-side, 0., 0.]],
            );
        }
    } else if matches!(root.model, CAGE | INTERIOR) {
        for side in [-1., 1.] {
            poster(
                [side * 19_456., 17_408., -90_112.],
                [[0., 1., 0.], [-1., 0., 0.], [0., 0., 1.]],
            );
        }
    }
    parts
}

struct Mesh<'a> {
    pose: Replacement,
    faces: &'a mut Vec<Triangle>,
}

impl Mesh<'_> {
    fn quad(&mut self, corners: [[f32; 3]; 4], colour: [f32; 3], material: Option<FaceTexture>) {
        let positions = corners.map(|p| point(self.pose, p));
        let edge = |k: usize| std::array::from_fn::<_, 3, _>(|i| positions[k][i] - positions[0][i]);
        let (a, b) = (edge(1), edge(2));
        let normal: [f32; 3] = std::array::from_fn(|i| {
            a[(i + 1) % 3] * b[(i + 2) % 3] - a[(i + 2) % 3] * b[(i + 1) % 3]
        });
        let length = normal.iter().map(|v| v * v).sum::<f32>().sqrt().max(1.0);
        let distance = |end: usize, start: usize| {
            (0..3)
                .map(|axis| (corners[end][axis] - corners[start][axis]).powi(2))
                .sum::<f32>()
                .sqrt()
                * 0.001
        };
        let (u, v) = (distance(1, 0), distance(3, 0));
        let uv = [[0., 0.], [u, 0.], [u, v], [0., v]];
        let [r, g, b] = colour;
        for indices in [[0, 1, 2], [0, 2, 3]] {
            self.faces.push(Triangle {
                positions: indices.map(|k| positions[k]),
                colours: [[r, g, b, 1.0]; 3],
                texture: material.map(|mut map| {
                    map.uvs = indices.map(|k| uv[k]);
                    map
                }),
                normals: Some([normal.map(|v| v / length); 3]),
                fire: None,
            });
        }
    }

    fn block(&mut self, low: [f32; 3], high: [f32; 3], colour: [f32; 3]) {
        let corners: [[f32; 3]; 8] = std::array::from_fn(|k| {
            std::array::from_fn(|axis| {
                if k & (1 << axis) == 0 {
                    low[axis]
                } else {
                    high[axis]
                }
            })
        });
        for side in [
            [0, 4, 6, 2],
            [1, 3, 7, 5],
            [0, 1, 5, 4],
            [2, 6, 7, 3],
            [0, 2, 3, 1],
            [4, 5, 7, 6],
        ] {
            self.quad(side.map(|k| corners[k]), colour, None);
        }
    }

    fn tunnel(&mut self, half: f32, floor: f32, ceiling: f32, rear: f32, front: f32) {
        let metal = [0.28, 0.33, 0.40];
        let material = Some(FaceTexture::lift_metal([[0.; 2]; 3]));
        for y in [floor, ceiling] {
            self.quad(
                [
                    [-half, y, rear],
                    [-half, y, front],
                    [half, y, front],
                    [half, y, rear],
                ],
                metal,
                material,
            );
        }
        for x in [-half, half] {
            self.quad(
                [
                    [x, floor, rear],
                    [x, ceiling, rear],
                    [x, ceiling, front],
                    [x, floor, front],
                ],
                metal,
                material,
            );
            let x = x * 0.996;
            let y = ceiling - 5_000.0;
            self.quad(
                [
                    [x, y, rear],
                    [x, y, front],
                    [x, y + 950., front],
                    [x, y + 950., rear],
                ],
                [0.40, 0.86, 1.0],
                Some(FaceTexture::lift_strip()),
            );
        }
    }

    fn shutter(&mut self, z: f32, half: f32, floor: f32, ceiling: f32) {
        let closed = f32::from(self.pose.animation_word) / 65_535.0;
        if closed == 0.0 {
            return;
        }
        let edge = ceiling - (ceiling - floor) * closed;
        self.block(
            [-half, edge, z - 1200.0],
            [half, ceiling, z],
            [0.32, 0.37, 0.43],
        );
        let stripe = (ceiling - edge).min(1000.0);
        self.quad(
            [
                [-half, edge, z + 60.],
                [half, edge, z + 60.],
                [half, edge + stripe, z + 60.],
                [-half, edge + stripe, z + 60.],
            ],
            [0.85, 0.51, 0.15],
            Some(FaceTexture::lift_strip()),
        );
    }

    fn hull(&mut self, radius: f32, front: f32) {
        let outer = (radius * 0.96).max(110_000.0);
        let inner = (outer * 0.50).max(85_000.0);
        let near = front - 120_000.0;
        let far = near - outer * 0.38;
        self.block(
            [-inner, -inner, far],
            [inner, inner, far + 6_000.0],
            [0.25, 0.31, 0.38],
        );
        let p = |k, r, z| {
            let (sin, cos) = (k as f32 * std::f32::consts::TAU / 32.0).sin_cos();
            [r * cos, r * sin, z]
        };
        for i in 0..32 {
            let j = i + 1;
            let tint = if i % 4 < 2 {
                [0.35, 0.41, 0.49]
            } else {
                [0.25, 0.30, 0.37]
            };
            for (r, colour) in [(outer, tint), (inner, [0.16, 0.20, 0.25])] {
                self.quad(
                    [p(i, r, far), p(j, r, far), p(j, r, near), p(i, r, near)],
                    colour,
                    None,
                );
            }
            for z in [near, far] {
                self.quad(
                    [
                        p(i, inner, z),
                        p(i, outer, z),
                        p(j, outer, z),
                        p(j, inner, z),
                    ],
                    tint,
                    None,
                );
            }
        }
        for side in [-1., 1.] {
            let [left, right] = [62_000. * side, inner * 1.05 * side];
            self.block(
                [left.min(right), -24_000., far],
                [left.max(right), 24_000., near],
                [0.23, 0.29, 0.36],
            );
        }
    }
}

pub(crate) fn draw(
    root: Replacement,
    geometry: &Geometry,
    children: &[Replacement],
    authored: &[usize],
    triangles: &mut Vec<Triangle>,
) {
    let mut mesh = Mesh {
        pose: root,
        faces: triangles,
    };
    if !authored.contains(&0) {
        match geometry {
            Geometry::Orbital { radius, front } => mesh.hull(*radius, *front),
            Geometry::Lift if root.model == ffe_core::lift::BAY => {
                mesh.tunnel(60_000., -34_000., 36_000., -95_000., 100_000.);
            }
            Geometry::Lift if root.model == ffe_core::lift::CAGE => {
                mesh.tunnel(41_000., -14_000., 56_000., 92_000., 327_000.);
                mesh.shutter(327_000., 41_000., -14_000., 56_000.);
            }
            Geometry::Lift
                if root.model == ffe_core::lift::INTERIOR && root.animation_word != u16::MAX =>
            {
                mesh.shutter(91_000., 41_000., -14_000., 56_000.);
            }
            _ => {}
        }
    }
    for (index, &child) in children.iter().enumerate() {
        if authored.contains(&(index + 1)) {
            continue;
        }
        mesh.pose = child;
        match child.model {
            ENTRANCE => {
                mesh.tunnel(58_000., -24_000., 24_000., -120_000., 92_000.);
                mesh.shutter(90_000., 58_000., -24_000., 24_000.);
            }
            ARM => {
                mesh.block(
                    [-38_000., -55_000., -42_000.],
                    [38_000., 230_000., 42_000.],
                    [0.32, 0.38, 0.45],
                );
                mesh.block(
                    [-72_000., 220_000., -65_000.],
                    [72_000., 310_000., 65_000.],
                    [0.40, 0.46, 0.54],
                );
            }
            ffe_core::lift::INTERIOR => mesh.shutter(91_000., 41_000., -14_000., 56_000.),
            POSTER => {
                let blue = f32::from(child.animation_word) / 45.0;
                mesh.quad(
                    [
                        [-3200., -6200., 0.],
                        [3200., -6200., 0.],
                        [3200., 6200., 0.],
                        [-3200., 6200., 0.],
                    ],
                    [0.28, 0.43, 0.42 + blue],
                    Some(FaceTexture::lift_strip()),
                );
            }
            _ => {}
        }
    }
    if let Geometry::Surface {
        pads,
        seed,
        structures,
        plinths,
        ..
    } = geometry
    {
        for plinth in plinths {
            if authored.contains(&plinth.owner) {
                continue;
            }
            mesh.pose = match plinth.owner {
                0 => root,
                child => children[child - 1],
            };
            for &face in &plinth.faces {
                mesh.quad(
                    face,
                    PLINTH_COLOUR,
                    Some(FaceTexture::pavement([[0.0; 2]; 3])),
                );
            }
        }
        let has_buildings = !structures.is_empty()
            || (above_ground_structure(root.model) && authored.contains(&0))
            || children.iter().enumerate().any(|(index, part)| {
                above_ground_structure(part.model) && authored.contains(&(index + 1))
            });
        if pads.is_empty() && !has_buildings && !authored.contains(&0) {
            mesh.pose = root;
            for side in [-1.0_f32, 1.0] {
                let x = side * 145_000.0;
                mesh.block(
                    [x - 70_000., -30_000., -160_000.],
                    [x + 70_000., 75_000. + (*seed & 0x3fff) as f32, 60_000.],
                    [0.27, 0.35, 0.42],
                );
            }
        }
        for &(owner, [low, high]) in structures {
            if !authored.contains(&owner) {
                mesh.pose = if owner == 0 {
                    root
                } else {
                    children[owner - 1]
                };
                mesh.block(low, high, [0.28, 0.33, 0.39]);
            }
        }
        // Some FFED3D sites have their ground skin just above the original
        // pad plane. Keep the pavement and its lights visible on that floor.
        const PAD_DEPTH: f32 = 1600.0;
        for (index, &origin) in pads.iter().enumerate() {
            mesh.pose = Replacement { origin, ..root };
            mesh.quad(
                [
                    [-PAD_HALF_SIZE[0], 0., -PAD_HALF_SIZE[1]],
                    [-PAD_HALF_SIZE[0], 0., PAD_HALF_SIZE[1]],
                    [PAD_HALF_SIZE[0], 0., PAD_HALF_SIZE[1]],
                    [PAD_HALF_SIZE[0], 0., -PAD_HALF_SIZE[1]],
                ],
                [0.28, 0.30, 0.33],
                Some(FaceTexture::pavement([[0.; 2]; 3]).with_pad_depth(PAD_DEPTH)),
            );
            for x in [-62_000., 62_000.] {
                for z in [-54_000., 0., 54_000.] {
                    mesh.quad(
                        [
                            [x - 2100., 120., z - 1100.],
                            [x - 2100., 120., z + 1100.],
                            [x + 2100., 120., z + 1100.],
                            [x + 2100., 120., z - 1100.],
                        ],
                        [0.67, 0.88, 1.0],
                        Some(FaceTexture::lift_strip().with_pad_depth(PAD_DEPTH)),
                    );
                }
            }
            if !has_buildings {
                let side = if index % 2 == 0 { 1.0 } else { -1.0 };
                let x = 230_000.0 * side;
                let height =
                    34_000.0 + (crate::modern_world::pcg(*seed ^ index as u32) & 0xffff) as f32;
                mesh.block(
                    [x - 38_000., -32_000., -48_000.],
                    [x + 38_000., height, 48_000.],
                    [0.29, 0.35, 0.42],
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_eiffel_tower_stands_only_where_asked() {
        let piece = |model| crate::modern_town::Piece {
            model,
            at: [0.0; 3],
            rows: IDENTITY,
            word: 0,
        };
        let towers = |pieces: &[crate::modern_town::Piece]| {
            pieces
                .iter()
                .filter(|piece| piece.model == EIFFEL_TOWER)
                .map(|piece| piece.at)
                .collect::<Vec<_>>()
        };
        let mut pieces = vec![piece(EIFFEL_TOWER), piece(POSTER)];
        place_eiffel_tower(&mut pieces, false);
        assert_eq!(pieces, [piece(POSTER)]);
        place_eiffel_tower(&mut pieces, true);
        assert_eq!(towers(&pieces), [EIFFEL_AT_PARIS]);
    }

    #[test]
    fn foundations_follow_the_indexed_slope_and_keep_pads_clear() {
        let root = Replacement {
            model: 86,
            animation_word: 0,
            facility: true,
            rows: IDENTITY,
            origin: [0.0, 0.0, 20_000.0],
        };
        let building = Replacement { model: 271, ..root };
        let bounds = [[-5_000.0, 0.0, -5_000.0], [5_000.0, 10_000.0, 5_000.0]];
        let vertices = [
            [-8., -2., -8.],
            [-8., -2., 8.],
            [8., -4., 8.],
            [8., -4., -8.],
        ]
        .map(|position| ffe_render::MeshVertex {
            position,
            landscape: -2.0,
            normal: [0.0, 1.0, 0.0],
            uv: [0.0; 2],
            colour: [0.0, 0.0, 0.0, 1.0],
            canopy: 0.0,
            terrain_y: 0.0,
            relief: [0.0; 3],
        });
        let world = crate::modern3d::World {
            terrain_scales: vec![(0, 5.0)],
            terrain_meshes: vec![(
                0,
                vec![MeshInstance {
                    mesh: Arc::new(ffe_render::StaticMesh {
                        vertices: vertices.to_vec(),
                        bounds: [[-8.0, -4.0, -8.0], [8.0, -2.0, 8.0]],
                    }),
                    rows: IDENTITY.map(|row| row.map(|v| v * 200.0)),
                    origin: [0.0, 0.0, 4_000.0],
                    map: 0,
                    landscaping: None,
                    woodland: None,
                    geology: None,
                    relief_weight: 0.0,
                    windows: 0,
                    opacity: 1.0,
                    shadow_only: false,
                    indices: Some(&[0, 1, 2, 0, 2, 3]),
                }],
            )],
            ..Default::default()
        };
        let ground = FoundationGround::new(&world);
        let mut faces = Vec::new();
        let mut cache = FoundationCache::default();
        draw_foundation(root, building, bounds, &[], &ground, &mut cache, &mut faces);
        assert_eq!(faces.len(), 8);
        // The next frame takes the depths from the cache and draws the same skirt.
        let first: Vec<_> = faces.iter().map(|face| face.positions).collect();
        faces.clear();
        draw_foundation(root, building, bounds, &[], &ground, &mut cache, &mut faces);
        assert_eq!(cache.depths.len(), 1);
        assert!(faces.iter().map(|face| face.positions).eq(first));
        for point in faces.iter().flat_map(|face| face.positions) {
            let terrain_y = -3000.0 - point[0] * 0.125;
            assert!((point[1] - 350.0).abs() < 0.1 || (point[1] - terrain_y + 450.0).abs() < 0.1);
        }
        faces.clear();
        draw_foundation(
            root,
            building,
            bounds,
            &[root.origin],
            &ground,
            &mut cache,
            &mut faces,
        );
        assert!(faces.is_empty());
    }

    #[test]
    fn a_plinth_is_drawn_only_where_no_art_replaces_it() {
        let root = Replacement {
            model: 84,
            animation_word: 0,
            facility: true,
            rows: IDENTITY,
            origin: [0.0; 3],
        };
        let children = [part(root, 252, [0.0; 3], IDENTITY)];
        let geometry = Geometry::Surface {
            pads: vec![[0.0; 3]],
            seed: 8,
            structures: Vec::new(),
            dome: None,
            plinths: vec![Plinth {
                owner: 1,
                faces: vec![[[0.0; 3], [0.0, 9e4, 0.0], [9e4, 9e4, 0.0], [9e4, 0.0, 0.0]]],
            }],
        };
        let drawn = |authored: &[usize]| {
            let mut triangles = Vec::new();
            draw(root, &geometry, &children, authored, &mut triangles);
            triangles
                .iter()
                .filter(|face| face.colours[0][..3] == PLINTH_COLOUR)
                .count()
        };
        assert_eq!(drawn(&[]), 2);
        assert_eq!(drawn(&[1]), 0);
    }

    /// Local only: `FFE_WORLD_CACHE=<data.bin> cargo test -p ffe-rs --lib
    /// towers_stand_on_their_plinths -- --ignored`.
    #[test]
    #[ignore = "Local-only: needs the content cache (FFE_WORLD_CACHE)"]
    fn towers_stand_on_their_plinths() {
        let cache = ffe_content::read(
            &std::fs::read(std::env::var_os("FFE_WORLD_CACHE").unwrap()).unwrap(),
        )
        .unwrap();
        let viewer = crate::model_viewer::ModelViewer::new(&cache).unwrap();
        let nav = crate::navigation::Navigator::new_game(&cache, 2).unwrap();
        let port = nav
            .bodies
            .iter()
            .find(|body| body.name == "Olympus Village")
            .unwrap();
        let root = Replacement {
            model: port.model,
            animation_word: 0,
            facility: true,
            rows: IDENTITY,
            origin: [0.0; 3],
        };
        let (parts, _) = surface_parts(root, &viewer, port.seed, false, true, false);
        let plinths = surface_plinths(root, &parts, &viewer);
        let mound = plinths
            .iter()
            .find(|plinth| parts[plinth.owner - 1].model == 252)
            .expect("the control tower's mound");
        // Its faces reach the height the tower stands at.
        let top = mound
            .faces
            .iter()
            .flatten()
            .fold(0.0_f32, |most, p| most.max(p[1]));
        assert!((top - 98_303.0).abs() < 3_000.0, "{top}");
    }

    #[test]
    fn city_tiles_alone_do_not_suppress_surface_buildings() {
        let root = Replacement {
            model: 86,
            animation_word: 0,
            facility: true,
            rows: IDENTITY,
            origin: [0.0; 3],
        };
        let children = [271]
            .into_iter()
            .chain(273..=279)
            .map(|model| part(root, model, [0.0; 3], IDENTITY))
            .collect::<Vec<_>>();
        let geometry = Geometry::Surface {
            pads: vec![[0.0; 3]],
            seed: 8,
            structures: Vec::new(),
            dome: None,
            plinths: Vec::new(),
        };
        let tiles = [2, 3, 4, 5, 6, 7, 8];
        let mut triangles = Vec::new();
        draw(root, &geometry, &children, &tiles, &mut triangles);
        assert!(triangles
            .iter()
            .flat_map(|face| face.positions)
            .any(|p| p[1] > 30_000.0));

        triangles.clear();
        draw(root, &geometry, &children, &[1], &mut triangles);
        assert!(triangles
            .iter()
            .flat_map(|face| face.positions)
            .all(|p| p[1] <= 120.0));
    }
}
