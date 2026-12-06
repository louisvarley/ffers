//! `enhancement-25`: queueing settlements into the Modern world.

use super::*;
use crate::modern_floor::Chunk;
use std::sync::Arc;

impl Screen {
    /// Cull the distant lots before choosing authored meshes or simpler silhouettes.
    pub(super) fn queue_scenery(&mut self, scene: &ModelViewer, camera: &Camera) {
        use ffe_core::settlement::Shape as Form;
        const METRE: f64 = 1.0 / 9.7;
        const RANGE: f64 = 6_500.0;
        const NEAR: f64 = 2.0;
        const MAX_SCENERY_PARTS: usize = 1_800;
        const MAX_CITY_MESHES: usize = 1_600;
        const MAX_CITY_VERTICES: usize = 1_000_000;
        const DETAIL_CITY_VERTICES: usize = 90_000;
        if !self.capture || self.scenery.is_empty() {
            return;
        }
        let Some(scale) = model_scale(scene) else {
            return;
        };
        let eye = camera.position;
        let sun = self.sun;
        self.settle_ground(camera, scale);
        let sub3 = |a: [f64; 3], b: [f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
        let dot3 = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        // The parts in range, with their distance.
        let mut items: Vec<(f64, usize, usize)> = Vec::new();
        for (patch_index, patch) in self.scenery.iter().enumerate() {
            let [east, up, north] = patch.axes;
            let (centre_of_planet, _) = patch.planet;
            // The planet's radius where this settlement stands, for the horizon.
            let horizon2 = (distance(patch.origin, centre_of_planet) * 0.999_95).powi(2);
            let to_eye = sub3(eye, centre_of_planet);
            for (part_index, built) in patch.built.iter().enumerate() {
                let at = built.part.at;
                let centre: [f64; 3] = std::array::from_fn(|k| {
                    patch.origin[k] + (east[k] * at[0] + north[k] * at[1]) * METRE
                });
                let view = camera.point(centre);
                let reach = built.reach * METRE;
                let range = dot3(view, view).sqrt();
                if range - reach > RANGE || view[2] + reach < NEAR {
                    continue;
                }
                // Under a pixel across: not worth its polygons.
                if 512.0 * reach / range.max(1.0) < 1.6 {
                    continue;
                }
                // A street or field too thin to hold a pixel flickers: leave it out.
                let flat = matches!(built.part.shape, Form::Flat);
                if flat {
                    let thin = built.part.size[0].min(built.part.size[2]) * METRE;
                    if 256.0 * thin / range.max(1.0) < 1.6 {
                        continue;
                    }
                }
                // The planet hides the part when its top is behind the horizon.
                let top = built.part.size[1] * METRE;
                let target: [f64; 3] = std::array::from_fn(|k| centre[k] + up[k] * top.max(0.05));
                let ray = sub3(target, eye);
                let length2 = dot3(ray, ray);
                if length2 > 0.0 {
                    let along = (-dot3(to_eye, ray) / length2).clamp(0.0, 1.0);
                    let closest: [f64; 3] = std::array::from_fn(|k| to_eye[k] + ray[k] * along);
                    if dot3(closest, closest) < horizon2 {
                        continue;
                    }
                }
                // Parts behind or beside the view, and parts on a spaceport's
                // own ground, must not use up the budget below. A city round a
                // port has both.
                if !flat {
                    let [x, y, z] = camera.point(std::array::from_fn(|k| {
                        centre[k] + up[k] * built.part.size[1] * 0.5 * METRE
                    }));
                    if x.abs() > z * (160.0 / 256.0) + reach * 1.2
                        || y.abs() > z * (79.0 / 256.0) + reach * 1.1
                    {
                        continue;
                    }
                }
                // A port's own town is planned round it; nothing else builds there.
                if !patch.port
                    && self
                        .terrain_streamer
                        .as_ref()
                        .is_some_and(|streamer| streamer.on_port(view.map(|v| v * scale)))
                {
                    continue;
                }
                items.push((range, patch_index, part_index));
            }
        }
        // No early return without buildings: the paving and what stands on it
        // are drawn from their own list below.
        // How much lamp light the settlements in range give the air after dark.
        self.settlement_glow = (items.len() as f32 / 500.0).min(1.0);
        // The nearest are kept; the ground (paving, streets, fields) is queued first
        // and in layout order so it never fights the buildings or itself.
        let nearest_first = |a: &(f64, usize, usize), b: &(f64, usize, usize)| {
            a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2))
        };
        if items.len() > MAX_SCENERY_PARTS {
            items.select_nth_unstable_by(MAX_SCENERY_PARTS, nearest_first);
            items.truncate(MAX_SCENERY_PARTS);
        }
        items.sort_unstable_by(nearest_first);
        let is_ground = |scenery: &[crate::navigation::Patch], item: &(f64, usize, usize)| {
            matches!(
                scenery[item.1].built[item.2].part.shape,
                Form::Flat | Form::Disc
            )
        };
        let (mut ground_items, mut solid_items): (Vec<_>, Vec<_>) = items
            .into_iter()
            .partition(|item| is_ground(&self.scenery, item));
        ground_items.sort_by_key(|item| (item.1, item.2));
        // Nearest first, so the detailed meshes go to the buildings close by.
        solid_items.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut modern_ground: Vec<Solid> = Vec::new();
        let mut modern_built: Vec<Solid> = Vec::new();
        let mut ground_lamps: Vec<Option<SurfaceLamps>> = Vec::new();
        let mut built_lamps: Vec<Option<SurfaceLamps>> = Vec::new();
        let mut city_meshes = Vec::new();
        let mut city_vertices = 0;
        let mut shells = Vec::new();
        // The ground: one mesh for each kind in each square of a settlement.
        for patch in &self.scenery {
            let [east, up, north] = patch.axes;
            for chunk in self.floors_of(patch).iter() {
                let [x, z] = chunk.middle;
                let middle: [f64; 3] =
                    std::array::from_fn(|k| patch.origin[k] + (east[k] * x + north[k] * z) * METRE);
                let view = camera.point(middle);
                let reach = chunk.mesh.bounds[1]
                    .iter()
                    .zip(chunk.mesh.bounds[0])
                    .map(|(high, low)| f64::from(high.abs().max(low.abs())))
                    .fold(0.0, f64::max)
                    * 1.42
                    * METRE;
                let range = dot3(view, view).sqrt();
                if range - reach > RANGE.min(chunk.far / 9.7)
                    || !chunk.shown.at(range / METRE)
                    || view[2] + reach < NEAR
                    || view[0].abs() > view[2] * (160.0 / 256.0) + reach * 1.4
                    || view[1].abs() > view[2] * (79.0 / 256.0) + reach * 1.4
                {
                    continue;
                }
                let at = view.map(|v| v * scale);
                city_meshes.push(ffe_render::MeshInstance {
                    mesh: chunk.mesh.clone(),
                    rows: [east, up, north]
                        .map(|axis| camera.direction(axis).map(|v| (v * METRE * scale) as f32)),
                    origin: at.map(|v| v as f32),
                    map: chunk.slot,
                    landscaping: None,
                    opacity: 1.0,
                    shadow_only: false,
                    woodland: None,
                    geology: None,
                    relief_weight: 0.0,
                    windows: 0,
                    indices: None,
                });
            }
        }
        let ground_meshes = city_meshes.len();
        for (item, is_flat) in ground_items
            .iter()
            .map(|item| (item, true))
            .chain(solid_items.iter().map(|item| (item, false)))
        {
            let (item_range, patch_index, part_index) = *item;
            let patch = &self.scenery[patch_index];
            let [east, up, north] = patch.axes;
            let built = &patch.built[part_index];
            let world = |p: [f64; 3]| -> [f64; 3] {
                std::array::from_fn(|k| {
                    patch.origin[k] + (east[k] * p[0] + up[k] * p[1] + north[k] * p[2]) * METRE
                })
            };
            let form = built.part.shape;
            let [width, height, depth] = built.part.size;
            // Near a spaceport the drawn ground is levelled: stand on it (view mm).
            let mut lift = [0.0; 3];
            if let Some(streamer) = &self.terrain_streamer {
                let base = built
                    .faces
                    .iter()
                    .flat_map(|face| &face.points)
                    .map(|point| point[1])
                    .fold(f64::INFINITY, f64::min);
                if base.is_finite() {
                    let [x, z] = built.part.at;
                    let rise = streamer.port_height(&patch.ground, x, base, z) - base;
                    lift = camera.direction(up).map(|v| v * rise * METRE * scale);
                }
            }
            let projected_height = 256.0 * height * METRE / item_range.max(1.0);
            if matches!(form, Form::Block | Form::Tower | Form::Spire | Form::Round)
                && projected_height >= 0.5
                && city_meshes.len() - ground_meshes < MAX_CITY_MESHES
            {
                let [x, z] = built.part.at;
                let key = (x.round() as i64 as u64).rotate_left(32) ^ z.round() as i64 as u64;
                let detailed = projected_height >= 44.0 && city_vertices < DETAIL_CITY_VERTICES;
                if let Some((mesh, map)) = self
                    .city_models
                    .as_ref()
                    .and_then(|models| models.mesh(key, detailed))
                    .filter(|(mesh, _)| city_vertices + mesh.vertices.len() <= MAX_CITY_VERTICES)
                {
                    let y = built
                        .faces
                        .iter()
                        .flat_map(|face| &face.points)
                        .map(|point| point[1])
                        .fold(f64::INFINITY, f64::min);
                    if y.is_finite() {
                        let [low, high] = mesh.bounds;
                        // The pieces are one unit tall. They keep their own shape,
                        // fitted to the lot rather than stretched to its height.
                        let fit = (width / f64::from(high[0] - low[0]))
                            .min(depth / f64::from(high[2] - low[2]))
                            .min((height * 2.5).max(20.0));
                        let (sin, cos) = built.part.yaw.sin_cos();
                        let axes = [
                            std::array::from_fn(|k| east[k] * cos + north[k] * sin),
                            up,
                            std::array::from_fn(|k| north[k] * cos - east[k] * sin),
                        ];
                        let rows = std::array::from_fn(|k| {
                            camera
                                .direction(axes[k])
                                .map(|axis| (axis * fit * METRE * scale) as f32)
                        });
                        city_vertices += mesh.vertices.len();
                        city_meshes.push(ffe_render::MeshInstance {
                            mesh,
                            rows,
                            origin: {
                                let at = camera.point(world([x, y, z]));
                                std::array::from_fn(|k| (at[k] * scale + lift[k]) as f32)
                            },
                            map,
                            landscaping: None,
                            opacity: 1.0,
                            shadow_only: false,
                            woodland: None,
                            geology: None,
                            relief_weight: 0.0,
                            windows: weathered_seed(built.part.at, patch.grime),
                            indices: None,
                        });
                        continue;
                    }
                }
            }
            // A clear dome: its footing draws below, its glass with the meshes.
            if form == Form::Dome && built.part.material == ffe_core::settlement::Material::Glass {
                let [x, z] = built.part.at;
                let base = built
                    .faces
                    .iter()
                    .flat_map(|face| &face.points)
                    .map(|point| point[1])
                    .fold(f64::NEG_INFINITY, f64::max);
                if base.is_finite() {
                    let radius = width * 0.5;
                    let view = |axis: [f64; 3], size: f64| -> [f32; 3] {
                        camera
                            .direction(axis)
                            .map(|v| (v * size * METRE * scale) as f32)
                    };
                    let at = camera.point(world([x, base, z]));
                    shells.push(crate::modern3d::GlassShell {
                        centre: std::array::from_fn(|k| (at[k] * scale + lift[k]) as f32),
                        axes: [
                            view(east, radius),
                            view(up, height - ffe_core::settlement::DOME_FOOTING),
                            view(north, radius),
                        ],
                        sides: (256.0 * radius * METRE / item_range.max(1.0) / 6.0) as u32 + 8,
                    });
                }
            }
            // A tall part under about 70 pixels is drawn as a plain box and mast.
            let far = !built.far.is_empty() && projected_height < 70.0;
            let faces = if far { &built.far } else { &built.faces };
            for face in faces {
                let normal: [f64; 3] = std::array::from_fn(|k| {
                    east[k] * face.normal[0] + up[k] * face.normal[1] + north[k] * face.normal[2]
                });
                let first = world(face.points[0]);
                if dot3(normal, sub3(eye, first)) <= 0.0 {
                    continue;
                }
                let sun_lit = sun.map_or(0.7, |sun| dot3(normal, sun).max(0.0));
                // Ground is never darker than a dull day; walls take the sun's angle.
                let lit = if face.glow {
                    // Windows read dimmer on the sunlit side.
                    1.0 - 0.45 * sun_lit
                } else if is_flat {
                    0.45 + 0.55 * sun_lit
                } else {
                    0.2 + 0.8 * sun_lit
                };
                let base = ffe_core::settlement::colour(face.material, patch.climate, lit);
                let base = if face.glow {
                    base
                } else {
                    soiled(base, built.part.at, patch.grime)
                };
                let (kind, coordinates) = lamp_face(&built.part, face);
                // To view space (with the lamp coordinates), then clipped against
                // the near plane.
                let polygon: Vec<[f64; 5]> = face
                    .points
                    .iter()
                    .zip(&coordinates)
                    .map(|(p, [u, v])| {
                        let at = camera.point(world(*p));
                        let [x, y, z] = std::array::from_fn(|k| at[k] + lift[k] / scale);
                        [x, y, z, *u, *v]
                    })
                    .collect();
                let mut clipped: Vec<[f64; 5]> = Vec::with_capacity(polygon.len() + 1);
                for i in 0..polygon.len() {
                    let (a, b) = (polygon[i], polygon[(i + 1) % polygon.len()]);
                    let (a_in, b_in) = (a[2] >= NEAR, b[2] >= NEAR);
                    if a_in {
                        clipped.push(a);
                    }
                    if a_in != b_in {
                        let t = (NEAR - a[2]) / (b[2] - a[2]);
                        clipped.push(std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t));
                    }
                }
                let polygon = clipped;
                if polygon.len() < 3 {
                    continue;
                }
                let points: Vec<(i32, i32)> = polygon
                    .iter()
                    .map(|p| {
                        (
                            (160.0 + 256.0 * p[0] / p[2]).round().clamp(-4000.0, 4000.0) as i32,
                            (79.0 - 256.0 * p[1] / p[2]).round().clamp(-4000.0, 4000.0) as i32,
                        )
                    })
                    .collect();
                // Wholly off the view: nothing to draw.
                let (min_x, max_x) = points.iter().fold((i32::MAX, i32::MIN), |(lo, hi), p| {
                    (lo.min(p.0), hi.max(p.0))
                });
                let (min_y, max_y) = points.iter().fold((i32::MAX, i32::MIN), |(lo, hi), p| {
                    (lo.min(p.1), hi.max(p.1))
                });
                if max_x < 0 || min_x > 319 || max_y < 0 || min_y > VIEW_HEIGHT as i32 {
                    continue;
                }
                // A window band under two pixels tall is only noise.
                if face.detail && max_y - min_y < 2 {
                    continue;
                }
                let lamps = SurfaceLamps {
                    kind,
                    seed: lamp_seed(built.part.at),
                    coordinates: polygon.iter().map(|p| [p[3] as f32, p[4] as f32]).collect(),
                };
                let solid = Solid {
                    views: polygon
                        .iter()
                        .map(|p| [p[0], p[1], p[2]].map(|v| (v * scale) as i32))
                        .collect(),
                    rgb: base,
                    texture: None,
                    path: false,
                    outline: None,
                    flame: None,
                    sprite: None,
                };
                if is_flat {
                    modern_ground.push(solid);
                    ground_lamps.push(Some(lamps));
                } else {
                    modern_built.push(solid);
                    built_lamps.push(Some(lamps));
                }
            }
        }
        // The ground first, so the buildings draw over it.
        for (batch, lamps) in [(modern_ground, ground_lamps), (modern_built, built_lamps)] {
            if !batch.is_empty() {
                self.lamps.push((self.batches.len(), lamps));
                self.batches.push(batch);
                self.batch_models.resize(self.batches.len(), None);
            }
        }
        self.queue_traffic(camera, scale, &mut city_meshes);
        if !city_meshes.is_empty() || !shells.is_empty() {
            let batch = self.batches.len();
            self.city_geometry.push((batch, city_meshes));
            self.glass_shells
                .extend(shells.into_iter().map(|shell| (batch, shell)));
            self.lights.extend(sun.map(|direction| {
                (
                    batch,
                    camera
                        .direction(direction)
                        .map(|axis| (-axis * 32768.0) as i32),
                )
            }));
            self.batches.push(Vec::new());
            self.batch_models.resize(self.batches.len(), None);
        }
    }
}

