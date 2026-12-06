//! Retained GPU terrain for the Modern engine.

use super::{
    bootstrap::Bootstrap,
    difference,
    drainage::{DrainageStream, ViewRiver},
    geology_relief,
    grading::{self, Grade},
    length,
    settling::Field,
    Face, Point, SelectedTile, TileId, TileMesh, TileStream, TileView,
};
use crate::navigation::{Body, Kind};
use ffe_render::{MeshInstance, MeshVertex, StaticMesh};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

const MAX_ACTIVE_BODIES: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TerrainPose {
    pub model: u32,
    pub seed: u32,
    pub eye: Point,
    pub rows: [Point; 3],
    pub units_per_metre: f64,
}

impl TerrainPose {
    fn point(self, anchor: Point) -> Point {
        let relative = difference(anchor, self.eye);
        std::array::from_fn(|k| {
            self.units_per_metre * (0..3).map(|j| self.rows[j][k] * relative[j]).sum::<f64>()
        })
    }
}

pub(crate) struct TerrainStreamer {
    cache: Arc<ffe_content::VerifiedCache>,
    system: Option<(u32, i32)>,
    bodies: Vec<Body>,
    sites: Vec<Vec<Point>>,
    /// Every body's starports, in its rotating frame.
    ports: Vec<Vec<Point>>,
    active: HashMap<usize, ActiveBody>,
    /// Every body's measured settlements.
    fields: HashMap<usize, Vec<Arc<Field>>>,
    #[cfg(test)]
    pub delay_tiles: bool,
}

struct ActiveBody {
    stream: Option<TileStream>,
    meshes: HashMap<(TileId, u32), Arc<StaticMesh>>,
    bootstrap: Bootstrap,
    drawing: bool,
    relief_weight: f32,
    drainage: Option<DrainageStream>,
    /// This frame's view of the body, once its terrain has been asked for.
    pose: Option<TerrainPose>,
    /// The footprints of the spaceports seen on it.
    grades: Vec<Grade>,
    /// How often those have changed.
    revision: u64,
}

impl TerrainStreamer {
    pub fn new(cache: Arc<ffe_content::VerifiedCache>) -> Self {
        Self {
            cache,
            system: None,
            bodies: Vec::new(),
            sites: Vec::new(),
            ports: Vec::new(),
            active: HashMap::new(),
            fields: HashMap::new(),
            #[cfg(test)]
            delay_tiles: false,
        }
    }

    pub fn set_system(&mut self, system: u32, bodies: &[Body], detail: i32) {
        if self.system == Some((system, detail)) {
            return;
        }
        self.system = Some((system, detail));
        (self.bodies, self.sites) = bodies
            .iter()
            .enumerate()
            .filter(|(_, body)| matches!(body.kind, Kind::Planet | Kind::Moon))
            .map(|(index, body)| (body.clone(), protected_sites(index, body, bodies)))
            .unzip();
        self.ports = bodies
            .iter()
            .enumerate()
            .filter(|(_, body)| matches!(body.kind, Kind::Planet | Kind::Moon))
            .map(|(index, body)| starports(index, body, bodies))
            .collect();
        self.active.clear();
        self.fields.clear();
    }

    fn index_of(&self, field: &Field) -> Option<usize> {
        let anchor = field.anchor();
        self.bodies
            .iter()
            .position(|body| body.model == anchor.model && body.seed == anchor.seed)
    }

    /// A settlement standing on a body: the drawn ground is levelled to it.
    pub fn level_settlement(&mut self, field: &Arc<Field>) {
        let Some(index) = self.index_of(field) else {
            return;
        };
        let held = self.fields.entry(index).or_default();
        if held
            .iter()
            .any(|held| Arc::ptr_eq(held, field) || held.anchor().up == field.anchor().up)
        {
            return;
        }
        held.push(field.clone());
        if let Some(active) = self.active.get_mut(&index) {
            // Only the tiles the settlement reaches are levelled again.
            let up = field.anchor().up;
            let reach = field.extent() / length(field.centre());
            active.meshes.retain(|(id, _), _| {
                id.grid_direction(2, 1, 1).is_some_and(|ray| {
                    length(difference(ray, up)) > reach + 2.0 / f64::from(1u32 << id.level)
                })
            });
        }
    }

