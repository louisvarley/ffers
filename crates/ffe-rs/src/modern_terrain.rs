//! Planet-fixed terrain tiles for Modern. Positions are measured in metres in
//! the body's rotating frame. Only the small offsets inside a tile use f32.

use crate::navigation::{self, Body, Kind};
use ffe_core::surface::{Hull, Mesh, Registers, Scene, Shape, SurfaceTools};
use ffe_core::terrain::Terrain;

mod bootstrap;
mod coast;
mod drainage;
mod geology_relief;
mod grading;
mod orbit;
mod renderer;
mod settling;
mod staged;
mod stream;
mod thames;
pub use coast::reclaimed;
pub use drainage::ViewRiver;
pub use orbit::OrbitalBody;
pub(crate) use orbit::OrbitalMeshes;
pub(crate) use renderer::ray_triangle;
pub use renderer::TerrainPose;
pub(crate) use renderer::{world_of, TerrainStreamer};
pub use settling::{Anchor, Field, Survey, Taken, SINK};
pub use staged::{Hill, StagedGround};
pub use stream::{SelectedTile, TileStream, TileView};

type Point = [f64; 3];
const CELLS: u32 = 16;
#[cfg(test)]
const SIDE: usize = CELLS as usize + 1;
const MM_PER_METRE: f64 = 1000.0;

/// The collision query, with its own scratch arena and no live physics state.
pub struct RadialSurface<'a> {
    tools: &'a SurfaceTools<'a>,
    terrain: Terrain<'a>,
    shape: Shape<'a>,
    body: Hull,
    probe: Hull,
    probe_radius: f64,
    accurate_earth: bool,
}

impl<'a> RadialSurface<'a> {
    pub fn new(body: &Body, tools: &'a SurfaceTools<'a>) -> Option<Self> {
        if !matches!(body.kind, Kind::Planet | Kind::Moon) || body.radius <= 0 {
            return None;
        }
        let accurate_earth = ffe_core::earth::applies(body.seed);
        let shape = tools.shapes.shape(body.model)?;
        let model = tools.shapes.model(body.model)?;
        let mut body = Hull::from_body(&navigation::landing_body(body, &model));
        if !body.complex {
            return None;
        }
        // F879 starts at the model's nominal radius, then moves most of the
        // way toward the returned surface before making its final query.
        let probe_radius = f64::from(model.radius_dword.checked_sub(1)?)
            * 2.0_f64.powi(model.scale + model.scale_offset - 8);
        if !probe_radius.is_finite() || probe_radius <= 0.0 {
            return None;
        }
        // Keep the scratch probe within the collision query's broad-phase
        // shell at every latitude, so it reaches the original height search.
        body.inner = 0;
        body.outer = body.outer.saturating_mul(2);
        let mut probe = body.clone();
        probe.parent = body.index;
        probe.rotating = 1;
        probe.complex = false;
        probe.inner = 0;
        probe.outer = 0;
        Some(Self {
            tools,
            terrain: Terrain::new(tools.terrain_table, tools.terrain_maps),
            shape,
            body,
            probe,
            probe_radius,
            accurate_earth,
        })
    }

    /// Radius of the land along a unit direction in the rotating body frame.
    pub fn radius(&mut self, direction: Point) -> Option<f64> {
        self.sample(direction).map(|(radius, _)| radius)
    }

    fn sample(&mut self, direction: Point) -> Option<(f64, Option<f32>)> {
        if direction.iter().any(|v| !v.is_finite()) {
            return None;
        }
        let outer = self.probe_radius;
        let first = self.query(direction, outer)?;
        let close = outer + (first - outer) * 0.875;
        self.terrain.capture_surface_height();
        let ground = self.query(direction, close)? / MM_PER_METRE;
        let shoreline = if self.accurate_earth {
            Some((ffe_core::earth::map().elevation(direction) / 2.0) as f32)
        } else {
            self.terrain.surface_height()
        };
        Some((ground, shoreline))
    }

