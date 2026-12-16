//! Baked ambient occlusion for Modern's buildings.
//!
//! A building's own geometry and the ground under it shut out part of the sky: the foot of a wall,
//! a courtyard, a balcony's underside. That is worked out once, when the model is first loaded, by
//! firing a few rays from each vertex through a coarse voxel copy of the model, and folded into
//! the vertex colours. Drawing it costs nothing: the colours are there already.
//!
//! The meshes are Y-up with the ground at the lowest point. The result also dims direct light a
//! little where the surface is shut in, which is the price of keeping the shader unchanged; it is
//! kept gentle for that reason.

use ffe_render::MeshVertex;

/// How many cells the longest side of the model is cut into.
const CELLS: f32 = 28.0;
/// Rays per vertex, spread over the cosine-weighted hemisphere.
const RAYS: usize = 10;
/// How far a ray looks, as a share of the model's longest side.
const REACH: f32 = 0.45;

struct Grid {
    low: [f32; 3],
    cell: f32,
    dims: [usize; 3],
    solid: Vec<bool>,
    /// Below this height is the ground.
    ground: f32,
}

impl Grid {
    fn index(&self, p: [f32; 3]) -> Option<usize> {
        let mut at = [0usize; 3];
        for k in 0..3 {
            let v = ((p[k] - self.low[k]) / self.cell).floor();
            if v < 0.0 || v >= self.dims[k] as f32 {
                return None;
            }
            at[k] = v as usize;
        }
        Some((at[2] * self.dims[1] + at[1]) * self.dims[0] + at[0])
    }

    fn mark(&mut self, p: [f32; 3]) {
        if let Some(i) = self.index(p) {
            self.solid[i] = true;
        }
    }

    /// Whether a point is inside the ground or the model; `None` once it has left the grid.
    fn blocked(&self, p: [f32; 3]) -> Option<bool> {
        if p[1] <= self.ground {
            return Some(true);
        }
        self.index(p).map(|i| self.solid[i])
    }
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|k| a[k] - b[k])
}