/// A settlement's paving once the ground levelled for a port has moved it.
pub(crate) type LevelledFloors = Arc<Vec<Chunk>>;

impl Screen {
    /// Level the drawn ground to the settlements in sight, and keep plants off
    /// what they have built. `scale` is view millimetres to a flight unit.
    fn settle_ground(&mut self, camera: &Camera, scale: f64) {
        for patch in &self.scenery {
            if let Some(streamer) = &mut self.terrain_streamer {
                streamer.level_settlement(&patch.ground);
            }
            let [east, _, north] = patch.axes;
            self.footprints.push(crate::modern3d::Footprint {
                origin: camera.point(patch.origin).map(|v| (v * scale) as f32),
                east: camera.direction(east).map(|v| v as f32),
                north: camera.direction(north).map(|v| v as f32),
                taken: Arc::clone(&patch.taken),
            });
        }
        let Some(streamer) = &self.terrain_streamer else {
            return;
        };
        let held: std::collections::HashSet<(usize, u64)> = self
            .scenery
            .iter()
            .map(|patch| {
                (
                    Arc::as_ptr(&patch.floors) as usize,
                    streamer.port_revision(&patch.ground),
                )
            })
            .collect();
        self.levelled_floors.retain(|key, _| held.contains(key));
        for patch in &self.scenery {
            let revision = streamer.port_revision(&patch.ground);
            if revision == 0 {
                continue;
            }
            self.levelled_floors
                .entry((Arc::as_ptr(&patch.floors) as usize, revision))
                .or_insert_with(|| {
                    Arc::new(
                        patch
                            .floors
                            .iter()
                            .map(|chunk| {
                                // Each point moves as the ground under it does,
                                // so standing things keep their height.
                                chunk.raised(|x, y, z| {
                                    let ground = patch.ground.ground([x, z]).unwrap_or(y);
                                    y + streamer.port_height(&patch.ground, x, ground, z) - ground
                                })
                            })
                            .collect(),
                    )
                });
        }
    }