    fn query(&mut self, direction: Point, radius: f64) -> Option<f64> {
        let position = direction.map(|v| (v * radius).round() as i64);
        let probe_shape = Shape {
            mesh: Mesh {
                vertices: &[],
                normals: &[],
                scale: 0,
                offset: 0,
            },
            stream: &[],
            back: &[],
        };
        let mut result = Registers {
            distance: i64::MAX,
            altitude: i64::MAX,
            ..Registers::default()
        };
        // A missed query may leave its feature layers set. Each tile sample
        // must be independent of previous queries, including misses.
        self.terrain.layers = Default::default();
        let mut scene = Scene {
            terrain: &mut self.terrain,
            shapes: self.tools.shapes,
            detail: self.tools.detail,
        };
        scene
            .hit(
                &mut result,
                &self.probe,
                &probe_shape,
                &self.body,
                &self.shape,
                position,
            )
            .ok()?;
        if result.altitude == i64::MAX || result.planet == 0 {
            return None;
        }
        let origin = length(position.map(|v| v as f64));
        let ground = origin - result.altitude as f64;
        (ground > 0.0 && ground < self.body.outer as f64).then_some(ground)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Face {
    PositiveX,
    NegativeX,
    PositiveY,
    NegativeY,
    PositiveZ,
    NegativeZ,
}

impl Face {
    pub const ALL: [Self; 6] = [
        Self::PositiveX,
        Self::NegativeX,
        Self::PositiveY,
        Self::NegativeY,
        Self::PositiveZ,
        Self::NegativeZ,
    ];

    fn cube(self, u: f64, v: f64) -> Point {
        match self {
            Self::PositiveX => [1.0, v, -u],
            Self::NegativeX => [-1.0, v, u],
            Self::PositiveY => [u, 1.0, -v],
            Self::NegativeY => [u, -1.0, v],
            Self::PositiveZ => [u, v, 1.0],
            Self::NegativeZ => [-u, v, -1.0],
        }
    }

    fn project([x, y, z]: Point) -> (Self, f64, f64) {
        let [ax, ay, az] = [x.abs(), y.abs(), z.abs()];
        if ax >= ay && ax >= az {
            if x > 0.0 {
                (Self::PositiveX, -z / ax, y / ax)
            } else {
                (Self::NegativeX, z / ax, y / ax)
            }
        } else if ay >= az {
            if y > 0.0 {
                (Self::PositiveY, x / ay, -z / ay)
            } else {
                (Self::NegativeY, x / ay, z / ay)
            }
        } else if z > 0.0 {
            (Self::PositiveZ, x / az, y / az)
        } else {
            (Self::NegativeZ, -x / az, y / az)
        }
    }
}

/// A tile key contains no camera state. Coordinates are in the face's quadtree.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TileId {
    pub face: Face,
    pub level: u8,
    pub x: u32,
    pub y: u32,
}

impl TileId {
    fn roots() -> [Self; 6] {
        Face::ALL.map(|face| Self {
            face,
            level: 0,
            x: 0,
            y: 0,
        })
    }

    fn children(self) -> [Self; 4] {
        std::array::from_fn(|i| Self {
            face: self.face,
            level: self.level + 1,
            x: self.x * 2 + (i & 1) as u32,
            y: self.y * 2 + (i >> 1) as u32,
        })
    }

    fn edge_neighbours(self) -> [Self; 4] {
        let width = f64::from(1u32 << self.level);
        let step = 2.0 / width;
        let u = (f64::from(self.x) + 0.5) * step - 1.0;
        let v = (f64::from(self.y) + 0.5) * step - 1.0;
        [(-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0)].map(|(dx, dy)| {
            let (face, u, v) = Face::project(self.face.cube(u + dx * step, v + dy * step));
            let cell = |coordinate: f64| {
                ((coordinate + 1.0) / step).floor().clamp(0.0, width - 1.0) as u32
            };
            Self {
                face,
                level: self.level,
                x: cell(u),
                y: cell(v),
            }
        })
    }

    fn contains(self, other: Self) -> bool {
        if self.face != other.face || self.level > other.level {
            return false;
        }
        let shift = other.level - self.level;
        self.x == other.x >> shift && self.y == other.y >> shift
    }

    fn coarser_neighbour(self, mut cover: impl Iterator<Item = Self>) -> Option<usize> {
        let edges = self.edge_neighbours();
        cover.position(|id| id.level < self.level && edges.iter().any(|&edge| id.contains(edge)))
    }

    fn covers(self, point: (Face, f64, f64)) -> bool {
        self.grid_position(point).is_some()
    }

    fn grid_position(self, point: (Face, f64, f64)) -> Option<[f64; 2]> {
        let (face, u, v) = point;
        let width = f64::from(1u32 << self.level);
        let column = (u + 1.0) * 0.5 * width - f64::from(self.x);
        let row = (v + 1.0) * 0.5 * width - f64::from(self.y);
        (self.face == face && (0.0..=1.0).contains(&column) && (0.0..=1.0).contains(&row))
            .then_some([column, row])
    }

