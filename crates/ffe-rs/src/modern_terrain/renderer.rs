//! Retained GPU terrain for the Modern engine.

use super::{
    bootstrap::Bootstrap,
    difference,
    drainage::{DrainageStream, ViewRiver},
    geology_relief,
    grading::{self, Grade},
    length,
    settling::Field,
    staged::StagedGround,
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

/// The kind of ground this body has.
pub(crate) fn world_of(body: &Body) -> crate::modern_zones::World {
    let mut world = crate::modern_zones::World::of(
        &body.name,
        body.model,
        body.system_type,
        body.seed,
        body.temperature.max(0) as u16,
    );
    if body.radius as f64 <= body.inner_radius as f64 * 1.002 {
        world.climate = None;
    }
    if body.polluted {
        // A habitable world of an industrial and mining system: its air and
        // ground are the polluted ones, with no green climate left.
        world.kind = crate::modern_world::Kind::Polluted;
        world.climate = None;
    }
    world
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
    /// A generated ground standing in for one body's measured one.
    staged: Option<StagedGround>,
    pub(crate) view_pending: bool,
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
    /// Where each river point meets the ground, with the tile that said so: the
    /// ground under a point does not move, so it is found again only when that tile
    /// leaves the cover or is stitched differently.
    draped: HashMap<[u64; 3], (Option<f64>, usize, u8)>,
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
            staged: None,
            view_pending: false,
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

    /// Stands a generated ground in for the measured one under one body, or ends it.
    pub fn set_staged(&mut self, staged: Option<StagedGround>) {
        if self.staged == staged {
            return;
        }
        self.staged = staged;
        self.active.clear();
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
        self.port_lifter(field)(x, y, z)
    }

    /// [`Self::port_height`] over one field, for many points and many threads.
    pub fn port_lifter<'a>(
        &'a self,
        field: &'a Field,
    ) -> impl Fn(f64, f64, f64) -> f64 + Sync + 'a {
        let grades = self
            .index_of(field)
            .and_then(|index| self.active.get(&index))
            .map_or(&[][..], |active| &active.grades[..]);
        let up = field.anchor().up;
        move |x, y, z| {
            if grades.is_empty() {
                return y;
            }
            let point = field.point(x, y, z);
            grades
                .iter()
                .find_map(|grade| grade.lift(point))
                .map_or(y, |(lift, _)| {
                    y + (0..3).map(|k| lift[k] * up[k]).sum::<f64>()
                })
        }
    }

    /// [`Self::port_lifter`] that owns what it reads, to be sent to a worker thread.
    pub fn port_lifter_owned(
        &self,
        field: std::sync::Arc<Field>,
    ) -> impl Fn(f64, f64, f64) -> f64 + Send + Sync + 'static {
        let grades: Vec<Grade> = self
            .index_of(&field)
            .and_then(|index| self.active.get(&index))
            .map_or_else(Vec::new, |active| active.grades.clone());
        let up = field.anchor().up;
        move |x, y, z| {
            if grades.is_empty() {
                return y;
            }
            let point = field.point(x, y, z);
            grades
                .iter()
                .find_map(|grade| grade.lift(point))
                .map_or(y, |(lift, _)| {
                    y + (0..3).map(|k| lift[k] * up[k]).sum::<f64>()
                })
        }
    }

    /// A spaceport drawn this frame: its origin and axes in view millimetres, and
    /// where its parts stand. Its ground is levelled from the next frame on.
    /// Returns the points to keep clear of vegetation, in view millimetres.
    pub fn level_port(
        &mut self,
        origin: Point,
        axes: [Point; 3],
        parts: impl Iterator<Item = Point>,
        pads: &[[f32; 3]],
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
            )
            .with_pads(pads.iter().map(|pad| {
                view.direction(difference(pad.map(f64::from), origin).map(|v| v / 1000.0))
            }));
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
        let staged = self
            .staged
            .filter(|staged| staged.model == body.model && staged.seed == body.seed);
        let active = self.active.entry(index).or_insert_with(|| ActiveBody {
            stream: match staged {
                Some(_) => None,
                None => TileStream::new(self.cache.clone(), body.clone(), detail).ok(),
            },
            meshes: HashMap::new(),
            bootstrap: Bootstrap::default(),
            drawing: false,
            relief_weight: 0.0,
            drainage: None,
            pose: None,
            grades: Vec::new(),
            revision: 0,
            draped: HashMap::new(),
        });
        active.pose = Some(*pose);
        let stream = active.stream.as_mut();
        #[cfg(test)]
        let stream = stream.filter(|_| !self.delay_tiles);
        let view_pending = &mut self.view_pending;
        let dense = stream.and_then(|stream| {
            let cover = stream.select(TileView {
                eye: pose.eye,
                focal_pixels,
                error_pixels: 3.5,
            });
            *view_pending |= stream.view_pending();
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
                .select(&self.cache, body, detail, pose.eye, staged.as_ref())?
        };
        let target_relief = if ready && geology_relief::enabled(body.model, body.system_type) {
            let airless = matches!(body.model, 118..=122);
            clearance.map_or(0.0, |(height, error)| {
                geology_relief::weight(height, error, airless)
            })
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
        let accurate_earth = ffe_core::earth::applies(body.seed);
        if staged.is_none() && accurate_earth {
            let altitude = clearance.or_else(|| surface_clearance(cover, pose.eye));
            if altitude.is_none_or(|(height, _)| height > 26_000.0) {
                return Some((instances, rivers));
            }
            let mut draped = HashMap::new();
            rivers.extend(
                super::thames::visible(pose.eye, body.inner_radius as f64 / 1000.0).filter_map(
                    |river| {
                        let mut on_ground = |point: Point| {
                            *draped.entry(point.map(f64::to_bits)).or_insert_with(|| {
                                let radius = length(point);
                                let (offset, _) =
                                    graded_clearance(cover, point, (&active.grades, fields))?;
                                Some(
                                    pose.point(point.map(|v| v * (1.0 - offset / radius)))
                                        .map(|v| v as f32),
                                )
                            })
                        };
                        let points = [on_ground(river.points[0])?, on_ground(river.points[1])?];
                        let [a, b] = points;
                        let [x, y, z] = std::array::from_fn(|k| f64::from(a[k] + b[k]) * 0.5);
                        let margin = 500.0 * pose.units_per_metre;
                        if z < -margin
                            || x.abs() * 1.6 > z + margin
                            || y.abs() * y_scale > z + margin
                        {
                            return None;
                        }
                        Some(ViewRiver {
                            mapped: true,
                            points,
                            width: river.width,
                            along: river.along,
                            speed: river.speed,
                        })
                    },
                ),
            );
        } else if matches!(body.system_type, 9..=11)
            && staged.is_none()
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
                let ground = &mut active.draped;
                let tiles: HashMap<usize, u8> = cover
                    .iter()
                    .map(|tile| (Arc::as_ptr(&tile.mesh) as usize, tile.stitch_edges))
                    .collect();
                if ground.len() > 16_384 {
                    ground.clear();
                }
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
                        let key = point.map(f64::to_bits);
                        let offset = match ground.get(&key) {
                            Some(&(offset, tile, stitch)) if tiles.get(&tile) == Some(&stitch) => {
                                offset
                            }
                            _ => {
                                let found = surface_clearance(cover, point);
                                let tile = found
                                    .and_then(|_| ground_tile(cover, point))
                                    .map_or((0, 0), |tile| {
                                        (Arc::as_ptr(&tile.mesh) as usize, tile.stitch_edges)
                                    });
                                let offset = found.map(|(offset, _)| offset);
                                ground.insert(key, (offset, tile.0, tile.1));
                                offset
                            }
                        };
                        let radius = length(point);
                        pose.point(point.map(|v| v * (1.0 - offset.unwrap_or_default() / radius)))
                            .map(|v| v as f32)
                    });
                    Some(ViewRiver {
                        mapped: false,
                        points,
                        width: river.width,
                        along: river.along,
                        speed: river.speed,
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
        let world = world_of(body);
        let climate_seed = world.climate;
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
                .or_insert_with(|| Arc::new(retained(tile, body, (sites, ports), (grades, fields))))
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

/// The tile of the cover that holds a point of the body's surface.
fn ground_tile(cover: &[SelectedTile], point: Point) -> Option<&SelectedTile> {
    let focus = Face::project(point);
    cover
        .iter()
        .find(|tile| tile.id.grid_position(focus).is_some())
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
    (sites, ports): (&[Point], &[Point]),
    (grades, fields): Levels,
) -> StaticMesh {
    let tile = &selected.mesh;
    let near = reaching(tile, fields);
    let mut bounds = [[f32::INFINITY; 3], [f32::NEG_INFINITY; 3]];
    let world = world_of(body);
    let phase = tile.anchor.map(|v| v.rem_euclid(32768.0));
    let has_sea = matches!(body.model, 125..=129 | 131);
    let accurate_earth = ffe_core::earth::applies(body.seed);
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
            let exposure = geology.map_or(1.0, |g| {
                let terrain = geology_relief::exposed(radial, sites, g.kind);
                if g.kind == ffe_render::GeologyKind::Airless {
                    // A port grade may span from the landing court to outlying
                    // domes. Keep impacts on the ground between those buildings.
                    terrain
                        * grades.iter().fold(1.0_f32, |open, grade| {
                            open.min(grade.impact_exposure(radial))
                        })
                } else {
                    terrain * (1.0 - levelled)
                }
            });
            let relief = geology.map_or([0.0; 3], |g| {
                let sample = radial.map(|v| v.rem_euclid(32768.0) as f32);
                let metres =
                    geology_relief::offset(radial, sample, slope, g.kind, g.seed, exposure);
                direction.map(|v| v * metres)
            });
            for k in 0..3 {
                let raised = position[k] + relief[k];
                bounds[0][k] = bounds[0][k].min(raised);
                bounds[1][k] = bounds[1][k].max(raised);
            }
            let rock = crate::modern_weather::smooth(0.025, 0.29, slope);
            let ground = world.ground(direction);
            let [r, g, b] = ground.colour;
            let mut colour = [r, g, b, 1.0];
            let canopy = ground.canopy * (1.0 - rock);
            for k in 0..3 {
                colour[k] += (ground.stone[k] - colour[k]) * rock;
            }
            // Dry cliffs show the layers they were laid down in.
            if world.kind == crate::modern_world::Kind::Dust {
                let layer = (radius / 11.0).sin() + 0.6 * (radius / 3.7).sin();
                let shade = 1.0 + 0.12 * rock * layer as f32;
                for channel in &mut colour[..3] {
                    *channel *= shade;
                }
            }
            colour[3] = if has_sea {
                let shore = shoreline.unwrap_or(32.0).clamp(-32.0, 32.0);
                if accurate_earth {
                    shore
                } else {
                    super::coast::reclaimed(shore, radial, ports)
                }
            } else if geology.is_some_and(|g| g.kind == ffe_render::GeologyKind::Airless) {
                // Keep full land coverage while packing crater exposure in the dry shore field.
                16.0 + 16.0 * exposure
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
    if geology.is_some_and(|g| g.kind == ffe_render::GeologyKind::Airless) {
        impact_normals(&mut vertices, tile.cells as usize + 1);
    }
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

/// Tilt a grid of terrain vertices' normals onto the ground the impacts leave,
/// `side` samples each way, so the star shades the bowls as bowls instead of
/// as a painted flat.
fn impact_normals(vertices: &mut [MeshVertex], side: usize) {
    let drawn = |column: usize, row: usize| -> [f32; 3] {
        let vertex = &vertices[row * side + column];
        std::array::from_fn(|k| vertex.position[k] + vertex.relief[k])
    };
    let tilted: Vec<[f32; 3]> = (0..side * side)
        .map(|at| {
            let (column, row) = (at % side, at / side);
            let (west, east) = (column.saturating_sub(1), (column + 1).min(side - 1));
            let (south, north) = (row.saturating_sub(1), (row + 1).min(side - 1));
            let [a, b] = [drawn(west, row), drawn(east, row)];
            let [c, d] = [drawn(column, south), drawn(column, north)];
            let across: [f32; 3] = std::array::from_fn(|k| b[k] - a[k]);
            let along: [f32; 3] = std::array::from_fn(|k| d[k] - c[k]);
            let mut normal = [
                across[1] * along[2] - across[2] * along[1],
                across[2] * along[0] - across[0] * along[2],
                across[0] * along[1] - across[1] * along[0],
            ];
            let base = vertices[at].normal;
            if (0..3).map(|k| normal[k] * base[k]).sum::<f32>() < 0.0 {
                normal = normal.map(|v| -v);
            }
            let length = normal.iter().map(|v| v * v).sum::<f32>().sqrt().max(1.0e-9);
            normal.map(|v| v / length)
        })
        .collect();
    for (vertex, tilted) in vertices.iter_mut().zip(tilted) {
        // Where the impacts leave the ground flat, the sampler's own normal is
        // the better one; where they steepen it, theirs wins.
        let flat = (0..3)
            .map(|k| tilted[k] * vertex.normal[k])
            .sum::<f32>()
            .clamp(-1.0, 1.0);
        let weight = crate::modern_weather::smooth(0.0005, 0.02, 1.0 - flat);
        vertex.normal =
            std::array::from_fn(|k| vertex.normal[k] + (tilted[k] - vertex.normal[k]) * weight);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "Local-only: needs FFE_WORLD_CACHE"]
    fn london_gets_its_mapped_river_and_the_north_sea_gets_wet_tiles() {
        use ffe_core::earth::{self, EarthMap};
        let bytes = std::fs::read(std::env::var_os("FFE_WORLD_CACHE").unwrap()).unwrap();
        let cache = Arc::new(ffe_content::read(&bytes).unwrap());
        let previous = earth::enabled();
        earth::set_enabled(true);
        struct RestoreEarth(bool);
        impl Drop for RestoreEarth {
            fn drop(&mut self) {
                earth::set_enabled(self.0);
            }
        }
        let _restore = RestoreEarth(previous);
        let entries = crate::navigation::galaxy(&cache).unwrap();
        let sol = entries.iter().find(|entry| entry.name == "Sol").unwrap();
        let bodies = crate::navigation::bodies(&cache, sol, [0x1000, 0]).unwrap();
        let earth = bodies.iter().find(|body| body.name == "Earth").unwrap();
        let mut stream = TerrainStreamer::new(cache);
        stream.set_system(sol.params.code, &bodies, ffe_core::surface::DEFAULT_DETAIL);
        stream.delay_tiles = true;
        let pose = |lat, lon, above| {
            let up = EarthMap::direction(lat, lon);
            let angle = f64::to_radians(lon);
            let east = [-angle.sin(), 0.0, -angle.cos()];
            let north = [
                up[1] * east[2] - up[2] * east[1],
                up[2] * east[0] - up[0] * east[2],
                up[0] * east[1] - up[1] * east[0],
            ];
            let down = up.map(|v| -v);
            TerrainPose {
                model: earth.model,
                seed: earth.seed,
                eye: up.map(|v| v * (earth.inner_radius as f64 / 1000.0 + above)),
                rows: std::array::from_fn(|k| [east[k], north[k], down[k]]),
                units_per_metre: 1.0,
            }
        };
        let (_, rivers) = stream
            .select(&pose(51.5074, -0.1278, 6_000.0), 800.0, 1.2, None)
            .unwrap();
        assert!(rivers.iter().filter(|river| river.mapped).count() >= 8);

        let (tiles, _) = stream
            .select(&pose(51.65, 2.3, 6_000.0), 800.0, 1.2, None)
            .unwrap();
        assert!(tiles.iter().any(|tile| {
            tile.mesh
                .vertices
                .iter()
                .filter(|vertex| vertex.colour[3] < 0.0)
                .count()
                >= 3
        }));
    }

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

    #[test]
    fn impact_normals_tilt_onto_the_carved_ground() {
        let side = 3;
        let vertex = |column: usize, row: usize, relief: f32| MeshVertex {
            position: [column as f32, 0.0, row as f32],
            normal: [0.0, 1.0, 0.0],
            colour: [1.0; 4],
            landscape: -2.0,
            uv: [0.0; 2],
            canopy: 0.0,
            terrain_y: 0.0,
            // A bank falling a metre a cell towards the east.
            relief: [0.0, relief, 0.0],
        };
        let mut vertices: Vec<MeshVertex> = (0..side * side)
            .map(|at| {
                let (column, row) = (at % side, at / side);
                vertex(column, row, 1.0 - column as f32)
            })
            .collect();
        impact_normals(&mut vertices, side);
        let middle = vertices[4].normal;
        assert!(middle[0] > 0.4 && middle[1] > 0.4, "{middle:?}");

        // With no relief the sampler's own normal is kept.
        let mut flat: Vec<MeshVertex> = (0..side * side)
            .map(|at| vertex(at % side, at / side, 0.0))
            .collect();
        impact_normals(&mut flat, side);
        assert!(flat.iter().all(|v| v.normal == [0.0, 1.0, 0.0]));
    }
}