    fn floors_of(&self, patch: &crate::navigation::Patch) -> LevelledFloors {
        let revision = self
            .terrain_streamer
            .as_ref()
            .map_or(0, |streamer| streamer.port_revision(&patch.ground));
        self.levelled_floors
            .get(&(Arc::as_ptr(&patch.floors) as usize, revision))
            .unwrap_or(&patch.floors)
            .clone()
    }
}

/// How weathered a building is, 0 to 1: the place's grime, varied from lot to
/// lot.
fn wear(at: [f64; 2], grime: f32) -> f32 {
    let hash = lamp_seed([at[1] + 31.0, at[0] - 17.0]);
    (grime + (f32::from(hash % 1000) / 1000.0 - 0.5) * 0.55).clamp(0.0, 1.0)
}

/// The lamp seed with the building's wear (0 to 3) above it, as the shader reads
/// a façade's.
fn weathered_seed(at: [f64; 2], grime: f32) -> u16 {
    (lamp_seed(at) & 0x0fff).max(1) | (((wear(at, grime) * 3.0).round() as u16) << 12)
}

/// A flat colour dulled towards dust by the building's wear.
fn soiled(colour: [u8; 3], at: [f64; 2], grime: f32) -> [u8; 3] {
    let wear = wear(at, grime) * 0.6;
    let dust = [112.0, 92.0, 70.0];
    std::array::from_fn(|k| {
        let own = f32::from(colour[k]);
        (own + (dust[k] * (own / 160.0) - own) * wear) as u8
    })
}

