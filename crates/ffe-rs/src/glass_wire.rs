//! Wireframes of the game's own models, for the glass dashboard's scan screen and ship bay.
//!
//! The model renderer keeps each drawn face's corners in view space. Rendering a model from the
//! six axis directions (so that every face is front-facing once) and turning those corners back
//! into the model's own frame gives its true outline, at any distance from the player. It only
//! reads the models; nothing here touches game state.

use crate::model_viewer::{AnimationInputs, Frame, ModelViewer};
use std::{collections::HashMap, sync::Arc};

/// A model's edges, centred and scaled so that its farthest corner is one unit out. The axes are
/// the model's: x right, y up, z forward.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Wire {
    pub points: Vec<[f32; 3]>,
    pub edges: Vec<(u32, u32)>,
}

/// The most edges a wireframe keeps (the longest ones), so a large starport stays readable.
const MOST_EDGES: usize = 700;

/// The views the model is drawn from: each is the model's three axes in view space.
const VIEWS: [[[f64; 3]; 3]; 6] = [
    [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
    [[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, -1.0]],
    [[0.0, 0.0, 1.0], [0.0, 1.0, 0.0], [-1.0, 0.0, 0.0]],
    [[0.0, 0.0, -1.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]],
    [[1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, -1.0, 0.0]],
    [[1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]],
];

/// Faces (and open lines) gathered in the model's frame.
#[derive(Default)]
struct Gathered {
    faces: Vec<Vec<[f64; 3]>>,
    lines: Vec<[[f64; 3]; 2]>,
}

fn gather(frame: &Frame, rows: [[f64; 3]; 3], origin: [f64; 3], out: &mut Gathered) {
    for solid in frame.solids.iter().flatten() {
        if solid.sprite.is_some() || solid.flame.is_some() {
            continue;
        }
        let points: Vec<[f64; 3]> = solid
            .views
            .iter()
            .map(|view| {
                let rel: [f64; 3] = std::array::from_fn(|i| f64::from(view[i]) - origin[i]);
                std::array::from_fn(|k| (0..3).map(|i| rel[i] * rows[k][i]).sum())
            })
            .collect();
        if solid.path {
            out.lines
                .extend(points.windows(2).map(|pair| [pair[0], pair[1]]));
        } else if let Some(loops) = &solid.outline {
            let mut at = 0;
            for &length in loops {
                if let Some(ring) = points.get(at..at + length) {
                    out.faces.push(ring.to_vec());
                }
                at += length;
            }
        } else {
            out.faces.push(points);
        }
    }
}

/// An edge's first face normal (none for an open line), whether another face turns away from
/// it, and how many faces share it.
type Edge = (Option<[f64; 3]>, bool, usize);

fn normal(face: &[[f64; 3]]) -> [f64; 3] {
    // Newell's sum, which holds for any planar polygon.
    let mut n = [0.0; 3];
    for i in 0..face.len() {
        let (a, b) = (face[i], face[(i + 1) % face.len()]);
        n[0] += (a[1] - b[1]) * (a[2] + b[2]);
        n[1] += (a[2] - b[2]) * (a[0] + b[0]);
        n[2] += (a[0] - b[0]) * (a[1] + b[1]);
    }
    let length = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
    if length > 0.0 {
        n.map(|c| c / length)
    } else {
        n
    }
}

/// Turn gathered faces into unique edges, leaving out the seams between faces in one plane.
fn edges_of(gathered: &Gathered) -> Wire {
    let mut low = [f64::INFINITY; 3];
    let mut high = [f64::NEG_INFINITY; 3];
    for point in gathered
        .faces
        .iter()
        .flatten()
        .chain(gathered.lines.iter().flatten())
    {
        for k in 0..3 {
            low[k] = low[k].min(point[k]);
            high[k] = high[k].max(point[k]);
        }
    }
    if !low[0].is_finite() {
        return Wire::default();
    }
    let all = || {
        gathered
            .faces
            .iter()
            .flatten()
            .chain(gathered.lines.iter().flatten())
    };
    let away = |p: &[f64; 3], centre: [f64; 3]| -> f64 {
        (0..3)
            .map(|k| (p[k] - centre[k]).powi(2))
            .sum::<f64>()
            .sqrt()
    };
    let mut centre: [f64; 3] = std::array::from_fn(|k| (low[k] + high[k]) / 2.0);
    let mut reach = all().map(|p| away(p, centre)).fold(0.0, f64::max);
    // A starport can have a few small pieces far from everything else, which would shrink the
    // rest to a speck: then frame the main body (the middle nine tenths) and drop the strays.
    let middle: [f64; 3] = std::array::from_fn(|k| {
        let mut values: Vec<f64> = all().map(|p| p[k]).collect();
        values.sort_by(f64::total_cmp);
        values[values.len() / 2]
    });
    let mut distances: Vec<f64> = all().map(|p| away(p, middle)).collect();
    distances.sort_by(f64::total_cmp);
    let body = distances[distances.len() * 9 / 10] * 1.15;
    let farthest = distances[distances.len() - 1];
    if body > 0.0 && farthest > body * 2.0 {
        centre = middle;
        reach = body;
    }
    let reach = reach.max(1e-9);
    let mut points: Vec<[f32; 3]> = Vec::new();
    let mut ids: HashMap<[i32; 3], u32> = HashMap::new();
    let mut id = |p: [f64; 3]| -> u32 {
        let unit: [f64; 3] = std::array::from_fn(|k| (p[k] - centre[k]) / reach);
        let key = unit.map(|c| (c * 250.0).round() as i32);
        *ids.entry(key).or_insert_with(|| {
            points.push(unit.map(|c| c as f32));
            points.len() as u32 - 1
        })
    };
    let mut edges: HashMap<(u32, u32), Edge> = HashMap::new();
    let mut seen = std::collections::HashSet::new();
    for face in &gathered.faces {
        let ring: Vec<u32> = face.iter().map(|p| id(*p)).collect();
        let mut sorted = ring.clone();
        sorted.sort_unstable();
        if !seen.insert(sorted) {
            continue;
        }
        let n = normal(face);
        for i in 0..ring.len() {
            let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
            if a == b {
                continue;
            }
            let entry = edges
                .entry((a.min(b), a.max(b)))
                .or_insert((Some(n), false, 0));
            if let Some(first) = entry.0 {
                let dot: f64 = (0..3).map(|k| first[k] * n[k]).sum();
                entry.1 |= dot.abs() < 0.998;
            }
            entry.2 += 1;
        }
    }
    for line in &gathered.lines {
        let (a, b) = (id(line[0]), id(line[1]));
        if a != b {
            edges.insert((a.min(b), a.max(b)), (None, true, 1));
        }
    }
    let near = |id: u32| points[id as usize].iter().map(|c| c * c).sum::<f32>() <= 1.3 * 1.3;
    let mut kept: Vec<(u32, u32)> = edges
        .into_iter()
        .filter(|(_, (_, creased, faces))| *faces < 2 || *creased)
        .map(|(edge, _)| edge)
        .filter(|&(a, b)| near(a) && near(b))
        .collect();
    let length = |&(a, b): &(u32, u32)| -> f32 {
        let (p, q) = (points[a as usize], points[b as usize]);
        (0..3).map(|k| (p[k] - q[k]).powi(2)).sum()
    };
    kept.sort_by(|a, b| length(b).total_cmp(&length(a)).then(a.cmp(b)));
    kept.truncate(MOST_EDGES);
    Wire {
        points,
        edges: kept,
    }
}

/// One face of a model, in the model's own frame, wound to face outwards.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelFace {
    pub corners: Vec<[f32; 3]>,
    pub colour: [u8; 3],
}