    /// Even samples of a child edge have the exact same ray as its parent.
    /// The six faces also share their cube edges before normalisation.
    pub fn direction(self, column: u32, row: u32) -> Option<Point> {
        self.grid_direction(CELLS, column, row)
    }

    fn grid_direction(self, cells: u32, column: u32, row: u32) -> Option<Point> {
        if self.level > 24 || column > cells || row > cells {
            return None;
        }
        let width = 1 << self.level;
        if self.x >= width || self.y >= width {
            return None;
        }
        let coordinate =
            |tile, point| -1.0 + 2.0 * f64::from(tile * cells + point) / f64::from(width * cells);
        let ray = self
            .face
            .cube(coordinate(self.x, column), coordinate(self.y, row));
        let radius = length(ray);
        Some(ray.map(|v| v / radius))
    }
}

/// One cacheable mesh with a double-precision anchor and indexed local vertices.
#[derive(Debug, PartialEq)]
pub struct TileMesh {
    pub anchor: Point,
    pub vertices: Vec<[f32; 3]>,
    /// Original radial samples before the vertices are rebased and rounded.
    radii: Vec<f64>,
    normals: Vec<[f32; 3]>,
    shoreline: Vec<Option<f32>>,
    /// Conservative sphere about the anchor that holds the sampled vertices.
    bound: f64,
    /// Estimated geometric error in metres, derived from samples in this tile.
    error: f64,
    sample_errors: Vec<f32>,
    cells: u32,
}

impl TileMesh {
    pub fn sample(id: TileId, mut radius: impl FnMut(Point) -> Option<f64>) -> Option<Self> {
        Self::sample_surface(id, |ray| radius(ray).map(|radius| (radius, None)))
    }

    /// The span of one grid cell, metres: how far apart neighbouring samples
    /// of the surface are.
    pub fn cell(&self) -> f64 {
        let [a, b] = [self.vertices[0], self.vertices[1]].map(|v| v.map(f64::from));
        length(std::array::from_fn(|k| b[k] - a[k]))
    }

    fn sample_surface(
        id: TileId,
        surface: impl FnMut(Point) -> Option<(f64, Option<f32>)>,
    ) -> Option<Self> {
        Self::sample_grid(id, CELLS, surface)
    }

    fn sample_grid(
        id: TileId,
        cells: u32,
        mut surface: impl FnMut(Point) -> Option<(f64, Option<f32>)>,
    ) -> Option<Self> {
        let side = cells as usize + 1;
        let mut points = Vec::with_capacity(side * side);
        let mut radii = Vec::with_capacity(side * side);
        let mut shoreline = Vec::with_capacity(side * side);
        let mut normals = Vec::with_capacity(side * side);
        for row in 0..=cells {
            for column in 0..=cells {
                let ray = id.grid_direction(cells, column, row)?;
                let (height, sea) = surface(ray).filter(|(v, _)| v.is_finite() && *v > 0.0)?;
                let point = ray.map(|v| v * height);
                points.push(point);
                radii.push(height);
                shoreline.push(sea);
                normals.push(relief_normal(ray, point, height, &mut surface));
            }
        }
        let anchor = points[side * side / 2];
        let bound = points
            .iter()
            .map(|point| length(difference(*point, anchor)))
            .fold(0.0_f64, f64::max);
        // Compare each fine sample with the triangle it would lie on in a
        // half-resolution grid. This measures relief and sphere curvature.
        // A sampling floor keeps a quiet patch eligible for further refinement.
        let floor = bound / f64::from(cells * cells);
        let mut error = floor;
        let mut sample_errors = vec![floor as f32; side * side];
        for y in 0..side {
            for x in 0..side {
                let (a, b) = match (x & 1, y & 1) {
                    (1, 0) => ((x - 1, y), (x + 1, y)),
                    (0, 1) => ((x, y - 1), (x, y + 1)),
                    (1, 1) => ((x + 1, y - 1), (x - 1, y + 1)),
                    _ => continue,
                };
                let a = points[a.1 * side + a.0];
                let b = points[b.1 * side + b.0];
                let middle = std::array::from_fn(|k| 0.5 * (a[k] + b[k]));
                let deviation = length(difference(points[y * side + x], middle));
                sample_errors[y * side + x] = deviation.max(floor) as f32;
                error = error.max(deviation);
            }
        }
        let vertices = points
            .into_iter()
            .map(|point| std::array::from_fn(|k| (point[k] - anchor[k]) as f32))
            .collect();
        Some(Self {
            anchor,
            vertices,
            radii,
            normals,
            shoreline,
            bound,
            error,
            sample_errors,
            cells,
        })
    }