    /// Changes when the ground levelled for ports on a settlement's body does.
    pub fn port_revision(&self, field: &Field) -> u64 {
        self.index_of(field)
            .and_then(|index| self.active.get(&index))
            .map_or(0, |active| active.revision)
    }

    /// The height, above a settlement's level plane, of something that stands
    /// `y` high at (`x`, `z`) once the ground under a port there is levelled.
    pub fn port_height(&self, field: &Field, x: f64, y: f64, z: f64) -> f64 {
        let Some(active) = self
            .index_of(field)
            .and_then(|index| self.active.get(&index))
        else {
            return y;
        };
        let point = field.point(x, y, z);
        let up = field.anchor().up;
        active
            .grades
            .iter()
            .find_map(|grade| grade.lift(point))
            .map_or(y, |(lift, _)| {
                y + (0..3).map(|k| lift[k] * up[k]).sum::<f64>()
            })
    }

    /// A spaceport drawn this frame: its origin and axes in view millimetres, and
    /// where its parts stand. Its ground is levelled from the next frame on.
    /// Returns the points to keep clear of vegetation, in view millimetres.
    pub fn level_port(
        &mut self,
        origin: Point,
        axes: [Point; 3],
        parts: impl Iterator<Item = Point>,
    ) -> Vec<Point> {
        let parts: Vec<Point> = parts.collect();
        for (&index, active) in &mut self.active {
            let Some((pose, view)) = active
                .pose
                .and_then(|pose| Some((pose, BodyView::new(pose)?)))
            else {
                continue;
            };
            let found = view.body(origin);
            // The port object's own place, free of the camera's rounding.
            let Some(&site) = self.ports[index]
                .iter()
                .find(|&&site| length(difference(site, found)) < 600.0)
            else {
                continue;
            };
            let axes = axes.map(|axis| {
                let turned = view.direction(axis);
                let size = length(turned).max(1.0e-12);
                turned.map(|v| v / size)
            });
            let grade = Grade::around(
                site,
                axes,
                parts
                    .iter()
                    .map(|&part| view.direction(difference(part, origin).map(|v| v / 1000.0))),
            );
            if grading::merge(&mut active.grades, grade) {
                active.meshes.clear();
                active.revision += 1;
            }
            return active
                .grades
                .iter()
                .flat_map(Grade::clearings)
                .map(|point| view.view(point, pose))
                .collect();
        }
        Vec::new()
    }

    /// Whether the ground at `at` (view millimetres) is a spaceport's own.
    pub fn on_port(&self, at: Point) -> bool {
        self.active.values().any(|active| {
            !active.grades.is_empty()
                && active.pose.and_then(BodyView::new).is_some_and(|view| {
                    let ground = view.body(at);
                    active.grades.iter().any(|grade| grade.covers(ground))
                })
        })
    }

    pub fn begin_frame(&mut self, candidates: &[(u32, u32)]) {
        self.active.retain(|index, _| {
            let body = &self.bodies[*index];
            candidates.contains(&(body.model, body.seed))
        });
        for active in self.active.values_mut() {
            active.pose = None;
        }
    }