fn length(a: [f32; 3]) -> f32 {
    a.iter().map(|v| v * v).sum::<f32>().sqrt()
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// The model's faces as solid cells.
fn voxelise(vertices: &[MeshVertex], low: [f32; 3], high: [f32; 3]) -> Grid {
    let extent = sub(high, low);
    let longest = extent.into_iter().fold(1.0e-6, f32::max);
    let cell = longest / CELLS;
    let pad = 2.0 * cell;
    let low = low.map(|v| v - pad);
    let dims = std::array::from_fn(|k| (((extent[k] + 2.0 * pad) / cell).ceil() as usize).max(1));
    let mut grid = Grid {
        low,
        cell,
        dims,
        solid: vec![false; dims[0] * dims[1] * dims[2]],
        ground: low[1] + pad + 0.35 * cell,
    };
    for face in vertices.chunks_exact(3) {
        let [a, b, c] = [face[0].position, face[1].position, face[2].position];
        let widest = length(sub(b, a))
            .max(length(sub(c, a)))
            .max(length(sub(c, b)));
        let steps = ((widest / (0.5 * cell)).ceil() as usize).clamp(1, 64);
        for i in 0..=steps {
            for j in 0..=steps - i {
                let (s, t) = (i as f32 / steps as f32, j as f32 / steps as f32);
                grid.mark(std::array::from_fn(|k| {
                    a[k] + (b[k] - a[k]) * s + (c[k] - a[k]) * t
                }));
            }
        }
    }
    grid
}

/// The hemisphere's rays about +Z: cosine-weighted, so nearly-overhead ones count most.
fn hemisphere() -> [[f32; 3]; RAYS] {
    std::array::from_fn(|k| {
        let u = (k as f32 + 0.5) / RAYS as f32;
        let (radius, height) = (u.sqrt(), (1.0 - u).sqrt());
        let turn = k as f32 * 2.399_963;
        [radius * turn.cos(), radius * turn.sin(), height]
    })
}

/// How much of the sky a point on a surface facing `normal` sees (0 shut in, 1 open).
fn visibility(
    grid: &Grid,
    rays: &[[f32; 3]; RAYS],
    at: [f32; 3],
    normal: [f32; 3],
    reach: f32,
) -> f32 {
    let n = length(normal);
    if n < 1.0e-6 {
        return 1.0;
    }
    let normal = normal.map(|v| v / n);
    // Any tangent frame will do.
    let helper = if normal[1].abs() < 0.9 {
        [0.0, 1.0, 0.0]
    } else {
        [1.0, 0.0, 0.0]
    };
    let tangent = cross(helper, normal);
    let tangent = tangent.map(|v| v / length(tangent));
    let bitangent = cross(normal, tangent);
    let start: [f32; 3] = std::array::from_fn(|k| at[k] + normal[k] * grid.cell * 1.2);
    let step = grid.cell * 0.6;
    let mut shut = 0.0;
    for ray in rays {
        let direction: [f32; 3] = std::array::from_fn(|k| {
            tangent[k] * ray[0] + bitangent[k] * ray[1] + normal[k] * ray[2]
        });
        let mut distance = step;
        while distance < reach {
            let p = std::array::from_fn(|k| start[k] + direction[k] * distance);
            match grid.blocked(p) {
                None => break,
                // Near things shut out more than far ones.
                Some(true) => {
                    shut += 1.0 - 0.6 * distance / reach;
                    break;
                }
                Some(false) => {}
            }
            distance += step;
        }
    }
    (1.0 - shut / RAYS as f32).clamp(0.0, 1.0)
}

/// Darken each vertex's colour by how shut in it is, by up to `strength` (0..1). `bounds` are the
/// mesh's own. Triangles are read three vertices at a time.
pub fn bake(vertices: &mut [MeshVertex], bounds: [[f32; 3]; 2], strength: f32) {
    if vertices.len() < 3 || strength <= 0.0 {
        return;
    }
    let grid = voxelise(vertices, bounds[0], bounds[1]);
    let longest = sub(bounds[1], bounds[0]).into_iter().fold(0.0, f32::max);
    let rays = hemisphere();
    let reach = longest * REACH;
    for vertex in vertices.iter_mut() {
        let open = visibility(&grid, &rays, vertex.position, vertex.normal, reach);
        let shade = 1.0 - strength * (1.0 - open);
        for channel in &mut vertex.colour[..3] {
            *channel *= shade;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vertex(position: [f32; 3], normal: [f32; 3]) -> MeshVertex {
        MeshVertex {
            position,
            landscape: 0.0,
            normal,
            uv: [0.0; 2],
            colour: [1.0; 4],
            canopy: 0.0,
            terrain_y: 0.0,
            relief: [0.0; 3],
        }
    }

    /// A box 10 wide, 10 deep and 10 tall on the ground at y = 0, as twelve triangles, with
    /// every vertex of a face pointing the way the face does.
    fn block() -> (Vec<MeshVertex>, [[f32; 3]; 2]) {
        let mut vertices = Vec::new();
        let mut quad = |corners: [[f32; 3]; 4], normal: [f32; 3]| {
            for t in [[0, 1, 2], [0, 2, 3]] {
                vertices.extend(t.map(|i| vertex(corners[i], normal)));
            }
        };
        let (x, y, z) = (10.0, 10.0, 10.0);
        quad(
            [[0.0, 0.0, 0.0], [x, 0.0, 0.0], [x, y, 0.0], [0.0, y, 0.0]],
            [0.0, 0.0, -1.0],
        );
        quad(
            [[0.0, 0.0, z], [x, 0.0, z], [x, y, z], [0.0, y, z]],
            [0.0, 0.0, 1.0],
        );
        quad(
            [[0.0, 0.0, 0.0], [0.0, 0.0, z], [0.0, y, z], [0.0, y, 0.0]],
            [-1.0, 0.0, 0.0],
        );
        quad(
            [[x, 0.0, 0.0], [x, 0.0, z], [x, y, z], [x, y, 0.0]],
            [1.0, 0.0, 0.0],
        );
        quad(
            [[0.0, y, 0.0], [x, y, 0.0], [x, y, z], [0.0, y, z]],
            [0.0, 1.0, 0.0],
        );
        (vertices, [[0.0; 3], [x, y, z]])
    }

    #[test]
    fn the_foot_of_a_wall_is_darker_than_its_top_and_a_roof_is_open() {
        let (mut vertices, bounds) = block();
        bake(&mut vertices, bounds, 0.5);
        let shade = |at: [f32; 3], facing: [f32; 3]| {
            vertices
                .iter()
                .find(|v| v.position == at && v.normal == facing)
                .unwrap()
                .colour[0]
        };
        let foot = shade([0.0, 0.0, 0.0], [0.0, 0.0, -1.0]);
        let top = shade([0.0, 10.0, 0.0], [0.0, 0.0, -1.0]);
        let roof = shade([0.0, 10.0, 0.0], [0.0, 1.0, 0.0]);
        assert!(foot < top - 0.05, "foot {foot}, top {top}");
        assert!(roof > 0.95, "roof {roof}");
        // Nothing goes darker than the strength allows, and alpha is left alone.
        assert!(vertices
            .iter()
            .all(|v| v.colour[0] >= 0.5 && v.colour[3] == 1.0));
    }

    #[test]
    fn a_courtyard_is_darker_than_the_open_side() {
        // The block with a second wall standing close to its +X face.
        let (mut vertices, _) = block();
        let near = 2.0;
        for (a, b, c) in [(0, 1, 2), (0, 2, 3)] {
            let wall = [
                [10.0 + near, 0.0, 0.0],
                [10.0 + near, 0.0, 10.0],
                [10.0 + near, 10.0, 10.0],
                [10.0 + near, 10.0, 0.0],
            ];
            vertices.extend([a, b, c].map(|i| vertex(wall[i], [-1.0, 0.0, 0.0])));
        }
        let bounds = [[0.0; 3], [10.0 + near, 10.0, 10.0]];
        bake(&mut vertices, bounds, 0.6);
        let at = |position: [f32; 3], normal: [f32; 3]| {
            vertices
                .iter()
                .find(|v| v.position == position && v.normal == normal)
                .unwrap()
                .colour[0]
        };
        let enclosed = at([10.0, 10.0, 0.0], [1.0, 0.0, 0.0]);
        let open = at([0.0, 10.0, 0.0], [-1.0, 0.0, 0.0]);
        assert!(enclosed < open - 0.05, "enclosed {enclosed}, open {open}");
    }

    #[test]
    fn an_empty_or_unwanted_bake_changes_nothing() {
        let (mut vertices, bounds) = block();
        let before: Vec<_> = vertices.iter().map(|v| v.colour).collect();
        bake(&mut vertices, bounds, 0.0);
        bake(&mut vertices[..2], bounds, 0.5);
        assert!(vertices.iter().map(|v| v.colour).eq(before));
    }
}