/// One building's pattern of lamps, from where it stands (never 0).
fn lamp_seed(at: [f64; 2]) -> u16 {
    let [x, z] = at.map(|v| v.round() as i64 as u64);
    let hash = (x.rotate_left(32) ^ z).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    ((hash >> 48) as u16 & 0x7fff).max(1)
}

/// What lamps a settlement face carries, and its corners' coordinates in metres:
/// across and up a wall, or east and north of the part's centre on the ground.
fn lamp_face(
    part: &ffe_core::settlement::Part,
    face: &ffe_core::settlement::Face,
) -> (ffe_render::SettlementFace, Vec<[f64; 2]>) {
    use ffe_core::settlement::{Material, Shape};
    use ffe_render::SettlementFace as Lamps;
    let level = face.normal[1].abs() > 0.7;
    let kind = if face.glow {
        Lamps::Band
    } else if matches!(part.shape, Shape::Flat | Shape::Disc) {
        match face.material {
            Material::Asphalt => Lamps::Street,
            Material::Concrete => Lamps::Paving,
            _ => Lamps::Dark,
        }
    } else if level || part.size[1] < 3.0 {
        Lamps::Dark
    } else {
        Lamps::Wall
    };
    let [x, z] = part.at;
    let (sin, cos) = part.yaw.sin_cos();
    let along = [face.normal[2], -face.normal[0]];
    let length = along[0].hypot(along[1]).max(1.0e-6);
    let coordinates = face
        .points
        .iter()
        .map(|p| {
            let (east, north) = (p[0] - x, p[2] - z);
            if level {
                [east * cos + north * sin, north * cos - east * sin]
            } else {
                [(east * along[0] + north * along[1]) / length, p[1]]
            }
        })
        .collect();
    (kind, coordinates)
}