    pub fn select(
        &mut self,
        pose: &TerrainPose,
        focal_pixels: f64,
        y_scale: f64,
        approach: Option<Point>,
    ) -> Option<(Vec<MeshInstance>, Vec<ViewRiver>)> {
        let (_, detail) = self.system?;
        let index = self
            .bodies
            .iter()
            .position(|body| body.model == pose.model && body.seed == pose.seed)?;
        if self.active.len() >= MAX_ACTIVE_BODIES && !self.active.contains_key(&index) {
            return None;
        }
        let body = &self.bodies[index];
        let active = self.active.entry(index).or_insert_with(|| ActiveBody {
            stream: TileStream::new(self.cache.clone(), body.clone(), detail).ok(),
            meshes: HashMap::new(),
            bootstrap: Bootstrap::default(),
            drawing: false,
            relief_weight: 0.0,
            drainage: None,
            pose: None,
            grades: Vec::new(),
            revision: 0,
        });
        active.pose = Some(*pose);
        let stream = active.stream.as_mut();
        #[cfg(test)]
        let stream = stream.filter(|_| !self.delay_tiles);
        let dense = stream.and_then(|stream| {
            let cover = stream.select(TileView {
                eye: pose.eye,
                focal_pixels,
                error_pixels: 3.5,
            });
            if let Some(eye) = approach {
                stream.prefetch(eye);
            }
            cover
        });
        let fields = self.fields.get(&index).map_or(&[][..], Vec::as_slice);
        let clearance = dense
            .as_deref()
            .and_then(|cover| graded_clearance(cover, pose.eye, (&active.grades, fields)));
        let ready =
            clearance.is_some_and(|(height, error)| can_draw(height, error, active.drawing));
        let cover = if ready {
            dense.as_deref()?
        } else {
            active
                .bootstrap
                .select(&self.cache, body, detail, pose.eye)?
        };
        let target_relief = if ready && geology_relief::enabled(body.model, body.system_type) {
            clearance.map_or(0.0, |(height, error)| geology_relief::weight(height, error))
        } else {
            0.0
        };
        // Ease in after a cold cover is replaced. A fall in clearance
        // always takes effect immediately so contact can never retain relief.
        active.relief_weight = target_relief.min(active.relief_weight + 0.15);
        let instances = ActiveBody::instances(
            &mut active.meshes,
            cover,
            pose,
            body,
            (&self.sites[index], &self.ports[index]),
            (&active.grades, fields),
            (active.relief_weight, y_scale),
        );
        if ready && !active.drawing && !instances.is_empty() {
            eprintln!(
                "TERRAIN: {} drawing {} indexed tiles",
                body.name,
                instances.len()
            );
        }
        active.drawing = ready;
        let mut rivers = Vec::new();
        if matches!(body.system_type, 9..=11)
            && body.model != 127
            && clearance
                .or_else(|| surface_clearance(cover, pose.eye))
                .is_some_and(|(height, _)| height < 16_000.0)
        {
            if active.drainage.is_none() {
                active.drainage =
                    DrainageStream::new(self.cache.clone(), body.clone(), detail).ok();
            }
            if let Some(drainage) = &mut active.drainage {
                let mut draped = HashMap::new();
                rivers.extend(drainage.visible(pose.eye).filter_map(|river| {
                    if length(difference(river.points[0], pose.eye)) >= 8_000.0 {
                        return None;
                    }
                    let [a, b] = river.points.map(|point| pose.point(point));
                    let [x, y, z] = std::array::from_fn(|k| (a[k] + b[k]) * 0.5);
                    let margin = 200.0 * pose.units_per_metre;
                    if z < -margin || x.abs() * 1.6 > z + margin || y.abs() * y_scale > z + margin {
                        return None;
                    }
                    let points = river.points.map(|point| {
                        *draped.entry(point.map(f64::to_bits)).or_insert_with(|| {
                            let radius = length(point);
                            let (offset, _) = surface_clearance(cover, point).unwrap_or_default();
                            pose.point(point.map(|v| v * (1.0 - offset / radius)))
                                .map(|v| v as f32)
                        })
                    });
                    Some(ViewRiver {
                        points,
                        width: river.width,
                    })
                }));
            }
        }
        Some((instances, rivers))
    }
}

/// How a body's frame stands to the view, for objects measured in view millimetres.
struct BodyView {
    eye: Point,
    to_view: [Point; 3],
    to_body: [Point; 3],
}

impl BodyView {
    fn new(pose: TerrainPose) -> Option<Self> {
        let to_view = std::array::from_fn(|k| std::array::from_fn(|j| pose.rows[j][k]));
        Some(Self {
            eye: pose.eye,
            to_view,
            to_body: crate::model_viewer::invert(to_view)?,
        })
    }

    /// A direction (or a span in metres) from view axes to the body's.
    fn direction(&self, view: Point) -> Point {
        self.to_body
            .map(|row| row.into_iter().zip(view).map(|(a, b)| a * b).sum())
    }

    /// A place in view millimetres, in the body's frame in metres.
    fn body(&self, view: Point) -> Point {
        let relative = self.direction(view.map(|v| v / 1000.0));
        std::array::from_fn(|k| self.eye[k] + relative[k])
    }

    /// A span in the body's metres, in view millimetres.
    fn offset(&self, span: Point) -> Point {
        self.to_view
            .map(|row| row.into_iter().zip(span).map(|(a, b)| a * b).sum::<f64>() * 1000.0)
    }

    fn view(&self, body: Point, pose: TerrainPose) -> Point {
        self.offset(difference(body, pose.eye))
    }
}

