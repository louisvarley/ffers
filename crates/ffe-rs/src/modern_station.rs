//! Part placement and procedural geometry for Modern facilities.

use crate::enhancements::station_interiors::cargo::Cargo;
use crate::modern3d::Replacement;
use ffe_core::port_plan::Role;
use ffe_core::settlement::{Material, Part, Shape as SettlementShape};
use ffe_render::{Concrete, FaceTexture, MeshInstance, Triangle};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

pub(crate) const ENTRANCE: u32 = 227;
pub(crate) const ARM: u32 = 238;
const POSTER: u32 = 235;
pub(crate) const GLASS_DOME: u32 = 387;
pub(crate) const HOPE_HALL: u32 = 1_000_271;
pub(crate) const HOPE_HALL_EXPORT: &str = "new/271-new.x";
pub(crate) const TOWER_HILL: u32 = 252;
/// The square hatch a port closed to the air launches through (model 295).
const DOCK_HATCH: u32 = 295;
/// The original's Eiffel Tower. Its layouts put one at some ports, by the port's
/// seed (New York and Olympus Village in Sol); Modern puts it at Paris instead.
const EIFFEL_TOWER: u32 = 260;
/// Where it stands at Paris: open ground south of the port's hall, port units.
const EIFFEL_AT_PARIS: [f32; 3] = [0.0, 0.0, -3_200_000.0];
const IDENTITY: [[f32; 3]; 3] = [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];
const PAD_HALF_SIZE: [f32; 2] = [75_000.0, 72_000.0];
const FOUNDATION_RANGE: [f64; 2] = [-4_000.0, 40_000.0];
const FOUNDATION_COLOUR: [f32; 3] = [0.24, 0.25, 0.26];

/// Half the width of a stencil stroke, in digit cells.
const STENCIL_HALF: f32 = 0.30;
/// The concrete a settlement's ground wears: its climate first, then how
/// advanced and how grimy the place is. Pads keep the reinforced slab look
/// unless the world itself covers them.
fn concrete_style(
    climate: ffe_core::settlement::Climate,
    tier: ffe_core::planet::Tier,
    grime: f32,
    pad: bool,
) -> Concrete {
    use ffe_core::planet::Tier;
    use ffe_core::settlement::Climate;
    match climate {
        Climate::Frozen => Concrete::Frosted,
        Climate::Hot => Concrete::Dusty,
        Climate::Airless => match tier {
            Tier::Advanced => Concrete::Polished,
            Tier::Settled => Concrete::Slabs,
            Tier::Frontier => Concrete::Cracked,
        },
        Climate::Temperate => match tier {
            Tier::Advanced => Concrete::Polished,
            Tier::Settled if grime > 0.6 => Concrete::Dirty,
            Tier::Settled if pad => Concrete::Slabs,
            Tier::Settled => Concrete::Industrial,
            Tier::Frontier => Concrete::Cracked,
        },
    }
}

/// The stencil capitals painted with the digits, A to Z, in the same cells:
/// x across a letter, z up it. Built from the same runs of points.
const STENCIL_LETTERS: [&[&[(f32, f32)]]; 26] = [
    // A
    &[
        &[(-1.19, -2.19), (-1.19, 1.6), (-0.9, 2.19), (0.0, 2.19)],
        &[(0.4, 2.19), (0.9, 2.19), (1.19, 1.6), (1.19, -2.19)],
        &[(-1.19, 0.0), (0.4, 0.0)],
    ],
    // B
    &[
        &[
            (-1.19, -2.19),
            (-1.19, 2.19),
            (0.9, 2.19),
            (1.19, 1.6),
            (1.19, 0.4),
            (0.9, 0.0),
            (-0.6, 0.0),
        ],
        &[
            (-0.6, 0.0),
            (0.9, 0.0),
            (1.19, -0.4),
            (1.19, -1.6),
            (0.9, -2.19),
            (-1.19, -2.19),
        ],
    ],
    // C
    &[
        &[(-1.19, -1.6), (-1.19, 1.6), (-0.9, 2.19), (1.19, 2.19)],
        &[(-1.19, 1.6), (-1.19, -1.6)],
        &[(-1.19, -1.6), (-0.9, -2.19), (1.19, -2.19)],
    ],
    // D
    &[&[
        (-1.19, -2.19),
        (-1.19, 2.19),
        (0.6, 2.19),
        (1.19, 1.4),
        (1.19, -1.4),
        (0.6, -2.19),
        (-1.19, -2.19),
    ]],
    // E
    &[
        &[(-1.19, 2.19), (1.0, 2.19)],
        &[(-1.19, 2.19), (-1.19, -2.19)],
        &[(-1.19, 0.0), (0.4, 0.0)],
        &[(-1.19, -2.19), (1.0, -2.19)],
    ],
    // F
    &[
        &[(-1.19, -2.19), (-1.19, 2.19), (1.0, 2.19)],
        &[(-1.19, 0.0), (0.4, 0.0)],
    ],
    // G
    &[
        &[(-1.19, -1.6), (-1.19, 1.6), (-0.9, 2.19), (1.19, 2.19)],
        &[(-1.19, -1.6), (-0.9, -2.19), (1.19, -2.19), (1.19, -0.4)],
        &[(0.4, 0.0), (1.19, 0.0)],
    ],
    // H
    &[
        &[(-1.19, 2.19), (-1.19, -2.19)],
        &[(1.19, 2.19), (1.19, -2.19)],
        &[(-1.19, 0.0), (1.19, 0.0)],
    ],
    // I
    &[
        &[(-0.9, 2.19), (0.9, 2.19)],
        &[(0.0, 2.19), (0.0, -2.19)],
        &[(-0.9, -2.19), (0.9, -2.19)],
    ],
    // J
    &[&[
        (0.8, 2.19),
        (0.8, -1.6),
        (0.6, -2.19),
        (-0.6, -2.19),
        (-0.9, -1.6),
        (-0.9, -1.0),
    ]],
    // K
    &[
        &[(-1.19, 2.19), (-1.19, -2.19)],
        &[(-1.19, 0.0), (0.9, 2.19)],
        &[(-1.19, 0.0), (1.19, -2.19)],
    ],
    // L
    &[&[(-1.19, 2.19), (-1.19, -2.19), (1.0, -2.19)]],
    // M
    &[&[
        (-1.19, -2.19),
        (-1.19, 2.19),
        (0.0, 0.2),
        (1.19, 2.19),
        (1.19, -2.19),
    ]],
    // N
    &[&[(-1.19, -2.19), (-1.19, 2.19), (1.19, -2.19), (1.19, 2.19)]],
    // O
    &[
        &[(-1.19, -1.55), (-1.19, 1.55), (-0.9, 2.19), (0.0, 2.19)],
        &[
            (0.4, 2.19),
            (0.9, 2.19),
            (1.19, 1.55),
            (1.19, -1.55),
            (0.9, -2.19),
            (0.0, -2.19),
        ],
        &[(-0.4, -2.19), (-0.9, -2.19), (-1.19, -1.55)],
    ],
    // P
    &[&[
        (-1.19, -2.19),
        (-1.19, 2.19),
        (0.9, 2.19),
        (1.19, 1.6),
        (1.19, 0.4),
        (0.9, 0.0),
        (-0.6, 0.0),
    ]],
    // Q
    &[
        &[(-1.19, -1.55), (-1.19, 1.55), (-0.9, 2.19), (0.0, 2.19)],
        &[
            (0.4, 2.19),
            (0.9, 2.19),
            (1.19, 1.55),
            (1.19, -1.55),
            (0.9, -2.19),
            (0.0, -2.19),
        ],
        &[(-0.4, -2.19), (-0.9, -2.19), (-1.19, -1.55)],
        &[(0.2, -1.2), (1.19, -2.19)],
    ],
    // R
    &[
        &[
            (-1.19, -2.19),
            (-1.19, 2.19),
            (0.9, 2.19),
            (1.19, 1.6),
            (1.19, 0.4),
            (0.9, 0.0),
            (-0.6, 0.0),
        ],
        &[(0.0, 0.0), (1.19, -2.19)],
    ],
    // S
    &[
        &[(1.19, 2.19), (-0.9, 2.19), (-1.19, 1.8), (-1.19, 0.35)],
        &[(-1.19, -0.35), (-1.19, -1.8), (-0.9, -2.19), (1.19, -2.19)],
        &[(-1.0, 0.0), (0.4, 0.0)],
        &[(0.4, -1.8), (0.4, -0.35)],
    ],
    // T
    &[&[(-1.19, 2.19), (1.19, 2.19)], &[(0.0, 2.19), (0.0, -2.19)]],
    // U
    &[&[
        (-1.19, 2.19),
        (-1.19, -1.6),
        (-0.9, -2.19),
        (0.9, -2.19),
        (1.19, -1.6),
        (1.19, 2.19),
    ]],
    // V
    &[&[(-1.19, 2.19), (0.0, -2.19), (1.19, 2.19)]],
    // W
    &[&[
        (-1.19, 2.19),
        (-0.6, -2.19),
        (0.0, 0.4),
        (0.6, -2.19),
        (1.19, 2.19),
    ]],
    // X
    &[
        &[(-1.19, 2.19), (1.19, -2.19)],
        &[(1.19, 2.19), (0.2, 0.0)],
        &[(-0.2, 0.0), (-1.19, -2.19)],
    ],
    // Y
    &[
        &[(-1.19, 2.19), (0.0, 0.2), (1.19, 2.19)],
        &[(0.0, 0.2), (0.0, -2.19)],
    ],
    // Z
    &[&[(-1.19, 2.19), (1.19, 2.19), (-1.19, -2.19), (1.19, -2.19)]],
];

/// The most a surface port structure is drawn, in port millimetres: about six
/// Eagle lengths across and three high (the Eagle Mk II is 31.2 m long).
const STRUCTURE_LIMIT: [f32; 3] = [200_000.0, 100_000.0, 200_000.0];
/// The port's own great building ([`crate::modern_town::HALL`]), its landmark: a
/// little larger than the rest.
const HALL_LIMIT: [f32; 3] = [320_000.0, 100_000.0, 320_000.0];
/// The Eiffel Tower at Paris keeps the height of the real one.
const EIFFEL_LIMIT: [f32; 3] = [200_000.0, 330_000.0, 200_000.0];

fn length(v: [f32; 3]) -> f32 {
    v.iter().map(|c| c * c).sum::<f32>().sqrt()
}

/// How much a piece is scaled: its drawn bounds along each axis, the model's
/// own times the length of that axis's row, fitted into `limit`. Never above 1,
/// so a piece already small enough is left alone.
fn envelope_scale(bounds: [[f32; 3]; 2], rows: [[f32; 3]; 3], limit: [f32; 3]) -> f32 {
    (0..3)
        .map(|k| limit[k] / ((bounds[1][k] - bounds[0][k]).max(1.0) * length(rows[k]).max(1.0e-9)))
        .fold(1.0_f32, f32::min)
        .clamp(0.0, 1.0)
}

/// The envelope a port piece is fitted into, or `None` where it keeps the
/// original's size ([`modern_town::keeps_native_size`]).
fn envelope(model: u32) -> Option<[f32; 3]> {
    if model == GLASS_DOME || crate::modern_town::keeps_native_size(model) {
        return None;
    }
    Some(match model {
        crate::modern_town::HALL => HALL_LIMIT,
        EIFFEL_TOWER => EIFFEL_LIMIT,
        _ => STRUCTURE_LIMIT,
    })
}

/// Fit a port structure into the envelope its role allows, in place. Pads,
/// ground and furniture keep the original's size ([`modern_town::keeps_native_size`]).
fn fit_piece(viewer: &crate::model_viewer::ModelViewer, piece: &mut crate::modern_town::Piece) {
    let Some(limit) = envelope(piece.model) else {
        return;
    };
    let Some(bounds) = viewer.find(piece.model).and_then(|model| model.bounds()) else {
        return;
    };
    let scale = envelope_scale(bounds, piece.rows, limit);
    if scale < 1.0 {
        piece.rows = piece.rows.map(|row| row.map(|v| v * scale));
    }
}

fn fit_pieces(viewer: &crate::model_viewer::ModelViewer, pieces: &mut [crate::modern_town::Piece]) {
    for piece in pieces {
        fit_piece(viewer, piece);
    }
}

#[cfg(test)]
pub(crate) fn foundation_face(face: &Triangle) -> bool {
    face.colours[0][..3] == FOUNDATION_COLOUR
        && face
            .texture
            .is_some_and(|texture| texture.map == u32::MAX && texture.field == [0.0; 3])
}

#[derive(Clone, Debug, PartialEq)]
pub struct PortPavement {
    pub bays: Vec<usize>,
    pub hexagonal: bool,
    pub grime: f32,
    pub security: f32,
    /// The world's climate: its concrete is frosted, dusty or plain.
    pub climate: ffe_core::settlement::Climate,
    /// How advanced the place is: its concrete is polished or rough, cracked or sound.
    pub tier: ffe_core::planet::Tier,
    /// Terminal centre in port-local millimetres.
    pub hub: Option<[f32; 3]>,
    pub terminal: Option<ffe_core::port_plan::Lot>,
    pub freight: Option<ffe_core::port_plan::Lot>,
    pub buildings: Vec<ffe_core::port_plan::Lot>,
    /// Inner edge of an airless port's crater rim, in metres.
    pub crater: Option<f64>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Geometry {
    Orbital {
        radius: f32,
        front: f32,
    },
    Surface {
        pads: Vec<[f32; 3]>,
        pavement: Option<PortPavement>,
        seed: u32,
        /// The first children are seated on generated aprons.
        generated_lots: usize,
        structures: Vec<(usize, [[f32; 3]; 2])>,
        /// The parts drawn in their own shape where no replacement art does.
        shapes: Vec<(usize, Shape)>,
        dome: Option<Arc<GlassDome>>,
        plinths: Vec<Plinth>,
        /// The ground the port holds, metres along its x and z: no stone lies
        /// there (see [`surface_holds`]).
        holds: Vec<[[f64; 2]; 2]>,
    },
    Lift,
    /// A lift object drawn by `enhancements::station_interiors` in place of any art.
    /// `alone`: no other lift object is drawn with it.
    Interior {
        style: crate::enhancements::station_interiors::Style,
        alone: bool,
        /// What the bay's screens show.
        channel: Option<Arc<crate::enhancements::station_interiors::Channel>>,
        /// The cage's tunnel carried on to the station's outer door.
        way_out: Option<crate::enhancements::station_interiors::WayOut>,
    },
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

/// A model's own faces.
pub type Shape = Arc<[crate::glass_wire::ModelFace]>;

const PLINTH_COLOUR: [f32; 3] = [0.30, 0.30, 0.31];

/// Distance along a ray to the edge of a convex ring around the model origin.
fn hill_radius(ring: &[[f32; 2]], ray: [f32; 2]) -> f32 {
    let cross = |[x, z]: [f32; 2], [u, v]: [f32; 2]| x * v - z * u;
    ring.iter()
        .zip(ring.iter().cycle().skip(1))
        .filter_map(|(&a, &b)| {
            let edge = [b[0] - a[0], b[1] - a[1]];
            let det = cross(ray, edge);
            if det.abs() < 0.001 {
                return None;
            }
            let along = cross(a, ray) / det;
            let radius = cross(a, edge) / det;
            ((-0.0001..=1.0001).contains(&along) && radius > 0.0).then_some(radius)
        })
        .fold(0.0, f32::max)
}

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
    // Repeat the last vertex of triangles for the quad mesh builder.
    let mut quads: Vec<[u8; 4]> = program
        .faces
        .iter()
        .filter_map(|face| match *face.vertices.as_slice() {
            [a, b, c] => Some([a, b, c, c]),
            [a, b, c, d] => Some([a, b, c, d]),
            _ => None,
        })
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
            quads.push([outline[0], outline[k], outline[k + 1], next]);
        }
    }
    let Some([low, high]) = model.bounds() else {
        return Vec::new();
    };
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for quad in quads {
        let mut key = quad.to_vec();
        key.sort_unstable();
        key.dedup();
        let [Some(a), Some(b), Some(c), Some(d)] = quad.map(at) else {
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
        out.push(if outward >= 0.0 {
            corners
        } else if c == d {
            [a, c, b, b]
        } else {
            [a, d, c, b]
        });
    }
    out
}

/// One model's faces and the outlines of its polygons, curves followed, in its units.
fn likeness(model: &crate::model_viewer::ViewerModel) -> Vec<[[f32; 3]; 4]> {
    use ffe_core::model::{evaluate, VertexContext};
    use ffe_core::model_polygon::Segment;
    let context = VertexContext {
        scale: model.scale,
        ..VertexContext::default()
    };
    let (Ok(program), Ok(vertices)) = (
        ffe_core::model_commands::decode(model.commands(), model.vertex_count),
        evaluate(model.vertex_records(), model.vertex_count, &context),
    ) else {
        return Vec::new();
    };
    // A vertex its parent would supply is left out.
    let at = |index: u8| {
        vertices
            .get(usize::from(index))
            .map(|v| v.map(|c| c as f32))
    };
    let mut out = Vec::new();
    // A flat outline as a fan about its middle.
    let mut fan = |outline: &mut Vec<[f32; 3]>| {
        if outline.len() >= 3 {
            let middle: [f32; 3] = std::array::from_fn(|k| {
                outline.iter().map(|p| p[k]).sum::<f32>() / outline.len() as f32
            });
            for (i, &p) in outline.iter().enumerate() {
                let next = outline[(i + 1) % outline.len()];
                out.push([middle, p, next, next]);
            }
        }
        outline.clear();
    };
    for face in &program.faces {
        let mut outline: Vec<_> = face.vertices.iter().filter_map(|&v| at(v)).collect();
        fan(&mut outline);
    }
    for polygon in &program.polygons {
        let mut outline = Vec::new();
        let curve = |outline: &mut Vec<[f32; 3]>, [a, b]: [u8; 2], end: u8| {
            let (Some(&from), Some(a), Some(b), Some(to)) = (outline.last(), at(a), at(b), at(end))
            else {
                return;
            };
            for step in 1..=8 {
                let t = step as f32 / 8.0;
                let s = 1.0 - t;
                outline.push(std::array::from_fn(|k| {
                    s * s * s * from[k]
                        + 3.0 * s * s * t * a[k]
                        + 3.0 * s * t * t * b[k]
                        + t * t * t * to[k]
                }));
            }
        };
        for segment in &polygon.segments {
            match *segment {
                Segment::LineStart { start, end } => {
                    fan(&mut outline);
                    outline.extend([at(start), at(end)].into_iter().flatten());
                }
                Segment::CurveStart {
                    start,
                    controls,
                    end,
                } => {
                    fan(&mut outline);
                    outline.extend(at(start));
                    curve(&mut outline, controls, end);
                }
                Segment::Line { vertex } => outline.extend(at(vertex)),
                Segment::Curve { controls, end } => curve(&mut outline, controls, end),
                Segment::Close | Segment::Circle { .. } => fan(&mut outline),
            }
        }
        fan(&mut outline);
    }
    out
}