/// The faces model `index` draws, with the object word `state` (a starport's
/// door), for drawing its true shape where there is no replacement art.
pub fn faces_of(scene: &ModelViewer, index: u32, state: u16) -> Vec<ModelFace> {
    let Some(radius) = scene
        .find(index)
        .and_then(|model| model.radius())
        .filter(|radius| *radius > 0.0)
        .or_else(|| scene.model_radius(index).map(f64::from))
        .filter(|radius| *radius > 0.0)
    else {
        return Vec::new();
    };
    let inputs = AnimationInputs::original(0, state, &scene.shades());
    let origin = [0.0, 0.0, (radius * 6.0).min(1.0e9).trunc()];
    let mut found = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for rows in VIEWS {
        let Ok(frame) =
            scene.render_scene_with(index, rows, origin, scene.light_direction(), &inputs)
        else {
            continue;
        };
        for solid in frame.solids.iter().flatten() {
            if solid.sprite.is_some() || solid.flame.is_some() || solid.path {
                continue;
            }
            let views: Vec<[f64; 3]> = solid.views.iter().map(|v| v.map(f64::from)).collect();
            let lengths = solid.outline.clone().unwrap_or_else(|| vec![views.len()]);
            let mut at = 0;
            for length in lengths {
                let Some(ring) = views.get(at..at + length).filter(|ring| ring.len() > 2) else {
                    break;
                };
                at += length;
                // Seen from the eye, so its front is the side turned this way.
                let n = normal(ring);
                let towards: f64 = (0..3).map(|k| n[k] * ring[0][k]).sum();
                let mut corners: Vec<[f32; 3]> = ring
                    .iter()
                    .map(|view| {
                        let rel: [f64; 3] = std::array::from_fn(|i| view[i] - origin[i]);
                        std::array::from_fn(|k| {
                            (0..3).map(|i| rel[i] * rows[k][i]).sum::<f64>() as f32
                        })
                    })
                    .collect();
                if towards > 0.0 {
                    corners.reverse();
                }
                // The same face from another side, within the projection's rounding.
                let mut key: Vec<[i32; 3]> = corners
                    .iter()
                    .map(|c| c.map(|v| (f64::from(v) / (radius / 256.0)).round() as i32))
                    .collect();
                key.sort_unstable();
                if seen.insert(key) {
                    found.push(ModelFace {
                        corners,
                        colour: solid.rgb,
                    });
                }
            }
        }
    }
    found
}