    fn surface_point(&self, id: TileId, index: usize) -> Option<Point> {
        let side = self.cells as usize + 1;
        let radius = *self.radii.get(index)?;
        id.grid_direction(self.cells, (index % side) as u32, (index / side) as u32)
            .map(|ray| ray.map(|v| v * radius))
    }

    /// Shared by every tile. Face orientation gives outward winding.
    pub fn indices() -> &'static [u16] {
        Self::indices_for_edges(0)
    }

    fn local_error(&self, face: &[u16]) -> f64 {
        let side = self.cells as usize + 1;
        let mut error: f32 = 0.0;
        for &index in face {
            let x = usize::from(index) % side;
            let y = usize::from(index) / side;
            for row in y.saturating_sub(1)..=(y + 1).min(side - 1) {
                for col in x.saturating_sub(1)..=(x + 1).min(side - 1) {
                    error = error.max(self.sample_errors[row * side + col]);
                }
            }
        }
        f64::from(error)
    }

    /// Collapse odd edge vertices where a neighbour is one level coarser.
    /// Bits are left, right, bottom and top in face coordinates.
    pub fn indices_for_edges(stitch_edges: u8) -> &'static [u16] {
        Self::grid_indices(CELLS, stitch_edges)
    }

    fn stitched_indices(&self, edges: u8) -> &'static [u16] {
        Self::grid_indices(self.cells, edges)
    }

    fn rim_vertex(cells: u16, edge: usize, n: u16) -> u16 {
        let side = cells + 1;
        match edge {
            0 => (cells - n) * side,
            1 => n * side + cells,
            2 => n,
            _ => cells * side + cells - n,
        }
    }

    /// The stitched surface plus a short downward rim. The rim covers the
    /// residual subpixel cracks from independently rebased GPU vertices.
    fn draw_indices(&self, edges: u8) -> &'static [u16] {
        type Patterns = std::sync::OnceLock<[Vec<u16>; 16]>;
        static DENSE: Patterns = Patterns::new();
        static SPARSE: Patterns = Patterns::new();
        let index = if self.cells == CELLS { &DENSE } else { &SPARSE };
        let cells = self.cells as u16;
        let side = cells + 1;
        &index.get_or_init(|| {
            std::array::from_fn(|mask| {
                let mut indices = Self::grid_indices(u32::from(cells), mask as u8).to_vec();
                for edge in 0..4 {
                    let step = if mask & (1 << edge) == 0 { 1 } else { 2 };
                    let rim = side * side + edge as u16 * side;
                    for n in (0..cells).step_by(step as usize) {
                        let a = Self::rim_vertex(cells, edge, n);
                        let b = Self::rim_vertex(cells, edge, n + step);
                        indices.extend([a, rim + n + step, b, a, rim + n, rim + n + step]);
                    }
                }
                indices
            })
        })[usize::from(edges & 15)]
    }

    fn grid_indices(cells: u32, stitch_edges: u8) -> &'static [u16] {
        type Patterns = std::sync::OnceLock<[Vec<u16>; 16]>;
        static DENSE: Patterns = Patterns::new();
        static SPARSE: Patterns = Patterns::new();
        let index = if cells == CELLS { &DENSE } else { &SPARSE };
        let side = cells as u16 + 1;
        &index.get_or_init(|| {
            std::array::from_fn(|edges| {
                let vertex = |index: u16| {
                    let x = index % side;
                    let y = index / side;
                    if y & 1 != 0
                        && ((x == 0 && edges & 1 != 0) || (x == cells as u16 && edges & 2 != 0))
                    {
                        index - side
                    } else if x & 1 != 0
                        && ((y == 0 && edges & 4 != 0) || (y == cells as u16 && edges & 8 != 0))
                    {
                        index - 1
                    } else {
                        index
                    }
                };
                let mut indices = Vec::with_capacity(cells as usize * cells as usize * 6);
                for y in 0..cells as u16 {
                    for x in 0..cells as u16 {
                        let a = y * side + x;
                        let c = a + side;
                        for triangle in [[a, a + 1, c], [c, a + 1, c + 1]] {
                            let [a, b, c] = triangle.map(vertex);
                            if a != b && a != c && b != c {
                                indices.extend([a, b, c]);
                            }
                        }
                    }
                }
                indices
            })
        })[usize::from(stitch_edges & 15)]
    }
}