fn protected_sites(index: usize, body: &Body, bodies: &[Body]) -> Vec<Point> {
    if !geology_relief::enabled(body.model, body.system_type) {
        return Vec::new();
    }
    starports(index, body, bodies)
}

fn starports(index: usize, body: &Body, bodies: &[Body]) -> Vec<Point> {
    let Some(inverse) = crate::model_viewer::invert(body.orientation) else {
        return Vec::new();
    };
    bodies
        .iter()
        .filter(|site| site.kind == Kind::Starport && site.parent == Some(index))
        .map(|site| {
            let relative: Point =
                std::array::from_fn(|k| (site.position[k] - body.position[k]) as f64 * 0.001);
            std::array::from_fn(|k| (0..3).map(|axis| relative[axis] * inverse[axis][k]).sum())
        })
        .collect()
}

impl ActiveBody {
    fn instances(
        meshes: &mut HashMap<(TileId, u32), Arc<StaticMesh>>,
        cover: &[SelectedTile],
        pose: &TerrainPose,
        body: &Body,
        (sites, ports): (&[Point], &[Point]),
        (grades, fields): Levels,
        (relief_weight, y_scale): (f32, f64),
    ) -> Vec<MeshInstance> {
        let rows = pose
            .rows
            .map(|row| row.map(|v| (v * pose.units_per_metre) as f32));
        let climate_seed = (matches!(body.system_type, 9..=11) && body.model != 127)
            .then(|| (body.seed.wrapping_mul(0x9e37_79b9) >> 16) as f32 / 1024.0);
        let mut instances = Vec::new();
        for tile in cover {
            let centre = pose.point(tile.mesh.anchor);
            let radius = terrain_bound(&tile.mesh, (grades, fields), relief_weight);
            let bound = radius * pose.units_per_metre;
            let shadow_only = outside_view(centre, bound, y_scale);
            // Hold nearby occluders as the camera turns. Large distant tiles
            // still follow the ordinary camera culling rules.
            if shadow_only && length(difference(tile.mesh.anchor, pose.eye)) - radius > 4_000.0 {
                continue;
            }
            let mesh = meshes
                .entry((tile.id, tile.mesh.cells))
                .or_insert_with(|| {
                    Arc::new(retained(
                        tile,
                        body,
                        climate_seed,
                        (sites, ports),
                        (grades, fields),
                    ))
                })
                .clone();
            let body_origin = tile.mesh.anchor.map(|v| (v - v.rem_euclid(32768.0)) as f32);
            instances.push(MeshInstance {
                mesh,
                rows,
                origin: centre.map(|v| v as f32),
                map: 0,
                landscaping: None,
                woodland: climate_seed.map(|seed| ffe_render::TerrainWoodland {
                    origin: body_origin,
                    seed: (seed.to_bits() & 32767) as u16,
                }),
                geology: crate::modern_world::geology(body.model, body.seed, Some(body_origin)),
                relief_weight,
                windows: 0,
                opacity: 1.0,
                shadow_only,
                indices: Some(tile.mesh.draw_indices(tile.stitch_edges)),
            });
        }
        if meshes.len() > 192 {
            let current: HashSet<_> = cover
                .iter()
                .map(|tile| (tile.id, tile.mesh.cells))
                .collect();
            meshes.retain(|id, _| current.contains(id));
        }
        instances
    }
}

fn skirt_depth(radius: f64) -> f64 {
    (radius * 1.0e-6).clamp(0.02, 5.0)
}

fn outside_view([x, y, z]: Point, radius: f64, y_scale: f64) -> bool {
    z + radius < 0.0
        || x.abs() * 1.6 > z + 1.89 * radius
        || y.abs() * y_scale > z + (1.0 + y_scale * y_scale).sqrt() * radius
}

/// What levels the drawn ground: the ports' decks and the settlements' ground.
type Levels<'a> = (&'a [Grade], &'a [Arc<Field>]);

/// The settlements that reach a tile.
fn reaching<'a>(tile: &TileMesh, fields: &'a [Arc<Field>]) -> Vec<&'a Arc<Field>> {
    fields
        .iter()
        .filter(|field| {
            length(difference(tile.anchor, field.centre())) <= tile.bound + field.extent() + 100.0
        })
        .collect()
}

