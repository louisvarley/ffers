//! The indexed cube sphere used when relief is smaller than a screen pixel.

use super::{length, Point, TileId, TileMesh};
use ffe_render::{MeshInstance, MeshVertex, StaticMesh};
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OrbitalBody {
    pub centre: Point,
    pub radius: f64,
    pub rows: [Point; 3],
    pub light: [f32; 3],
    pub colour: [u8; 3],
    pub seed: u32,
    /// The two in-plane axes of the original ring child, if it was selected.
    pub ring_axes: Option<[Point; 2]>,
}

#[derive(Default)]
pub(crate) struct OrbitalMeshes {
    meshes: HashMap<(u32, [u8; 3]), [Arc<StaticMesh>; 6]>,
    /// The real Earth's globe: finer, and coloured by the real map.
    earth: Option<Vec<Arc<StaticMesh>>>,
}

/// The tiles each face of the real Earth's globe is cut into, along a side.
const EARTH_TILES: u32 = 8;

/// The real Earth as a globe of small tiles, each vertex coloured by the map.
fn earth_globe() -> Vec<Arc<StaticMesh>> {
    let mut globe = Vec::new();
    for root in TileId::roots() {
        for x in 0..EARTH_TILES {
            for y in 0..EARTH_TILES {
                let id = TileId {
                    face: root.face,
                    level: EARTH_TILES.trailing_zeros() as u8,
                    x,
                    y,
                };
                let tile = TileMesh::sample(id, |_| Some(1.0)).expect("unit cube sphere");
                let vertices = tile
                    .vertices
                    .iter()
                    .map(|position| {
                        let radial: Point =
                            std::array::from_fn(|k| tile.anchor[k] + f64::from(position[k]));
                        let unit = radial.map(|v| v / length(radial));
                        let [r, g, b] = ffe_core::earth::map().colour(unit);
                        MeshVertex {
                            position: radial.map(|v| v as f32),
                            landscape: -3.0,
                            normal: unit.map(|v| v as f32),
                            uv: [0.0; 2],
                            colour: [
                                f32::from(r) / 255.0,
                                f32::from(g) / 255.0,
                                f32::from(b) / 255.0,
                                1.0,
                            ],
                            canopy: 0.0,
                            terrain_y: 0.0,
                            relief: [0.0; 3],
                        }
                    })
                    .collect();
                globe.push(Arc::new(StaticMesh {
                    vertices,
                    bounds: [[-1.0; 3], [1.0; 3]],
                }));
            }
        }
    }
    globe
}

impl OrbitalMeshes {
    pub fn draw(
        &mut self,
        body: OrbitalBody,
        map: u32,
        tint: [u8; 3],
        model: u32,
    ) -> Vec<MeshInstance> {
        if ffe_core::earth::applies(body.seed) {
            let rows = body.rows.map(|row| row.map(|v| (v * body.radius) as f32));
            let globe = self.earth.get_or_insert_with(earth_globe);
            return globe
                .iter()
                .map(|mesh| MeshInstance {
                    mesh: mesh.clone(),
                    rows,
                    origin: body.centre.map(|v| v as f32),
                    map,
                    landscaping: None,
                    opacity: 1.0,
                    shadow_only: false,
                    woodland: None,
                    geology: None,
                    relief_weight: 0.0,
                    windows: 0,
                    indices: Some(TileMesh::indices()),
                })
                .collect();
        }
        let key = (body.seed, tint);
        if self.meshes.len() >= 32 && !self.meshes.contains_key(&key) {
            self.meshes.clear();
        }
        let meshes = self.meshes.entry(key).or_insert_with(|| {
            let phase = f64::from(ffe_core::terrain::hash(body.seed)) / f64::from(u32::MAX)
                * std::f64::consts::TAU;
            TileId::roots().map(|id| {
                let tile = TileMesh::sample(id, |_| Some(1.0)).expect("unit cube sphere");
                let vertices = tile
                    .vertices
                    .into_iter()
                    .map(|position| {
                        let radial =
                            std::array::from_fn(|k| tile.anchor[k] + f64::from(position[k]));
                        let normal = radial.map(|v| (v / length(radial)) as f32);
                        let detail = 1.0
                            + 0.045
                                * (radial[0] * 14.0 + radial[1] * 19.0 + radial[2] * 11.0 + phase)
                                    .sin() as f32;
                        let [r, g, b] = tint.map(|v| f32::from(v) * detail / 255.0);
                        MeshVertex {
                            position: radial.map(|v| v as f32),
                            landscape: -3.0,
                            normal,
                            uv: [0.0; 2],
                            colour: [r, g, b, 1.0],
                            canopy: 0.0,
                            terrain_y: 0.0,
                            relief: [0.0; 3],
                        }
                    })
                    .collect();
                Arc::new(StaticMesh {
                    vertices,
                    bounds: [[-1.0; 3], [1.0; 3]],
                })
            })
        });
        let rows = body.rows.map(|row| row.map(|v| (v * body.radius) as f32));
        meshes
            .iter()
            .map(|mesh| MeshInstance {
                mesh: mesh.clone(),
                rows,
                origin: body.centre.map(|v| v as f32),
                map,
                landscaping: None,
                opacity: 1.0,
                shadow_only: false,
                woodland: None,
                geology: crate::modern_world::geology(model, body.seed, None),
                relief_weight: 0.0,
                windows: 0,
                indices: Some(TileMesh::indices()),
            })
            .collect()
    }
}