/// Use the same body-space sample footprint on either side of a tile or cube
/// edge. A normal derived from the tile's own triangles changes with its LOD.
fn relief_normal(
    ray: Point,
    point: Point,
    radius: f64,
    surface: &mut impl FnMut(Point) -> Option<(f64, Option<f32>)>,
) -> [f32; 3] {
    let cross = |[ax, ay, az]: Point, [bx, by, bz]: Point| {
        [ay * bz - az * by, az * bx - ax * bz, ax * by - ay * bx]
    };
    let unit = |v: Point| v.map(|p| p / length(v));
    let axis = if ray[1].abs() < 0.8 {
        [0.0, 1.0, 0.0]
    } else {
        [1.0, 0.0, 0.0]
    };
    let east = unit(cross(axis, ray));
    let north = cross(ray, east);
    let offset = (32.0 / radius).min(0.02);
    let mut sample = |direction: Point| {
        let next = unit(std::array::from_fn(|k| ray[k] + offset * direction[k]));
        let (height, _) = surface(next)?;
        (height.is_finite() && height > 0.0).then(|| difference(next.map(|v| v * height), point))
    };
    let normal = sample(east)
        .zip(sample(north))
        .map(|(east, north)| cross(east, north))
        .filter(|v| length(*v) > 1.0e-6)
        .map_or(ray, unit);
    normal.map(|v| v as f32)
}

fn difference(a: Point, b: Point) -> Point {
    std::array::from_fn(|k| a[k] - b[k])
}