/// A point of the drawn ground moved to meet the settlement there, then the
/// port: the move, the up to turn its normal to and how far.
fn level(point: Point, grades: &[Grade], fields: &[&Arc<Field>]) -> Option<(Point, Point, f64)> {
    let mut moved = [0.0; 3];
    let mut turn = None;
    if let Some((lift, weight)) = fields.iter().find_map(|field| field.lift(point)) {
        let radius = length(point);
        moved = lift;
        turn = Some((point.map(|v| v / radius), weight));
    }
    let settled = std::array::from_fn(|k| point[k] + moved[k]);
    if let Some((grade, (lift, weight))) = grades
        .iter()
        .find_map(|grade| Some((grade, grade.lift(settled)?)))
    {
        moved = std::array::from_fn(|k| moved[k] + lift[k]);
        let held = turn.map_or(0.0, |(_, weight)| weight);
        turn = Some((grade.axes[1], weight.max(held)));
    }
    turn.map(|(up, weight)| (moved, up, weight))
}

fn terrain_bound(tile: &TileMesh, (grades, fields): Levels, relief_weight: f32) -> f64 {
    // The sampled sphere does not include the displacement applied to the retained mesh.
    let grading = grades
        .iter()
        .map(|grade| grade.displacement_bound(tile.anchor, tile.bound))
        .fold(0.0_f64, f64::max);
    let settling = reaching(tile, fields)
        .iter()
        .map(|field| field.deviation())
        .fold(0.0_f64, f64::max);
    tile.bound
        + grading
        + settling
        + skirt_depth(tile.bound)
        + f64::from(geology_relief::MAX_OFFSET * relief_weight)
}

fn can_draw(height: f64, error: f64, drawing: bool) -> bool {
    // Stay on a measured, stitched surface while it has positive clearance
    // beyond the estimated relief error. A cold surface needs more margin.
    let error_margin = if drawing { 1.25 } else { 2.0 };
    height > (error_margin * error).max(0.75)
}

pub(super) fn surface_clearance(cover: &[SelectedTile], eye: Point) -> Option<(f64, f64)> {
    graded_clearance(cover, eye, (&[], &[]))
}

fn graded_clearance(
    cover: &[SelectedTile],
    eye: Point,
    (grades, fields): Levels,
) -> Option<(f64, f64)> {
    let radius = length(eye);
    if radius <= 0.0 || !radius.is_finite() {
        return None;
    }
    let focus = Face::project(eye);
    let direction = eye.map(|v| -v / radius);
    cover.iter().find_map(|tile| {
        let uv = tile.id.grid_position(focus)?;
        let origin = difference(eye, tile.mesh.anchor);
        let near = reaching(&tile.mesh, fields);
        let can_move_tile = !near.is_empty()
            || grades
                .iter()
                .any(|grade| grade.displacement_bound(tile.mesh.anchor, tile.mesh.bound) > 0.0);
        let hit = |face: &[u16]| {
            let points = [face[0], face[1], face[2]].map(|i| {
                let mut position = tile.mesh.vertices[usize::from(i)];
                if can_move_tile {
                    let point =
                        std::array::from_fn(|k| tile.mesh.anchor[k] + f64::from(position[k]));
                    if let Some((lift, ..)) = level(point, grades, &near) {
                        for k in 0..3 {
                            position[k] += lift[k] as f32;
                        }
                    }
                }
                position.map(f64::from)
            });
            ray_triangle(origin, direction, points)
                .map(|height| (height, tile.mesh.local_error(face)))
        };
        let cells = tile.mesh.cells as u16;
        let [x, y] = uv.map(|v| (v * f64::from(cells)) as u16);
        if x > 0 && x + 1 < cells && y > 0 && y + 1 < cells {
            let a = y * (cells + 1) + x;
            let c = a + cells + 1;
            if let Some(height) = hit(&[a, a + 1, c]).or_else(|| hit(&[c, a + 1, c + 1])) {
                return Some(height);
            }
        }
        tile.mesh
            .stitched_indices(tile.stitch_edges)
            .chunks_exact(3)
            .find_map(hit)
    })
}