/// The wireframe of model `index`, or `None` when the model draws no faces.
pub fn from_model(scene: &ModelViewer, index: u32) -> Option<Wire> {
    let radius = scene
        .find(index)?
        .radius()
        .filter(|r| *r > 0.0)
        .or_else(|| scene.model_radius(index).map(f64::from))
        .filter(|r| *r > 0.0)?;
    let inputs = AnimationInputs::original(0, 0, &scene.shades());
    let origin = [0.0, 0.0, (radius * 6.0).min(1.0e9).trunc()];
    let mut gathered = Gathered::default();
    for rows in VIEWS {
        if let Ok(frame) =
            scene.render_scene_with(index, rows, origin, scene.light_direction(), &inputs)
        {
            gather(&frame, rows, origin, &mut gathered);
        }
    }
    let wire = edges_of(&gathered);
    (!wire.edges.is_empty()).then_some(wire)
}

/// Wireframes already built, by model. Building draws the model six times, so each is kept.
#[derive(Default)]
pub struct Wires {
    built: HashMap<u32, Option<Arc<Wire>>>,
}

impl Wires {
    pub fn get(&mut self, scene: &ModelViewer, index: u32) -> Option<Arc<Wire>> {
        self.built
            .entry(index)
            .or_insert_with(|| from_model(scene, index).map(Arc::new))
            .clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_square_of_two_triangles_keeps_its_outline_and_loses_the_seam() {
        let gathered = Gathered {
            faces: vec![
                vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0]],
                vec![[0.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0]],
                // The same face again, as another view would draw it.
                vec![[1.0, 1.0, 0.0], [0.0, 0.0, 0.0], [1.0, 0.0, 0.0]],
            ],
            lines: Vec::new(),
        };
        let wire = edges_of(&gathered);
        assert_eq!(wire.points.len(), 4);
        assert_eq!(wire.edges.len(), 4);
        assert!(wire
            .points
            .iter()
            .all(|p| (p[0].hypot(p[1]) - 1.0).abs() < 1e-3));
    }

    #[test]
    fn nothing_drawn_is_an_empty_wire() {
        assert_eq!(edges_of(&Gathered::default()), Wire::default());
    }
}