fn length(point: Point) -> f64 {
    point.iter().map(|v| v * v).sum::<f64>().sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relief_normals_agree_across_the_cube_and_at_different_lods() {
        let radius = |ray: Point| Some(6_000.0 + 1200.0 * ray[0] * ray[1] + 480.0 * ray[2]);
        let root = TileId::roots()[0];
        let tile = TileMesh::sample(root, radius).unwrap();
        let child = TileMesh::sample(root.children()[0], radius).unwrap();
        assert_eq!(tile.normals[0], child.normals[0]);
        assert_eq!(
            tile.surface_point(root, 0),
            child.surface_point(root.children()[0], 0)
        );
        let sample = root.direction(0, 0).unwrap();
        for face in TileId::roots().into_iter().skip(1) {
            let neighbour = TileMesh::sample(face, radius).unwrap();
            for (index, normal) in neighbour.normals.iter().enumerate() {
                let direction = face
                    .direction((index % SIDE) as u32, (index / SIDE) as u32)
                    .unwrap();
                if direction == sample {
                    assert_eq!(*normal, tile.normals[0]);
                    assert_eq!(
                        neighbour.surface_point(face, index),
                        tile.surface_point(root, 0)
                    );
                }
            }
        }
        let centre = tile.normals[SIDE * SIDE / 2];
        assert!(centre[0] > 0.9 && centre[1] < -0.1, "{centre:?}");
    }

    #[test]
    fn tile_edges_use_the_same_rays_across_faces_and_levels() {
        let root = TileId {
            face: Face::PositiveZ,
            level: 0,
            x: 0,
            y: 0,
        };
        let next = TileId {
            face: Face::PositiveX,
            ..root
        };
        let child = TileId {
            level: 1,
            x: 1,
            ..root
        };
        for row in 0..=CELLS {
            assert_eq!(root.direction(CELLS, row), next.direction(0, row));
        }
        for row in 0..=CELLS / 2 {
            assert_eq!(root.direction(CELLS, row), child.direction(CELLS, 2 * row));
        }
        let mesh = TileMesh::sample(root, |_| Some(6_000_000.0)).unwrap();
        assert_eq!(mesh.anchor, [0.0, 0.0, 6_000_000.0]);
        assert_eq!(mesh.vertices.len(), SIDE * SIDE);
        assert_eq!(
            TileMesh::indices().len(),
            6 * CELLS as usize * CELLS as usize
        );
        assert!(TileMesh::indices()
            .iter()
            .all(|&i| usize::from(i) < mesh.vertices.len()));
        assert!(TileMesh::sample(root, |_| None).is_none());
        let mut edges = std::collections::HashMap::new();
        for face in Face::ALL {
            let tile = TileId { face, ..root };
            for row in 0..=CELLS {
                for column in 0..=CELLS {
                    if row == 0 || row == CELLS || column == 0 || column == CELLS {
                        let ray = tile.direction(column, row).unwrap();
                        let bits = ray.map(|v| if v == 0.0 { 0 } else { v.to_bits() });
                        *edges.entry(bits).or_insert(0) += 1;
                    }
                }
            }
        }
        assert_eq!(edges.values().filter(|&&count| count == 3).count(), 8);
        assert_eq!(
            edges.values().filter(|&&count| count == 2).count(),
            12 * (CELLS as usize - 1)
        );
        for face in Face::ALL {
            for y in 0..8 {
                for x in 0..8 {
                    let tile = TileId {
                        face,
                        level: 3,
                        x,
                        y,
                    };
                    assert!(tile
                        .edge_neighbours()
                        .iter()
                        .all(|neighbour| neighbour.edge_neighbours().contains(&tile)));
                }
            }
        }
    }

    #[test]
    fn stitched_indices_preserve_coverage_and_use_only_shared_edge_samples() {
        for cells in [2, CELLS] {
            for mask in 0..16 {
                let indices = TileMesh::grid_indices(cells, mask);
                let point = |index| {
                    [
                        i32::from(index % (cells as u16 + 1)),
                        i32::from(index / (cells as u16 + 1)),
                    ]
                };
                let mut area = 0;
                for triangle in indices.chunks_exact(3) {
                    let [a, b, c] = [triangle[0], triangle[1], triangle[2]].map(point);
                    let twice = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
                    assert!(twice >= 0);
                    area += twice;
                    for [x, y] in [a, b, c] {
                        if (x == 0 && mask & 1 != 0) || (x == cells as i32 && mask & 2 != 0) {
                            assert_eq!(y & 1, 0);
                        }
                        if (y == 0 && mask & 4 != 0) || (y == cells as i32 && mask & 8 != 0) {
                            assert_eq!(x & 1, 0);
                        }
                    }
                }
                assert_eq!(area, 2 * (cells * cells) as i32);
            }
        }
    }

    #[test]
    #[ignore = "Local-only: needs FFE_WORLD_CACHE"]
    fn sampled_solid_world_types_have_complete_root_cover() {
        let bytes = std::fs::read(std::env::var_os("FFE_WORLD_CACHE").unwrap()).unwrap();
        let cache = ffe_content::read(&bytes).unwrap();
        let library = navigation::Library(&cache);
        let tools = SurfaceTools {
            shapes: &library,
            terrain_table: cache.asset("base:terrain/tables").unwrap(),
            terrain_maps: cache.asset("base:terrain/maps").unwrap(),
            detail: ffe_core::surface::DEFAULT_DETAIL,
        };
        let mut tested = std::collections::BTreeSet::new();
        let mut checked_earth = false;
        let home = navigation::Navigator::new(&cache)
            .unwrap()
            .current_system_code();
        let entries = navigation::galaxy_around(&cache, home, 4).unwrap();
        for entry in entries.iter().take(64) {
            for body in navigation::bodies(&cache, entry, [0x1000, 0]).unwrap() {
                if !matches!(body.kind, Kind::Planet | Kind::Moon)
                    || !matches!(body.model, 118..=133)
                    || (!tested.insert(body.model) && body.name != "Earth")
                {
                    continue;
                }
                let mut sampler = RadialSurface::new(&body, &tools)
                    .unwrap_or_else(|| panic!("no sampler for {} ({})", body.name, body.model));
                let mut coast = [false; 2];
                for root in TileId::roots() {
                    let tile = TileMesh::sample_surface(root, |ray| sampler.sample(ray))
                        .unwrap_or_else(|| {
                            panic!("{} ({}) missed on {:?}", body.name, body.model, root.face)
                        });
                    for height in tile.shoreline.iter().flatten() {
                        coast[usize::from(*height >= 0.0)] = true;
                    }
                }
                if body.name == "Earth" {
                    assert_eq!(coast, [true, true], "Earth has both water and land");
                    checked_earth = true;
                }
            }
        }
        eprintln!("Complete root covers for models {tested:?}");
        assert!(tested.contains(&120) && checked_earth);
    }

    #[test]
    #[ignore = "Local-only: needs FFE_WORLD_CACHE"]
    fn the_same_sampler_builds_tiles_for_hope_merlin_and_luna() {
        let bytes = std::fs::read(std::env::var_os("FFE_WORLD_CACHE").unwrap()).unwrap();
        let cache = std::sync::Arc::new(ffe_content::read(&bytes).unwrap());
        let library = navigation::Library(&cache);
        let tools = SurfaceTools {
            shapes: &library,
            terrain_table: cache.asset("base:terrain/tables").unwrap(),
            terrain_maps: cache.asset("base:terrain/maps").unwrap(),
            detail: ffe_core::surface::DEFAULT_DETAIL,
        };
        let hope = navigation::Navigator::new_game(&cache, 0).unwrap();
        let merlin = navigation::Navigator::new_game(&cache, 1).unwrap();
        let entries = navigation::galaxy(&cache).unwrap();
        let sol = entries.iter().find(|entry| entry.name == "Sol").unwrap();
        let sol = navigation::bodies(&cache, sol, [0x1000, 0]).unwrap();
        for (name, bodies) in [
            ("Hope", hope.bodies.as_slice()),
            ("Merlin", merlin.bodies.as_slice()),
            ("Moon", sol.as_slice()),
        ] {
            let body = bodies
                .iter()
                .find(|body| body.name == name || (name == "Moon" && body.name == "Luna"))
                .unwrap_or_else(|| {
                    panic!(
                        "{name} not found among {:?}",
                        bodies.iter().map(|b| &b.name).collect::<Vec<_>>()
                    )
                });
            let mut sampler =
                RadialSurface::new(body, &tools).unwrap_or_else(|| panic!("no sampler for {name}"));
            for face in Face::ALL {
                let root = TileId {
                    face,
                    level: 0,
                    x: 0,
                    y: 0,
                };
                assert!(
                    sampler
                        .radius(root.direction(CELLS / 2, CELLS / 2).unwrap())
                        .is_some(),
                    "{name}: no height at the centre of {face:?}"
                );
            }
            let id = TileId {
                face: Face::PositiveZ,
                level: 3,
                x: 4,
                y: 4,
            };
            let began = std::time::Instant::now();
            let tile = TileMesh::sample(id, |ray| sampler.radius(ray))
                .unwrap_or_else(|| panic!("surface query missed on {name}"));
            let centre_radius = length(tile.anchor);
            let reference_radius = body.radius as f64 / MM_PER_METRE;
            assert!(
                (centre_radius / reference_radius - 1.0).abs() < 0.20,
                "{name}: {centre_radius} vs {reference_radius}"
            );
            assert_eq!(
                TileMesh::sample(id, |ray| sampler.radius(ray)).unwrap(),
                tile
            );
            eprintln!(
                "{name}: {centre_radius:.2} m, two tiles sampled in {:?}",
                began.elapsed()
            );
            let port_name = match name {
                "Hope" => "Old Blackelk",
                "Merlin" => "Sirocco Station",
                _ => "Apollonius City",
            };
            if let Some(port) = bodies.iter().find(|port| port.name == port_name) {
                assert!(port.parent.is_some_and(|i| bodies[i].name == body.name));
                let relative: Point =
                    std::array::from_fn(|k| (port.position[k] - body.position[k]) as f64);
                let radius = length(relative);
                let local = body.orientation.map(|axis| {
                    axis.into_iter()
                        .zip(relative)
                        .map(|(a, b)| a * b)
                        .sum::<f64>()
                });
                let ground = sampler.radius(local.map(|v| v / length(local))).unwrap();
                let delta = ground - radius / MM_PER_METRE;
                eprintln!(
                    "{}: surface query minus port centre {delta:.2} m",
                    port.name
                );
                assert!(delta.abs() < 20.0, "{}: {delta:.2} m", port.name);
            }
            let mut stream = TileStream::new(cache.clone(), body.clone(), tools.detail).unwrap();
            let view = TileView {
                eye: [0.0, 0.0, reference_radius * 1.04],
                focal_pixels: 900.0,
                error_pixels: 2.0,
            };
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            loop {
                if let Some(cover) = stream.select(view) {
                    if cover.iter().any(|tile| tile.id.level > 0) {
                        break;
                    }
                }
                assert!(
                    std::time::Instant::now() < deadline,
                    "{name}: no refinement arrived"
                );
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        }
    }
}