/// A whole station as its model assembles it, in the station's units: a plain likeness
/// for one with no replacement art.
pub(crate) fn station_hull(
    viewer: &crate::model_viewer::ModelViewer,
    model: u32,
) -> Vec<[[f32; 3]; 4]> {
    let own = |model| viewer.find(model).map_or_else(Vec::new, likeness);
    let mut faces = own(model);
    for piece in town_pieces(viewer, model, 0) {
        faces.extend(own(piece.model).into_iter().map(|face| {
            face.map(|p| {
                std::array::from_fn(|k| {
                    piece.at[k]
                        + (0..3)
                            .map(|axis| piece.rows[axis][k] * p[axis])
                            .sum::<f32>()
                })
            })
        }));
    }
    faces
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
    // Each part's top and how far it reaches sideways, in order of height. A
    // port can hold thousands of parts and asks every frame, so one standing on
    // another is looked for among the tops at its own height only.
    let mut tops: Vec<(f32, f32, usize)> = parts
        .iter()
        .enumerate()
        .filter_map(|(under, part)| {
            let [low, high] = viewer.find(part.model)?.bounds()?;
            let scale = length(part.rows[1]) / length(root.rows[1]);
            let reach = [low[0], high[0], low[2], high[2]]
                .into_iter()
                .fold(0.0_f32, |most, v| most.max(v.abs()))
                * scale;
            let top = local[under][1] + high[1] * scale;
            Some((top, reach.min(2_500_000.0), under))
        })
        .collect();
    tops.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut found = BTreeSet::new();
    found.extend(
        parts
            .iter()
            .enumerate()
            .filter_map(|(index, part)| (part.model == TOWER_HILL).then_some(index)),
    );
    for (index, above) in local.iter().enumerate() {
        if above[1] < 10_000.0 || parts[index].model == POSTER {
            continue;
        }
        let first = tops.partition_point(|&(top, ..)| top <= above[1] - 3_000.0);
        for &(_, reach, under) in tops[first..]
            .iter()
            .take_while(|&&(top, ..)| top < above[1] + 3_000.0)
        {
            let below = local[under];
            if under != index
                && below[1] < above[1]
                && [0, 2].iter().all(|&k| (above[k] - below[k]).abs() <= reach)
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

/// Modelled districts inside the original port biodomes. The centre has the
/// most headroom, so the towers sit inside a ring of lower commercial blocks.
pub(crate) fn biodome_buildings(
    dome: &GlassDome,
    pose: Replacement,
    seed: u32,
) -> impl Iterator<Item = MeshInstance> + '_ {
    const TOWERS: [&str; 2] = ["office-far", "hq-far"];
    const BLOCKS: [&str; 4] = ["tech-far", "hq-far", "industrial-far", "factory-far"];
    let [low, high] = dome.bounds.map(|point| point.map(|v| v as f32));
    let radius = [0, 2].map(|axis| (high[axis] - low[axis]) * 0.5);
    let centre = [0, 2].map(|axis| (high[axis] + low[axis]) * 0.5);
    (-2_i32..=2).flat_map(move |z| {
        (-2_i32..=2).filter_map(move |x| {
            // The park interrupts the avenues only at their central square.
            let park = x == 0 && z == 0;
            if (!park && (x == 0 || z == 0)) || (x.abs() == 2 && z.abs() == 2) {
                return None;
            }
            let key = (x + 2 + 5 * (z + 2)) as u32;
            let random = crate::modern_world::pcg(seed ^ key);
            let central = x.abs() == 1 && z.abs() == 1;
            let palette: &[&str] = if central { &TOWERS } else { &BLOCKS };
            let (map, mesh) = if park {
                crate::modern_props::biodome_park()
            } else {
                crate::modern_props::shared_model_mesh(palette[random as usize % palette.len()])
            }?;
            let at = [
                centre[0] + radius[0] * x as f32 * 0.265,
                low[1] + 150.0,
                centre[1] + radius[1] * z as f32 * 0.265,
            ];
            let [min, max] = mesh.bounds;
            let span = std::array::from_fn::<_, 3, _>(|axis| max[axis] - min[axis]);
            let (height_fraction, max_height) = if central {
                (0.70, 145_000.0)
            } else {
                (0.38, 62_000.0)
            };
            let metro = length(pose.rows[1]).max(1.0e-6);
            let height = ((high[1] - at[1]) * height_fraction).min(max_height / metro);
            let quarter_turn = random & 4 != 0;
            let (wide, deep) = if quarter_turn {
                (span[2], span[0])
            } else {
                (span[0], span[2])
            };
            let scale = (radius[0] * 0.235 / wide.max(0.01))
                .min(radius[1] * 0.235 / deep.max(0.01))
                .min(height / span[1].max(0.01));
            let scale = if park {
                scale.min(1_000.0 / metro)
            } else {
                scale
            };
            if scale <= 0.0 {
                return None;
            }
            let rows = if quarter_turn {
                [[0.0, 0.0, -scale], [0.0, scale, 0.0], [scale, 0.0, 0.0]]
            } else {
                IDENTITY.map(|row| row.map(|v| v * scale))
            };
            let base = [(min[0] + max[0]) * 0.5, min[1], (min[2] + max[2]) * 0.5];
            let origin = std::array::from_fn(|axis| {
                at[axis] - (0..3).map(|k| base[k] * rows[k][axis]).sum::<f32>()
            });
            let placement = part(pose, pose.model, origin, rows);
            Some(MeshInstance {
                mesh,
                map,
                rows: placement.rows,
                origin: placement.origin,
                landscaping: None,
                woodland: None,
                geology: None,
                relief_weight: 0.0,
                windows: 0,
                opacity: 1.0,
                shadow_only: false,
                indices: None,
            })
        })
    })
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

/// A port's parts in its own frame.
fn town_pieces(
    viewer: &crate::model_viewer::ModelViewer,
    model: u32,
    seed: u32,
) -> Vec<crate::modern_town::Piece> {
    viewer
        .surface_layout(model, seed)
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
        .collect()
}

/// What a surface port's layout holds, for audits: its piece models, its landing
/// places (east, north metres in its own frame) and whether it has no ground tiles.
pub fn port_inventory(
    viewer: &crate::model_viewer::ModelViewer,
    model: u32,
    seed: u32,
) -> (Vec<u32>, Vec<[f64; 2]>, bool) {
    let mut pieces = town_pieces(viewer, model, seed);
    crate::modern_town::tidy(&mut pieces);
    fit_pieces(viewer, &mut pieces);
    (
        pieces.iter().map(|piece| piece.model).collect(),
        crate::modern_town::pads(&pieces),
        crate::modern_town::bare(&pieces),
    )
}

/// The ground a port holds, rectangles in metres along its own x and z axes
/// ([`crate::modern_town::holds`]): the town round it builds nothing there.
pub(crate) fn surface_holds(
    viewer: &crate::model_viewer::ModelViewer,
    model: u32,
    seed: u32,
    decks: bool,
    authored_skyline: bool,
) -> Vec<[[f64; 2]; 2]> {
    let pieces = surface_town_pieces(viewer, model, seed, true, authored_skyline);
    let bounds = |model| viewer.find(model)?.bounds();
    let mut held = crate::modern_town::holds(&pieces, bounds);
    if decks {
        held.extend(crate::modern_town::decks(
            &pieces,
            bounds,
            above_ground_structure,
        ));
    }
    held
}

pub(crate) fn dome_holds(
    viewer: &crate::model_viewer::ModelViewer,
    model: u32,
    seed: u32,
) -> Vec<[[f64; 2]; 2]> {
    crate::modern_town::dome_holds(&town_pieces(viewer, model, seed), |id| {
        viewer.find(id)?.bounds()
    })
}

/// A compact surface court beside the original docking lift.
pub(crate) fn crater_services(seed: u32) -> (f64, [ffe_core::port_plan::Lot; 2]) {
    use ffe_core::port_plan::Lot;
    let side = if seed & 1 == 0 { 1.0 } else { -1.0 };
    let radius = 370.0 + f64::from(crate::modern_world::pcg(seed) % 75);
    (
        radius,
        [
            Lot {
                role: Role::Tower,
                at: [side * 62.0, -182.0],
                size: [24.0, 26.0],
                height: 44.0,
                yaw: 0.0,
            },
            Lot {
                role: Role::Hangar,
                at: [-side * 53.0, -182.0],
                size: [44.0, 54.0],
                height: 15.0,
                yaw: 0.0,
            },
        ],
    )
}

pub(crate) fn enclosed_crater_part(model: u32) -> bool {
    matches!(model, GLASS_DOME | DOCK_HATCH | ENTRANCE)
}

/// Reserve the relocated domes when planning the surrounding colony.
pub(crate) fn crater_dome_holds(
    viewer: &crate::model_viewer::ModelViewer,
    model: u32,
    seed: u32,
    radius: f64,
) -> impl Iterator<Item = [[f64; 2]; 2]> + '_ {
    let root = Replacement {
        model,
        animation_word: 0,
        facility: true,
        origin: [0.0; 3],
        rows: IDENTITY,
    };
    town_pieces(viewer, model, seed)
        .into_iter()
        .filter(|piece| piece.model == GLASS_DOME)
        .enumerate()
        .filter_map(move |(index, piece)| {
            let dome = viewer.glass_dome.as_deref()?;
            let mut placement = part(root, piece.model, piece.at, piece.rows);
            Some(clear_crater_dome(root, &mut placement, dome, radius, index))
        })
}

/// Outermost possible reach of the modelled rim, including its uneven edge.
pub(crate) const CRATER_OUTER: f64 = 1.91;

/// Keep the whole biodome outside the outer slope while retaining its bearing.
pub(crate) fn clear_crater_dome(
    root: Replacement,
    child: &mut Replacement,
    dome: &GlassDome,
    radius: f64,
    index: usize,
) -> [[f64; 2]; 2] {
    let [low, high] = dome.bounds.map(|p| p.map(|v| v as f32));
    let middle = std::array::from_fn(|axis| (low[axis] + high[axis]) * 0.5);
    let local = port_local(root, point(*child, middle));
    let footprint = (0..8)
        .map(|i| {
            let corner = point(
                *child,
                std::array::from_fn(|k| if i & (1 << k) == 0 { low[k] } else { high[k] }),
            );
            let corner = port_local(root, corner);
            (corner[0] - local[0]).hypot(corner[2] - local[2])
        })
        .fold(0.0_f32, f32::max);
    let clearance = (radius * CRATER_OUTER * 1000.0) as f32 + footprint + 45_000.0;
    let range = local[0].hypot(local[2]);
    let bearing = if range > 1.0 {
        [local[0] / range, local[2] / range]
    } else {
        let (sin, cos) = (index as f32 * 2.4).sin_cos();
        [cos, sin]
    };
    let distance = range.max(clearance);
    let shift = turn(
        root,
        [
            (distance - range) * bearing[0],
            0.0,
            (distance - range) * bearing[1],
        ],
    );
    for (origin, shift) in child.origin.iter_mut().zip(shift) {
        *origin += shift;
    }
    let centre = bearing.map(|v| f64::from(v * distance) / 1000.0);
    let half = f64::from(footprint) / 1000.0 + 10.0;
    [centre.map(|v| v - half), centre.map(|v| v + half)]
}

/// The AdTek board (model 368), which carries a port's welcome.
pub(crate) const WELCOME_BOARD: u32 = 368;
/// Original surface-port model with a full-site deck.
pub(crate) const LEGACY_APRON: u32 = 89;
/// A bay's own board: half the art's size (35 m wide).
const BOARD_SCALE: f32 = 0.5;
/// Placement is measured from the landing pad in port millimetres.
const BOARD_STAND: f32 = 155_000.0;
const BOARD_REACH: f32 = 250_000.0;
const BOARD_ANGLES: [f32; 8] = [16.0, -16.0, 20.0, -20.0, 24.0, -24.0, 28.0, -28.0];
/// A part smaller across than this is furniture, not an obstruction.
const BOARD_SMALL: f32 = 8_000.0;

/// A view-space point in the port's own space (mm).
pub(crate) fn port_local(root: Replacement, at: [f32; 3]) -> [f32; 3] {
    let from: [f32; 3] = std::array::from_fn(|k| at[k] - root.origin[k]);
    port_local_dir(root, from)
}

/// A view-space direction in the port's own space (no origin shift).
fn port_local_dir(root: Replacement, v: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|axis| {
        let row = root.rows[axis];
        let length = row.iter().map(|x| x * x).sum::<f32>().max(1.0e-12);
        (0..3).map(|k| v[k] * row[k]).sum::<f32>() / length
    })
}

/// A solid part's footprint in the port's x-z plane: a turned rectangle.
pub(crate) struct BoardObstacle {
    centre: [f32; 3],
    /// Unit x and z axes, in port space.
    axes: [[f32; 2]; 2],
    /// Half extents along those axes (mm).
    half: [f32; 2],
}

/// Whether the segment `a`-`b` (port x-z plane) crosses the obstacle.
fn segment_hits(obstacle: &BoardObstacle, a: [f32; 2], b: [f32; 2]) -> bool {
    segment_overlap(obstacle, a, b).is_some()
}

fn segment_overlap(obstacle: &BoardObstacle, a: [f32; 2], b: [f32; 2]) -> Option<[f32; 2]> {
    let centre = [obstacle.centre[0], obstacle.centre[2]];
    let local = |p: [f32; 2]| -> [f32; 2] {
        let d = [p[0] - centre[0], p[1] - centre[1]];
        [
            d[0] * obstacle.axes[0][0] + d[1] * obstacle.axes[0][1],
            d[0] * obstacle.axes[1][0] + d[1] * obstacle.axes[1][1],
        ]
    };
    let (a, b) = (local(a), local(b));
    let delta = [b[0] - a[0], b[1] - a[1]];
    let (mut near, mut far) = (0.0_f32, 1.0_f32);
    for k in 0..2 {
        let half = obstacle.half[k];
        if delta[k].abs() < 1.0e-6 {
            if a[k] < -half || a[k] > half {
                return None;
            }
        } else {
            let t1 = (-half - a[k]) / delta[k];
            let t2 = (half - a[k]) / delta[k];
            near = near.max(t1.min(t2));
            far = far.min(t1.max(t2));
            if near > far {
                return None;
            }
        }
    }
    Some([near, far])
}

/// The footprints of the solid parts: what can hide a welcome board from a
/// pad.
pub(crate) fn board_obstacles(
    viewer: &crate::model_viewer::ModelViewer,
    root: Replacement,
    parts: &[Replacement],
) -> Vec<BoardObstacle> {
    parts
        .iter()
        .filter(|part| part.model != WELCOME_BOARD)
        .filter_map(|part| {
            let [low, high] = viewer.find(part.model)?.bounds()?;
            let x = port_local_dir(root, part.rows[0]);
            let z = port_local_dir(root, part.rows[2]);
            let (sx, sz) = (length(x), length(z));
            if sx <= 0.0 || sz <= 0.0 {
                return None;
            }
            let half = [
                0.5 * (high[0] - low[0]).abs() * sx,
                0.5 * (high[2] - low[2]).abs() * sz,
            ];
            if half[0].max(half[1]) <= BOARD_SMALL
                || (high[1] - low[1]).abs() * length(part.rows[1]) <= BOARD_SMALL
            {
                return None;
            }
            Some(BoardObstacle {
                centre: port_local(
                    root,
                    point(*part, std::array::from_fn(|k| (low[k] + high[k]) * 0.5)),
                ),
                axes: [[x[0] / sx, x[2] / sx], [z[0] / sz, z[2] / sz]],
                half,
            })
        })
        .collect()
}

/// Generated envelopes include structures that have no replacement model.
pub(crate) fn lot_obstacles(
    lots: impl IntoIterator<Item = ffe_core::port_plan::Lot>,
) -> impl Iterator<Item = BoardObstacle> {
    lots.into_iter().map(|lot| {
        let (sin, cos) = (lot.yaw as f32).sin_cos();
        BoardObstacle {
            centre: [lot.at[0] as f32 * 1000., 0., lot.at[1] as f32 * 1000.],
            axes: [[cos, -sin], [sin, cos]],
            half: lot.size.map(|span| span as f32 * 500.),
        }
    })
}

/// Give each bay a readable board inside its forward view, clear of the centreline.
pub(crate) fn welcome_boards(
    root: Replacement,
    pads: &[[f32; 3]],
    obstacles: &[BoardObstacle],
    forward: f32,
) -> Vec<Replacement> {
    let pads: Vec<_> = pads.iter().map(|&pad| port_local(root, pad)).collect();
    let mut laid: Vec<([f32; 3], [f32; 2])> = Vec::new();
    let mut boards = Vec::new();
    for &pad in &pads {
        let obstruction_count = |at: [f32; 3]| {
            obstacles
                .iter()
                .filter(|obstacle| segment_hits(obstacle, [pad[0], pad[2]], [at[0], at[2]]))
                .count()
        };
        if laid.iter().any(|&(at, [x, z])| {
            let (dx, dz) = (at[0] - pad[0], at[2] - pad[2]);
            let range = dx.hypot(dz);
            let angle = dx.abs().atan2(dz * forward).to_degrees();
            (BOARD_STAND..=BOARD_REACH).contains(&range)
                && (15.0..=29.0).contains(&angle)
                && x * dx + z * dz > 0.9 * range
                && obstruction_count(at) == 0
        }) {
            continue;
        }

        // Search both sides of the cockpit and prefer a clear stand outside
        // every pad's clearance area. Keep the best available stand at crowded ports.
        let Some((at, [x, z])) = BOARD_ANGLES
            .into_iter()
            .flat_map(|angle| {
                let (x, z) = angle.to_radians().sin_cos();
                let z = z * forward;
                (0..=10).map(move |step| {
                    let range = BOARD_STAND + (BOARD_REACH - BOARD_STAND) * step as f32 / 10.0;
                    ([pad[0] + x * range, pad[1], pad[2] + z * range], [x, z])
                })
            })
            .filter(|&(at, _)| {
                let [x, _, z] = at;
                obstacles.iter().all(|obstacle| {
                    let clearance = BoardObstacle {
                        half: obstacle.half.map(|side| side + 20_000.),
                        ..*obstacle
                    };
                    !segment_hits(&clearance, [x, z], [x, z])
                })
            })
            .min_by_key(|&(at, _)| {
                let near_pad = pads
                    .iter()
                    .any(|other| (at[0] - other[0]).hypot(at[2] - other[2]) < BOARD_STAND - 1.0);
                (near_pad, obstruction_count(at))
            })
        else {
            continue;
        };
        laid.push((at, [x, z]));
        let rows = [[-z, 0.0, x], [0.0, 1.0, 0.0], [-x, 0.0, -z]];
        boards.push(part(
            root,
            WELCOME_BOARD,
            at,
            rows.map(|row| row.map(|v| v * BOARD_SCALE)),
        ));
    }
    boards
}

pub(crate) fn surface_parts(
    root: Replacement,
    viewer: &crate::model_viewer::ModelViewer,
    seed: u32,
    enclosed: bool,
    town: bool,
    eiffel: bool,
    authored_skyline: bool,
) -> (Vec<Replacement>, Vec<Part>) {
    let mut pieces = surface_town_pieces(viewer, root.model, seed, town, authored_skyline);
    place_eiffel_tower(&mut pieces, eiffel);
    if eiffel {
        fit_piece(viewer, pieces.last_mut().expect("Eiffel Tower was placed"));
    }
    let mut ground = Vec::new();
    if town {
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
        // The legacy pad marker still informs the layout, but its Modern
        // stand-in looks like a tree and cones. Pads draw their own lamps.
        .filter(|piece| piece.model != crate::modern_town::PAD_LAMP)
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

/// Old Blackelk's authored buildings define the skyline from the landing bays.
pub(crate) fn keeps_authored_skyline(port_name: &str) -> bool {
    port_name == "Old Blackelk"
}

pub(crate) fn hope_skyline_parts(
    root: Replacement,
    viewer: &crate::model_viewer::ModelViewer,
    seed: u32,
) -> impl Iterator<Item = Replacement> {
    town_pieces(viewer, root.model, seed)
        .into_iter()
        .filter(|piece| matches!(piece.model, 304 | 396 | 401))
        .map(move |piece| part(root, piece.model, piece.at, piece.rows))
}

fn surface_town_pieces(
    viewer: &crate::model_viewer::ModelViewer,
    model: u32,
    seed: u32,
    town: bool,
    authored_skyline: bool,
) -> Vec<crate::modern_town::Piece> {
    let mut pieces = town_pieces(viewer, model, seed);
    if town && !authored_skyline {
        crate::modern_town::tidy(&mut pieces);
    }
    if !authored_skyline {
        fit_pieces(viewer, &mut pieces);
    }
    pieces
}

/// The models the original layout of port `model` uses, each once, sorted by
/// role: every FFED3D building the port could show stays available to the plan.
fn port_art(
    viewer: &crate::model_viewer::ModelViewer,
    model: u32,
    seed: u32,
) -> BTreeMap<Role, Vec<u32>> {
    let mut pieces = town_pieces(viewer, model, seed);
    crate::modern_town::tidy(&mut pieces);
    let mut art: BTreeMap<Role, Vec<u32>> = BTreeMap::new();
    let mut seen = BTreeSet::new();
    for piece in pieces {
        // The Eiffel Tower is placed deliberately (at Paris), never as generic
        // art: the original layouts put one at New York and Olympus Village.
        if !seen.insert(piece.model)
            || piece.model == EIFFEL_TOWER
            || piece.model == GLASS_DOME
            || matches!(piece.model, 29 | 83)
            || (model == 86 && piece.model == crate::modern_town::HALL)
            || crate::modern_town::keeps_native_size(piece.model)
        {
            continue;
        }
        let Some([low, high]) = viewer.find(piece.model).and_then(|held| held.bounds()) else {
            continue;
        };
        let size = [high[0] - low[0], high[1] - low[1], high[2] - low[2]];
        art.entry(role_of(piece.model, size))
            .or_default()
            .push(piece.model);
    }
    if model == 86 {
        art.insert(Role::Hall, vec![393]);
    }
    art
}

/// Which role a building model is like, from its own size.
fn role_of(model: u32, size: [f32; 3]) -> Role {
    if model == crate::modern_town::HALL {
        return Role::Hall;
    }
    if model == GLASS_DOME {
        return Role::Dome;
    }
    if model == 235 {
        return Role::Board;
    }
    let footprint = size[0].max(size[2]);
    let height = size[1];
    if footprint < 6.0 && height < 6.0 {
        return Role::Lamp;
    }
    if height > footprint * 1.2 {
        return if footprint < 20.0 {
            Role::Comms
        } else {
            Role::Tower
        };
    }
    if footprint > 400.0 {
        return Role::Hall;
    }
    if footprint > 100.0 {
        return Role::Warehouse;
    }
    if footprint > 35.0 {
        return Role::Shed;
    }
    if height > 8.0 {
        Role::Tank
    } else {
        Role::Shed
    }
}

/// The models to draw a role with: the layout's own of that kind, plus the
/// furniture the layout marks as special.
fn role_art(
    role: Role,
    art: &BTreeMap<Role, Vec<u32>>,
    viewer: &crate::model_viewer::ModelViewer,
) -> Vec<u32> {
    let mut pool = art.get(&role).cloned().unwrap_or_default();
    match role {
        Role::Solar => pool.extend([458, 460]),
        Role::Hangar => {
            pool.extend([392, 393]);
            for alternative in [Role::Warehouse, Role::Shed] {
                pool.extend(art.get(&alternative).into_iter().flatten());
            }
        }
        Role::Dome => pool.push(GLASS_DOME),
        _ => {}
    }
    pool.retain(|&model| viewer.find(model).is_some());
    pool.sort_unstable();
    pool.dedup();
    pool
}

/// The ground a planned building stands on, metres beyond its walls.
const PLANNED_YARD: f64 = 8.0;
pub(crate) const GENERATED_APRON_HEIGHT_MM: f32 = 350.0;
/// The ground the terrain grading leaves under a port, in port millimetres
/// along its up axis (`modern_terrain::grading` levels it to -0.5 m).
pub(crate) const PORT_GROUND_LEVEL_MM: f32 = -500.0;

/// Stage a planned port with the art this viewer has: each lot with a model
/// fitted into its envelope, and the yard under it. Models of a role are taken
/// in turn, so no FFED3D building of the port is left out while its role has
/// lots.
pub(crate) fn planned_parts(
    root: Replacement,
    viewer: &crate::model_viewer::ModelViewer,
    seed: u32,
    plan: &ffe_core::port_plan::Plan,
    eiffel: bool,
    retained_roles: &[Role],
) -> (
    Vec<Replacement>,
    Vec<Part>,
    Vec<ffe_core::port_plan::Lot>,
    usize,
) {
    let mut parts = Vec::new();
    let mut ground = Vec::new();
    let mut buildings = Vec::new();
    let art = port_art(viewer, root.model, seed);
    // Keep the original biodomes' positions and dimensions. Ports without
    // authored domes use the planned dome lots.
    let domes: Vec<crate::modern_town::Piece> = town_pieces(viewer, root.model, seed)
        .into_iter()
        .filter(|piece| piece.model == GLASS_DOME)
        .collect();
    let mut used: BTreeMap<Role, usize> = BTreeMap::new();
    for lot in &plan.lots {
        if retained_roles.contains(&lot.role) {
            if lot.role == Role::Hall {
                ground.push(lot_yard(lot));
            }
            continue;
        }
        if lot.role == Role::Freight {
            ground.push(Part {
                shape: SettlementShape::Flat,
                material: Material::Concrete,
                at: lot.at,
                size: [lot.size[0], 0.2, lot.size[1]],
                yaw: lot.yaw,
            });
            continue;
        }
        if lot.role == Role::Dome && !domes.is_empty() {
            continue;
        }
        let available = role_art(lot.role, &art, viewer);
        if available.is_empty() {
            if matches!(
                lot.role,
                Role::Hall | Role::Tower | Role::Hangar | Role::Warehouse | Role::Wing
            ) {
                buildings.push(*lot);
                if lot.role != Role::Tower {
                    ground.push(lot_yard(lot));
                }
            }
            continue;
        }
        let turn = used.entry(lot.role).or_default();
        let model = available[*turn % available.len()];
        *turn += 1;
        let Some([low, high]) = viewer.find(model).and_then(|held| held.bounds()) else {
            continue;
        };
        // The lot is in metres; the port draws in millimetres.
        let envelope = [
            lot.size[0] as f32 * 1000.0,
            lot.height as f32 * 1000.0,
            lot.size[1] as f32 * 1000.0,
        ];
        let scale = envelope_scale([low, high], IDENTITY, envelope);
        if lot.role == Role::Hall
            && ((high[0] - low[0]) * scale < envelope[0] * 0.60
                || (high[1] - low[1]) * scale < envelope[1] * 0.45)
        {
            buildings.push(*lot);
            ground.push(lot_yard(lot));
            continue;
        }
        let (sin, cos) = lot.yaw.sin_cos();
        let (sin, cos) = (sin as f32, cos as f32);
        let rows = [
            [cos * scale, 0.0, -sin * scale],
            [0.0, scale, 0.0],
            [sin * scale, 0.0, cos * scale],
        ];
        // Place the measured base on the finished apron and centre it in its lot.
        let base = [(low[0] + high[0]) * 0.5, low[1], (low[2] + high[2]) * 0.5];
        let seat = [
            lot.at[0] as f32 * 1000.0,
            GENERATED_APRON_HEIGHT_MM,
            lot.at[1] as f32 * 1000.0,
        ];
        let origin = std::array::from_fn(|k| {
            seat[k] - (0..3).map(|axis| base[axis] * rows[axis][k]).sum::<f32>()
        });
        parts.push(part(root, model, origin, rows));
        if matches!(
            lot.role,
            Role::Hall | Role::Hangar | Role::Warehouse | Role::Wing
        ) && [0, 2]
            .into_iter()
            .all(|axis| (high[axis] - low[axis]) * scale >= 14_000.)
        {
            ground.push(lot_yard(lot));
        }
    }
    let generated = parts.len();
    for dome in domes {
        parts.push(part(root, dome.model, dome.at, dome.rows));
    }
    if eiffel {
        if let Some([low, high]) = viewer.find(EIFFEL_TOWER).and_then(|held| held.bounds()) {
            let scale = envelope_scale([low, high], IDENTITY, EIFFEL_LIMIT);
            parts.push(part(
                root,
                EIFFEL_TOWER,
                EIFFEL_AT_PARIS,
                IDENTITY.map(|row| row.map(|v| v * scale)),
            ));
        }
    }
    (parts, ground, buildings, generated)
}

/// Asset packs share the same retained mesh and lot fitting path.
#[derive(Clone, Copy)]
pub(crate) enum PortModel {
    Terminal,
    Prop(&'static str),
    AdvancedTower,
    Eiffel,
    Westminster,
    IvanBellTower,
}

pub(crate) fn earth_landmark(
    system: &str,
    port: &str,
) -> Option<(PortModel, ffe_core::port_plan::Lot)> {
    if system != "Sol" {
        return None;
    }
    let (model, size, height) = match port {
        "Paris" => (PortModel::Eiffel, [130., 130.], 330.),
        "London" => (PortModel::Westminster, [320., 190.], 96.),
        "New Moscow" => (PortModel::IvanBellTower, [23., 23.], 81.),
        _ => return None,
    };
    Some((
        model,
        ffe_core::port_plan::Lot {
            role: Role::Tower,
            at: [-350., -1250.],
            yaw: 0.,
            size,
            height,
        },
    ))
}

pub(crate) fn landmark_hold(lot: ffe_core::port_plan::Lot) -> [[f64; 2]; 2] {
    [-1., 1.]
        .map(|side| std::array::from_fn(|axis| lot.at[axis] + side * (lot.size[axis] * 0.5 + 35.)))
}

pub(crate) fn retained_mesh(bytes: &[u8]) -> Option<Arc<ffe_render::StaticMesh>> {
    use ffe_render::{MeshVertex, StaticMesh};
    let model = ffe_convert::xfile::read(bytes).ok()?;
    let mut bounds = [[f32::INFINITY; 3], [f32::NEG_INFINITY; 3]];
    let mut vertices = Vec::with_capacity(model.triangles.len() * 3);
    for face in &model.triangles {
        let colour = model
            .materials
            .get(face.material?)
            .map(|material| material.colour)?;
        for (index, (position, normal)) in face.positions.into_iter().zip(face.normals?).enumerate()
        {
            for (axis, value) in position.into_iter().enumerate() {
                bounds[0][axis] = bounds[0][axis].min(value);
                bounds[1][axis] = bounds[1][axis].max(value);
            }
            vertices.push(MeshVertex {
                position,
                normal,
                colour,
                uv: face
                    .uvs
                    .map_or_else(|| crate::modern_props::Paint::White.uv(), |uvs| uvs[index]),
                landscape: ffe_render::CITY_PROP,
                canopy: 0.0,
                terrain_y: 0.0,
                relief: [0.0; 3],
            });
        }
    }
    (!vertices.is_empty()).then(|| Arc::new(StaticMesh { vertices, bounds }))
}

/// The same station consistently gets the same family of terminal.
pub(crate) fn terminal_model(site: crate::screen::PortSite, seed: u32) -> PortModel {
    use ffe_core::{planet::Tier, settlement::Climate};
    let name = match (site.climate, site.tier, site.allegiance) {
        (Climate::Airless | Climate::Frozen, Tier::Frontier, _) => "hangar",
        (Climate::Airless | Climate::Frozen, _, _) => "industrial",
        (_, Tier::Frontier, _) => "hangar",
        (_, _, _) if site.character.industry > 0.62 => "factory",
        (_, Tier::Advanced, 1) => "office",
        (_, Tier::Advanced, 2) => "relay",
        (_, Tier::Advanced, _) if seed & 1 != 0 => "relay",
        (_, Tier::Advanced, _) => "hq",
        (Climate::Hot, _, _) => "industrial",
        (_, _, _) if seed & 1 == 0 => "relay",
        _ => "hq",
    };
    PortModel::Prop(name)
}

pub(crate) fn retained_port_model(
    root: Replacement,
    lot: &ffe_core::port_plan::Lot,
    model: PortModel,
) -> Option<ffe_render::MeshInstance> {
    use std::sync::OnceLock;
    let (map, mesh) = if let PortModel::Prop(name) = model {
        crate::modern_props::shared_model_mesh(name)?
    } else {
        let map = match model {
            PortModel::Terminal => crate::modern_props::TERMINAL_SLOT,
            PortModel::AdvancedTower => crate::modern_props::PROP_SLOT,
            _ => crate::modern_props::LANDMARK_SLOT,
        };
        type Loaded = OnceLock<Option<Arc<ffe_render::StaticMesh>>>;
        static TERMINAL: Loaded = OnceLock::new();
        static TOWER: Loaded = OnceLock::new();
        static EIFFEL: Loaded = OnceLock::new();
        static WESTMINSTER: Loaded = OnceLock::new();
        static IVAN: Loaded = OnceLock::new();
        // The port models are read from `assets/Ports/<folder>/model.x` with the other
        // bought art (`modern_props::install`); without the art, none stands.
        let (cache, path): (_, &str) = match model {
            PortModel::Terminal => (&TERMINAL, "terminal/model.x"),
            PortModel::AdvancedTower => (&TOWER, "building-107/model.x"),
            PortModel::Eiffel => (&EIFFEL, "eiffel/model.x"),
            PortModel::Westminster => (&WESTMINSTER, "westminster/model.x"),
            PortModel::IvanBellTower => (&IVAN, "ivan-bell-tower/model.x"),
            PortModel::Prop(_) => unreachable!("baked props use the city atlas"),
        };
        (
            map,
            cache
                .get_or_init(|| retained_mesh(crate::modern_props::port_file(path)?))
                .as_ref()?
                .clone(),
        )
    };
    let [low, high] = mesh.bounds;
    let centre = [(low[0] + high[0]) * 0.5, low[1], (low[2] + high[2]) * 0.5];
    let envelope = [lot.size[0] as f32, lot.height as f32, lot.size[1] as f32];
    let scale = (0..3)
        .map(|axis| envelope[axis] / (high[axis] - low[axis]).max(0.01))
        .fold(f32::INFINITY, f32::min)
        * 1000.0;
    let (sin, cos) = (lot.yaw as f32).sin_cos();
    let rows = [
        [cos * scale, 0.0, -sin * scale],
        [0.0, scale, 0.0],
        [sin * scale, 0.0, cos * scale],
    ];
    let at = [
        lot.at[0] as f32 * 1000.0,
        GENERATED_APRON_HEIGHT_MM,
        lot.at[1] as f32 * 1000.0,
    ];
    let origin = std::array::from_fn(|axis| {
        at[axis] - (0..3).map(|k| centre[k] * rows[k][axis]).sum::<f32>()
    });
    let pose = part(root, root.model, origin, rows);
    Some(ffe_render::MeshInstance {
        mesh,
        rows: pose.rows,
        origin: pose.origin,
        map,
        landscaping: None,
        opacity: 1.0,
        shadow_only: false,
        woodland: None,
        geology: None,
        relief_weight: 0.0,
        windows: 0,
        indices: None,
    })
}

pub(crate) fn freight_vehicles(
    root: Replacement,
    yard: ffe_core::port_plan::Lot,
    seed: u32,
) -> impl Iterator<Item = MeshInstance> {
    let count = 1 + crate::modern_world::pcg(seed ^ 0x1656_67b1) as usize % 3;
    let (sin, cos) = yard.yaw.sin_cos();
    let z = yard.size[1] * 0.315;
    [-7.5, 0., 7.5]
        .into_iter()
        .take(count)
        .filter_map(move |x| {
            let vehicle = ffe_core::port_plan::Lot {
                at: [
                    yard.at[0] + x * cos + z * sin,
                    yard.at[1] - x * sin + z * cos,
                ],
                size: [4.8, 3.2],
                height: 2.2,
                ..yard
            };
            retained_port_model(root, &vehicle, PortModel::Prop("car"))
        })
}

pub(crate) fn lot_yard(lot: &ffe_core::port_plan::Lot) -> Part {
    Part {
        shape: SettlementShape::Flat,
        material: match lot.role {
            Role::Hangar | Role::Gate => Material::Tarmac,
            _ => Material::Concrete,
        },
        at: lot.at,
        size: [
            lot.size[0] + 2.0 * PLANNED_YARD,
            0.2,
            lot.size[1] + 2.0 * PLANNED_YARD,
        ],
        yaw: lot.yaw,
    }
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
            | 293..=300 | 302 | 304 | 365 | 366 | 368..=374 | 376..=381 | 389..=414 | 419..=427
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
        self.height_in(top, down, FOUNDATION_RANGE)
    }

    pub(crate) fn seat_landmark(&self, instance: &mut MeshInstance) {
        let [low, high] = instance.mesh.bounds;
        let bottom = [(low[0] + high[0]) * 0.5, low[1], (low[2] + high[2]) * 0.5];
        let point = instance.point(bottom);
        let up = instance.rows[1];
        let down = up.map(|v| -v / length(up).max(0.0001));
        if let Some(height) = self.height_in(point, down, [-250_000., 250_000.]) {
            for (axis, direction) in down.into_iter().enumerate() {
                instance.origin[axis] += direction * (height - 350.);
            }
        }
    }

    fn height_in(&self, top: [f32; 3], down: [f32; 3], bounds: [f64; 2]) -> Option<f32> {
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
                    let [a, b] = bounds.map(|t| origin[k] + direction[k] * t);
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
                            .filter(|&t| (bounds[0]..=bounds[1]).contains(&t))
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

/// The original's tile of many separate towers. FFED3D has no art for it, so
/// Modern draws the original's own shapes; they were modelled far too large,
/// so they are kept on the skyline at [`TOWER_SCALE`].
pub(crate) const TOWER_TILE: u32 = 272;
/// How much the towers tile is shrunk (owner request: keep the skyline, smaller).
const TOWER_SCALE: f32 = 0.25;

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

/// The parts of a port drawn in their own shape where there is no art for them: its
/// buildings, and at a port closed to the air everything standing, so the dock
/// itself is there, its door open for ships to pass.
pub(crate) fn surface_shapes(
    root: Replacement,
    parts: &[Replacement],
    viewer: &crate::model_viewer::ModelViewer,
    closed: bool,
) -> Vec<(usize, Shape)> {
    std::iter::once(&root)
        .chain(parts)
        .enumerate()
        .filter_map(|(owner, part)| {
            let model = part.model;
            let drawn_apart = matches!(
                model,
                ENTRANCE | ARM | POSTER | TOWER_HILL | ffe_core::lift::INTERIOR
            ) || model == crate::modern_town::PAVED
                || crate::modern_town::is_floor(model);
            if drawn_apart || !(closed || above_ground_structure(model)) {
                return None;
            }
            let faces = viewer.shape(model);
            (!faces.is_empty()).then_some((owner, faces))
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
    fn tower_hill(&mut self, faces: &[[[f32; 3]; 4]], enclosed: bool) -> bool {
        const SIDES: usize = 48;
        const COURSES: usize = 10;
        let vertices = || faces.iter().flatten().copied();
        let (low, high) = vertices().fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), p| {
            (lo.min(p[1]), hi.max(p[1]))
        });
        let outline = |height| {
            let mut ring: Vec<_> = vertices()
                .filter_map(|[x, y, z]| (y == height).then_some([x, z]))
                .collect();
            ring.sort_by(|[x, z], [u, v]| z.atan2(*x).total_cmp(&v.atan2(*u)));
            ring.dedup();
            ring
        };
        let (summit, foot) = (outline(high), outline(low));
        if summit.len() < 3 || foot.len() < 3 || high <= low {
            return false;
        }
        let height = high - low;
        let rays: [_; SIDES] = std::array::from_fn(|side| {
            let angle = (side as f32) * std::f32::consts::TAU / SIDES as f32;
            let (sin, cos) = angle.sin_cos();
            let ray = [cos, sin];
            let top = hill_radius(&summit, ray);
            let toe = hill_radius(&foot, ray);
            (angle, ray, top, toe)
        });
        if rays
            .iter()
            .any(|&(_, _, top, toe)| top <= 0.0 || toe <= 0.0)
        {
            return false;
        }
        let rings: [[_; SIDES]; COURSES + 1] = std::array::from_fn(|row| {
            let t = row as f32 / COURSES as f32;
            let shoulder = 4.0 * (t * (1.0 - t)).powi(2);
            rays.map(|(angle, [x, z], top, toe)| {
                let lobes = 0.032 * (3.0 * angle + 0.7).sin() + 0.031 * (7.0 * angle - 0.4).cos();
                let toe = toe.max(top + height * 1.4);
                let radius = top + (toe * (0.93 + lobes) - top) * t;
                let gullies =
                    (5.0 * angle + 3.0 * t).sin() * 0.25 + (11.0 * angle - 4.0 * t).cos() * 0.14;
                let rise = 1.0 - t * t * (3.0 - 2.0 * t) + gullies * shoulder;
                // Keep the original summit as the landing floor. Raise the
                // rim outside its edge so the approach and structures keep
                // their original elevation.
                let rim = if enclosed {
                    let band = (t / 0.4).clamp(0.0, 1.0);
                    let crest = 16.0 * (band * (1.0 - band)).powi(2);
                    crest * (0.21 + 0.035 * (6.0 * angle + 0.7).sin())
                } else {
                    0.0
                };
                [
                    x * radius,
                    low + height * (rise + rim - 0.008 * t),
                    z * radius,
                ]
            })
        });
        let subtract =
            |a: [f32; 3], b: [f32; 3]| -> [f32; 3] { std::array::from_fn(|k| a[k] - b[k]) };
        let normals: [[_; SIDES]; COURSES + 1] = std::array::from_fn(|row| {
            std::array::from_fn(|side| {
                if row == 0 {
                    return [0.0, 1.0, 0.0];
                }
                let a = subtract(
                    rings[row][(side + 1) % SIDES],
                    rings[row][(side + SIDES - 1) % SIDES],
                );
                let b = subtract(rings[(row + 1).min(COURSES)][side], rings[row - 1][side]);
                std::array::from_fn(|i| {
                    a[(i + 1) % 3] * b[(i + 2) % 3] - a[(i + 2) % 3] * b[(i + 1) % 3]
                })
            })
        });
        let size = self.pose.rows[1].iter().map(|v| v * v).sum::<f32>().sqrt() * 0.001;
        let mut face = |corners: [[f32; 3]; 3], slopes: [[f32; 3]; 3]| {
            self.faces.push(Triangle {
                positions: corners.map(|p| point(self.pose, p)),
                colours: [[0.40, 0.29, 0.23, 1.0]; 3],
                texture: Some(FaceTexture::regolith(corners.map(|p| p.map(|v| v * size)))),
                normals: Some(slopes.map(|slope| {
                    let view = turn(self.pose, slope);
                    let length = view.iter().map(|v| v * v).sum::<f32>().sqrt().max(1.0e-6);
                    view.map(|v| v / length)
                })),
                fire: None,
            });
        };
        for side in 0..SIDES {
            let next = (side + 1) % SIDES;
            face(
                [[0.0, high, 0.0], rings[0][next], rings[0][side]],
                [[0.0, 1.0, 0.0]; 3],
            );
            for row in 0..COURSES {
                let corners = [[row, side], [row, next], [row + 1, next], [row + 1, side]];
                for indices in [[0, 1, 2], [0, 2, 3]] {
                    let indices = indices.map(|k| corners[k]);
                    face(
                        indices.map(|[r, s]| rings[r][s]),
                        indices.map(|[r, s]| normals[r][s]),
                    );
                }
            }
        }
        true
    }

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
        let uv = if material.is_some_and(|map| {
            map.field[0] > 0.0
                && (map.map == u32::MAX
                    || FaceTexture::is_concrete(map.map)
                    || map.terrain_z[0] < 0.0)
        }) {
            corners.map(|[x, _, z]| [x * 0.001, z * 0.001])
        } else {
            [[0., 0.], [u, 0.], [u, v], [0., v]]
        };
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

    /// One stencil stroke, a run of points in digit cells placed by `at`: a bar
    /// between each pair, and a square at each point so a bend has no notch.
    fn stencil(
        &mut self,
        stroke: &[(f32, f32)],
        at: impl Fn([f32; 2]) -> [f32; 3],
        colour: [f32; 3],
        material: Option<FaceTexture>,
    ) {
        let half = STENCIL_HALF;
        for pair in stroke.windows(2) {
            let ((x0, z0), (x1, z1)) = (pair[0], pair[1]);
            let across = [x1 - x0, z1 - z0];
            let length = across[0].hypot(across[1]);
            if length < 1.0e-4 {
                continue;
            }
            let side = [-across[1] / length * half, across[0] / length * half];
            self.quad(
                [
                    at([x0 + side[0], z0 + side[1]]),
                    at([x1 + side[0], z1 + side[1]]),
                    at([x1 - side[0], z1 - side[1]]),
                    at([x0 - side[0], z0 - side[1]]),
                ],
                colour,
                material,
            );
        }
        for &(x, z) in stroke {
            self.quad(
                [
                    at([x - half, z - half]),
                    at([x + half, z - half]),
                    at([x + half, z + half]),
                    at([x - half, z + half]),
                ],
                colour,
                material,
            );
        }
    }

    fn port_stripe(
        &mut self,
        from: [f32; 3],
        to: [f32; 3],
        half_width: f32,
        color: [f32; 3],
        texture: Option<FaceTexture>,
    ) {
        let dx = to[0] - from[0];
        let dz = to[2] - from[2];
        let scale = half_width / dx.hypot(dz).max(1.0);
        let edge =
            |p: [f32; 3], sign: f32| [p[0] + sign * dz * scale, p[1], p[2] - sign * dx * scale];
        self.quad(
            [edge(from, 1.), edge(from, -1.), edge(to, -1.), edge(to, 1.)],
            color,
            texture,
        );
    }

    /// A painted line along `points` on the pad, dashed `on` metres every
    /// `period` (a period of 0 paints it solid).
    fn painted_line(
        &mut self,
        points: &[[f32; 3]],
        half: f32,
        on: f32,
        period: f32,
        colour: [f32; 3],
        material: Option<FaceTexture>,
    ) {
        let mut travelled = 0.0_f32;
        for pair in points.windows(2) {
            let [from, to] = [pair[0], pair[1]];
            let length = (to[0] - from[0]).hypot(to[2] - from[2]);
            if length < 1.0e-4 {
                continue;
            }
            let point = |along: f32| {
                let t = along / length;
                [
                    from[0] + (to[0] - from[0]) * t,
                    from[1] + (to[1] - from[1]) * t,
                    from[2] + (to[2] - from[2]) * t,
                ]
            };
            let mut along = 0.0;
            while along < length - 1.0e-4 {
                let phase = if period > 0.0 {
                    (travelled + along) % period
                } else {
                    0.0
                };
                if period > 0.0 && phase >= on {
                    along += period - phase;
                    continue;
                }
                let painted = if period > 0.0 { on - phase } else { length };
                let end = (along + painted).min(length);
                self.port_stripe(point(along), point(end), half, colour, material);
                along = end;
            }
            travelled += length;
        }
        // Fill the bends, so a corner is not notched.
        if points.len() > 2 {
            for &[x, y, z] in &points[1..points.len() - 1] {
                self.quad(
                    [
                        [x - half, y, z - half],
                        [x - half, y, z + half],
                        [x + half, y, z + half],
                        [x + half, y, z - half],
                    ],
                    colour,
                    material,
                );
            }
        }
    }

    /// Painted capital letters, four cells to a letter, placed by `at` (which
    /// takes cell coordinates, as [`Mesh::stencil`] does).
    fn painted_text(
        &mut self,
        text: &str,
        at: impl Fn([f32; 2]) -> [f32; 3],
        colour: [f32; 3],
        material: Option<FaceTexture>,
    ) {
        for (index, letter) in text.chars().enumerate() {
            let Some(slot) = letter
                .is_ascii_uppercase()
                .then(|| letter as usize - 'A' as usize)
            else {
                continue;
            };
            let offset = index as f32 * 4.0;
            for stroke in STENCIL_LETTERS[slot] {
                let placed = |[x, z]: [f32; 2]| at([x + offset, z]);
                self.stencil(stroke, placed, colour, material);
            }
        }
    }

    /// A painted arrow along `from`..`to` on the pad, its chevron head at the
    /// far end.
    fn painted_arrow(
        &mut self,
        from: [f32; 3],
        to: [f32; 3],
        half: f32,
        colour: [f32; 3],
        material: Option<FaceTexture>,
    ) {
        let along = [to[0] - from[0], to[2] - from[2]];
        let length = along[0].hypot(along[1]);
        if length < 1.0e-3 {
            return;
        }
        let direction = [along[0] / length, along[1] / length];
        let across = [-direction[1], direction[0]];
        let head = (length * 0.4).min(5.0 * half);
        let neck = [
            to[0] - direction[0] * head,
            to[1],
            to[2] - direction[1] * head,
        ];
        self.port_stripe(from, neck, half, colour, material);
        for side in [-1.0, 1.0] {
            let wing = [
                neck[0] + across[0] * side * 1.8 * half,
                neck[1],
                neck[2] + across[1] * side * 1.8 * half,
            ];
            self.port_stripe(wing, to, half, colour, material);
        }
    }

    /// A restricted zone marked by brackets at the corners of `half`.
    fn zone_corners(
        &mut self,
        centre: [f32; 3],
        half: [f32; 2],
        arm: f32,
        thickness: f32,
        colour: [f32; 3],
        material: Option<FaceTexture>,
    ) {
        for [sx, sz] in [[-1.0, -1.0], [1.0, -1.0], [-1.0, 1.0], [1.0, 1.0]] {
            let [x, y, z] = [
                centre[0] + sx * half[0],
                centre[1],
                centre[2] + sz * half[1],
            ];
            self.port_stripe([x, y, z], [x - sx * arm, y, z], thickness, colour, material);
            self.port_stripe([x, y, z], [x, y, z - sz * arm], thickness, colour, material);
        }
    }

    fn pad_beacon(&mut self, [x, _, z]: [f32; 3], depth: f32) {
        let dark = [0.17, 0.14, 0.11];
        self.block_surface(
            [x - 1050., 0., z - 1050.],
            [x + 1050., 380., z + 1050.],
            dark,
            Some(FaceTexture::lift_metal([[0.; 2]; 3]).with_pad_depth(depth)),
        );
        self.block_surface(
            [x - 610., 380., z - 610.],
            [x + 610., 820., z + 610.],
            [0.69, 0.28, 0.06],
            Some(FaceTexture::lift_metal([[0.; 2]; 3]).with_pad_depth(depth)),
        );
        for y in [390., 840.] {
            let half = if y < 500. { 980. } else { 710. };
            self.quad(
                [
                    [x - half, y, z - half],
                    [x - half, y, z + half],
                    [x + half, y, z + half],
                    [x + half, y, z - half],
                ],
                if y < 500. {
                    [0.88, 0.39, 0.045]
                } else {
                    [1.0, 0.67, 0.20]
                },
                Some(FaceTexture::lift_strip().with_pad_depth(depth + 600.)),
            );
        }
    }

    /// The pavement built straight in view: what the cache is checked against.
    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    fn port_pavement(
        &mut self,
        pavement: &PortPavement,
        pads: &[[f32; 3]],
        depth: f32,
        seed: u32,
        cargo: Option<(&Cargo, u32)>,
        lights: &mut Vec<ffe_render::LocalLight>,
        night: f32,
    ) {
        self.port_pavement_in(
            pavement,
            pads,
            depth,
            seed,
            cargo,
            lights,
            night,
            LampMode::Whole,
        );
    }

    /// The pavement. With [`LampMode::Sites`] the street lamps are not drawn:
    /// where they stand is noted for the caller to draw them.
    #[allow(clippy::too_many_arguments)]
    fn port_pavement_in(
        &mut self,
        pavement: &PortPavement,
        pads: &[[f32; 3]],
        depth: f32,
        seed: u32,
        cargo: Option<(&Cargo, u32)>,
        lights: &mut Vec<ffe_render::LocalLight>,
        night: f32,
        mut lamps: LampMode<'_>,
    ) {
        let root = self.pose;
        let lamp_corners = lamp_corners(seed);
        let local: Vec<_> = pads.iter().map(|&at| port_local(root, at)).collect();
        let grime = pavement.grime.clamp(0.0, 1.0);
        let climate_wear = match pavement.climate {
            ffe_core::settlement::Climate::Frozen => 0.6,
            ffe_core::settlement::Climate::Hot => 1.15,
            _ => 1.0,
        };
        let wear = ((0.08 + 0.62 * (1.0 - pavement.security) + 0.30 * grime) * climate_wear)
            .clamp(0.0, 1.0);
        let variation = crate::modern_world::pcg(seed ^ 0xc2b2_ae35) % 3;
        let with_wear = |mut texture: FaceTexture| {
            let code = variation * 256 + (wear * 255.0).round() as u32;
            texture.terrain_z = [-1.0 - code as f32; 3];
            texture
        };
        let concrete = [
            0.27 - grime * 0.10,
            0.26 - grime * 0.11,
            0.25 - grime * 0.12,
        ];
        let paint = [0.78 - grime * 0.22; 3];
        let amber = [0.80, 0.43, 0.11];
        let paving = Some(with_wear(
            FaceTexture::concrete(
                concrete_style(pavement.climate, pavement.tier, grime, false),
                [[0.; 2]; 3],
            )
            .with_pad_depth(depth),
        ));
        // The pads themselves are reinforced slabs, whatever the world around.
        let pad_paving = Some(with_wear(
            FaceTexture::concrete(
                concrete_style(pavement.climate, pavement.tier, grime, true),
                [[0.; 2]; 3],
            )
            .with_pad_depth(depth),
        ));
        let mut paint_material = FaceTexture::lift_strip().with_pad_depth(depth);
        paint_material.terrain_z = [-1.0; 3];
        let marking = Some(paint_material);
        let radius_for = |index| pad_radius(&local, index, pavement.hexagonal);
        // The surface the port's roads stand on: the graded ground, cut down
        // under the pads as their skirts are.
        let ground = |x: f32, z: f32| {
            let cut = local
                .iter()
                .map(|pad| pad_cut(f64::from((x - pad[0]).hypot(z - pad[2])) * 0.001) as f32)
                .fold(0., f32::max);
            PORT_GROUND_LEVEL_MM - cut * 1000.
        };
        // A road's bank is graded earth, paler at its crest than at its toe.
        let bank_top = [
            0.40 - grime * 0.14,
            0.37 - grime * 0.13,
            0.33 - grime * 0.12,
        ];
        let bank_foot = [
            0.26 - grime * 0.07,
            0.23 - grime * 0.06,
            0.19 - grime * 0.05,
        ];
        let bank_tint =
            |t: f32| std::array::from_fn(|k| bank_top[k] + (bank_foot[k] - bank_top[k]) * t);

        let metres = |at: [f32; 3]| [f64::from(at[0]) / 1000.0, f64::from(at[2]) / 1000.0];
        let positions: Vec<_> = local.iter().copied().map(metres).collect();
        const ROAD_HALF: f32 = 9_000.;
        // Terrain tiles interpolate across the shallow approach. Give the
        // continuous ribbon and its paint a common contact depth allowance.
        let road_paving = paving.map(|map| map.with_pad_depth(depth + 1200.));
        let road_marking = marking.map(|map| map.with_pad_depth(depth + 1200.));
        let terminal_clearance = lot_obstacles(pavement.terminal).next().map(|mut obstacle| {
            obstacle.half = obstacle.half.map(|half| half + ROAD_HALF);
            obstacle
        });
        let links = ffe_core::port_plan::service_links(&positions, pavement.hub.map(metres));
        let mut entrances = vec![Vec::new(); local.len()];
        let connections: Vec<_> = links
            .iter()
            .map(|&(parent, index)| {
                let from =
                    parent.map_or_else(|| pavement.hub.expect("terminal link"), |i| local[i]);
                let to = local[index];
                let mut entrance = |bay: usize, toward: [f32; 3]| {
                    let centre = local[bay];
                    let direction = [toward[0] - centre[0], toward[2] - centre[2]];
                    let ramp = pad_entrance(
                        radius_for(bay),
                        pavement.hexagonal,
                        direction,
                        &entrances[bay],
                    );
                    entrances[bay].push(ramp);
                    ramp
                };
                let start = parent.map(|i| entrance(i, to)).or_else(|| {
                    pavement.terminal.map(|lot| {
                        forecourt_entrance(&lot, [to[0] - from[0], to[2] - from[2]], ROAD_HALF)
                    })
                });
                let end = entrance(index, from);
                (from, to, start, end, parent.is_some())
            })
            .collect();
        for (from, pad, start, end, inter_pad) in connections {
            let delta = [pad[0] - from[0], pad[2] - from[2]];
            let link_length = delta[0].hypot(delta[1]);
            if link_length <= 1. {
                continue;
            }
            let heading = delta.map(|v| v / link_length);
            let projection =
                |ramp: PadEntrance| ramp.offset[0] * heading[0] + ramp.offset[1] * heading[1];
            let start_edge = start.map_or(0., projection);
            let end_edge = link_length + projection(end);
            if end_edge <= start_edge {
                continue;
            }
            let span = end_edge - start_edge;
            let reverse = heading.map(|v| -v);
            let start_reach = start.map_or(0., |ramp| ramp.bend_reach(heading));
            let end_reach = end.bend_reach(reverse);
            let reach_scale = (span / (start_reach + end_reach)).min(1.);
            let start_bend = start_reach * reach_scale;
            let end_bend = end_reach * reach_scale;
            let centre = |distance: f32| {
                let t = (distance - start_edge) / (end_edge - start_edge);
                let mut at = [
                    from[0] + heading[0] * distance,
                    from[1] + (pad[1] - from[1]) * t,
                    from[2] + heading[1] * distance,
                ];
                if let Some(ramp) = start {
                    ramp.bend(&mut at, from, heading, distance - start_edge, start_bend);
                }
                end.bend(&mut at, pad, reverse, end_edge - distance, end_bend);
                let cut = local
                    .iter()
                    .map(|pad| {
                        pad_cut(f64::from((at[0] - pad[0]).hypot(at[2] - pad[2])) * 0.001) as f32
                    })
                    .fold(0., f32::max);
                let to_deck = if start.is_some() {
                    (distance - start_edge).min(end_edge - distance)
                } else {
                    end_edge - distance
                };
                let fall = (to_deck / 22_000.).clamp(0., 1.);
                at[1] -= (cut * 170. + 200.) * fall * fall * (3. - 2. * fall);
                at
            };
            let road_point = |distance: f32, side: f32, paint_height: f32| {
                let [x, y, z] = centre(distance);
                let a = centre((distance - 40.).max(start_edge));
                let b = centre((distance + 40.).min(end_edge));
                let tangent = [b[2] - a[2], a[0] - b[0]];
                let norm = tangent[0].hypot(tangent[1]).max(0.01);
                let width = |ramp: PadEntrance, distance: f32, bend: f32| {
                    ramp.half_width
                        + (ROAD_HALF - ramp.half_width) * (distance / bend).clamp(0., 1.)
                };
                let half_width = start
                    .map_or(ROAD_HALF, |ramp| {
                        width(ramp, distance - start_edge, start_bend)
                    })
                    .min(width(end, end_edge - distance, end_bend));
                let offset = side * half_width / norm;
                [
                    x + tangent[0] * offset,
                    y + paint_height,
                    z + tangent[1] * offset,
                ]
            };
            let blocked = terminal_clearance
                .as_ref()
                .filter(|_| inter_pad)
                .and_then(|terminal| {
                    segment_overlap(terminal, [from[0], from[2]], [pad[0], pad[2]])
                });
            // The deck's edge and the direction away from it across the road.
            let edge_at = |distance: f32, side: f32| {
                let a = centre((distance - 40.).max(start_edge));
                let b = centre((distance + 40.).min(end_edge));
                let tangent = [b[2] - a[2], a[0] - b[0]];
                let norm = tangent[0].hypot(tangent[1]).max(0.01);
                (
                    road_point(distance, side, 0.),
                    [side * tangent[0] / norm, side * tangent[1] / norm],
                )
            };
            let spans = blocked.map_or([[0., 1.], [1., 1.]], |[near, far]| [[0., near], [far, 1.]]);
            for [first, last] in spans {
                let first = first.max(start_edge / link_length);
                let last = last.min(end_edge / link_length);
                if last <= first {
                    continue;
                }
                let count = (((last - first) * link_length / 9000.).ceil().max(1.)) as usize;
                for span in 0..count {
                    let distance =
                        |i: usize| (first + (last - first) * i as f32 / count as f32) * link_length;
                    let sample = |i, side: f32| road_point(distance(i), side, 0.);
                    self.quad(
                        [
                            sample(span, 1.),
                            sample(span, -1.),
                            sample(span + 1, -1.),
                            sample(span + 1, 1.),
                        ],
                        concrete.map(|v| v * 0.82),
                        road_paving,
                    );
                    // The roadway is raised: each edge is graded down to the
                    // ground, so it reads as a bank instead of a floating plane.
                    for side in [-1., 1.] {
                        let (near, near_side) = edge_at(distance(span), side);
                        let (far, far_side) = edge_at(distance(span + 1), side);
                        for band in BANK_PROFILE.windows(2) {
                            let [inner, outer] = [band[0], band[1]];
                            self.quad(
                                [
                                    bank_point(near, near_side, ground, inner),
                                    bank_point(far, far_side, ground, inner),
                                    bank_point(far, far_side, ground, outer),
                                    bank_point(near, near_side, ground, outer),
                                ],
                                bank_tint(outer),
                                paving,
                            );
                        }
                    }
                }
                let start = first * link_length;
                let end = last * link_length;
                let lamp_count = ((end - start) / 42_000.0).round().clamp(1.0, 24.0) as usize;
                for lamp in 0..lamp_count {
                    let at = start + (end - start) * (lamp as f32 + 0.5) / lamp_count as f32;
                    let side = if lamp % 2 == 0 { 1. } else { -1. };
                    // Stand each lamp on the bank, 1.8 m out from the deck.
                    let (edge, lateral) = edge_at(at, side);
                    let stand = (edge[1] - ground(edge[0], edge[2])).max(0.);
                    let run = (stand * BANK_RUN).clamp(BANK_MIN, BANK_MAX);
                    let [x, y, z] = bank_point(edge, lateral, ground, (1_800. / run).min(1.));
                    let [lx, lz] = lateral;
                    let site = LampSite {
                        base: [x, y, z],
                        lateral: [lx, lz],
                    };
                    match &mut lamps {
                        LampMode::Sites(sites) => sites.push(site),
                        LampMode::Whole => {
                            let position = point(root, site.light());
                            if night > 0.02 && self::length(position) <= 1_800_000. {
                                lights.push(site.local_light(root, night));
                            }
                        }
                    }
                    match &lamp_corners {
                        Some(corners) => {
                            if matches!(lamps, LampMode::Whole) {
                                lamp_triangles(root, corners, site, night, self.faces);
                            }
                        }
                        None => {
                            self.block(
                                [x - 125., y - 500., z - 125.],
                                [x + 125., y + 6500., z + 125.],
                                [0.16, 0.19, 0.21],
                            );
                            self.block_surface(
                                [x - 520., y + 6390., z - 350.],
                                [x + 520., y + 6700., z + 350.],
                                [
                                    0.54 + night * 0.65,
                                    0.50 + night * 0.50,
                                    0.39 + night * 0.28,
                                ],
                                Some(FaceTexture::lift_strip()),
                            );
                        }
                    }
                }
                let start = start + 300.;
                let end = end - 300.;
                if end <= start {
                    continue;
                }
                let stripe = |distance, side| road_point(distance, side, 85.);
                for offset in [-0.85, 0.85] {
                    for span in 0..count {
                        let at = |step| start + (end - start) * step as f32 / count as f32;
                        self.port_stripe(
                            stripe(at(span), offset),
                            stripe(at(span + 1), offset),
                            230.,
                            amber,
                            road_marking,
                        );
                    }
                }
                for dash in
                    (0..((end - start) / 9000.0).ceil() as usize).map(|i| start + i as f32 * 9000.)
                {
                    self.port_stripe(
                        stripe(dash, 0.),
                        stripe((dash + 3600.).min(end), 0.),
                        195.,
                        paint,
                        road_marking,
                    );
                }
            }
        }

        if let Some(hub) = pavement
            .hub
            .filter(|_| pavement.terminal.is_none() && !pads.is_empty())
        {
            let corner = |step: usize| {
                let angle = -(step as f32) * std::f32::consts::TAU / 12.0;
                let (sin, cos) = angle.sin_cos();
                [
                    hub[0] + cos * 16_000.,
                    hub[1] - 245.,
                    hub[2] + sin * 16_000.,
                ]
            };
            for step in (0..12).step_by(2) {
                self.quad(
                    [
                        [hub[0], hub[1] - 245., hub[2]],
                        corner(step),
                        corner(step + 1),
                        corner(step + 2),
                    ],
                    concrete,
                    paving,
                );
            }
        }

        for (index, (&origin, &bay)) in pads.iter().zip(&pavement.bays).enumerate() {
            self.pose = Replacement { origin, ..root };
            let radius = radius_for(index);
            let sides = if pavement.hexagonal { 6 } else { 4 };
            let vertex = |side, inset, y| pad_vertex(radius, pavement.hexagonal, side, inset, y);
            let [sin, negative_cos] = entrances[index]
                .first()
                .map_or([0., -1.], |ramp| ramp.outward);
            let cos = -negative_cos;
            let decal = |[x, y, z]: [f32; 3]| [x * cos - z * sin, y, x * sin + z * cos];
            // Split the face fan into pairs of triangles.
            for side in (0..sides).step_by(2) {
                self.quad(
                    [
                        [0.; 3],
                        vertex(side, 0., 0.),
                        vertex(side + 1, 0., 0.),
                        vertex(side + 2, 0., 0.),
                    ],
                    concrete,
                    pad_paving,
                );
            }
            for side in 0..sides {
                let next = side + 1;
                let deck = vertex(side, 0., 0.);
                let deck_next = vertex(next, 0., 0.);
                let bevel = vertex(side, -2100., -2500.);
                let bevel_next = vertex(next, -2100., -2500.);
                self.quad(
                    [deck, bevel, bevel_next, deck_next],
                    [0.31, 0.29, 0.24],
                    pad_paving,
                );
                self.quad(
                    [
                        bevel,
                        vertex(side, -3600., -4300.),
                        vertex(next, -3600., -4300.),
                        bevel_next,
                    ],
                    [0.17, 0.16, 0.14],
                    pad_paving,
                );
                let panel = |t: f32, from: [f32; 3], to: [f32; 3]| {
                    std::array::from_fn(|k| from[k] + (to[k] - from[k]) * t)
                };
                for t in [0.18, 0.82] {
                    let corner = |at: f32, depth: f32| {
                        let upper = panel(at, deck, deck_next);
                        let lower = panel(at, bevel, bevel_next);
                        let mut p = panel(depth, upper, lower);
                        p[1] += 28.;
                        p
                    };
                    self.quad(
                        [
                            corner(t - 0.045, 0.14),
                            corner(t - 0.065, 0.88),
                            corner(t + 0.065, 0.88),
                            corner(t + 0.045, 0.14),
                        ],
                        [0.49, 0.45, 0.36],
                        Some(FaceTexture::lift_metal([[0.; 2]; 3])),
                    );
                }
                let span = (deck[0] - deck_next[0]).hypot(deck[2] - deck_next[2]);
                let gap = entrances[index]
                    .iter()
                    .find(|ramp| ramp.side == side)
                    .map_or(0., |ramp| (ramp.half_width + 850.) / span);
                let [start, end] = [0.5 - gap, 0.5 + gap];
                let rail = |inset, t| {
                    let a = vertex(side, inset, 85.);
                    let b = vertex(next, inset, 85.);
                    std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t)
                };
                for (from, to) in [(0., start), (end, 1.)] {
                    if from == to {
                        continue;
                    }
                    self.quad(
                        [
                            rail(1050., from),
                            rail(1050., to),
                            rail(2350., to),
                            rail(2350., from),
                        ],
                        [0.62, 0.56, 0.43],
                        pad_paving,
                    );
                    self.port_stripe(rail(3050., from), rail(3050., to), 150., amber, marking);
                }
                let a = vertex(side, 5100., 120.);
                let b = vertex(side + 1, 5100., 120.);
                let x = (a[0] + b[0]) * 0.5;
                let z = (a[2] + b[2]) * 0.5;
                self.quad(
                    [
                        [x - 650., 120., z - 650.],
                        [x - 650., 120., z + 650.],
                        [x + 650., 120., z + 650.],
                        [x + 650., 120., z - 650.],
                    ],
                    [0.32, 0.77, 1.0],
                    Some(FaceTexture {
                        map: FaceTexture::PAD_GUIDANCE,
                        palette: (side % 2) as u32,
                        ..FaceTexture::lift_strip().with_pad_depth(depth)
                    }),
                );
            }
            for beacon in pad_beacons(radius, pavement.hexagonal) {
                self.pad_beacon(beacon, depth);
            }
            let ring = |step: f32, ratio| {
                let angle = step * std::f32::consts::TAU / 48.;
                let (sin, cos) = angle.sin_cos();
                [cos * radius * ratio, 105., sin * radius * ratio]
            };
            for step in 0..48 {
                let [x, _, z] = ring(step as f32 + 0.5, 1.0);
                if x * sin - z * cos > radius * 0.96 {
                    continue;
                }
                if step % 8 < 5 {
                    self.port_stripe(
                        ring(step as f32, 0.55),
                        ring(step as f32 + 1.02, 0.55),
                        265.,
                        amber,
                        marking,
                    );
                }
                if matches!(step, 0..=3 | 12..=15 | 24..=27 | 36..=39) {
                    self.port_stripe(
                        ring(step as f32, 0.61),
                        ring(step as f32 + 1.02, 0.61),
                        190.,
                        amber,
                        marking,
                    );
                }
            }
            for row in 0..3 {
                let z = -radius * (0.60 + 0.065 * row as f32);
                let wing = radius * 0.115;
                let slope = 0.45_f32;
                let normal = 420. / 1.0_f32.hypot(slope);
                let offset = slope * normal;
                let tip = z + wing * slope;
                let miter = 420. * 1.0_f32.hypot(slope);
                let inner = [0., 105., tip - miter];
                let outer = [0., 105., tip + miter];
                self.quad(
                    [
                        [-wing + offset, 105., z - normal],
                        [-wing - offset, 105., z + normal],
                        outer,
                        inner,
                    ]
                    .map(decal),
                    paint,
                    marking,
                );
                self.quad(
                    [
                        inner,
                        outer,
                        [wing + offset, 105., z + normal],
                        [wing - offset, 105., z - normal],
                    ]
                    .map(decal),
                    paint,
                    marking,
                );
            }
            // Paint the number beyond the parked ship so it stays legible when occupied.
            let cell = (radius * 0.072).min(3900.0);
            let mut paint_decal = |slot: usize, x: f32, y, centre_z| {
                let z = x * 128.0 / 204.0;
                let u = (slot % 10 * 204) as f32;
                let v = (slot / 10 * 128) as f32;
                let uv = [[u, v + 128.], [u, v], [u + 204., v], [u + 204., v + 128.]]
                    .map(|uv| uv.map(|pixel| pixel / 2048.0));
                let first = self.faces.len();
                self.quad(
                    [[-x, y, -z], [-x, y, z], [x, y, z], [x, y, -z]]
                        .map(|[x, y, z]| decal([x, y, z + centre_z])),
                    paint,
                    Some(FaceTexture {
                        map: FaceTexture::PAD_NUMBER,
                        ..FaceTexture::lift_strip().with_pad_depth(depth)
                    }),
                );
                for (face, corners) in self.faces[first..].iter_mut().zip([[0, 1, 2], [0, 2, 3]]) {
                    face.texture.as_mut().unwrap().uvs = corners.map(|i| uv[i]);
                }
            };
            paint_decal(bay % 100, 4.5 * cell, 100., 0.);
            paint_decal(100, 3.25 * cell, 96., -3.8 * cell);
            // A taxi guide from the number towards the ramp: dashed, ending
            // in an arrow that points the way out.
            if let Some(ramp) = entrances[index].first() {
                let [dx, dz] = ramp.outward;
                let at = |distance: f32, lift: f32| decal([dx * distance, lift, dz * distance]);
                let near = radius * 0.24;
                let far = (radius * 0.52).min(16_000.);
                self.painted_line(
                    &[at(near, 96.), at(far, 96.)],
                    80.,
                    900.,
                    1500.,
                    paint,
                    marking,
                );
                self.painted_arrow(
                    at(far + 500., 98.),
                    at(far + 2800., 98.),
                    150.,
                    paint,
                    marking,
                );
            }
        }
        self.pose = root;
        if let Some(lot) = pavement.terminal {
            let yard = lot_yard(&lot);
            let [x, _, z] = yard.size.map(|metres| metres * 500.0);
            let (sin, cos) = yard.yaw.sin_cos();
            let corners = [[-x, -z], [-x, z], [x, z], [x, -z]].map(|[x, z]| {
                [
                    (yard.at[0] * 1000.0 + x * cos - z * sin) as f32,
                    GENERATED_APRON_HEIGHT_MM,
                    (yard.at[1] * 1000.0 + x * sin + z * cos) as f32,
                ]
            });
            // The apron already meets the building floor. A millimetre selects the
            // same material path as the pads without lifting it over the building.
            self.quad(corners, concrete, paving.map(|map| map.with_pad_depth(1.0)));
            self.terminal_supplies(lot, cargo);
        }
        if let Some(lot) = pavement.freight {
            self.freight_yard(lot, cargo);
        }
        if let Some(radius) = pavement.crater {
            self.crater_rim(radius as f32 * 1000.0);
            if pads.is_empty() {
                let level = GENERATED_APRON_HEIGHT_MM - 10.0;
                self.quad(
                    [
                        [-86_000.0, level, -214_000.0],
                        [-86_000.0, level, -116_000.0],
                        [86_000.0, level, -116_000.0],
                        [86_000.0, level, -214_000.0],
                    ],
                    concrete,
                    paving,
                );
                self.port_stripe(
                    [-76_000.0, level + 60.0, -125_000.0],
                    [76_000.0, level + 60.0, -125_000.0],
                    380.0,
                    amber,
                    marking,
                );
            }
        }
        for &lot in &pavement.buildings {
            let [x, depth] = lot.size.map(|v| v as f32 * 500.0);
            let h = lot.height as f32 * 1000.0;
            let (sin, cos) = (lot.yaw as f32).sin_cos();
            let at = [
                lot.at[0] as f32 * 1000.0,
                GENERATED_APRON_HEIGHT_MM,
                lot.at[1] as f32 * 1000.0,
            ];
            self.pose = part(
                root,
                root.model,
                at,
                [[cos, 0., -sin], [0., 1., 0.], [sin, 0., cos]],
            );
            self.port_building(x, depth, h, lot.role);
        }
        self.pose = root;
    }

    fn port_building(&mut self, x: f32, z: f32, h: f32, role: Role) {
        let wall = [0.35, 0.38, 0.40];
        let steel = [0.20, 0.23, 0.25];
        let glazing = [0.71, 0.43, 0.16];
        if role == Role::Tower {
            self.block(
                [-x * 0.42, 0., -z * 0.42],
                [x * 0.42, h * 0.8, z * 0.42],
                wall,
            );
            self.block([-x, h * 0.73, -z], [x, h * 0.94, z], glazing);
            self.block([-x, h * 0.94, -z], [x, h, z], steel);
            return;
        }
        self.block_surface(
            [-x, 0., -z],
            [x, h * 0.8, z],
            wall,
            Some(FaceTexture::lift_metal([[0.; 2]; 3])),
        );
        self.block([-x, h * 0.8, -z], [x, h * 0.87, z], steel);
        self.block(
            [-x * 0.68, h * 0.87, -z * 0.64],
            [x * 0.68, h, z * 0.64],
            wall,
        );
        let bays = if x > 30_000. { 5 } else { 3 };
        let span = 2.0 * x / bays as f32;
        let hall = role == Role::Hall;
        let ledge = (z * 0.065).min(1900.0);
        if hall {
            self.block([-x, h * 0.67, z - 100.], [x, h * 0.70, z + ledge], steel);
        }
        for i in 0..bays {
            let mid = -x + (i as f32 + 0.5) * span;
            self.block(
                [mid - span * 0.4, h * 0.08, z - 90.],
                [mid + span * 0.4, h * 0.64, z + 90.],
                steel,
            );
            if hall {
                let [left, right] = [mid - span * 0.36, mid + span * 0.36];
                let front = z + 105.0;
                for floor in [0.33, 0.57] {
                    self.quad(
                        [
                            [left, h * (floor - 0.055), front],
                            [right, h * (floor - 0.055), front],
                            [right, h * floor, front],
                            [left, h * floor, front],
                        ],
                        glazing,
                        Some(FaceTexture::lift_strip()),
                    );
                }
            }
        }
    }

    fn crater_rim(&mut self, floor: f32) {
        const SIDES: usize = 72;
        let height = floor * 0.16;
        let ring = |side: usize, radius: f32, rise: f32| {
            let angle = side as f32 * std::f32::consts::TAU / SIDES as f32;
            let (sin, cos) = angle.sin_cos();
            let uneven = 0.045 * (angle * 7.0).sin() + 0.035 * (angle * 13.0).cos();
            let distance = floor * (radius + uneven);
            [
                cos * distance,
                height * (rise + uneven * 2.0),
                sin * distance,
            ]
        };
        let profiles = [
            (1.10, -0.17),
            (1.22, 0.35),
            (1.38, 1.0),
            (1.53, 0.66),
            (1.83, -0.22),
        ];
        for side in 0..SIDES {
            let next = (side + 1) % SIDES;
            for pair in profiles.windows(2) {
                let [(r0, y0), (r1, y1)] = [pair[0], pair[1]];
                let corners = [
                    ring(side, r0, y0),
                    ring(next, r0, y0),
                    ring(next, r1, y1),
                    ring(side, r1, y1),
                ];
                self.quad(
                    corners,
                    [0.24, 0.25, 0.27],
                    Some(FaceTexture::regolith(
                        [corners[0], corners[1], corners[2]].map(|p| p.map(|v| v * 0.001)),
                    )),
                );
            }
        }
    }

    fn terminal_supplies(&mut self, lot: ffe_core::port_plan::Lot, cargo: Option<(&Cargo, u32)>) {
        let root = self.pose;
        let (sin, cos) = (lot.yaw as f32).sin_cos();
        self.pose = part(
            root,
            root.model,
            [
                lot.at[0] as f32 * 1000.,
                GENERATED_APRON_HEIGHT_MM,
                lot.at[1] as f32 * 1000.,
            ],
            [[cos, 0., -sin], [0., 1., 0.], [sin, 0., cos]],
        );
        // A narrow loading strip on the flank leaves both terminal approaches open.
        let x = lot.size[0] as f32 * 500. + 2200.;
        for (name, z, y) in [
            ("container-white", -7400., 0.),
            ("crate-steel", -7400., 2500.),
            ("crate-steel", 220., 0.),
        ] {
            let origin = [x, y, z];
            let size = [2400., 2500., 5950.];
            if let Some((model, map)) = cargo.and_then(|(kit, first)| {
                kit.get(name)
                    .map(|model| (model, first + model.first_map() as u32))
            }) {
                let span = model.size();
                for face in &model.faces {
                    self.faces.push(Triangle {
                        positions: face.map(|corner| {
                            point(
                                self.pose,
                                std::array::from_fn(|k| {
                                    origin[k]
                                        + (corner.at[k] - model.low[k]) / span[k].max(1e-6)
                                            * size[k]
                                }),
                            )
                        }),
                        colours: [[1.; 4]; 3],
                        texture: Some(
                            FaceTexture::interior(face.map(|corner| corner.uv), 5)
                                .with_surface_maps(map as u16, (map + 1) as u16),
                        ),
                        normals: None,
                        fire: None,
                    });
                }
            } else {
                self.block(
                    origin,
                    std::array::from_fn(|k| origin[k] + size[k]),
                    [0.28, 0.15, 0.08],
                );
            }
        }
        self.pose = root;
    }

    fn freight_yard(&mut self, lot: ffe_core::port_plan::Lot, cargo: Option<(&Cargo, u32)>) {
        let (sin, cos) = lot.yaw.sin_cos();
        let at = |[x, y, z]: [f32; 3]| {
            [
                (lot.at[0] + f64::from(x) * cos + f64::from(z) * sin) as f32 * 1000.0,
                GENERATED_APRON_HEIGHT_MM + y * 1000.0,
                (lot.at[1] - f64::from(x) * sin + f64::from(z) * cos) as f32 * 1000.0,
            ]
        };
        for (name, x, y, z, dimensions, colour) in [
            (
                "container-white",
                -10.,
                0.,
                -7.,
                [6., 2.5, 2.4],
                [0.35, 0.13, 0.08],
            ),
            (
                "container-white",
                -10.,
                2.5,
                -7.,
                [6., 2.5, 2.4],
                [0.26, 0.28, 0.16],
            ),
            (
                "crate-steel",
                -10.,
                0.,
                -10.,
                [6., 2.5, 2.4],
                [0.28, 0.19, 0.12],
            ),
            (
                "crate-steel",
                -10.,
                0.,
                -4.,
                [6., 2.5, 2.4],
                [0.15, 0.24, 0.28],
            ),
            (
                "crate-steel",
                -10.,
                2.5,
                -4.,
                [6., 2.5, 2.4],
                [0.29, 0.25, 0.14],
            ),
            (
                "container-white",
                4.,
                0.,
                -10.,
                [6., 2.5, 2.4],
                [0.34, 0.15, 0.08],
            ),
            (
                "crate-steel",
                4.,
                2.5,
                -10.,
                [6., 2.5, 2.4],
                [0.15, 0.24, 0.28],
            ),
            (
                "container-white",
                4.,
                5.,
                -10.,
                [6., 2.5, 2.4],
                [0.32, 0.24, 0.12],
            ),
            (
                "crate-bronze",
                -9.,
                2.5,
                -3.8,
                [2.4, 1.1, 1.8],
                [0.26, 0.28, 0.16],
            ),
            ("drum", -2., 0., -7., [3.2, 1.6, 2.0], [0.15, 0.24, 0.28]),
        ] {
            if let Some((model, map)) = cargo.and_then(|(kit, first)| {
                kit.get(name)
                    .map(|model| (model, first + model.first_map() as u32))
            }) {
                let size = model.size();
                for face in &model.faces {
                    let positions = face.map(|corner| {
                        let local = std::array::from_fn(|axis| {
                            [x, y, z][axis]
                                + dimensions[axis] * (corner.at[axis] - model.low[axis])
                                    / size[axis].max(1e-6)
                        });
                        point(self.pose, at(local))
                    });
                    self.faces.push(Triangle {
                        positions,
                        colours: [[1.; 4]; 3],
                        texture: Some(
                            FaceTexture::interior(face.map(|corner| corner.uv), 5)
                                .with_surface_maps(map as u16, (map + 1) as u16),
                        ),
                        normals: None,
                        fire: None,
                    });
                }
                continue;
            }
            let [width, height, length] = dimensions;
            let corners = [
                [x, y, z],
                [x, y, z + length],
                [x + width, y, z + length],
                [x + width, y, z],
            ];
            let top = corners.map(|[x, y, z]| [x, y + height, z]);
            self.quad(top.map(at), colour, None);
            for index in 0..4 {
                let next = (index + 1) % 4;
                self.quad(
                    [corners[index], corners[next], top[next], top[index]].map(at),
                    colour,
                    None,
                );
            }
        }
        let reach = lot.size.map(|v| v as f32 * 0.5);
        // Cargo crane straddles the loading lane. Service vehicles sit in the
        // marked-out parking strip on the other side of the yard.
        let (sin, cos) = (lot.yaw as f32).sin_cos();
        let yard = self.pose;
        self.pose = part(
            yard,
            yard.model,
            at([0., 0., 0.]),
            [[cos, 0., -sin], [0., 1., 0.], [sin, 0., cos]],
        );
        let amber = [0.60, 0.32, 0.07];
        let steel = [0.16, 0.18, 0.19];
        for x in [-0.28, 0.28].map(|side| reach[0] * side * 1000.) {
            self.block([x - 320., 0., -900.], [x + 320., 6750., 900.], amber);
        }
        let beam = reach[0] * 280. + 400.;
        self.block([-beam, 6300., -850.], [beam, 7100., 850.], amber);
        // The back fence leaves the loading approach open.
        let [boundary_x, boundary_z] = reach.map(|value| (value - 1.0) * 1000.0);
        for step in 0..=8 {
            let x = boundary_x * (step as f32 * 0.25 - 1.0);
            self.block(
                [x - 65., 0., -boundary_z - 65.],
                [x + 65., 1800., -boundary_z + 65.],
                steel,
            );
        }
        for height in [450., 1150., 1720.] {
            self.block(
                [-boundary_x, height, -boundary_z - 35.],
                [boundary_x, height + 65., -boundary_z + 35.],
                steel,
            );
        }
        self.pose = yard;
        for (centre, axis, radius, length, colour) in [
            ([8., 0., -1.], 1, 0.3, 1.0, [0.49, 0.22, 0.08]),
            ([9., 0., -1.], 1, 0.3, 1.0, [0.49, 0.22, 0.08]),
            ([8.5, 0., 0.], 1, 0.3, 1.0, [0.28, 0.32, 0.36]),
            ([-10., 0.7, 7.], 0, 0.35, 20., [0.40, 0.35, 0.22]),
            ([-10., 0.7, 7.], 1, 0.35, -0.7, [0.40, 0.35, 0.22]),
            ([10., 0.7, 7.], 1, 0.35, -0.7, [0.40, 0.35, 0.22]),
        ] {
            let point = |side: usize, end: f32| {
                let (sine, cosine) = (side as f32 * std::f32::consts::TAU / 12.0).sin_cos();
                let mut p = centre;
                p[axis] += end;
                p[1 - axis] += radius * cosine;
                p[2] += radius * sine;
                p
            };
            let mut cap = centre;
            cap[axis] += length;
            for side in 0..12 {
                let a = point(side, length);
                let b = point(side + 1, length);
                let mut wall = [point(side, 0.), a, b, point(side + 1, 0.)];
                let mut lid = [cap, b, a, a];
                if (axis == 1) != (length > 0.0) {
                    wall.reverse();
                    lid = [cap, a, b, b];
                }
                self.quad(wall.map(at), colour, None);
                self.quad(lid.map(at), colour, None);
            }
        }
    }

    /// A model's own faces as panelled walls and roofs, in a muted cast of their
    /// colours. What lies flat on the port's ground is left to the paving.
    fn shape(&mut self, root: Replacement, faces: &[crate::glass_wire::ModelFace]) {
        const LIFTED: f32 = 1_500.0;
        // The hatch's open leaves are painted flat on the ground in the original:
        // build the shaft they stand for.
        if self.pose.model == DOCK_HATCH {
            self.silo(180_000.0, 40_000.0);
            return;
        }
        let up = root.rows[1];
        let up_length = up.iter().map(|v| v * v).sum::<f32>().max(1.0e-12);
        let r = self.pose.rows;
        let mirrored = r[0][0] * (r[1][1] * r[2][2] - r[1][2] * r[2][1])
            - r[0][1] * (r[1][0] * r[2][2] - r[1][2] * r[2][0])
            + r[0][2] * (r[1][0] * r[2][1] - r[1][1] * r[2][0])
            < 0.0;
        for face in faces {
            let positions: Vec<[f32; 3]> =
                face.corners.iter().map(|&p| point(self.pose, p)).collect();
            let high = |p: &[f32; 3]| {
                (0..3).map(|k| up[k] * (p[k] - root.origin[k])).sum::<f32>() / up_length
            };
            if positions.iter().all(|p| high(p) < LIFTED) {
                continue;
            }
            // Newell's sum, which holds for any flat polygon.
            let mut normal = [0.0_f32; 3];
            for i in 0..positions.len() {
                let (a, b) = (positions[i], positions[(i + 1) % positions.len()]);
                normal[0] += (a[1] - b[1]) * (a[2] + b[2]);
                normal[1] += (a[2] - b[2]) * (a[0] + b[0]);
                normal[2] += (a[0] - b[0]) * (a[1] + b[1]);
            }
            let length = normal.iter().map(|v| v * v).sum::<f32>().sqrt();
            if length <= 0.0 {
                continue;
            }
            let sign = if mirrored { -1.0 } else { 1.0 };
            let normal = normal.map(|v| sign * v / length);
            // Panels laid across the face, in metres.
            let edge: [f32; 3] = std::array::from_fn(|k| face.corners[1][k] - face.corners[0][k]);
            let long = edge.iter().map(|v| v * v).sum::<f32>().sqrt().max(1.0e-6);
            let along = edge.map(|v| v / long);
            let uv = |p: [f32; 3]| {
                let d: [f32; 3] = std::array::from_fn(|k| p[k] - face.corners[0][k]);
                let u: f32 = (0..3).map(|k| d[k] * along[k]).sum();
                let all: f32 = d.iter().map(|v| v * v).sum();
                [u * 0.001, (all - u * u).max(0.0).sqrt() * 0.001]
            };
            let rgb = face.colour.map(|v| f32::from(v) / 255.0);
            let lum = rgb[0] * 0.3 + rgb[1] * 0.55 + rgb[2] * 0.15;
            let concrete = [0.94, 0.97, 1.02];
            let [r, g, b]: [f32; 3] = std::array::from_fn(|k| {
                (rgb[k] * 0.35 + (0.2 + lum * 0.45) * concrete[k] * 0.65).clamp(0.0, 1.0)
            });
            for i in 1..positions.len() - 1 {
                let indices = [0, i, i + 1];
                let mut map = FaceTexture::pavement([[0.0; 2]; 3]);
                map.uvs = indices.map(|k| uv(face.corners[k]));
                self.faces.push(Triangle {
                    positions: indices.map(|k| positions[k]),
                    colours: [[r, g, b, 1.0]; 3],
                    texture: Some(map),
                    normals: Some([normal; 3]),
                    fire: None,
                });
            }
        }
    }

    /// A square launch shaft open to the sky: sloped walls `half` out at the
    /// foot and `high` tall, a lit floor, and lamps round the rim.
    fn silo(&mut self, half: f32, high: f32) {
        let outer = half * 0.86;
        let inner = half * 0.66;
        let floor = 2_000.0;
        let concrete = Some(FaceTexture::pavement([[0.0; 2]; 3]));
        let strip = Some(FaceTexture::lift_strip());
        // One side, then the same a quarter turn on.
        let turn = |[x, y, z]: [f32; 3], quarter: usize| match quarter {
            0 => [x, y, z],
            1 => [z, y, -x],
            2 => [-x, y, -z],
            _ => [-z, y, x],
        };
        for quarter in 0..4 {
            let mut side = |corners: [[f32; 3]; 4], colour, material| {
                self.quad(corners.map(|p| turn(p, quarter)), colour, material);
            };
            side(
                [
                    [half, 0.0, half],
                    [half, 0.0, -half],
                    [outer, high, -outer],
                    [outer, high, outer],
                ],
                [0.30, 0.31, 0.33],
                concrete,
            );
            side(
                [
                    [outer, high, outer],
                    [outer, high, -outer],
                    [inner, high, -inner],
                    [inner, high, inner],
                ],
                [0.44, 0.42, 0.34],
                concrete,
            );
            side(
                [
                    [inner, floor, -inner],
                    [inner, floor, inner],
                    [inner, high, inner],
                    [inner, high, -inner],
                ],
                [0.15, 0.16, 0.18],
                concrete,
            );
            // A lamp bar down the middle of each wall, and one along the rim.
            let x = inner - 200.0;
            side(
                [
                    [x, high * 0.2, -3_000.0],
                    [x, high * 0.2, 3_000.0],
                    [x, high * 0.8, 3_000.0],
                    [x, high * 0.8, -3_000.0],
                ],
                [0.70, 0.88, 1.0],
                strip,
            );
            let (a, b) = (inner + 4_000.0, inner + 9_000.0);
            let y = high + 200.0;
            side(
                [
                    [b, y, inner * 0.4],
                    [b, y, -inner * 0.4],
                    [a, y, -inner * 0.4],
                    [a, y, inner * 0.4],
                ],
                [1.0, 0.72, 0.30],
                strip,
            );
        }
        self.quad(
            [
                [-inner, floor, -inner],
                [-inner, floor, inner],
                [inner, floor, inner],
                [inner, floor, -inner],
            ],
            [0.20, 0.21, 0.23],
            concrete,
        );
    }

    fn block(&mut self, low: [f32; 3], high: [f32; 3], colour: [f32; 3]) {
        self.block_surface(low, high, colour, None);
    }

    fn block_surface(
        &mut self,
        low: [f32; 3],
        high: [f32; 3],
        colour: [f32; 3],
        surface: Option<FaceTexture>,
    ) {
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
            self.quad(side.map(|k| corners[k]), colour, surface);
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
            self.quad(
                [
                    p(i, inner, far),
                    p(j, inner, far),
                    p(j, inner, near),
                    p(i, inner, near),
                ],
                [0.16, 0.20, 0.25],
                None,
            );
            // The outer wall is plated in three courses of slightly different metal, each
            // catching the light in its own way, with two rows of lit windows.
            let depth = near - far;
            for course in 0..3_i32 {
                let shade = 0.86 + 0.07 * ((i * 7 + course * 3) % 5) as f32;
                let [from, to] = [course, course + 1].map(|c| far + depth * c as f32 / 3.0);
                self.quad(
                    [
                        p(i, outer, from),
                        p(j, outer, from),
                        p(j, outer, to),
                        p(i, outer, to),
                    ],
                    tint.map(|v| v * shade),
                    None,
                );
            }
            let [a, b] = [i, j].map(|k| p(k, outer * 1.002, 0.0));
            let at = |along: f32, z: f32| {
                [
                    a[0] + (b[0] - a[0]) * along,
                    a[1] + (b[1] - a[1]) * along,
                    z,
                ]
            };
            for (row, height) in [0.36, 0.64].into_iter().enumerate() {
                for k in 0..5 {
                    let pick = (i * 11 + k * 5 + row as i32 * 3) % 7;
                    if pick < 3 {
                        continue;
                    }
                    let along = 0.12 + 0.16 * k as f32;
                    let [low, high] = [height - 0.012, height + 0.012].map(|h| far + depth * h);
                    self.quad(
                        [
                            at(along, low),
                            at(along + 0.07, low),
                            at(along + 0.07, high),
                            at(along, high),
                        ],
                        if pick == 6 {
                            [0.45, 0.80, 1.0]
                        } else {
                            [0.98, 0.80, 0.52]
                        },
                        Some(FaceTexture::lift_strip()),
                    );
                }
            }
            let middle = (inner + outer) * 0.5;
            // Each end of the ring is plated in two circles of panels.
            for z in [near, far] {
                for (course, [from, to]) in
                    [[inner, middle], [middle, outer]].into_iter().enumerate()
                {
                    let shade = 0.84 + 0.09 * ((i * 5 + course as i32 * 2) % 4) as f32;
                    self.quad(
                        [p(i, from, z), p(i, to, z), p(j, to, z), p(j, from, z)],
                        tint.map(|v| v * shade),
                        None,
                    );
                }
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

fn pad_radius(local: &[[f32; 3]], index: usize, hexagonal: bool) -> f32 {
    local
        .iter()
        .enumerate()
        .filter(|(other, _)| *other != index)
        .map(|(_, at)| {
            let [x, z] = [0, 2].map(|k| (at[k] - local[index][k]).abs());
            (if hexagonal { x.hypot(z) } else { x.max(z) }) * 0.46
        })
        .fold(60_000., f32::min)
        .max(18_000.)
}

fn pad_vertex(radius: f32, hexagonal: bool, side: usize, inset: f32, y: f32) -> [f32; 3] {
    let sides = if hexagonal { 6. } else { 4. };
    let angle = (0.5 + side as f32) * std::f32::consts::TAU / sides;
    let (sin, cos) = angle.sin_cos();
    let radius = if hexagonal {
        radius
    } else {
        radius * std::f32::consts::SQRT_2
    };
    [cos * (radius - inset), y, -sin * (radius - inset)]
}

#[derive(Clone, Copy)]
struct PadEntrance {
    side: usize,
    offset: [f32; 2],
    outward: [f32; 2],
    half_width: f32,
}

fn forecourt_entrance(lot: &ffe_core::port_plan::Lot, toward: [f32; 2], width: f32) -> PadEntrance {
    let [wide, _, deep] = lot_yard(lot).size;
    let half = [wide as f32 * 500., deep as f32 * 500.];
    let (sin, cos) = (lot.yaw as f32).sin_cos();
    let local = [
        toward[0] * cos - toward[1] * sin,
        toward[0] * sin + toward[1] * cos,
    ];
    let axis = usize::from(local[1].abs() / half[1] > local[0].abs() / half[0]);
    let side = 1 - axis;
    let sign = if local[axis] < 0. { -1. } else { 1. };
    let width = width.min(half[side] * 0.5);
    let mut offset = [0.; 2];
    offset[axis] = sign * (half[axis] - 180.);
    offset[side] = (local[side] * half[axis] / local[axis].abs().max(1.))
        .clamp(width - half[side], half[side] - width);
    let mut normal = [0.; 2];
    normal[axis] = sign;
    let rotate = |[x, z]: [f32; 2]| [x * cos + z * sin, -x * sin + z * cos];
    PadEntrance {
        side: axis,
        offset: rotate(offset),
        outward: rotate(normal),
        half_width: width,
    }
}

impl PadEntrance {
    /// Leave room for the apron to turn before it reaches the pad's edge plane.
    fn bend_reach(self, heading: [f32; 2]) -> f32 {
        let facing = (self.outward[0] * heading[0] + self.outward[1] * heading[1]).clamp(0.01, 1.);
        let apothem = self.offset[0].hypot(self.offset[1]);
        let setback = apothem * (1. - facing * facing);
        48_000_f32.max(1.5 * (setback + self.half_width) / facing)
    }

    /// Ease out from the edge normal to the original road's heading.
    fn bend(self, at: &mut [f32; 3], pad: [f32; 3], heading: [f32; 2], distance: f32, reach: f32) {
        let t = (distance / reach).clamp(0., 1.);
        let rest = 1. - t;
        for (i, axis) in [0, 2].into_iter().enumerate() {
            let edge = pad[axis] + self.offset[i];
            let trunk_at_edge = at[axis] - heading[i] * distance;
            at[axis] += (edge - trunk_at_edge) * rest * rest * (1. + 2. * t)
                + (self.outward[i] - heading[i]) * distance * rest * rest;
        }
    }
}

fn pad_entrance(
    radius: f32,
    hexagonal: bool,
    toward: [f32; 2],
    used: &[PadEntrance],
) -> PadEntrance {
    let sides = if hexagonal { 6 } else { 4 };
    (0..sides)
        .map(|side| {
            let a = pad_vertex(radius, hexagonal, side, 0., 0.);
            let b = pad_vertex(radius, hexagonal, side + 1, 0., 0.);
            let offset = [(a[0] + b[0]) * 0.5, (a[2] + b[2]) * 0.5];
            let normal = offset[0].hypot(offset[1]);
            PadEntrance {
                side,
                offset,
                outward: offset.map(|v| v / normal),
                half_width: 9000_f32.min((a[0] - b[0]).hypot(a[2] - b[2]) * 0.30),
            }
        })
        .max_by(|a, b| {
            let score = |ramp: &PadEntrance| {
                let available = !used.iter().any(|other| other.side == ramp.side);
                let facing = ramp.outward[0] * toward[0] + ramp.outward[1] * toward[1];
                (available && facing > 0., facing)
            };
            let a = score(a);
            let b = score(b);
            a.0.cmp(&b.0).then_with(|| a.1.total_cmp(&b.1))
        })
        .expect("a pad has an edge")
}

fn pad_beacons(radius: f32, hexagonal: bool) -> [[f32; 3]; 6] {
    let corner = |side| pad_vertex(radius, hexagonal, side, 2050., 0.);
    std::array::from_fn(|i| {
        if hexagonal || i < 4 {
            return corner(i);
        }
        let a = corner((i - 4) * 2);
        let b = corner((i - 4) * 2 + 1);
        std::array::from_fn(|k| (a[k] + b[k]) * 0.5)
    })
}

/// Amber beacons on the nearest pad also light the apron after dark.
pub(crate) fn pad_lights(
    root: Replacement,
    pads: &[[f32; 3]],
    hexagonal: bool,
    night: f32,
    lights: &mut Vec<ffe_render::LocalLight>,
) {
    if night <= 0.02 {
        return;
    }
    let local: Vec<_> = pads.iter().map(|&pad| port_local(root, pad)).collect();
    for (index, &origin) in pads
        .iter()
        .enumerate()
        .filter(|(_, p)| length(**p) < 1_800_000.)
    {
        let pose = Replacement { origin, ..root };
        for [x, _, z] in pad_beacons(pad_radius(&local, index, hexagonal), hexagonal) {
            let position = point(pose, [x, 1450., z]);
            let target = point(pose, [0., 4500., 0.]);
            let direction = std::array::from_fn(|k| target[k] - position[k]);
            lights.push(ffe_render::LocalLight {
                position,
                radius: 100_000.,
                colour: [6.2, 3.6, 1.7].map(|channel| channel * night),
                direction: Some(direction.map(|v| v / length(direction).max(1.0))),
            });
        }
    }
}

/// Visual excavation under a generated pad, in metres. Roads use the same profile.
pub(crate) fn pad_cut(distance: f64) -> f64 {
    let t = ((distance - 115.) / 100.).clamp(0., 1.);
    3.4 * (1. - t * t * (3. - 2. * t))
}

/// How far a service road's bank runs out for each millimetre it stands above
/// the ground, and its shortest and longest run, millimetres.
const BANK_RUN: f32 = 1.8;
const BANK_MIN: f32 = 700.0;
const BANK_MAX: f32 = 16_000.0;
/// How far a bank's toe stands above the ground it meets, millimetres.
const BANK_LIP: f32 = 25.0;
/// The bank's cross-section, from the deck edge (0) to the toe (1).
const BANK_PROFILE: [f32; 4] = [0.0, 0.3, 0.65, 1.0];

/// A point across the graded bank of a raised road: `t` runs from the deck
/// edge (0) to the toe (1). `lateral` is the unit direction away from the road
/// in the port's x-z plane, and `ground` gives the surface height at a point.
/// The bank meets the ground smoothly and never cuts into it.
fn bank_point(
    edge: [f32; 3],
    lateral: [f32; 2],
    ground: impl Fn(f32, f32) -> f32,
    t: f32,
) -> [f32; 3] {
    let stand = (edge[1] - ground(edge[0], edge[2])).max(0.);
    let run = (stand * BANK_RUN).clamp(BANK_MIN, BANK_MAX) * t;
    let x = edge[0] + lateral[0] * run;
    let z = edge[2] + lateral[1] * run;
    let floor = ground(x, z) + BANK_LIP;
    let blend = 1. - t * t * (3. - 2. * t);
    [x, floor + (edge[1] - floor).max(0.) * blend, z]
}

/// Recessed floodlights on the docking mouth. The emitters are meshes and
/// their light is evaluated on nearby metal in the renderer.
pub(crate) fn docking_lights(
    entrance: Replacement,
    triangles: &mut Vec<Triangle>,
    lights: &mut Vec<ffe_render::LocalLight>,
) {
    let lip = point(entrance, [0.0, 0.0, 92_000.0]);
    if lip[2] < -180_000.0 || lip.iter().map(|v| v * v).sum::<f32>() > 10_000_000.0_f32.powi(2) {
        return;
    }
    let mut mesh = Mesh {
        pose: entrance,
        faces: triangles,
    };
    for side in [-1.0, 1.0] {
        let x = side * 58_000.0;
        for y in [-13_000.0, 13_000.0] {
            mesh.block(
                [x - 4_800.0, y - 7_600.0, 87_000.0],
                [x + 4_800.0, y + 7_600.0, 94_000.0],
                [0.17, 0.20, 0.23],
            );
            mesh.quad(
                [
                    [x - 2_800.0, y - 5_500.0, 94_100.0],
                    [x + 2_800.0, y - 5_500.0, 94_100.0],
                    [x + 2_800.0, y + 5_500.0, 94_100.0],
                    [x - 2_800.0, y + 5_500.0, 94_100.0],
                ],
                [0.79, 0.88, 0.98],
                Some(FaceTexture::lift_strip()),
            );
            let direction = [-0.36 * side, 0.0, -0.933];
            lights.push(ffe_render::LocalLight {
                position: point(entrance, [x, y, 108_000.0]),
                radius: 155_000.0,
                colour: [1.25, 1.40, 1.56],
                direction: Some(std::array::from_fn(|i| {
                    (0..3).map(|k| entrance.rows[k][i] * direction[k]).sum()
                })),
            });
        }
    }
}

/// One corner of the street lamp's model: where, its colour, whether it is a lit lens.
type LampCorner = ([f32; 3], [f32; 3], bool);

/// The street lamp the port's seed picks, as triangles' corners (empty of
/// geometry when its model is not installed).
fn lamp_corners(seed: u32) -> Option<Vec<LampCorner>> {
    crate::modern_props::port_street_lamp(seed).map(Iterator::collect)
}

/// Where a street lamp stands, in the port's space (mm), and the direction
/// across its road.
#[derive(Clone, Copy, Debug, PartialEq)]
struct LampSite {
    base: [f32; 3],
    lateral: [f32; 2],
}

impl LampSite {
    /// The point its light shines from.
    fn light(self) -> [f32; 3] {
        let [x, y, z] = self.base;
        let [lx, lz] = self.lateral;
        [x - lx * 1500., y + 6_600., z - lz * 1500.]
    }

    /// The lamp as a retained mesh in view: its model's metres turned across its road and
    /// stretched to `scale` millimetres, as the triangles of [`lamp_triangles`] stand.
    fn instance(
        self,
        root: Replacement,
        mesh: &Arc<ffe_render::StaticMesh>,
        map: u32,
        scale: f32,
    ) -> MeshInstance {
        let [lx, lz] = self.lateral;
        let across = [
            [-lx * scale, 0., -lz * scale],
            [0., scale, 0.],
            [lz * scale, 0., -lx * scale],
        ];
        MeshInstance {
            mesh: mesh.clone(),
            rows: across.map(|row| turn(root, row)),
            origin: point(root, self.base),
            map,
            landscaping: None,
            woodland: None,
            geology: None,
            relief_weight: 0.0,
            windows: 0,
            opacity: 1.0,
            shadow_only: false,
            indices: None,
        }
    }

    /// Its light at `night`, `root` carrying it into view.
    fn local_light(self, root: Replacement, night: f32) -> ffe_render::LocalLight {
        ffe_render::LocalLight {
            position: point(root, self.light()),
            radius: 27_000.,
            colour: [4.0, 3.1, 1.9].map(|channel| channel * night),
            direction: Some(root.rows[1].map(|v| -v / self::length(root.rows[1]).max(1e-6))),
        }
    }
}

/// Whether the street lamps are drawn with the pavement or left to the caller.
enum LampMode<'a> {
    /// The lamps drawn with the rest, as the pavement built straight in view does.
    #[cfg_attr(not(test), allow(dead_code))]
    Whole,
    /// Note where each stands (and draw none of the lamp model, only the
    /// stand-in the port makes when the model is not installed).
    Sites(&'a mut Vec<LampSite>),
}

/// A street lamp of `corners` standing at `site`, as triangles in view: its
/// lens glows with the night.
fn lamp_triangles(
    root: Replacement,
    corners: &[LampCorner],
    site: LampSite,
    night: f32,
    faces: &mut Vec<Triangle>,
) {
    let [x, y, z] = site.base;
    let [lx, lz] = site.lateral;
    faces.extend(corners.chunks_exact(3).map(|corner| {
        let lens = corner[0].2;
        let colour = if lens {
            corner[0].1.map(|v| v * (0.4 + night))
        } else {
            corner[0].1
        };
        Triangle {
            positions: std::array::from_fn(|k| {
                let [px, py, pz] = corner[k].0;
                point(root, [x - lx * px + lz * pz, y + py, z - lz * px - lx * pz])
            }),
            colours: [[colour[0], colour[1], colour[2], 1.0]; 3],
            texture: lens.then(FaceTexture::lift_strip),
            normals: None,
            fire: None,
        }
    }));
}

/// How far (mm) a pad may sit from where the cached pavement was built before
/// it is built again. The pads come back from view space every frame, so their
/// low bits wander; the port itself does not move.
const PAVEMENT_PAD_TOLERANCE: f32 = 50.0;
/// Night is kept in this many steps in the stand-in lamps (drawn when the lamp
/// model is not installed), which are cached with the paving.
const PAVEMENT_NIGHT_STEPS: f32 = 32.0;

/// A port's paving, road banks, markings and yards, built once in the port's
/// own space and set in view each frame, as a model would be. What depends on
/// the eye or the hour is made per frame: the street lamps (a shared model at
/// the noted sites, its lens glowing with the night) and their lights.
#[derive(Default)]
pub(crate) struct PavementCache {
    entry: Option<PavementEntry>,
    /// How many times it has been built, for the profile.
    pub(crate) builds: u32,
}

struct PavementEntry {
    pavement: PortPavement,
    /// The pads in the port's space (mm) as first seen.
    pads: Vec<[f32; 3]>,
    depth: f32,
    seed: u32,
    model: u32,
    animation_word: u16,
    /// Where the cargo kit's maps begin, which the yards' faces carry.
    cargo_first: Option<u32>,
    /// The hour in steps, which only matters while the stand-in lamps are cached.
    night_step: u32,
    /// The faces in the port's space, in the order they are drawn.
    faces: Vec<Triangle>,
    /// The street lamp's retained mesh, if its model is installed (its map slot, the
    /// mesh in metres, and millimetres to a metre), and where each lamp stands.
    lamp: Option<(u32, Arc<ffe_render::StaticMesh>, f32)>,
    sites: Vec<LampSite>,
}

impl PavementEntry {
    #[allow(clippy::too_many_arguments)]
    fn matches(
        &self,
        root: Replacement,
        pavement: &PortPavement,
        pads: &[[f32; 3]],
        depth: f32,
        seed: u32,
        cargo_first: Option<u32>,
        night_step: u32,
    ) -> bool {
        self.pavement == *pavement
            && self.depth == depth
            && self.seed == seed
            && self.model == root.model
            && self.animation_word == root.animation_word
            && self.cargo_first == cargo_first
            && (self.lamp.is_some() || self.night_step == night_step)
            && self.pads.len() == pads.len()
            && self.pads.iter().zip(pads).all(|(kept, now)| {
                kept.iter()
                    .zip(now)
                    .all(|(a, b)| (a - b).abs() <= PAVEMENT_PAD_TOLERANCE)
            })
    }
}

impl PavementCache {
    /// Draw the port's pavement at `root`: the faces appended to `faces` and the
    /// lamps' lights to `lights`, as `Mesh::port_pavement` makes them.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn draw(
        &mut self,
        root: Replacement,
        pavement: &PortPavement,
        pads: &[[f32; 3]],
        depth: f32,
        seed: u32,
        cargo: Option<(&Cargo, u32)>,
        faces: &mut Vec<Triangle>,
        meshes: &mut Vec<MeshInstance>,
        lights: &mut Vec<ffe_render::LocalLight>,
        night: f32,
    ) {
        let local: Vec<_> = pads.iter().map(|&pad| port_local(root, pad)).collect();
        let cargo_first = cargo.map(|(_, first)| first);
        let night_step = (night.clamp(0.0, 1.0) * PAVEMENT_NIGHT_STEPS).round() as u32;
        let fresh = self.entry.as_ref().is_some_and(|entry| {
            entry.matches(root, pavement, &local, depth, seed, cargo_first, night_step)
        });
        if !fresh {
            let port = Replacement {
                origin: [0.0; 3],
                rows: IDENTITY,
                ..root
            };
            let mut built = Vec::new();
            let mut sites = Vec::new();
            Mesh {
                pose: port,
                faces: &mut built,
            }
            .port_pavement_in(
                pavement,
                &local,
                depth,
                seed,
                cargo,
                &mut Vec::new(),
                night_step as f32 / PAVEMENT_NIGHT_STEPS,
                LampMode::Sites(&mut sites),
            );
            self.builds += 1;
            self.entry = Some(PavementEntry {
                pavement: pavement.clone(),
                pads: local,
                depth,
                seed,
                model: root.model,
                animation_word: root.animation_word,
                cargo_first,
                night_step,
                faces: built,
                lamp: crate::modern_props::port_street_lamp_mesh(seed),
                sites,
            });
        }
        let Some(entry) = &self.entry else {
            return;
        };
        let r = root.rows;
        let determinant = r[0][0] * (r[1][1] * r[2][2] - r[1][2] * r[2][1])
            - r[0][1] * (r[1][0] * r[2][2] - r[1][2] * r[2][0])
            + r[0][2] * (r[1][0] * r[2][1] - r[1][1] * r[2][0]);
        // A mirrored pose turns the faces inside out: so does the winding.
        let sign = if determinant < 0.0 { -1.0 } else { 1.0 };
        faces.extend(entry.faces.iter().map(|face| Triangle {
            positions: face.positions.map(|p| point(root, p)),
            normals: face.normals.map(|normals| {
                normals.map(|normal| {
                    let turned = turn(root, normal);
                    let length = length(turned).max(1.0e-6);
                    turned.map(|v| sign * v / length)
                })
            }),
            ..*face
        }));
        if let Some((map, mesh, scale)) = &entry.lamp {
            meshes.extend(
                entry
                    .sites
                    .iter()
                    .map(|&site| site.instance(root, mesh, *map, *scale)),
            );
        }
        if night > 0.02 {
            lights.extend(entry.sites.iter().filter_map(|site| {
                let light = site.local_light(root, night);
                (self::length(light.position) <= 1_800_000.).then_some(light)
            }));
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn draw(
    root: Replacement,
    geometry: &Geometry,
    children: &[Replacement],
    authored: &[usize],
    triangles: &mut Vec<Triangle>,
    meshes: &mut Vec<MeshInstance>,
    pavement_cache: &mut PavementCache,
    cargo: Option<(&Cargo, u32)>,
    lights: &mut Vec<ffe_render::LocalLight>,
    night: f32,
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
        pavement,
        seed,
        structures,
        shapes,
        plinths,
        ..
    } = geometry
    {
        let clock = std::time::Instant::now();
        for plinth in plinths {
            // A part drawn in its own shape needs no stand-in under what it holds.
            if authored.contains(&plinth.owner)
                || shapes.iter().any(|&(owner, _)| owner == plinth.owner)
            {
                continue;
            }
            mesh.pose = match plinth.owner {
                0 => root,
                child => children[child - 1],
            };
            if mesh.pose.model == TOWER_HILL && mesh.tower_hill(&plinth.faces, pads.is_empty()) {
                continue;
            }
            for &face in &plinth.faces {
                mesh.quad(
                    face,
                    PLINTH_COLOUR,
                    Some(FaceTexture::pavement([[0.0; 2]; 3])),
                );
            }
        }
        let has_buildings = !structures.is_empty()
            || !shapes.is_empty()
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
        let plinth_ms = clock.elapsed().as_secs_f32() * 1000.0;
        for (owner, faces) in shapes {
            if !authored.contains(owner) {
                mesh.pose = if *owner == 0 {
                    root
                } else {
                    children[*owner - 1]
                };
                // The towers tile keeps its skyline at a smaller scale.
                if mesh.pose.model == TOWER_TILE {
                    mesh.pose.rows = mesh
                        .pose
                        .rows
                        .map(|row| row.map(|value| value * TOWER_SCALE));
                }
                mesh.shape(root, faces);
            }
        }
        // Some FFED3D sites have their ground skin just above the original
        // pad plane. Keep the pavement and its lights visible on that floor.
        const PAD_DEPTH: f32 = 300.0;
        let shapes_ms = clock.elapsed().as_secs_f32() * 1000.0 - plinth_ms;
        if let Some(pavement) = pavement {
            let builds = pavement_cache.builds;
            pavement_cache.draw(
                root,
                pavement,
                pads,
                PAD_DEPTH,
                *seed,
                cargo,
                &mut *mesh.faces,
                meshes,
                lights,
                night,
            );
            if pavement_cache.builds != builds && std::env::var_os("FFE_PROFILE_MODERN").is_some() {
                eprintln!(
                    "MODERN pavement built (build {}, {} faces, {} lamps) plinths {plinth_ms:.2} shapes {shapes_ms:.2} total {:.2} ms",
                    pavement_cache.builds,
                    pavement_cache.entry.as_ref().map_or(0, |entry| entry.faces.len()),
                    pavement_cache.entry.as_ref().map_or(0, |entry| entry.sites.len()),
                    clock.elapsed().as_secs_f32() * 1000.0
                );
            }
            return;
        }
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
    #[test]
    fn markings_are_dashed_and_their_arrows_and_zones_are_drawn() {
        let root = Replacement {
            model: 89,
            animation_word: 0,
            facility: true,
            rows: IDENTITY,
            origin: [0.; 3],
        };
        let mut faces = Vec::new();
        let material = Some(FaceTexture::lift_strip().with_pad_depth(1600.));
        // Five metres with one-metre dashes every two: three dashes.
        {
            let mut mesh = Mesh {
                pose: root,
                faces: &mut faces,
            };
            mesh.painted_line(
                &[[0., 100., 0.], [5., 100., 0.]],
                100.,
                1.0,
                2.0,
                [1.0; 3],
                material,
            );
        }
        assert_eq!(faces.len() / 2, 3);
        // A solid bend is two strokes and a filled corner.
        faces.clear();
        {
            let mut mesh = Mesh {
                pose: root,
                faces: &mut faces,
            };
            mesh.painted_line(
                &[[0., 100., 0.], [5., 100., 0.], [5., 100., 5.]],
                100.,
                0.0,
                0.0,
                [1.0; 3],
                material,
            );
        }
        assert_eq!(faces.len() / 2, 3);
        // An arrow: its shaft and two head strokes.
        faces.clear();
        {
            let mut mesh = Mesh {
                pose: root,
                faces: &mut faces,
            };
            mesh.painted_arrow([0., 100., 0.], [10., 100., 0.], 100., [1.0; 3], material);
        }
        assert_eq!(faces.len() / 2, 3);
        // A zone: two arms at each of four corners.
        faces.clear();
        {
            let mut mesh = Mesh {
                pose: root,
                faces: &mut faces,
            };
            mesh.zone_corners([0., 100., 0.], [10., 6.], 3., 100., [1.0; 3], material);
        }
        assert_eq!(faces.len() / 2, 8);
        // Letters come from the stencil table, four cells apart; a space or a
        // lower-case letter paints nothing.
        faces.clear();
        {
            let mut mesh = Mesh {
                pose: root,
                faces: &mut faces,
            };
            mesh.painted_text(
                "AB c",
                |[x, z]| [x * 100., 100., z * 100.],
                [1.0; 3],
                material,
            );
        }
        let strokes: usize = [0, 1]
            .iter()
            .flat_map(|&letter| STENCIL_LETTERS[letter].iter())
            .map(|run| 2 * run.len() - 1)
            .sum();
        assert_eq!(faces.len() / 2, strokes);
    }

    #[test]
    fn worlds_wear_their_own_concrete() {
        use ffe_core::planet::Tier;
        use ffe_core::settlement::Climate;
        // The world sets the weathering, the place sets the finish.
        assert_eq!(
            concrete_style(Climate::Frozen, Tier::Settled, 0.3, false),
            Concrete::Frosted
        );
        assert_eq!(
            concrete_style(Climate::Hot, Tier::Frontier, 0.3, false),
            Concrete::Dusty
        );
        assert_eq!(
            concrete_style(Climate::Temperate, Tier::Advanced, 0.3, false),
            Concrete::Polished
        );
        assert_eq!(
            concrete_style(Climate::Temperate, Tier::Frontier, 0.3, false),
            Concrete::Cracked
        );
        assert_eq!(
            concrete_style(Climate::Temperate, Tier::Settled, 0.8, false),
            Concrete::Dirty
        );
        assert_eq!(
            concrete_style(Climate::Temperate, Tier::Settled, 0.3, true),
            Concrete::Slabs
        );
        assert_eq!(
            concrete_style(Climate::Temperate, Tier::Settled, 0.3, false),
            Concrete::Industrial
        );
    }

    #[test]
    fn a_road_bank_meets_the_ground_without_cutting_into_it() {
        // The pad's excavation: a bowl 3.4 m deep round the pad, the port's
        // plane 0.5 m under the deck elsewhere.
        let ground = |x: f32, z: f32| {
            PORT_GROUND_LEVEL_MM - pad_cut(f64::from(x.hypot(z)) * 0.001) as f32 * 1000.
        };
        for edge_height in [0.0, -400.0, 1_800.0] {
            let edge = [62_000., edge_height, 0.];
            for step in 0..=20 {
                let t = step as f32 / 20.;
                let at = bank_point(edge, [0., 1.], ground, t);
                assert!(
                    at[1] >= ground(at[0], at[2]) + BANK_LIP - 1e-2,
                    "{at:?} cuts the ground at {t}"
                );
                assert!(at[1] <= edge[1] + 1e-3, "{at:?} rises at {t}");
            }
            assert_eq!(bank_point(edge, [0., 1.], ground, 0.), edge);
            let toe = bank_point(edge, [0., 1.], ground, 1.);
            assert!((toe[1] - (ground(toe[0], toe[2]) + BANK_LIP)).abs() < 1e-2);
            let near = bank_point(edge, [0., 1.], ground, 0.98);
            assert!((toe[1] - near[1]).abs() < 120., "the toe ends in a cliff");
        }
        // A tall road runs no farther than the cap.
        let high = bank_point([62_000., 60_000., 0.], [1., 0.], ground, 1.);
        assert!((high[0] - 62_000. - BANK_MAX).abs() < 1e-2);
    }

    #[test]
    fn paved_bays_preserve_docking_centres_and_paint_the_assigned_numbers() {
        let root = Replacement {
            model: 89,
            animation_word: 0,
            facility: true,
            rows: [[0., 0., 1.], [0., 1., 0.], [-1., 0., 0.]],
            origin: [41000., 2000., 8000.],
        };
        let pads = [
            point(root, [100000., 800., 50000.]),
            point(root, [-100000., 300., 50000.]),
        ];
        let hub = [0., 350., -130000.];
        for (hexagonal, sides) in [(false, 4), (true, 6)] {
            let mut faces = Vec::new();
            Mesh {
                pose: root,
                faces: &mut faces,
            }
            .port_pavement(
                &PortPavement {
                    bays: vec![1, 4],
                    hexagonal,
                    grime: 0.3,
                    security: 0.4,
                    climate: ffe_core::settlement::Climate::Temperate,
                    tier: ffe_core::planet::Tier::Settled,
                    hub: Some(hub),
                    terminal: None,
                    freight: None,
                    buildings: Vec::new(),
                    crater: None,
                },
                &pads,
                1600.,
                17,
                None,
                &mut Vec::new(),
                0.,
            );
            let concrete: Vec<_> = faces
                .iter()
                .filter(|face| {
                    face.texture
                        .is_some_and(|map| map.map == u32::MAX || FaceTexture::is_concrete(map.map))
                })
                .collect();
            assert!(concrete.len() >= 16 + 2 * sides);
            assert_eq!(
                faces
                    .iter()
                    .filter(|face| face.colours[0][..3] == [1.0, 0.67, 0.20])
                    .count(),
                2 * 6 * pads.len(),
            );
            for (index, centre) in pads.iter().enumerate() {
                assert!(
                    concrete
                        .iter()
                        .filter(|face| face.positions.contains(centre))
                        .count()
                        == sides
                );
                let number: Vec<_> = faces
                    .iter()
                    .filter(|face| face.positions.iter().all(|p| p[1] == centre[1] + 100.))
                    .map(|face| face.texture.unwrap())
                    .collect();
                assert_eq!(number.len(), 2);
                assert!(number.iter().all(|map| map.map == FaceTexture::PAD_NUMBER));
                assert_eq!(number[0].uvs[0][0], [204., 816.][index] / 2048.);
                assert_eq!(
                    faces
                        .iter()
                        .filter(|face| face.positions.iter().all(|p| p[1] == centre[1] + 96.))
                        .filter_map(|face| face.texture)
                        .filter(|map| map.map == FaceTexture::PAD_NUMBER)
                        .count(),
                    2
                );
            }
            // The roads are raised: their banks run from the deck down to the
            // ground, never into it, and reach deep beside the pads. The root
            // stands upright here, so its origin only shifts the heights.
            let ground = |[x, _, z]: [f32; 3]| {
                let cut = pads
                    .iter()
                    .map(|pad| pad_cut(f64::from((x - pad[0]).hypot(z - pad[2])) * 0.001) as f32)
                    .fold(0., f32::max);
                root.origin[1] + PORT_GROUND_LEVEL_MM - cut * 1000.
            };
            let banks: Vec<_> = concrete
                .iter()
                // The two apron skirt bands deliberately sink into the excavated ground.
                .filter(|face| {
                    ![[0.31, 0.29, 0.24], [0.17, 0.16, 0.14]]
                        .contains(&face.colours[0][..3].try_into().unwrap())
                })
                .filter(|face| face.positions.iter().all(|p| p[1] < root.origin[1]))
                .collect();
            assert!(!banks.is_empty());
            for face in &banks {
                for p in face.positions {
                    assert!(p[1] >= ground(p) - 1., "{p:?} is under the ground");
                }
            }
            let above: Vec<f32> = banks
                .iter()
                .flat_map(|face| face.positions)
                .map(|p| p[1] - ground(p))
                .collect();
            assert!(
                above.iter().any(|&h| h < BANK_LIP + 2.),
                "no toe reaches the ground"
            );
            assert!(above.iter().any(|&h| h > 2_000.), "no bank stands raised");
        }
    }

    #[test]
    #[ignore = "requires the locally supplied Hope hall"]
    fn hope_replacement_hall_art_loads() {
        let assets = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
        let mut models = crate::ffed3d::Models::new(&assets);
        let mesh = models.mesh(HOPE_HALL).expect("Hope hall art");
        assert!(!mesh.triangles.is_empty());
        assert!(mesh
            .materials
            .iter()
            .all(|material| material.colour[3] >= 0.98));
        let [low, high] = models.bounds(HOPE_HALL).unwrap();
        assert_eq!(low[1], 0.0);
        assert!((low[0] + high[0]).abs() < 0.001);
        assert!((low[2] + high[2]).abs() < 0.001);
    }
    use super::*;

    #[test]
    #[ignore = "Local-only: needs the content cache (FFE_WORLD_CACHE)"]
    fn five_ports_have_centred_road_mouths_on_every_linked_pad() {
        use ffe_core::{planet::Tier, port_plan};
        let cache = ffe_content::read(
            &std::fs::read(std::env::var_os("FFE_WORLD_CACHE").unwrap()).unwrap(),
        )
        .unwrap();
        let viewer = crate::model_viewer::ModelViewer::new(&cache).unwrap();
        for (start, system, name) in [
            (0, None, "Old Blackelk"),
            (1, None, "Sirocco Station"),
            (0, Some(44341016), "London"),
            (0, Some(44341016), "Quenisset"),
            (0, Some(245659414), "Mayflower City"),
        ] {
            let mut nav = crate::navigation::Navigator::new_game(&cache, start).unwrap();
            if let Some(system) = system {
                nav.relocate_docked(&cache, system).unwrap();
            }
            let index = nav
                .bodies
                .iter()
                .position(|body| body.name == name)
                .unwrap();
            let body = &nav.bodies[index];
            let pads: Vec<[f32; 3]> = (0..=body.bays)
                .map(|bay| {
                    let pad = nav.precise_pad_point(index, bay).unwrap();
                    body.orientation.map(|axis| {
                        (0..3)
                            .map(|k| axis[k] * (pad[k] - body.position[k]) as f64)
                            .sum::<f64>() as f32
                    })
                })
                .collect();
            let locations: Vec<[f64; 2]> = pads
                .iter()
                .map(|pad| [0, 2].map(|axis| f64::from(pad[axis]) * 0.001))
                .collect();
            let character = nav.character();
            let seed = body.seed;
            let tier = character.tier();
            let hexagonal = tier == Tier::Settled
                || (tier == Tier::Advanced && crate::modern_world::pcg(seed) & 1 == 0);
            let mut excluded = dome_holds(&viewer, body.model, seed);
            excluded
                .extend(earth_landmark(nav.system_name(), name).map(|(_, lot)| landmark_hold(lot)));
            let plan = port_plan::plan_around(
                &port_plan::Profile {
                    seed,
                    band: nav.population_band(),
                    character: &character,
                    tier,
                    airless: false,
                    pads: &locations,
                },
                &excluded,
            );
            let terminal = plan.lots.iter().find(|lot| lot.role == Role::Hall).copied();
            let links = port_plan::service_links(&locations, terminal.map(|lot| lot.at));
            let pavement = PortPavement {
                bays: (1..=pads.len()).collect(),
                hexagonal,
                grime: character.grime,
                security: character.security,
                climate: ffe_core::settlement::Climate::Temperate,
                tier: ffe_core::planet::Tier::Settled,
                hub: terminal.map(|lot| {
                    [
                        lot.at[0] as f32 * 1000.,
                        GENERATED_APRON_HEIGHT_MM,
                        lot.at[1] as f32 * 1000.,
                    ]
                }),
                terminal,
                freight: None,
                buildings: Vec::new(),
                crater: None,
            };
            let pose = Replacement {
                model: body.model,
                animation_word: 0,
                facility: true,
                rows: IDENTITY,
                origin: [0.; 3],
            };
            let mut faces = Vec::new();
            Mesh {
                pose,
                faces: &mut faces,
            }
            .port_pavement(&pavement, &pads, 1600., seed, None, &mut Vec::new(), 0.);
            let roads: Vec<_> = faces
                .iter()
                .filter(|face| {
                    face.texture
                        .is_some_and(|map| map.map == u32::MAX && map.field[0] == 2800.)
                })
                .collect();
            let mut total = 0;
            for (bay, pad) in pads.iter().enumerate() {
                let expected = links
                    .iter()
                    .filter(|&&(a, b)| a == Some(bay) || b == bay)
                    .count();
                let radius = pad_radius(&pads, bay, hexagonal);
                let sides = if hexagonal { 6 } else { 4 };
                let deck: Vec<_> = (0..sides)
                    .map(|side| {
                        let [x, _, z] = pad_vertex(radius, hexagonal, side, 0., 0.);
                        [x, z]
                    })
                    .collect();
                for road in &roads {
                    let triangle = road.positions.map(|p| [p[0] - pad[0], p[2] - pad[2]]);
                    let separated = |polygon: &[[f32; 2]]| {
                        (0..polygon.len()).any(|i| {
                            let [ax, az] = polygon[i];
                            let [bx, bz] = polygon[(i + 1) % polygon.len()];
                            let [dx, dz] = [bx - ax, bz - az];
                            let bounds = |points: &[[f32; 2]]| {
                                points.iter().fold(
                                    [f32::INFINITY, f32::NEG_INFINITY],
                                    |range, p| {
                                        let projected = p[0] * dz - p[1] * dx;
                                        [range[0].min(projected), range[1].max(projected)]
                                    },
                                )
                            };
                            let [deck_min, deck_max] = bounds(&deck);
                            let [road_min, road_max] = bounds(&triangle);
                            let tolerance = dx.hypot(dz) * 40.;
                            deck_max <= road_min + tolerance || road_max <= deck_min + tolerance
                        })
                    };
                    assert!(
                        separated(&deck) || separated(&triangle),
                        "{name} pad {}: road crosses deck at {triangle:?}",
                        bay + 1
                    );
                }
                let attached = (0..sides)
                    .filter(|&side| {
                        let [a, b] = [side, side + 1]
                            .map(|edge| pad_vertex(radius, hexagonal, edge, 0., 0.));
                        let [dx, dz] = [b[0] - a[0], b[2] - a[2]];
                        let span = dx.hypot(dz);
                        let mid = [(a[0] + b[0]) * 0.5, (a[2] + b[2]) * 0.5];
                        roads.iter().any(|face| {
                            (0..3).any(|edge| {
                                let endpoints =
                                    [face.positions[edge], face.positions[(edge + 1) % 3]];
                                if !endpoints.iter().all(|p| {
                                    let [x, y, z] = std::array::from_fn(|k| p[k] - pad[k]);
                                    y.abs() < 20.
                                        && ((x - mid[0]) * dz - (z - mid[1]) * dx).abs() / span
                                            < 35.
                                }) {
                                    return false;
                                }
                                let [a, b] = endpoints;
                                (a[0] - b[0]).hypot(a[2] - b[2]) > 1000.
                                    && (a[0] * 0.5 + b[0] * 0.5 - pad[0] - mid[0]).abs() < 40.
                                    && (a[2] * 0.5 + b[2] * 0.5 - pad[2] - mid[1]).abs() < 40.
                            })
                        })
                    })
                    .count();
                assert_eq!(attached, expected, "{name} pad {}", bay + 1);
                total += attached;
            }
            eprintln!("{name}: {} pads, {total} joined ramp mouths", pads.len());
        }
    }

    #[test]
    fn corner_approaches_use_distinct_flat_edges_and_meet_them_squarely() {
        for hexagonal in [true, false] {
            let toward = [100_000., 91_000.];
            let first = pad_entrance(60_000., hexagonal, toward, &[]);
            let second = pad_entrance(60_000., hexagonal, toward, &[first]);
            assert_ne!(first.side, second.side);
            let edge = pad_vertex(60_000., hexagonal, first.side, 0., 0.);
            let distance = (edge[0] - first.offset[0]).hypot(edge[2] - first.offset[1]);
            assert!(distance - first.half_width > 2_050.);
            let heading = [0.8, 0.6];
            let sample = |d| {
                let mut at = [40_000. + heading[0] * d, 0., 24_000. + heading[1] * d];
                first.bend(&mut at, [0.; 3], heading, d, 48_000.);
                at
            };
            let gate = sample(0.);
            let next = sample(20.);
            assert_eq!([gate[0], gate[2]], first.offset);
            let normal = first.outward;
            let sideways = (next[0] - gate[0]) * normal[1] - (next[2] - gate[2]) * normal[0];
            assert!(sideways.abs() < 0.1);
        }
    }

    #[test]
    fn service_pavement_joins_the_forecourt_without_entering_the_terminal() {
        let root = Replacement {
            model: 86,
            animation_word: 0,
            facility: true,
            rows: IDENTITY,
            origin: [0.; 3],
        };
        let terminal = ffe_core::port_plan::Lot {
            role: Role::Hall,
            at: [0., 0.],
            yaw: 0.,
            size: [105., 60.],
            height: 24.,
        };
        let pavement = PortPavement {
            bays: vec![1],
            hexagonal: true,
            grime: 0.3,
            security: 0.4,
            climate: ffe_core::settlement::Climate::Temperate,
            tier: ffe_core::planet::Tier::Settled,
            hub: Some([0., GENERATED_APRON_HEIGHT_MM, 0.]),
            terminal: Some(terminal),
            freight: None,
            buildings: Vec::new(),
            crater: None,
        };
        let mut faces = Vec::new();
        let mut lights = Vec::new();
        Mesh {
            pose: root,
            faces: &mut faces,
        }
        .port_pavement(
            &pavement,
            &[[0., 0., 180_000.]],
            1600.,
            0,
            None,
            &mut lights,
            1.,
        );
        assert!(!lights.is_empty());
        let paving: Vec<_> = faces
            .iter()
            .filter(|face| {
                face.texture
                    .is_some_and(|m| m.map == u32::MAX || FaceTexture::is_concrete(m.map))
            })
            .collect();
        assert!(paving.len() > 6);
        let (apron, paving): (Vec<&Triangle>, Vec<&Triangle>) = paving
            .into_iter()
            .partition(|face| face.texture.unwrap().field == [1.0; 3]);
        assert_eq!(apron.len(), 2);
        assert!(apron
            .iter()
            .flat_map(|face| face.positions)
            .all(|[x, y, z]| x.abs() == 60_500.
                && y == GENERATED_APRON_HEIGHT_MM
                && z.abs() == 38_000.));
        assert!(paving
            .iter()
            .flat_map(|face| face.positions)
            .all(|[_, _, z]| z >= 37_819.));
        assert!(paving
            .iter()
            .flat_map(|face| face.positions)
            .any(|[_, y, z]| (z - 37_820.).abs() < 1. && y == GENERATED_APRON_HEIGHT_MM));
    }

    #[test]
    fn a_cached_pavement_matches_the_one_built_in_view_every_frame() {
        use ffe_core::{planet::Tier, settlement::Climate};

        let pavement = PortPavement {
            bays: vec![1, 2, 5],
            hexagonal: true,
            grime: 0.35,
            security: 0.5,
            climate: Climate::Frozen,
            tier: Tier::Settled,
            hub: Some([0., 350., -130_000.]),
            terminal: None,
            freight: None,
            buildings: Vec::new(),
            crater: None,
        };
        let local_pads = [
            [-90_000., 0., 30_000.],
            [60_000., 0., 20_000.],
            [10_000., 0., -80_000.],
        ];
        let mirrored = |scale: f32| IDENTITY.map(|row| row.map(|v| v * scale));
        let turn_about_y = |angle: f32, scale: f32| {
            let (sin, cos) = angle.sin_cos();
            [
                [cos * scale, 0., -sin * scale],
                [0., scale, 0.],
                [sin * scale, 0., cos * scale],
            ]
        };
        let mut flipped = mirrored(0.5);
        flipped[0][0] = -0.5;
        let mut cache = PavementCache::default();
        for (rows, origin, night) in [
            (turn_about_y(0.7, 1.0), [41_000., 2_000., 8_000.], 0.0),
            (turn_about_y(2.1, 0.5), [-1.0e6, 3.0e4, 7.0e5], 0.9),
            (flipped, [5_000., -300., 1_200.], 0.5),
        ] {
            let root = Replacement {
                model: 89,
                animation_word: 0,
                facility: true,
                rows,
                origin,
            };
            let pads = local_pads.map(|at| point(root, at));
            let mut direct = Vec::new();
            let mut direct_lights = Vec::new();
            Mesh {
                pose: root,
                faces: &mut direct,
            }
            .port_pavement(
                &pavement,
                &pads,
                1600.,
                17,
                None,
                &mut direct_lights,
                // The cache keeps night in steps: compare at one it holds exactly.
                (night * PAVEMENT_NIGHT_STEPS).round() / PAVEMENT_NIGHT_STEPS,
            );
            let mut cached = Vec::new();
            let mut cached_lights = Vec::new();
            let night_step = (night * PAVEMENT_NIGHT_STEPS).round() / PAVEMENT_NIGHT_STEPS;
            cache.draw(
                root,
                &pavement,
                &pads,
                1600.,
                17,
                None,
                &mut cached,
                &mut Vec::new(),
                &mut cached_lights,
                night_step,
            );
            assert_eq!(cached.len(), direct.len(), "{rows:?}");
            let near = |a: f32, b: f32| (a - b).abs() <= 0.02 + 2.0e-5 * a.abs().max(b.abs());
            for (index, (a, b)) in cached.iter().zip(&direct).enumerate() {
                for corner in 0..3 {
                    for axis in 0..3 {
                        assert!(
                            near(a.positions[corner][axis], b.positions[corner][axis]),
                            "face {index} corner {corner}: {:?} vs {:?}",
                            a.positions[corner],
                            b.positions[corner]
                        );
                    }
                }
                assert_eq!(a.colours, b.colours, "face {index}");
                assert_eq!(a.texture.is_some(), b.texture.is_some(), "face {index}");
                match (a.normals, b.normals) {
                    (Some(a), Some(b)) => {
                        for (a, b) in a.iter().zip(&b) {
                            assert!(
                                a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1.0e-3),
                                "normal {a:?} vs {b:?} at face {index}"
                            );
                        }
                    }
                    (None, None) => {}
                    other => panic!("face {index}: normals {other:?}"),
                }
            }
            assert_eq!(cached_lights.len(), direct_lights.len());
        }
    }

    #[test]
    fn cached_street_lamps_are_retained_meshes_standing_where_the_model_would() {
        crate::modern_props::load_port_files_for_tests();
        let assets = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets");
        crate::modern_props::install(&crate::art_source::ArtSource::Folder(assets));
        let pavement = PortPavement {
            bays: vec![1, 2],
            hexagonal: false,
            grime: 0.3,
            security: 0.4,
            climate: ffe_core::settlement::Climate::Temperate,
            tier: ffe_core::planet::Tier::Settled,
            hub: None,
            terminal: None,
            freight: None,
            buildings: Vec::new(),
            crater: None,
        };
        let (sin, cos) = 0.9_f32.sin_cos();
        let root = Replacement {
            model: 86,
            animation_word: 0,
            facility: true,
            rows: [
                [cos * 0.5, 0., -sin * 0.5],
                [0., 0.5, 0.],
                [sin * 0.5, 0., cos * 0.5],
            ],
            origin: [12_000., -500., 30_000.],
        };
        let pads = [[-55_000., 0., 0.], [55_000., 0., 0.]].map(|at| point(root, at));
        let mut cache = PavementCache::default();
        for night in [0.0, 0.5, 1.0] {
            let mut direct = Vec::new();
            let mut direct_lights = Vec::new();
            Mesh {
                pose: root,
                faces: &mut direct,
            }
            .port_pavement(&pavement, &pads, 1600., 3, None, &mut direct_lights, night);
            let mut cached = Vec::new();
            let mut meshes = Vec::new();
            let mut cached_lights = Vec::new();
            cache.draw(
                root,
                &pavement,
                &pads,
                1600.,
                3,
                None,
                &mut cached,
                &mut meshes,
                &mut cached_lights,
                night,
            );
            let entry = cache.entry.as_ref().unwrap();
            assert!(entry.lamp.is_some(), "the street lamp model is installed");
            assert!(!entry.sites.is_empty());
            // One retained mesh a lamp, and no triangle of the lamp model in the faces.
            assert_eq!(meshes.len(), entry.sites.len());
            let corners = lamp_corners(3).expect("the lamp's corners");
            assert_eq!(
                cached.len() + entry.sites.len() * corners.len() / 3,
                direct.len(),
                "night {night}"
            );
            // Each instance sets the mesh where the model's triangles stand in view.
            for (instance, &site) in meshes.iter().zip(&entry.sites) {
                let mut expected = Vec::new();
                lamp_triangles(root, &corners, site, night, &mut expected);
                assert_eq!(instance.mesh.vertices.len(), expected.len() * 3);
                for (vertex, want) in instance
                    .mesh
                    .vertices
                    .iter()
                    .zip(expected.iter().flat_map(|face| face.positions))
                {
                    let at: [f32; 3] = std::array::from_fn(|k| {
                        instance.origin[k]
                            + (0..3)
                                .map(|axis| vertex.position[axis] * instance.rows[axis][k])
                                .sum::<f32>()
                    });
                    assert!(
                        at.iter().zip(&want).all(|(a, b)| (a - b).abs() < 0.05),
                        "{at:?} vs {want:?}"
                    );
                }
            }
            assert_eq!(cached_lights.len(), direct_lights.len(), "night {night}");
            for (a, b) in cached_lights.iter().zip(&direct_lights) {
                assert_eq!(a.colour, b.colour);
                assert!(a
                    .position
                    .iter()
                    .zip(&b.position)
                    .all(|(a, b)| (a - b).abs() < 0.05));
            }
            assert_eq!(
                cache.builds, 1,
                "the hour alone must not rebuild the paving"
            );
        }
    }

    #[test]
    fn short_pad_roads_have_street_lamps_in_every_climate() {
        use ffe_core::{planet::Tier, settlement::Climate};

        for climate in [
            Climate::Airless,
            Climate::Frozen,
            Climate::Temperate,
            Climate::Hot,
        ] {
            let pavement = PortPavement {
                bays: vec![1, 2],
                hexagonal: false,
                grime: 0.3,
                security: 0.4,
                climate,
                tier: Tier::Settled,
                hub: None,
                terminal: None,
                freight: None,
                buildings: Vec::new(),
                crater: None,
            };
            for far in [false, true] {
                let root = Replacement {
                    model: 86,
                    animation_word: 0,
                    facility: true,
                    rows: IDENTITY,
                    origin: [0., 0., if far { 2_000_000. } else { 0. }],
                };
                let pads = [[-55_000., 0., 0.], [55_000., 0., 0.]].map(|at| point(root, at));
                let mut faces = Vec::new();
                let mut lights = Vec::new();
                Mesh {
                    pose: root,
                    faces: &mut faces,
                }
                .port_pavement(&pavement, &pads, 1600., 0, None, &mut lights, 1.);
                assert!(
                    faces
                        .iter()
                        .any(|face| face.positions.iter().all(|point| point[1] > 5000.)),
                    "{climate:?}, distant={far}: missing street-lamp head"
                );
                assert_eq!(lights.len(), usize::from(!far), "{climate:?}");
            }
        }
    }

    #[test]
    fn terminal_and_earth_models_load_and_fit_their_footprints() {
        crate::modern_props::load_port_files_for_tests();
        let root = Replacement {
            model: 86,
            animation_word: 0,
            facility: true,
            rows: IDENTITY,
            origin: [0.; 3],
        };
        assert!(earth_landmark("Gateway", "London").is_none());
        for name in ["Paris", "London", "New Moscow"] {
            let (model, lot) = earth_landmark("Sol", name).unwrap();
            let instance = retained_port_model(root, &lot, model).expect("load landmark");
            assert!(instance.mesh.vertices.len() >= 1000);
            let [low, high] = instance.mesh.bounds;
            assert!((high[1] - low[1]) * instance.rows[1][1] <= (lot.height * 1000. + 1.) as f32);
        }
        let mut terminal = earth_landmark("Sol", "London").unwrap().1;
        terminal.role = Role::Hall;
        let found =
            retained_port_model(root, &terminal, PortModel::Terminal).expect("load terminal");
        assert!(found.mesh.vertices.len() >= 6000);
        assert_eq!(found.map, crate::modern_props::TERMINAL_SLOT);
        assert!(found
            .mesh
            .vertices
            .windows(2)
            .any(|pair| pair[0].uv != pair[1].uv));
    }

    #[test]
    fn the_cc_by_tower_loads_as_a_retained_mesh() {
        crate::modern_props::load_port_files_for_tests();
        let root = Replacement {
            model: 86,
            animation_word: 0,
            facility: true,
            rows: IDENTITY,
            origin: [0.; 3],
        };
        let lot = ffe_core::port_plan::Lot {
            role: Role::Tower,
            at: [80.0, 20.0],
            yaw: 0.0,
            size: [25.0, 25.0],
            height: 55.0,
        };
        let tower =
            retained_port_model(root, &lot, PortModel::AdvancedTower).expect("valid tower art");
        assert_eq!(tower.mesh.vertices.len(), 8810 * 3);
        let ground = tower.origin[1] + tower.rows[1][1] * tower.mesh.bounds[0][1];
        assert!((ground - GENERATED_APRON_HEIGHT_MM).abs() < 0.1);
    }

    #[test]
    fn biodome_footprint_clears_the_crater_rim() {
        let root = Replacement {
            model: TOWER_HILL,
            animation_word: 0,
            facility: true,
            rows: IDENTITY,
            origin: [52_000.0, 12_000.0, 35_000.0],
        };
        let dome = GlassDome {
            edges: BTreeSet::new(),
            panes: Vec::new(),
            bounds: [[-100_000, 0, -80_000], [100_000, 60_000, 80_000]],
        };
        let mut child = part(root, GLASS_DOME, [570_000.0, 0.0, 90_000.0], IDENTITY);
        let radius = 350.0;
        let hold = clear_crater_dome(root, &mut child, &dome, radius, 0);
        let local = port_local(root, child.origin);
        assert!(
            f64::from(local[0].hypot(local[2]) - 128_063.0) / 1000.0 > radius * CRATER_OUTER + 44.0
        );
        assert_eq!(local[1], 0.0);
        for axis in 0..2 {
            let coord = f64::from(local[axis * 2]) / 1000.0;
            assert!(hold[0][axis] < coord && coord < hold[1][axis]);
        }
    }

    #[test]
    fn crater_services_fit_beside_the_lift() {
        for seed in 0..32 {
            let (radius, lots) = crater_services(seed);
            assert_eq!(lots.map(|lot| lot.role), [Role::Tower, Role::Hangar]);
            for lot in lots {
                let edge = [
                    lot.at[0].abs() + lot.size[0] * 0.5,
                    lot.at[1].abs() + lot.size[1] * 0.5,
                ];
                assert!(edge[0] <= 86.0 && edge[1] <= 214.0);
                assert!(edge[0].hypot(edge[1]) < radius);
                assert!(lot.at[1] + lot.size[1] * 0.5 < -115.0);
            }
        }
    }

    #[test]
    fn a_crater_leaves_open_sky_and_a_clear_floor() {
        let root = Replacement {
            model: 86,
            animation_word: 0,
            facility: true,
            rows: IDENTITY,
            origin: [0.0; 3],
        };
        let mut faces = Vec::new();
        Mesh {
            pose: root,
            faces: &mut faces,
        }
        .crater_rim(400_000.0);
        assert!(!faces.is_empty());
        assert!(faces.iter().all(|face| face.normals.unwrap()[0][1] > 0.0));
        assert!(faces
            .iter()
            .flat_map(|face| face.positions)
            .all(|[x, _, z]| { x.hypot(z) > 400_000.0 }));
        assert!(faces
            .iter()
            .flat_map(|face| face.positions)
            .any(|p| p[1] > 50_000.));
    }

    #[test]
    fn a_port_structure_is_fitted_into_its_envelope_and_never_enlarged() {
        // Hope's hall: 1.2 km wide, 295 m tall, 1.3 km deep, in millimetres.
        let hall = [[0.0, 0.0, 0.0], [1_196_000.0, 295_000.0, 1_327_000.0]];
        let scale = envelope_scale(hall, IDENTITY, HALL_LIMIT);
        assert!((scale - 320_000.0 / 1_327_000.0).abs() < 1.0e-6, "{scale}");

        // A 100 m shed is already inside the ordinary envelope.
        let shed = [[0.0; 3], [100_000.0; 3]];
        assert_eq!(envelope_scale(shed, IDENTITY, STRUCTURE_LIMIT), 1.0);

        // The layout may already draw a piece four times its model size; the
        // height limit (100 m) then binds first.
        let four = IDENTITY.map(|row| row.map(|v| v * 4.0));
        let scale = envelope_scale(shed, four, STRUCTURE_LIMIT);
        assert!((scale - 0.25).abs() < 1.0e-6, "{scale}");
    }

    #[test]
    fn pads_ground_and_furniture_keep_their_size() {
        for model in [29, 83, 273, 282, 459, 235] {
            assert!(crate::modern_town::keeps_native_size(model), "{model}");
        }
        for model in [271, 304, 393, 418, GLASS_DOME] {
            assert!(!crate::modern_town::keeps_native_size(model), "{model}");
        }
    }

    /// Local only: `FFE_WORLD_CACHE=<data.bin> FFED3D_DIR=<ffed3d> cargo test
    /// -p ffe-rs --lib a_planned_surface_port_is_compact -- --ignored --nocapture`.
    #[test]
    #[ignore = "Local-only: needs the content cache (FFE_WORLD_CACHE) and FFED3D_DIR"]
    fn a_planned_surface_port_is_compact() {
        let cache = ffe_content::read(
            &std::fs::read(std::env::var_os("FFE_WORLD_CACHE").unwrap()).unwrap(),
        )
        .unwrap();
        let viewer = crate::model_viewer::ModelViewer::new(&cache).unwrap();
        let nav = crate::navigation::Navigator::new_game(&cache, 0).unwrap();
        let docked = nav.docked.unwrap();
        let port = nav.bodies[docked].clone();
        // F650 pads in the port's own frame, metres.
        let pads: Vec<[f64; 2]> = (0..=port.bays)
            .filter_map(|bay| nav.precise_pad_point(docked, bay))
            .map(|pad| {
                [0, 2].map(|axis| {
                    (0..3)
                        .map(|k| port.orientation[axis][k] * (pad[k] - port.position[k]) as f64)
                        .sum::<f64>()
                        / 1000.0
                })
            })
            .collect();
        let character = nav.character();
        let plan = ffe_core::port_plan::plan(&ffe_core::port_plan::Profile {
            seed: port.seed,
            band: nav.population_band(),
            character: &character,
            tier: character.tier(),
            airless: false,
            pads: &pads,
        });
        eprintln!(
            "planned {} lots, {} holds for {} pads",
            plan.lots.len(),
            plan.holds.len(),
            pads.len()
        );
        for pad in &pads {
            assert!(
                plan.holds.iter().any(|[low, high]| low[0] <= pad[0]
                    && low[1] <= pad[1]
                    && high[0] >= pad[0]
                    && high[1] >= pad[1]),
                "pad {pad:?} is not held"
            );
        }
        let root = Replacement {
            model: port.model,
            animation_word: 0,
            facility: true,
            rows: IDENTITY,
            origin: [0.0; 3],
        };
        let (parts, ground, fallback, _) =
            planned_parts(root, &viewer, port.seed, &plan, false, &[]);
        assert!(plan
            .lots
            .iter()
            .any(|lot| lot.role == Role::Hall && ground.iter().any(|yard| yard.at == lot.at)));
        assert!(fallback
            .iter()
            .filter(|lot| lot.role != Role::Tower)
            .all(|lot| ground.iter().any(|yard| yard.at == lot.at)));
        let yards = crate::modern_floor::port_yards(
            ground.iter(),
            ffe_core::settlement::Climate::Temperate,
            character.tier(),
            f64::from(GENERATED_APRON_HEIGHT_MM) * 0.001,
        );
        assert!(!yards.is_empty());
        assert!(yards
            .iter()
            .flat_map(|yard| &yard.mesh.vertices)
            .all(|vertex| {
                (vertex.position[1] * 1000.0 - GENERATED_APRON_HEIGHT_MM).abs() < 0.1
            }));
        let mut whole = [[f64::INFINITY; 3], [f64::NEG_INFINITY; 3]];
        for piece in &parts {
            let [low, high] = viewer
                .find(piece.model)
                .and_then(|model| model.bounds())
                .unwrap();
            let base = point(
                *piece,
                [(low[0] + high[0]) * 0.5, low[1], (low[2] + high[2]) * 0.5],
            );
            assert!((base[1] - GENERATED_APRON_HEIGHT_MM).abs() < 0.1);
            assert!(plan.lots.iter().any(|lot| {
                (f64::from(base[0]) * 0.001 - lot.at[0]).abs() < 0.001
                    && (f64::from(base[2]) * 0.001 - lot.at[1]).abs() < 0.001
            }));
            for k in 0..3 {
                assert!(
                    f64::from((high[k] - low[k]) * length(piece.rows[k])) / 1000.0 <= 320.001,
                    "model {} is too big on axis {k}",
                    piece.model
                );
            }
            for corner in 0..8 {
                let local: [f32; 3] = std::array::from_fn(|k| {
                    if corner >> k & 1 == 0 {
                        low[k]
                    } else {
                        high[k]
                    }
                });
                let at: [f64; 3] = std::array::from_fn(|axis| {
                    f64::from(
                        piece.origin[axis]
                            + (0..3).map(|k| local[k] * piece.rows[k][axis]).sum::<f32>(),
                    ) / 1000.0
                });
                for k in 0..3 {
                    whole[0][k] = whole[0][k].min(at[k]);
                    whole[1][k] = whole[1][k].max(at[k]);
                }
            }
        }
        let span: [f64; 3] = std::array::from_fn(|k| whole[1][k] - whole[0][k]);
        eprintln!(
            "planned port extent {:.0} x {:.0} x {:.0} m",
            span[0], span[1], span[2]
        );
        assert!(span.iter().all(|&v| v < 2_500.0), "{span:?}");
    }

    /// Local only: `FFE_WORLD_CACHE=<data.bin> FFED3D_DIR=<ffed3d> cargo test
    /// -p ffe-rs --lib a_surface_ports_structures_fit_their_envelopes -- --ignored --nocapture`.
    #[test]
    #[ignore = "Local-only: needs the content cache (FFE_WORLD_CACHE) and FFED3D_DIR"]
    fn a_surface_ports_structures_fit_their_envelopes() {
        let cache = ffe_content::read(
            &std::fs::read(std::env::var_os("FFE_WORLD_CACHE").unwrap()).unwrap(),
        )
        .unwrap();
        let viewer = crate::model_viewer::ModelViewer::new(&cache).unwrap();
        let nav = crate::navigation::Navigator::new_game(&cache, 0).unwrap();
        let port = nav.bodies[nav.docked.unwrap()].clone();
        eprintln!(
            "port {} model {} seed {} on {}",
            port.name,
            port.model,
            port.seed,
            nav.bodies[port.parent.unwrap()].name
        );
        let root = Replacement {
            model: port.model,
            animation_word: 0,
            facility: true,
            rows: IDENTITY,
            origin: [0.0; 3],
        };
        if let Some([low, high]) = viewer.find(root.model).and_then(|model| model.bounds()) {
            eprintln!(
                "  root own mesh {:.0} x {:.0} x {:.0} m",
                f64::from(high[0] - low[0]) / 1000.0,
                f64::from(high[1] - low[1]) / 1000.0,
                f64::from(high[2] - low[2]) / 1000.0
            );
        }
        let (parts, _) = surface_parts(root, &viewer, port.seed, false, true, false, false);
        let mut whole = [[f64::INFINITY; 3], [f64::NEG_INFINITY; 3]];
        for piece in &parts {
            let Some([low, high]) = viewer.find(piece.model).and_then(|model| model.bounds())
            else {
                continue;
            };
            if let Some(limit) = envelope(piece.model) {
                let scale = envelope_scale([low, high], piece.rows, limit);
                assert!(
                    scale > 0.999_9,
                    "model {} is {scale} of its envelope",
                    piece.model
                );
            }
            for corner in 0..8 {
                let local: [f32; 3] = std::array::from_fn(|k| {
                    if corner >> k & 1 == 0 {
                        low[k]
                    } else {
                        high[k]
                    }
                });
                let at: [f64; 3] = std::array::from_fn(|axis| {
                    f64::from(
                        piece.origin[axis]
                            + (0..3).map(|k| local[k] * piece.rows[k][axis]).sum::<f32>(),
                    ) / 1000.0
                });
                for k in 0..3 {
                    whole[0][k] = whole[0][k].min(at[k]);
                    whole[1][k] = whole[1][k].max(at[k]);
                }
            }
        }
        let span: [f64; 3] = std::array::from_fn(|k| whole[1][k] - whole[0][k]);
        eprintln!(
            "  fitted port extent {:.0} x {:.0} x {:.0} m (x {:.0}..{:.0}, z {:.0}..{:.0})",
            span[0], span[1], span[2], whole[0][0], whole[1][0], whole[0][2], whole[1][2]
        );
        assert!(span.iter().all(|&v| v < 6_000.0), "{span:?}");
    }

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
    fn every_bay_gets_a_board_off_axis_even_when_the_view_is_blocked() {
        let root = Replacement {
            model: 86,
            animation_word: 0,
            facility: true,
            rows: IDENTITY,
            origin: [10_000.0, 0.0, 20_000.0],
        };
        let pads = [[510_000.0, 0.0, 20_000.0], [10_000.0, 0.0, -480_000.0]];
        let obstacles = [BoardObstacle {
            centre: [500_000.0, 0.0, 140_000.0],
            axes: [[1.0, 0.0], [0.0, 1.0]],
            half: [55_000.0, 30_000.0],
        }];
        let boards = welcome_boards(root, &pads, &obstacles, 1.0);
        assert_eq!(boards.len(), pads.len());
        for (board, pad) in boards.iter().zip(pads) {
            let (dx, dz) = (board.origin[0] - pad[0], board.origin[2] - pad[2]);
            assert!((BOARD_STAND - 1.0..=BOARD_REACH + 1.0).contains(&dx.hypot(dz)));
            assert!((15.0..=29.0).contains(&dx.abs().atan2(dz).to_degrees()));
            assert!(board.rows[2][0] * dx + board.rows[2][2] * dz < 0.0);
        }
        let [x, _, z] = port_local(root, boards[0].origin);
        assert!(!segment_hits(&obstacles[0], [500_000.0, 0.0], [x, z]));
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
            generated_lots: 0,
            pads: vec![[0.0; 3]],
            pavement: None,
            seed: 8,
            structures: Vec::new(),
            shapes: Vec::new(),
            dome: None,
            plinths: vec![Plinth {
                owner: 1,
                faces: vec![[[0.0; 3], [0.0, 9e4, 0.0], [9e4, 9e4, 0.0], [9e4, 0.0, 0.0]]],
            }],
            holds: Vec::new(),
        };
        let drawn = |authored: &[usize]| {
            let mut triangles = Vec::new();
            draw(
                root,
                &geometry,
                &children,
                authored,
                &mut triangles,
                &mut Vec::new(),
                &mut PavementCache::default(),
                None,
                &mut Vec::new(),
                0.,
            );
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
        let (parts, _) = surface_parts(root, &viewer, port.seed, false, true, false, false);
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
        let mut triangles = Vec::new();
        let mut mesh = Mesh {
            pose: part(root, TOWER_HILL, [0.0; 3], IDENTITY),
            faces: &mut triangles,
        };
        assert!(mesh.tower_hill(&mound.faces, false));
        assert!(triangles.len() > mound.faces.len() * 20);
        assert!(triangles
            .iter()
            .all(|face| face.positions.iter().all(|p| p[1] <= top)));
        assert!(triangles
            .iter()
            .any(|face| face.positions[0] == [0.0, top, 0.0]));
        assert!(triangles
            .iter()
            .any(|face| face.positions.iter().any(|p| p[1] < 0.0)));
        assert!(triangles
            .iter()
            .any(|face| face.normals.is_some_and(|n| n[0] != n[1])));

        triangles.clear();
        let mut mesh = Mesh {
            pose: part(root, TOWER_HILL, [0.0; 3], IDENTITY),
            faces: &mut triangles,
        };
        assert!(mesh.tower_hill(&mound.faces, true));
        assert!(triangles
            .iter()
            .any(|face| face.positions[0] == [0.0, top, 0.0]));
        assert!(triangles
            .iter()
            .any(|face| face.positions.iter().any(|p| p[1] > top)));
    }

    #[test]
    #[ignore = "Local-only: needs the content cache (FFE_WORLD_CACHE)"]
    fn raised_station_faces_keep_triangles() {
        let cache = ffe_content::read(
            &std::fs::read(std::env::var_os("FFE_WORLD_CACHE").unwrap()).unwrap(),
        )
        .unwrap();
        let viewer = crate::model_viewer::ModelViewer::new(&cache).unwrap();
        let has_triangle = (246..=427)
            .filter_map(|index| viewer.find(index))
            .filter(|model| {
                ffe_core::model_commands::decode(model.commands(), model.vertex_count)
                    .is_ok_and(|program| program.faces.iter().any(|face| face.vertices.len() == 3))
            })
            .flat_map(raised_faces)
            .any(|[a, b, c, d]| a != b && b != c && a != c && c == d);
        assert!(
            has_triangle,
            "surface station models include a raised triangle"
        );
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
            generated_lots: 0,
            pads: vec![[0.0; 3]],
            pavement: None,
            seed: 8,
            structures: Vec::new(),
            shapes: Vec::new(),
            dome: None,
            plinths: Vec::new(),
            holds: Vec::new(),
        };
        let tiles = [2, 3, 4, 5, 6, 7, 8];
        let mut triangles = Vec::new();
        draw(
            root,
            &geometry,
            &children,
            &tiles,
            &mut triangles,
            &mut Vec::new(),
            &mut PavementCache::default(),
            None,
            &mut Vec::new(),
            0.,
        );
        assert!(triangles
            .iter()
            .flat_map(|face| face.positions)
            .any(|p| p[1] > 30_000.0));

        triangles.clear();
        draw(
            root,
            &geometry,
            &children,
            &[1],
            &mut triangles,
            &mut Vec::new(),
            &mut PavementCache::default(),
            None,
            &mut Vec::new(),
            0.,
        );
        assert!(triangles
            .iter()
            .flat_map(|face| face.positions)
            .all(|p| p[1] <= 120.0));
    }

    #[test]
    #[ignore = "Local-only: needs the content cache (FFE_WORLD_CACHE) and FFED3D_DIR"]
    fn hope_keeps_its_authored_skyline() {
        let cache = ffe_content::read(
            &std::fs::read(std::env::var_os("FFE_WORLD_CACHE").unwrap()).unwrap(),
        )
        .unwrap();
        let viewer = crate::model_viewer::ModelViewer::new(&cache).unwrap();
        let nav = crate::navigation::Navigator::new_game(&cache, 0).unwrap();
        let port = &nav.bodies[nav.docked.unwrap()];
        assert_eq!(port.name, "Old Blackelk");
        let (state, _) = crate::boot::new_commander(&cache, &nav).unwrap();
        let axes = crate::camera::ship_axes(&state);
        let ship = state
            .position
            .map(|v| v * crate::original_flight::UNITS_PER_FLIGHT_UNIT);
        let root = Replacement {
            model: port.model,
            animation_word: 0,
            facility: true,
            rows: IDENTITY,
            origin: [0.0; 3],
        };
        let parts: Vec<_> = hope_skyline_parts(root, &viewer, port.seed).collect();
        let shapes = surface_shapes(root, &parts, &viewer, false);
        let art = std::path::PathBuf::from(std::env::var_os("FFED3D_DIR").unwrap());
        let mut art = crate::ffed3d::Models::new(&art);
        let original = town_pieces(&viewer, port.model, port.seed);
        let project = |piece: &crate::modern_town::Piece| {
            let offset: [f64; 3] = std::array::from_fn(|k| {
                port.position[k] as f64 - ship[k]
                    + (0..3)
                        .map(|axis| port.orientation[axis][k] * f64::from(piece.at[axis]))
                        .sum::<f64>()
            });
            let [x, _, z] = axes.map(|axis| (0..3).map(|k| axis[k] * offset[k]).sum::<f64>());
            (x, z)
        };
        for (model, horizontal, apparent_height) in [
            (396, -1.00_f64, 0.45_f64),
            (401, -0.16, 0.40),
            (304, 0.33, 0.58),
        ] {
            let (piece, z) = original
                .iter()
                .filter(|piece| piece.model == model)
                .find_map(|piece| {
                    let (x, z) = project(piece);
                    (z > 0.0 && (x / z - horizontal).abs() < 0.04).then_some((piece, z))
                })
                .unwrap_or_else(|| panic!("model {model} is outside its expected view"));
            let (index, placed) = parts
                .iter()
                .enumerate()
                .find(|(_, placed)| placed.model == model && placed.origin == piece.at)
                .unwrap();
            if model == 304 {
                assert!(shapes.iter().any(|(owner, _)| *owner == index + 1));
            } else {
                assert!(art.mesh(model).is_some(), "missing FFED3D model {model}");
            }
            assert_eq!(placed.origin, piece.at);
            assert_eq!(placed.rows, piece.rows);
            let [low, high] = viewer.find(model).unwrap().bounds().unwrap();
            let height = f64::from((high[1] - low[1]) * length(placed.rows[1]));
            assert!(height / z > apparent_height, "model {model}");
        }

        assert_eq!(port.model, 86);
        assert_eq!(port.bays + 1, 2);
        let pads: Vec<_> = (0..=port.bays)
            .map(|bay| {
                let pad = nav
                    .precise_pad_point(nav.docked.unwrap(), bay.into())
                    .unwrap();
                std::array::from_fn(|axis| {
                    (0..3)
                        .map(|k| (pad[k] - port.position[k]) as f64 * port.orientation[axis][k])
                        .sum::<f64>() as f32
                })
            })
            .collect();
        let obstacles = board_obstacles(&viewer, root, &parts);
        for forward in [1.0, -1.0] {
            let boards = welcome_boards(root, &pads, &obstacles, forward);
            for [px, _, pz] in pads.iter().copied() {
                assert!(boards.iter().any(|board| {
                    let [x, _, z] = board.origin;
                    (15.0..=29.0).contains(&(x - px).abs().atan2((z - pz) * forward).to_degrees())
                        && obstacles
                            .iter()
                            .all(|obstacle| !segment_hits(obstacle, [px, pz], [x, z]))
                }));
            }
        }
    }

    /// Local only: `FFE_WORLD_CACHE=<data.bin> FFED3D_DIR=<ffed3d> cargo test
    /// -p ffe-rs --lib siroccos_biodomes_stand_where_classic_has_them -- --ignored`.
    #[test]
    #[ignore = "Local-only: needs the content cache (FFE_WORLD_CACHE) and FFED3D_DIR"]
    fn siroccos_biodomes_stand_where_classic_has_them() {
        let cache = ffe_content::read(
            &std::fs::read(std::env::var_os("FFE_WORLD_CACHE").unwrap()).unwrap(),
        )
        .unwrap();
        let viewer = crate::model_viewer::ModelViewer::new(&cache).unwrap();
        let nav = crate::navigation::Navigator::new_game(&cache, 1).unwrap();
        let index = nav.docked.unwrap();
        let port = nav.bodies[index].clone();
        assert_eq!(port.name, "Sirocco Station");
        let mut original: Vec<_> = town_pieces(&viewer, port.model, port.seed)
            .into_iter()
            .filter(|piece| piece.model == GLASS_DOME)
            .collect();
        assert_eq!(original.len(), 2, "Sirocco has two authored biodomes");
        original.sort_by(|a, b| a.at[0].total_cmp(&b.at[0]));
        let assets = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
        let art = crate::art_source::ArtSource::Folder(assets);
        crate::modern_props::install(&art);
        let dome = viewer.glass_dome.as_deref().unwrap();
        let [low, high] = dome.bounds.map(|p| p.map(|v| v as f32));
        let middle = [0, 2].map(|k| (high[k] + low[k]) * 0.5);
        let radius = [0, 2].map(|k| (high[k] - low[k]) * 0.5);
        let pose = Replacement {
            model: GLASS_DOME,
            animation_word: 0,
            facility: true,
            rows: IDENTITY,
            origin: [0.0; 3],
        };
        let buildings: Vec<_> = biodome_buildings(dome, pose, port.seed).collect();
        assert_eq!(buildings.len(), 13, "twelve building lots and the park");
        for building in buildings {
            for vertex in &building.mesh.vertices {
                let p: [f32; 3] = std::array::from_fn(|axis| {
                    building.origin[axis]
                        + (0..3)
                            .map(|k| vertex.position[k] * building.rows[k][axis])
                            .sum::<f32>()
                });
                let x = (p[0] - middle[0]) / radius[0];
                let y = (p[1] - low[1]) / (high[1] - low[1]);
                let z = (p[2] - middle[1]) / radius[1];
                assert!(x * x + y * y + z * z < 0.90, "{:?}", [x, y, z]);
            }
        }
        let pads_mm: Vec<[f64; 2]> = (0..=port.bays)
            .filter_map(|bay| nav.precise_pad_point(index, bay))
            .map(|pad| {
                let offset: [f64; 3] = std::array::from_fn(|k| (pad[k] - port.position[k]) as f64);
                [0, 2].map(|axis| {
                    let row = port.orientation[axis];
                    (0..3).map(|k| row[k] * offset[k]).sum()
                })
            })
            .collect();
        // The plan works in metres; the boards in the port's millimetres.
        let pads: Vec<[f64; 2]> = pads_mm
            .iter()
            .map(|pad| [pad[0] / 1000.0, pad[1] / 1000.0])
            .collect();
        let character = nav.character();
        let plan = ffe_core::port_plan::plan(&ffe_core::port_plan::Profile {
            seed: port.seed,
            band: nav.population_band(),
            character: &character,
            tier: character.tier(),
            airless: false,
            pads: &pads,
        });
        let root = Replacement {
            model: port.model,
            animation_word: 0,
            facility: true,
            rows: IDENTITY,
            origin: [0.0; 3],
        };
        let (planned, _, _, _) = planned_parts(root, &viewer, port.seed, &plan, false, &[]);
        let mut placed: Vec<_> = planned
            .iter()
            .filter(|part| part.model == GLASS_DOME)
            .collect();
        placed.sort_by(|a, b| a.origin[0].total_cmp(&b.origin[0]));
        assert_eq!(placed.len(), original.len(), "one Modern dome per original");
        for (placed, original) in placed.iter().zip(&original) {
            assert_eq!(placed.origin, original.at);
            assert_eq!(placed.rows, original.rows);
        }
        // Every pad has a board inside the view and a clear line to it.
        let pad3: Vec<[f32; 3]> = pads_mm
            .iter()
            .map(|pad| [pad[0] as f32, 0.0, pad[1] as f32])
            .collect();
        let obstacles = board_obstacles(&viewer, root, &planned);
        let boards = welcome_boards(root, &pad3, &obstacles, 1.0);
        for pad in &pad3 {
            let seen = boards.iter().any(|board| {
                let at = board.origin;
                let (dx, dz) = (at[0] - pad[0], at[2] - pad[2]);
                (BOARD_STAND - 1.0..=BOARD_REACH + 1.0).contains(&dx.hypot(dz))
                    && (15.0..=29.0).contains(&dx.abs().atan2(dz).to_degrees())
                    && obstacles
                        .iter()
                        .all(|obstacle| !segment_hits(obstacle, [pad[0], pad[2]], [at[0], at[2]]))
            });
            assert!(seen, "no welcome board in clear view of pad {pad:?}");
        }
        // The spawn view faces the two Classic biodomes: both lie ahead of the
        // parked ship (the source heading, no F997 half-turn at Ross 154).
        let (state, _) = crate::boot::new_commander(&cache, &nav).unwrap();
        let forward = crate::camera::ship_axes(&state)[2];
        let ship = state
            .position
            .map(|v| v * crate::original_flight::UNITS_PER_FLIGHT_UNIT);
        for dome in &original {
            let world: [f64; 3] = std::array::from_fn(|k| {
                port.position[k] as f64
                    + (0..3)
                        .map(|axis| port.orientation[axis][k] * f64::from(dome.at[axis]))
                        .sum::<f64>()
            });
            let ahead: f64 = (0..3).map(|k| (world[k] - ship[k]) * forward[k]).sum();
            assert!(ahead > 0.0, "dome behind the spawn: {ahead:.0} mm");
        }
    }
}