pub(crate) fn ray_triangle(origin: Point, direction: Point, [a, b, c]: [Point; 3]) -> Option<f64> {
    let dot = |a: Point, b: Point| (0..3).map(|k| a[k] * b[k]).sum::<f64>();
    let cross = |a: Point, b: Point| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let ab = difference(b, a);
    let ac = difference(c, a);
    let p = cross(direction, ac);
    let determinant = dot(ab, p);
    if determinant.abs() < 1.0e-12 {
        return None;
    }
    let relative = difference(origin, a);
    let u = dot(relative, p) / determinant;
    let q = cross(relative, ab);
    let v = dot(direction, q) / determinant;
    // Include triangle edges with a small allowance for the f32 tile offsets.
    (u >= -1.0e-7 && v >= -1.0e-7 && u + v <= 1.0 + 1.0e-7).then(|| dot(ac, q) / determinant)
}

fn retained(
    selected: &SelectedTile,
    body: &Body,
    climate_seed: Option<f32>,
    (sites, ports): (&[Point], &[Point]),
    (grades, fields): Levels,
) -> StaticMesh {
    let tile = &selected.mesh;
    let near = reaching(tile, fields);
    let mut bounds = [[f32::INFINITY; 3], [f32::NEG_INFINITY; 3]];
    let colour = match crate::modern_world::Kind::from_model(body.model) {
        crate::modern_world::Kind::Ice => [0.72, 0.78, 0.82, 1.0],
        kind if kind.temperate() => [0.36, 0.47, 0.30, 1.0],
        _ => [0.63, 0.59, 0.54, 1.0],
    };
    let phase = tile.anchor.map(|v| v.rem_euclid(32768.0));
    let has_sea = matches!(body.model, 125..=129 | 131);
    let geology = crate::modern_world::geology(body.model, body.seed, None)
        .filter(|_| geology_relief::enabled(body.model, body.system_type));
    let mut vertices: Vec<_> = tile
        .vertices
        .iter()
        .zip(&tile.shoreline)
        .zip(&tile.normals)
        .enumerate()
        .map(|(index, ((&position, &shoreline), &normal))| {
            let mut position = position;
            let mut normal = normal;
            let mut levelled = 0.0;
            if !grades.is_empty() || !near.is_empty() {
                let point = std::array::from_fn(|k| tile.anchor[k] + f64::from(position[k]));
                if let Some((lift, up, weight)) = level(point, grades, &near) {
                    position = std::array::from_fn(|k| position[k] + lift[k] as f32);
                    let up = up.map(|v| v as f32);
                    let blended: [f32; 3] =
                        std::array::from_fn(|k| normal[k] + (up[k] - normal[k]) * weight as f32);
                    let size = blended
                        .iter()
                        .map(|v| v * v)
                        .sum::<f32>()
                        .sqrt()
                        .max(1.0e-6);
                    normal = blended.map(|v| v / size);
                    levelled = weight as f32;
                }
            }
            for k in 0..3 {
                bounds[0][k] = bounds[0][k].min(position[k]);
                bounds[1][k] = bounds[1][k].max(position[k]);
            }
            let radial = if geology.is_some() {
                tile.surface_point(selected.id, index)
                    .expect("sampled terrain vertex")
            } else {
                std::array::from_fn(|k| tile.anchor[k] + f64::from(position[k]))
            };
            let radius = length(radial);
            let direction = radial.map(|v| (v / radius) as f32);
            let slope = (1.0
                - direction
                    .into_iter()
                    .zip(normal)
                    .map(|(a, b)| a * b)
                    .sum::<f32>())
            .clamp(0.0, 1.0);
            let wrapped: [f32; 3] =
                std::array::from_fn(|k| (phase[k] + f64::from(position[k])) as f32);
            let relief = geology.map_or([0.0; 3], |g| {
                let sample = radial.map(|v| v.rem_euclid(32768.0) as f32);
                let metres = geology_relief::offset(radial, sample, slope, g.kind, g.seed, sites);
                direction.map(|v| v * metres * (1.0 - levelled))
            });
            for k in 0..3 {
                let raised = position[k] + relief[k];
                bounds[0][k] = bounds[0][k].min(raised);
                bounds[1][k] = bounds[1][k].max(raised);
            }
            let rock = crate::modern_weather::smooth(0.025, 0.29, slope);
            let mut colour = colour;
            let mut canopy = 0.0;
            if let Some(seed) = climate_seed {
                let (tint, wet) = crate::modern3d::land_cover(direction, seed);
                for k in 0..3 {
                    colour[k] = 0.35 * colour[k] + 0.65 * tint[k];
                }
                canopy = wet * (1.0 - rock);
            }
            let stone = match crate::modern_world::Kind::from_model(body.model) {
                crate::modern_world::Kind::Ice => [0.43, 0.51, 0.58],
                kind if kind.temperate() => [0.37, 0.34, 0.29],
                _ => [0.41, 0.36, 0.32],
            };
            for k in 0..3 {
                colour[k] += (stone[k] - colour[k]) * rock;
            }
            colour[3] = if has_sea {
                let shore = shoreline.unwrap_or(32.0).clamp(-32.0, 32.0);
                super::coast::reclaimed(shore, radial, ports)
            } else {
                32.0
            };
            MeshVertex {
                position,
                landscape: -2.0,
                normal,
                uv: [wrapped[0], wrapped[2]],
                colour,
                canopy,
                terrain_y: wrapped[1],
                relief,
            }
        })
        .collect();
    let cells = tile.cells as u16;
    let skirt = skirt_depth(tile.bound);
    for edge in 0..4 {
        for n in 0..=cells {
            let mut vertex = vertices[usize::from(TileMesh::rim_vertex(cells, edge, n))];
            let radial: Point =
                std::array::from_fn(|k| tile.anchor[k] + f64::from(vertex.position[k]));
            let radius = length(radial);
            for k in 0..3 {
                vertex.position[k] -= (radial[k] / radius * skirt) as f32;
                bounds[0][k] = bounds[0][k].min(vertex.position[k] + vertex.relief[k].min(0.0));
                bounds[1][k] = bounds[1][k].max(vertex.position[k] + vertex.relief[k].max(0.0));
                bounds[1][k] = bounds[1][k].max(vertex.position[k]);
            }
            vertices.push(vertex);
        }
    }
    StaticMesh { vertices, bounds }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terrain_bound_keeps_graded_vertices_on_the_visible_side() {
        let id = TileId {
            face: Face::PositiveZ,
            level: 10,
            x: 512,
            y: 512,
        };
        let tile = TileMesh::sample(id, |_| Some(1000.0)).unwrap();
        let eye = tile.anchor[2] + 50.0;
        let grade = Grade::around(
            [tile.anchor[0], tile.anchor[1], tile.anchor[2] + 100.0],
            [[1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, -1.0, 0.0]],
            std::iter::empty(),
        );

        // The original bound puts the whole tile behind the camera.
        let centre = [0.0, 0.0, tile.anchor[2] - eye];
        assert!(outside_view(centre, tile.bound, 2.0));
        let bound = terrain_bound(&tile, (std::slice::from_ref(&grade), &[]), 0.0);
        assert!(!outside_view(centre, bound, 2.0));
        assert!(outside_view([500.0, 0.0, centre[2]], bound, 2.0));
        for vertex in &tile.vertices {
            let local = vertex.map(f64::from);
            let point = std::array::from_fn(|k| tile.anchor[k] + local[k]);
            let (lift, _) = grade.lift(point).unwrap();
            assert!(point[2] + lift[2] > eye);
            assert!(length(std::array::from_fn(|k| local[k] + lift[k])) <= bound);
        }
    }

    #[test]
    fn clearance_uses_the_drawn_surface_and_handoff_has_hysteresis() {
        let id = TileId {
            face: Face::PositiveZ,
            level: 0,
            x: 0,
            y: 0,
        };
        let tile = SelectedTile {
            id,
            mesh: Arc::new(TileMesh::sample(id, |_| Some(1000.0)).unwrap()),
            stitch_edges: 0,
        };
        let cover = [tile];
        assert_eq!(
            surface_clearance(&cover, [0.0, 0.0, 1120.0]).unwrap().0,
            120.0
        );
        assert_eq!(
            surface_clearance(&cover, [0.0, 0.0, 980.0]).unwrap().0,
            -20.0
        );
        let grade = Grade::around(
            [0.0, 0.0, 950.0],
            [[1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, -1.0, 0.0]],
            std::iter::empty(),
        );
        let (height, _) = graded_clearance(&cover, [0.0, 0.0, 980.0], (&[grade], &[])).unwrap();
        assert!((height - 30.5).abs() < 1.0e-6);
        assert!(can_draw(120.0, 5.0, false));
        assert!(!can_draw(9.0, 5.0, false));
        assert!(can_draw(9.0, 5.0, true));
        assert!(!can_draw(6.0, 5.0, true));
        assert!(!can_draw(85.0, 70.0, true));
    }
}
