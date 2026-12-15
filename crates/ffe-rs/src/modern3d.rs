//! The modern engine's 3-D view: the flight view's models drawn by the GPU at the window's
//! resolution (`ffe_render`), the way FFED3D hands the original's model programs to Direct3D,
//! but from the port's own executor results and with wgpu.
//!
//! In Modern graphics the flight view runs the original drawing as always, except that each
//! model face the executor produced is set aside as a [`Solid`] (its view-space corners and the
//! original's flat colour) instead of being rasterised into the 320x200 frame. The frame then
//! holds everything else: the space colour, stars, background nebula, planets and the effects,
//! and, after the world, the HUD. [`World`] carries the solids (one batch per object, in the
//! original's painter order) and a copy of the frame as the world phase left it.
//!
//! This module draws the frame behind the models (edge-upscaled), the models over it with 4x
//! multisampling and a depth buffer, and then puts back every pixel the game drew after the world
//! phase (the HUD, labels, gunsight, scanner contacts). The same view-space points give the same
//! picture as the original's projection (F1479: `160 + 256x/z`, `79 - 256y/z`), only finer.
//!
//! Nothing here reaches game state: the solids are copies made while drawing, and the Classic
//! engine never sets them aside. See `docs/notes/modern-graphics.md`.

use crate::display::Rect;
use crate::indexed::{LOGICAL_HEIGHT, LOGICAL_WIDTH};
use crate::model_viewer::{Shell, Solid};
use crate::modern::scale2x;
pub use crate::modern_art::WorldBitmap;

/// The flight view's rows; the console starts below them.
pub const VIEW_ROWS: usize = 158;
/// How many levels finer than the "Level of Shape Detail" setting the GPU view has the planets'
/// surfaces subdivided (presentation only: landing and collision use their own query). Each level
/// about doubles the triangles; three overflow the original's node arena on a whole planet.
pub const TERRAIN_DETAIL: i32 = 1;
/// Faces whose normals are closer than this (the cosine of 50 degrees) are shaded smoothly
/// across their shared corners; sharper edges stay sharp.
const SMOOTH_EDGE: f32 = 0.643;
/// How much brighter than its colour the fully saturated parts of an object that gives off light
/// are drawn (fire, a beam), so that they run past white and the bloom spreads them.
const EMISSIVE: f32 = 2.2;
/// The light an object keeps in a planet's full shadow (from the planet's day side and the sky),
/// as a share of its sunlit colour.
const SHADOW_AMBIENT: f32 = 0.3;
/// Render at output resolution. The GPU already uses 4x multisampling.
const SUPERSAMPLE: f32 = 1.0;
/// How strongly the brightest parts (the star, lights, sunlit white) glow: modest.
const BLOOM: f32 = 0.6;
/// How much the frame behind the models is enlarged before the GPU filters it.
const BACKGROUND_SCALE: usize = 2;
/// The nearest view depth the original projects (F1479 rejects `z < 64`).
const NEAR: f32 = 64.0;

/// F1479's projection for a 3-D view of `rows` logical rows: centred on row 79, with
/// 256 units of focal length over a 160-wide, `rows`-high view.
pub fn flight_projection(rows: usize) -> ffe_render::Projection {
    let half = rows as f32 / 2.0;
    ffe_render::Projection {
        x_scale: 256.0 / 160.0,
        y_scale: 256.0 / half,
        near: NEAR,
        y_offset: 1.0 - 79.0 / half,
    }
}

/// The eye's movement from `previous` to `current` (each camera with the projection it
/// was drawn with), as the temporal filter's reprojection: a point of this frame's view
/// space maps to the last frame's by `rotation * p + translation`.
pub fn reprojection(
    previous: (crate::camera::Camera, ffe_render::Projection),
    current: (crate::camera::Camera, ffe_render::Projection),
) -> ffe_render::Reprojection {
    let (before, before_projection) = previous;
    let (now, _) = current;
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    // The rows are the view's basis in flight space: a current view-space vector is
    // expressed in the previous view's rows, and the eye's displacement is too.
    let rotation =
        std::array::from_fn(|i| std::array::from_fn(|j| dot(before.axes[i], now.axes[j]) as f32));
    let moved: [f64; 3] = std::array::from_fn(|k| now.position[k] - before.position[k]);
    let translation = std::array::from_fn(|i| dot(before.axes[i], moved) as f32);
    ffe_render::Reprojection {
        rotation,
        translation,
        previous_projection: before_projection,
    }
}
/// A crisp HUD stroke's width, in original pixels: a little under one, so it reads as a fine line.
const HUD_LINE: f32 = 0.9;
/// The faintest tint a target box's pane is still filled with.
const FAINTEST_PANE: f32 = 0.008;

/// One object's FFED3D replacement model: the model slot, and the object's rows and origin in
/// view space (model units) so the `.X` mesh gets the same transform as the original faces.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Replacement {
    pub model: u32,
    pub animation_word: u16,
    pub facility: bool,
    pub rows: [[f32; 3]; 3],
    pub origin: [f32; 3],
}

#[derive(Clone, Debug, PartialEq)]
pub struct FacilityParts {
    pub owners: Vec<usize>,
    pub children: Vec<Replacement>,
    pub geometry: Option<crate::modern_station::Geometry>,
    /// The loose cover of the world it stands on.
    pub cover: u8,
    /// What a surface port's lit boards read.
    pub banner: Option<ffe_render::ColourMap>,
}

/// A planet's axes in view space (unit rows) and the eye's position in the planet's frame
/// (along those axes, from the planet's centre, in the batch's view units), both as the
/// camera computed them, before anything is rounded to the view space's integers.
///
/// The ground's texture coordinates are metres from the planet's centre. Worked out from
/// the rounded view-space centre and `f32` axes, a planet's radius (tens of millions of
/// units) turned their rounding into tenths of a metre that changed with every turn of the
/// view: the ground's texture swam as the view turned, worst looking down at it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GroundBasis {
    pub rows: [[f64; 3]; 3],
    pub eye: [f64; 3],
}

/// The lamps of one settlement face: what it is, its building's pattern of lamps,
/// and its corners' coordinates on it in metres, one for each of the solid's points.
#[derive(Clone, Debug, PartialEq)]
pub struct SurfaceLamps {
    pub kind: ffe_render::SettlementFace,
    pub seed: u16,
    pub coordinates: Vec<[f32; 2]>,
}

/// Temporary material choices from the debug port inspection.
#[derive(Clone, Debug, PartialEq)]
pub struct PortPreview {
    pub tile_metres: f32,
    pub concrete: Option<[ffe_render::ColourMap; 2]>,
}

pub const PORT_CONCRETE_TILE_METRES: f32 = 30.0;

/// What the flight view set aside for the modern engine this frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct World {
    pub port_preview: Option<PortPreview>,
    /// The drawn objects' faces, one batch per object in the order the original paints them.
    pub batches: Vec<Vec<Solid>>,
    /// Each batch's object model and view-space placement, for FFED3D's replacement models.
    pub batch_models: Vec<Option<Replacement>>,
    pub batch_ship_skins: std::collections::HashMap<usize, crate::ffed3d::ShipSkin>,
    /// Settlement ground and buildings, each list with the batch it draws in.
    pub city_geometry: Vec<(usize, Vec<ffe_render::MeshInstance>)>,
    /// Settlement domes of glass, with the batch each draws in.
    pub glass_shells: Vec<(usize, GlassShell)>,
    /// The settlement faces' lamps, by batch: one entry for each of its solids.
    pub lamps: Vec<(usize, Vec<Option<SurfaceLamps>>)>,
    /// How much lamp light the settlements in range give the night air (0..1).
    pub settlement_glow: f32,
    /// Points over the levelled spaceports to keep clear of vegetation (view mm).
    pub clearings: Vec<[f32; 3]>,
    /// The ground the settlements have built on, kept clear of vegetation too.
    pub footprints: Vec<Footprint>,
    pub facility_parts: std::collections::HashMap<usize, FacilityParts>,
    /// The planets' atmospheres, each with the batch (its planet) it is drawn over.
    pub atmospheres: Vec<(usize, Shell)>,
    /// The atmosphere containing the eye and its conversion into object view units.
    pub local_atmosphere: Option<(usize, f32)>,
    pub terrain_scales: Vec<(usize, f32)>,
    /// For a near-surface planet's batches, its axes and the eye's place in its frame,
    /// unrounded: the ground's texture coordinates and details are measured from these.
    pub ground_bases: Vec<(usize, GroundBasis)>,
    pub terrain_meshes: Vec<(usize, Vec<ffe_render::MeshInstance>)>,
    pub terrain_rivers: Vec<(usize, Vec<crate::modern_terrain::ViewRiver>)>,
    pub clouds: Vec<(usize, ffe_render::Clouds)>,
    /// The light each batch was drawn in (view space, the way the light travels), by batch.
    pub lights: Vec<(usize, [i32; 3])>,
    /// The hyperspace clouds' and blasts' volumes, by batch.
    pub volumes: Vec<(usize, Vec<ffe_render::Volume>)>,
    /// How much of the star an object still sees past the planets (0..1), by batch, for the
    /// objects in a planet's shadow.
    pub eclipses: Vec<(usize, f32)>,
    /// The bodies' batches (star, planets, moons): [`Star::seen`] already counts how much of the
    /// star they hide.
    pub bodies: Vec<usize>,
    /// The primary star for lighting, including when it is behind the camera.
    pub star: Option<Star>,
    /// System stars, with a photosphere batch when they are in front of the camera.
    pub stellar_batches: Vec<(Option<usize>, Star)>,
    pub orbital_bodies: Vec<(usize, crate::modern_terrain::OrbitalBody)>,
    /// The batches that give off light (beams, explosions, a hit's sparks).
    pub glowing: Vec<usize>,
    /// Batches that hide one another by depth, not by draw order.
    pub shared_depth: Vec<usize>,
    /// The batches on fire (explosions): their coloured faces burn.
    pub burning: Vec<usize>,
    /// The generated sky, in flight (open space; not inside a planet's haze).
    pub sky: Option<SkyView>,
    /// The textured faces' bitmaps (their original indices), each once.
    pub bitmaps: Vec<WorldBitmap>,
    /// The logical frame as the world phase left it (without the set-aside faces).
    pub snapshot: Vec<u32>,
    /// The speed dust's streaks, drawn over the world.
    pub dust: Vec<DustStreak>,
    pub overlay: ViewOverlay,
    pub water_view: Option<crate::modern_water::WaterView>,
    pub precipitation: Option<crate::modern_rain::Precipitation>,
    /// HUD shapes drawn crisp over the 3-D view in place of their original pixels.
    pub hud: Vec<HudShape>,
    /// For each logical pixel, the value a crisp HUD shape put there (empty: none): while the
    /// frame still shows it, the 3-D view shows through instead.
    pub crisp: Vec<Option<u32>>,
    /// The view is the whole 320x200 screen (F917's tombstone, drawn under
    /// `ViewHeightGuard::full_screen`), not the 320x158 flight view; F1479's centre stays on
    /// row 79 either way.
    pub full_screen: bool,
    /// How the eye moved since the last frame, for the Modern engine's temporal filter.
    pub reprojection: Option<ffe_render::Reprojection>,
    /// Snow settled on the ground and objects (0..1), the ground's wetness (0..1) and
    /// the local up (towards the sky) in view space.
    pub snow: f32,
    pub wet: f32,
    pub up: [f32; 3],
    /// The Elite II intro's title, redrawn: layers in painter order, in view space.
    pub title: Vec<ffe_render::Batch>,
    /// The Modern intro draws the title mesh below the cinematic viewport.
    pub intro_wordmark: bool,
    /// The status screen's original ship preview viewport.
    pub ship_preview: bool,
    /// Draw FFED3D's 3-D console behind the models (the flight view, not the intro, tunnel or
    /// tombstone). [`Gpu3d`] supplies the console itself.
    pub panel: bool,
}

impl World {
    /// The logical rows the 3-D view covers.
    pub fn rows(&self) -> usize {
        if self.full_screen {
            LOGICAL_HEIGHT
        } else {
            VIEW_ROWS
        }
    }

    pub(crate) fn preview_contains(&self, x: usize, y: usize) -> bool {
        if self.full_screen {
            (21..299).contains(&x) && (34..172).contains(&y)
        } else {
            (189..318).contains(&x) && (2..131).contains(&y)
        }
    }
}

/// Lines and glows over the whole 3-D view, placed in original pixels: the enhancements'
/// jump streaks, veils and flashes. The lines draw in order, each over the last.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ViewOverlay {
    pub lines: Vec<ViewLine>,
    pub glows: Vec<ViewGlow>,
    pub star_motion: Option<[f32; 2]>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewLine {
    pub from: [f32; 2],
    pub to: [f32; 2],
    /// Its width in original pixels.
    pub width: f32,
    /// Red, green, blue (0 to 1) and how much it covers what is under it.
    pub colour: [f32; 4],
}

/// A soft round light, added to what is under it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewGlow {
    pub at: [f32; 2],
    /// Its reach in original pixels.
    pub radius: f32,
    pub colour: [f32; 3],
}

/// `overlay` as a batch for a view whose one original pixel is `pixel` of its own.
fn view_overlay(overlay: &ViewOverlay, pixel: f32) -> ffe_render::Batch {
    // The projection puts (160, 79) at the centre with 256 for the focal length, so at this
    // depth an original pixel is one unit.
    const DEPTH: f32 = 256.0;
    let at = |[x, y]: [f32; 2]| [x - 160.0, 79.0 - y, DEPTH];
    let mut batch = ffe_render::Batch::default();
    batch
        .lines
        .extend(overlay.lines.iter().map(|line| ffe_render::Line {
            positions: [at(line.from), at(line.to)],
            colour: line.colour,
            width: pixel * line.width,
        }));
    batch
        .sprites
        .extend(overlay.glows.iter().map(|glow| ffe_render::Sprite {
            position: at(glow.at),
            size: 0.0,
            colour: [0.0; 3],
            halo_size: pixel * glow.radius * 2.0,
            halo: glow.colour,
            photosphere: false,
            streak: 0.0,
            depth_test_at_source: false,
        }));
    batch
}

/// One mote of speed dust: from where it is (`head`) to where it was (`tail`), in view space at
/// its own scale, how strongly it shows (`alpha`, 0 to 1) and how near it is (`near`, 1 at the
/// ship, 0 at the edge of its layer).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DustStreak {
    pub head: [f32; 3],
    pub tail: [f32; 3],
    pub alpha: f32,
    pub near: f32,
}

/// The speed dust over the world: each streak a fine line, a little wider the nearer it is, pale
/// blue, brightest at the mote and tapering to nothing along its trail (four steps).
fn dust(streaks: &[DustStreak], pixel: f32) -> ffe_render::Batch {
    const STEPS: usize = 4;
    let mut batch = ffe_render::Batch::default();
    for streak in streaks {
        let at = |t: f32| -> [f32; 3] {
            std::array::from_fn(|k| streak.head[k] + (streak.tail[k] - streak.head[k]) * t)
        };
        let width = pixel * (0.3 + 0.45 * streak.near);
        let bright = streak.alpha.clamp(0.0, 1.0);
        for step in 0..STEPS {
            let (from, to) = (step as f32 / STEPS as f32, (step + 1) as f32 / STEPS as f32);
            let fade = (1.0 - from) * (1.0 - from).sqrt();
            batch.lines.push(ffe_render::Line {
                positions: [at(from), at(to)],
                // Straight alpha: dimming the colour as well would count it twice.
                colour: [0.74, 0.83, 1.0, bright * fade],
                width: width * (1.0 - 0.5 * from),
            });
        }
    }
    batch
}

/// FFED3D's replacement mesh in the object's view-space placement: each `.X` unit is 10,000
/// model units, as FFED3D's `DIVIDER` maps the original vertices into `.X` space.
fn replacement_point(p: [f32; 3], placement: &Replacement, tris: &crate::ffed3d::Tris) -> [f32; 3] {
    let p: [f32; 3] = std::array::from_fn(|k| (p[k] * tris.scale[k] + tris.offset[k]) * 10_000.0);
    std::array::from_fn(|k| {
        placement.origin[k]
            + placement.rows[0][k] * p[0]
            + placement.rows[1][k] * p[1]
            + placement.rows[2][k] * p[2]
    })
}

fn replacement_visible(
    bounds: [[f32; 3]; 2],
    placement: &Replacement,
    tris: &crate::ffed3d::Tris,
    rows: usize,
) -> bool {
    let corners: [[f32; 3]; 8] = std::array::from_fn(|i| {
        replacement_point(
            std::array::from_fn(|k| bounds[(i >> k) & 1][k]),
            placement,
            tris,
        )
    });
    // The cruiser's exterior can overlap the landed view. Keep its in-game
    // geometry when the eye is inside or very close to the shell.
    if placement.model == 71 {
        let near_shell = (placement.origin[2] * 0.10).max(NEAR);
        if corners.iter().any(|p| p[2] <= near_shell)
            && corners.iter().any(|p| p[2] >= 0.0)
            && (0..2)
                .all(|k| corners.iter().any(|p| p[k] <= 0.0) && corners.iter().any(|p| p[k] >= 0.0))
        {
            return false;
        }
    }
    view_bounds_visible(&corners, rows)
}

fn view_bounds_visible(corners: &[[f32; 3]; 8], rows: usize) -> bool {
    let bottom = (rows as f32 - 79.0) / 256.0;
    !corners.iter().all(|p| p[2] < NEAR)
        && !corners.iter().all(|p| p[0] < -p[2] * 0.625)
        && !corners.iter().all(|p| p[0] > p[2] * 0.625)
        && !corners.iter().all(|p| p[1] < -p[2] * bottom)
        && !corners.iter().all(|p| p[1] > p[2] * (79.0 / 256.0))
}

#[allow(clippy::too_many_arguments)]
fn replacement_triangles_into(
    mesh: &ffe_convert::xfile::Model,
    placement: &Replacement,
    map: Option<u32>,
    tris: &crate::ffed3d::Tris,
    preview: bool,
    landscaping: Option<&Replacement>,
    viewport_rows: usize,
    offscreen: &mut Vec<[[f32; 3]; 3]>,
    out: &mut Vec<ffe_render::Triangle>,
) {
    let place = |p| replacement_point(p, placement, tris);
    // A normal turns with the object's rows; a non-uniform scale bends it the other way.
    let inverse_scale = tris
        .scale
        .map(|k| if k.abs() > 1.0e-6 { 1.0 / k } else { 1.0 });
    let turn = |n: [f32; 3]| -> [f32; 3] {
        let n = [
            n[0] * inverse_scale[0],
            n[1] * inverse_scale[1],
            n[2] * inverse_scale[2],
        ];
        let v: [f32; 3] = std::array::from_fn(|k| {
            placement.rows[0][k] * n[0] + placement.rows[1][k] * n[1] + placement.rows[2][k] * n[2]
        });
        let length = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        if length > 1.0e-9 {
            v.map(|c| c / length)
        } else {
            [0.0, 0.0, -1.0]
        }
    };
    // A ship's mesh moves its own undercarriage (and doors and flaps) by the same
    // word the original ran its model with.
    let ship = !placement.facility
        && (crate::ships::FIRST_SHIP..=crate::ships::LAST_SHIP).contains(&placement.model);
    let pose = if matches!(placement.model, 227 | 234 | 236) || ship {
        let closed = f32::from(placement.animation_word) / 65_535.0;
        // The cage asset is a closed-open-closed loop. Sample its opening
        // half so the original door word controls a single direction.
        let time = if placement.model == 234 {
            (1.0 - closed) * 0.5
        } else {
            closed
        };
        mesh.door_pose(time)
    } else {
        Default::default()
    };
    let cull = placement.facility && !preview && mesh.triangles.len() >= 512;
    let bottom = (viewport_rows as f32 - 79.0) / 256.0;
    mesh.triangles
        .iter()
        .filter_map(|triangle| {
            let colour = triangle
                .material
                .and_then(|index| mesh.materials.get(index))
                .map_or([0.8, 0.8, 0.8, 1.0], |material| material.colour);
            let (positions, normals) = pose.corners(triangle);
            let positions = positions.map(place);
            if cull {
                let mut outside = 31;
                for [x, y, z] in positions {
                    outside &= u8::from(z < NEAR)
                        | (u8::from(x < -z * 0.625) << 1)
                        | (u8::from(x > z * 0.625) << 2)
                        | (u8::from(y < -z * bottom) << 3)
                        | (u8::from(y > z * (79.0 / 256.0)) << 4);
                    if outside == 0 {
                        break;
                    }
                }
                if outside != 0 {
                    if colour[3] >= 0.98 {
                        offscreen.push(positions);
                    }
                    return None;
                }
            }
            let landscape = landscaping.is_some_and(|port| landscape_face(port, positions));
            Some(ffe_render::Triangle {
                positions,
                colours: [colour; 3],
                texture: map.map(|map| ffe_render::FaceTexture {
                    map,
                    palette: if landscape { u32::MAX } else { 0 },
                    uvs: triangle.uvs.unwrap_or([[0.0, 0.0]; 3]),
                    colour: true,
                    field: [0.0; 3],
                    terrain_z: [0.0; 3],
                }),
                fire: None,
                normals: normals.map(|normals| normals.map(turn)),
            })
        })
        .for_each(|triangle| out.push(triangle));
}

// The atlas includes lawns, paths and building skins. Only broad, nearly
// horizontal faces at the original pad's ground level are landscaping.
fn landscape_face(port: &Replacement, positions: [[f32; 3]; 3]) -> bool {
    positions.iter().all(|p| {
        let relative = std::array::from_fn(|k| p[k] - port.origin[k]);
        planet_dot(relative, port.rows[1]).abs() < 18_000.0
    }) && pavement(port, positions).is_some()
}

fn retain_mesh(
    mesh: &ffe_convert::xfile::Model,
    placement: &Replacement,
    tris: &crate::ffed3d::Tris,
    landscaping: Option<&Replacement>,
    occlusion: bool,
) -> Option<std::sync::Arc<ffe_render::StaticMesh>> {
    let mut vertices = Vec::with_capacity(mesh.triangles.len() * 3);
    let mut bounds = [[f32::INFINITY; 3], [f32::NEG_INFINITY; 3]];
    let inverse_scale = tris
        .scale
        .map(|k| if k.abs() > 1.0e-6 { k.recip() } else { 1.0 });
    for face in &mesh.triangles {
        let normals = face.normals?;
        let colour = face
            .material
            .and_then(|index| mesh.materials.get(index))
            .map_or([0.8, 0.8, 0.8, 1.0], |material| material.colour);
        if colour[3] < 0.98 {
            return None;
        }
        let landscape = landscaping.is_some_and(|port| {
            landscape_face(
                port,
                face.positions
                    .map(|p| replacement_point(p, placement, tris)),
            )
        });
        let uvs = face.uvs.unwrap_or_default();
        for k in 0..3 {
            let position = std::array::from_fn(|i| {
                (face.positions[k][i] * tris.scale[i] + tris.offset[i]) * 10_000.0
            });
            for i in 0..3 {
                bounds[0][i] = bounds[0][i].min(position[i]);
                bounds[1][i] = bounds[1][i].max(position[i]);
            }
            vertices.push(ffe_render::MeshVertex {
                position,
                landscape: f32::from(landscape),
                normal: std::array::from_fn(|i| normals[k][i] * inverse_scale[i]),
                uv: uvs[k],
                colour,
                canopy: 0.0,
                terrain_y: 0.0,
                relief: [0.0; 3],
            });
        }
    }
    if occlusion {
        crate::modern_occlusion::bake(&mut vertices, bounds, 0.3);
    }
    Some(std::sync::Arc::new(ffe_render::StaticMesh {
        vertices,
        bounds,
    }))
}

/// How much of the star's light reaches an observer inside a planet's atmosphere, per colour
/// (1 in open space): a star low in the sky shines through a long path of air, so it is dimmer and
/// redder, and one at the horizon almost sets. The path grows as `1 / (sin elevation + 0.05)` (the
/// elevation is measured from the local horizon, the planet's centre to the eye) and its length
/// by how deep in the air the eye is; blue is scattered out the most.
pub fn dusk(world: &World) -> [f32; 3] {
    world
        .star
        .as_ref()
        .map_or([1.0; 3], |star| stellar_transmission(world, star))
}

fn stellar_transmission(world: &World, star: &Star) -> [f32; 3] {
    let mut worst = [1.0f32; 3];
    for (_, shell) in &world.atmospheres {
        if (138..=148).contains(&shell.model) {
            continue;
        }
        let centre = shell.centre.map(|c| c as f32);
        let distance =
            (centre[0] * centre[0] + centre[1] * centre[1] + centre[2] * centre[2]).sqrt();
        let (radius, outer) = (shell.radius as f32, shell.outer as f32);
        if distance <= 0.0 || distance >= outer || outer <= radius {
            continue;
        }
        // Up is from the planet's centre to the eye.
        let up = centre.map(|c| -c / distance);
        let elevation =
            (up[0] * star.direction[0] + up[1] * star.direction[1] + up[2] * star.direction[2])
                .clamp(-1.0, 1.0);
        let depth = ((outer - distance) / (outer - radius)).clamp(0.0, 1.0);
        let path = 1.0 / (elevation.max(0.0) + 0.05);
        let through = [0.06f32, 0.12, 0.22].map(|k| (-k * path * depth).exp());
        for k in 0..3 {
            worst[k] = worst[k].min(through[k]);
        }
    }
    worst
}

/// `rgb` with each channel scaled by `factor` (0..1).
fn scaled(rgb: [u8; 3], factor: [f32; 3]) -> [u8; 3] {
    std::array::from_fn(|k| (f32::from(rgb[k]) * factor[k]).round().clamp(0.0, 255.0) as u8)
}

/// The original's terrain bitmaps FFED3D replaces with a grey detail texture of its own
/// (`tex94`, the hillsides, and `tex64`, the plains: the AJ readme's "tex94", and `planet.cpp`'s
/// texture numbers 94 and 64). The other terrain bitmaps have no file of that number.
fn planet_material(
    pose: Replacement,
    positions: [[f32; 3]; 3],
    light: Option<[i32; 3]>,
) -> ([[f32; 2]; 3], [f32; 3]) {
    let normals = positions.map(|p| {
        let offset = std::array::from_fn::<_, 3, _>(|k| p[k] - pose.origin[k]);
        let length = offset.iter().map(|v| v * v).sum::<f32>().sqrt().max(1.0);
        offset.map(|v| v / length)
    });
    let mut uvs = normals.map(|normal| {
        let [x, y, z] = pose
            .rows
            .map(|axis| (0..3).map(|k| normal[k] * axis[k]).sum::<f32>());
        [
            0.5 + x.atan2(z) / std::f32::consts::TAU,
            0.5 - y.clamp(-1.0, 1.0).asin() / std::f32::consts::PI,
        ]
    });
    let min = uvs.iter().map(|uv| uv[0]).fold(1.0, f32::min);
    let max = uvs.iter().map(|uv| uv[0]).fold(0.0, f32::max);
    if max - min > 0.5 {
        for uv in &mut uvs {
            if uv[0] < 0.5 {
                uv[0] += 1.0;
            }
        }
    }
    let shades = normals.map(|normal| {
        light.map_or(1.0, |light| {
            let sun = (0..3)
                .map(|k| -normal[k] * light[k] as f32 / 32768.0)
                .sum::<f32>();
            0.28 + 0.72 * sun.clamp(0.0, 1.0)
        })
    });
    (uvs, shades)
}

fn terrain_detail_uv(pose: Replacement, point: [f32; 3]) -> [f32; 2] {
    let radial = std::array::from_fn(|k| point[k] - pose.origin[k]);
    let length = planet_dot(radial, radial).sqrt().max(1.0);
    let [x, y, z] = pose.rows.map(|row| planet_dot(radial, row) / length);
    [(x + 0.37 * y) * 8.0, (z + 0.53 * y) * 8.0]
}

fn terrain_bitmap(number: u32) -> bool {
    (52..=95).contains(&number)
}

/// `map` scaled so its mean brightness is one half (a grey detail texture then keeps the face's
/// own colour when that is doubled), under an id of its own. `None` for a texture with no
/// brightness to scale.
fn detail_map(map: &ffe_render::ColourMap) -> Option<ffe_render::ColourMap> {
    let texels = map.rgba.chunks_exact(4);
    let count = texels.len().max(1) as f32;
    let mean = texels
        .map(|t| (f32::from(t[0]) + f32::from(t[1]) + f32::from(t[2])) / 3.0)
        .sum::<f32>()
        / count
        / 255.0;
    if mean <= 0.0 {
        return None;
    }
    let gain = 0.5 / mean;
    let rgba: Vec<u8> = map
        .rgba
        .chunks_exact(4)
        .flat_map(|t| {
            [
                (f32::from(t[0]) * gain).min(255.0) as u8,
                (f32::from(t[1]) * gain).min(255.0) as u8,
                (f32::from(t[2]) * gain).min(255.0) as u8,
                t[3],
            ]
        })
        .collect();
    Some(ffe_render::ColourMap {
        id: map.id | 1 << 60,
        width: map.width,
        height: map.height,
        rgba: rgba.into(),
    })
}

/// FFED3D's ambient level (`ambient` = 32/255 in `w32video.cpp`).
const FFED3D_AMBIENT: f32 = 32.0 / 255.0;

fn station_interior(model: u32) -> bool {
    matches!(model, 227 | 233..=236)
}

/// Half the width and height of the shut leaves in the art's lift door.
const DOOR_LEAVES: [f32; 2] = [57_340.0, 24_575.0];

/// Plain Modern's lift cabin. `leaves` is the door texture's colour map.
fn lift_cabin(placement: &Replacement, leaves: Option<u32>, batch: &mut ffe_render::Batch) {
    let point = |p: [f32; 3]| {
        std::array::from_fn(|i| {
            placement.origin[i]
                + (0..3)
                    .map(|axis| placement.rows[axis][i] * p[axis])
                    .sum::<f32>()
        })
    };
    let mut panel = |corners: [[f32; 3]; 4], size: [f32; 2], colour: [f32; 3], strip: bool| {
        let uv = [[0.0, 0.0], [size[0], 0.0], size, [0.0, size[1]]];
        let [r, g, b] = colour;
        for face in [[0, 1, 2], [0, 2, 3]] {
            batch.triangles.push(ffe_render::Triangle {
                positions: face.map(|i| point(corners[i])),
                colours: [[r, g, b, 1.0]; 3],
                texture: Some(if strip {
                    ffe_render::FaceTexture::lift_strip()
                } else {
                    ffe_render::FaceTexture::lift_metal(face.map(|i| uv[i]))
                }),
                fire: None,
                normals: None,
            });
        }
    };
    let (left, right, floor, ceiling, rear, door) = (
        -41_000.0, 41_000.0, -14_000.0, 56_000.0, -75_000.0, 92_000.0,
    );
    for (height, colour) in [(floor, [0.20, 0.25, 0.29]), (ceiling, [0.18, 0.23, 0.28])] {
        panel(
            [
                [left, height, rear],
                [right, height, rear],
                [right, height, door],
                [left, height, door],
            ],
            [4.0, 9.0],
            colour,
            false,
        );
    }
    for side in [left, right] {
        panel(
            [
                [side, floor, rear],
                [side, floor, door],
                [side, ceiling, door],
                [side, ceiling, rear],
            ],
            [9.0, 4.0],
            [0.27, 0.33, 0.39],
            false,
        );
        let x = side * 0.997;
        for (bottom, top, colour) in [
            (-7_000.0, -5_500.0, [0.36, 0.91, 1.16]),
            (44_000.0, 46_500.0, [0.80, 1.13, 1.35]),
        ] {
            for z in [-58_000.0, -15_000.0, 28_000.0, 71_000.0] {
                panel(
                    [
                        [x, bottom, z],
                        [x, bottom, z + 15_000.0],
                        [x, top, z + 15_000.0],
                        [x, top, z],
                    ],
                    [1.0; 2],
                    colour,
                    true,
                );
            }
        }
    }
    if placement.animation_word == u16::MAX {
        // The wait frame used to inherit the closed bulkhead from the
        // previous software frame. Draw it explicitly in the GPU cabin.
        let z = door - 100.0;
        panel(
            [
                [left, floor, z],
                [right, floor, z],
                [right, ceiling, z],
                [left, ceiling, z],
            ],
            [4.0, 3.0],
            [0.27, 0.33, 0.40],
            false,
        );
        // The shut leaves, where and as large as the art's own.
        if let Some(map) = leaves {
            let [x, y] = DOOR_LEAVES;
            let z = door - 250.0;
            let corners = [[-x, -y, z], [x, -y, z], [x, y, z], [-x, y, z]];
            let uv = [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]];
            for face in [[0, 1, 2], [0, 2, 3]] {
                batch.triangles.push(ffe_render::Triangle {
                    positions: face.map(|i| point(corners[i])),
                    // Matched to the art's leaves under the cabin's lamps.
                    colours: [[1.18, 1.36, 1.55, 1.0]; 3],
                    texture: Some(ffe_render::FaceTexture {
                        map,
                        palette: 0,
                        uvs: face.map(|i| uv[i]),
                        colour: true,
                        field: [0.0; 3],
                        terrain_z: [0.0; 3],
                    }),
                    fire: None,
                    normals: None,
                });
            }
        }
    }
}

fn terrain_light(world: &World, batch: usize) -> Option<ffe_render::Light> {
    let (_, vector) = world.lights.iter().find(|(over, _)| *over == batch)?;
    let vector = vector.map(|v| v as f32);
    let length = planet_dot(vector, vector).sqrt();
    if length <= 0.0 {
        return None;
    }
    let colour = if world
        .terrain_scales
        .iter()
        .any(|(index, _)| *index == batch)
    {
        surface_starlight(world)
    } else {
        world
            .star
            .as_ref()
            .map_or([1.0; 3], |star| daylight_spectrum(star, 0.0))
    };
    // The sun can be below the observer's horizon while lighting distant
    // ground. The terrain normal determines which part of the globe is lit.
    Some(ffe_render::Light {
        direction: vector.map(|v| -v / length),
        colour,
        ambient: FFED3D_AMBIENT,
        ship: false,
        building: false,
        hull: None,
    })
}

/// The light a replacement model is lit by, as FFED3D sets it for `ships.fx`/`models.fx`: the
/// direction towards the simulated star, its spectrum, irradiance and eclipse visibility.
/// Unlit legacy batches keep their original material response.
fn replacement_light(world: &World, batch: usize, model: u32) -> Option<ffe_render::Light> {
    if world.ship_preview || station_interior(model) {
        return Some(ffe_render::Light {
            direction: [-0.38, 0.78, -0.50],
            colour: if world.ship_preview {
                [1.05, 1.02, 0.98]
            } else {
                [0.62, 0.72, 0.84]
            },
            ambient: if world.ship_preview { 0.57 } else { 0.38 },
            ship: false,
            building: false,
            hull: None,
        });
    }
    let (_, vector) = world.lights.iter().find(|(over, _)| *over == batch)?;
    let v = vector.map(|c| c as f32);
    let length = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if length <= 0.0 {
        return None;
    }
    // A low sun lights a model more gently than it dims the sun itself (the square root).
    let low = dusk(world).map(f32::sqrt);
    let source = surface_starlight(world);
    let colour = std::array::from_fn(|k| source[k] * low[k]);
    let visible = world
        .eclipses
        .iter()
        .find(|(index, _)| *index == batch)
        .map_or(1.0, |(_, fraction)| *fraction)
        .min(
            world
                .star
                .as_ref()
                .map_or(1.0, |star| horizon_visibility(world, star)),
        );
    let hull = world
        .facility_parts
        .get(&batch)
        .is_some_and(|parts| {
            matches!(
                parts.geometry,
                Some(crate::modern_station::Geometry::Orbital { .. })
            )
        })
        .then(|| station_surroundings(world));
    Some(ffe_render::Light {
        direction: world
            .star
            .as_ref()
            .map_or_else(|| v.map(|c| -c / length), |star| star.direction),
        colour: colour.map(|channel| channel * visible),
        ambient: FFED3D_AMBIENT,
        // FFED3D AJ's group shaders: ships 15..69 use `ships.fx`, the rest `models.fx`.
        ship: (15..=69).contains(&model),
        building: world
            .batch_models
            .get(batch)
            .and_then(Option::as_ref)
            .is_some_and(|placement| placement.facility && !station_interior(placement.model)),
        hull,
    })
}

/// What a space station's hull mirrors: the planet that fills most of its sky, if any.
fn station_surroundings(world: &World) -> ffe_render::Surroundings {
    let shells = world.atmospheres.iter().map(|(_, shell)| {
        let centre = shell.centre.map(f64::from);
        (centre, shell.radius as f64, shell.rgb)
    });
    let globes = world
        .orbital_bodies
        .iter()
        .map(|(_, body)| (body.centre, body.radius, body.colour));
    let mut around = ffe_render::Surroundings::default();
    for (centre, radius, rgb) in globes.chain(shells) {
        let distance = centre.iter().map(|v| v * v).sum::<f64>().sqrt();
        if distance <= 0.0 {
            continue;
        }
        let size = (radius / distance).min(0.995) as f32;
        if size > around.size {
            around = ffe_render::Surroundings {
                planet: centre.map(|v| (v / distance) as f32),
                size,
                // Art colours are brighter than a planet seen whole: its clouds and
                // oceans average to a soft, bluish grey-green.
                colour: [0, 1, 2].map(|k| f32::from(rgb[k]) / 255.0 * 0.55 + [0.05, 0.08, 0.13][k]),
            };
        }
    }
    around
}

/// A HUD shape the modern engine draws as anti-aliased strokes at the output's resolution in place
/// of the original's pixels (the gunsight and the targetter's cursor): polylines in the logical
/// frame's coordinates (a pixel's centre at .5), in the frame's 4:3 shape.
#[derive(Clone, Debug, PartialEq)]
pub struct HudShape {
    pub rgb: [u8; 3],
    pub strokes: Vec<Vec<[f32; 2]>>,
    /// A convex polygon to fill (none when empty).
    pub fill: Vec<[f32; 2]>,
    /// How much of what lies under the shape it covers, 0 to 1.
    pub alpha: f32,
    /// The strokes' width in original pixels.
    pub width: f32,
}

impl HudShape {
    /// Opaque crisp lines.
    pub fn lines(rgb: [u8; 3], strokes: Vec<Vec<[f32; 2]>>) -> Self {
        Self {
            rgb,
            strokes,
            fill: Vec::new(),
            alpha: 1.0,
            width: HUD_LINE,
        }
    }

    /// A filled convex polygon.
    pub fn filled(rgb: [u8; 3], alpha: f32, corners: Vec<[f32; 2]>) -> Self {
        Self {
            fill: corners,
            alpha,
            ..Self::lines(rgb, Vec::new())
        }
    }

    /// A filled disc.
    pub fn disc(centre: [f32; 2], radius: f32, rgb: [u8; 3], alpha: f32) -> Self {
        Self::filled(rgb, alpha, arc(centre, radius, 0.0, 348.0))
    }

    /// The Modern fixed gunsight uses bitmap 97's centre and broken-ring silhouette.
    /// The strokes are slightly translucent and white, with no dark keyline, so the sight
    /// reads as light projected on the view rather than a bordered decal.
    pub fn gunsight(at: [f32; 2]) -> [Self; 2] {
        let centre = [at[0] + 30.5, at[1] + 30.5];
        let line = |a: [f32; 2], b: [f32; 2]| {
            vec![
                [centre[0] + a[0], centre[1] + a[1]],
                [centre[0] + b[0], centre[1] + b[1]],
            ]
        };
        let mut primary = Vec::new();
        let mut graduations = Vec::new();
        for sign in [-1.0f32, 1.0] {
            primary.push(line([0.0, sign * 11.0], [0.0, sign * 30.0]));
            primary.push(line([sign * 11.0, 0.0], [sign * 30.0, 0.0]));
            for (out, half) in [(13.0, 1.35), (18.0, 0.8), (23.0, 1.05)] {
                graduations.push(line([-half, sign * out], [half, sign * out]));
                graduations.push(line([sign * out, -half], [sign * out, half]));
            }
        }
        for angle in [0.0, 90.0, 180.0, 270.0] {
            primary.push(arc(centre, 28.8, angle - 17.0, angle + 17.0));
            graduations.push(arc(centre, 28.8, angle + 42.0, angle + 48.0));
        }
        let graduations = Self {
            alpha: 0.64,
            width: 0.48,
            ..Self::lines([196, 230, 245], graduations)
        };
        let primary = Self {
            alpha: 0.80,
            width: 0.66,
            ..Self::lines([240, 250, 255], primary)
        };
        [graduations, primary]
    }

    /// F1112's velocity marker, secondary bitmap 98 (35x35) with its top left at `at`: four corner
    /// arcs of radius 16.8 about the bitmap's centre pixel, each 56 degrees long on a diagonal, in
    /// `ring`, and on each diagonal a spoke from 7 to 18.4 pixels out in `spoke`.
    pub fn velocity_marker(at: [f32; 2], ring: [u8; 3], spoke: [u8; 3]) -> [Self; 2] {
        let centre = [at[0] + 17.5, at[1] + 17.5];
        let diagonals = [45.0f32, 135.0, 225.0, 315.0];
        let arcs = diagonals
            .iter()
            .map(|middle| arc(centre, 16.8, middle - 28.0, middle + 28.0))
            .collect();
        let spokes = diagonals
            .iter()
            .map(|angle| {
                let (sin, cos) = angle.to_radians().sin_cos();
                [7.0, 18.4]
                    .map(|out| [centre[0] + cos * out, centre[1] + sin * out])
                    .to_vec()
            })
            .collect();
        [Self::lines(ring, arcs), Self::lines(spoke, spokes)]
    }

    /// A head-up display's target reticle, `half` pixels each way from `centre`: a faint tinted
    /// pane with cut corners, a thin edge round it, and bright corner brackets with a soft glow.
    /// `strength` (0 to 1) dims the whole of it.
    pub fn reticle(centre: [f32; 2], half: f32, rgb: [u8; 3], strength: f32) -> Vec<Self> {
        let cut = (half * 0.18).min(3.0);
        let arm = (half * 0.45).max(cut + 1.0);
        let [x, y] = centre;
        let corners = [[-1.0f32, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]];
        let brackets: Vec<Vec<[f32; 2]>> = corners
            .iter()
            .map(|&[sx, sy]| {
                vec![
                    [x + sx * half, y + sy * (half - arm)],
                    [x + sx * half, y + sy * (half - cut)],
                    [x + sx * (half - cut), y + sy * half],
                    [x + sx * (half - arm), y + sy * half],
                ]
            })
            .collect();
        let near = half - cut;
        let mut pane = vec![
            [x - near, y - half],
            [x + near, y - half],
            [x + half, y - near],
            [x + half, y + near],
            [x + near, y + half],
            [x - near, y + half],
            [x - half, y + near],
            [x - half, y - near],
        ];
        // A large box's pane is fainter, so that it does not veil the view. The largest one's
        // would change no pixel by more than a level or two for all its area, so it has none.
        let tint = 0.07 * strength * (12.0 / half).min(1.0);
        let tint = (tint >= FAINTEST_PANE).then(|| Self::filled(rgb, tint, pane.clone()));
        pane.push(pane[0]);
        let edge = Self {
            alpha: 0.22 * strength,
            width: HUD_LINE * 0.55,
            ..Self::lines(rgb, vec![pane])
        };
        let glow = Self {
            alpha: 0.20 * strength,
            width: HUD_LINE * 3.0,
            ..Self::lines(rgb, brackets.clone())
        };
        let bright = Self {
            alpha: 0.85 * strength,
            ..Self::lines(rgb, brackets)
        };
        tint.into_iter().chain([edge, glow, bright]).collect()
    }

    /// A circle about a pixel's centre.
    pub fn circle(centre: (i32, i32), radius: f32, rgb: [u8; 3]) -> Self {
        let centre = [centre.0 as f32 + 0.5, centre.1 as f32 + 0.5];
        Self::lines(rgb, vec![arc(centre, radius, 0.0, 360.0)])
    }

    /// A square `half` pixels each way from a pixel's centre.
    pub fn square(centre: (i32, i32), half: i32, rgb: [u8; 3]) -> Self {
        let (x, y) = (centre.0 as f32 + 0.5, centre.1 as f32 + 0.5);
        let h = half as f32;
        Self::lines(
            rgb,
            vec![vec![
                [x - h, y - h],
                [x + h, y - h],
                [x + h, y + h],
                [x - h, y + h],
                [x - h, y - h],
            ]],
        )
    }
}

/// An arc from `from` to `to` degrees (clockwise on the screen from the right), in two-degree steps.
fn arc(centre: [f32; 2], radius: f32, from: f32, to: f32) -> Vec<[f32; 2]> {
    let steps = ((to - from) / 2.0).ceil().max(1.0) as usize;
    (0..=steps)
        .map(|k| {
            let angle = (from + (to - from) * k as f32 / steps as f32).to_radians();
            [
                centre[0] + radius * angle.cos(),
                centre[1] + radius * angle.sin(),
            ]
        })
        .collect()
}

/// The columns of the row whose middle is `middle` that lie within `reach` of the line from
/// `a` to `b`.
fn stroke_columns(a: [f32; 2], b: [f32; 2], middle: f32, reach: f32) -> Option<[f32; 2]> {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let (from, to) = if dy.abs() < 1e-3 {
        if (a[1] - middle).abs() > reach + 1e-3 {
            return None;
        }
        (0.0, 1.0)
    } else {
        let low = (middle - reach - a[1]) / dy;
        let high = (middle + reach - a[1]) / dy;
        (low.min(high).max(0.0), low.max(high).min(1.0))
    };
    if from > to {
        return None;
    }
    let (u, v) = (a[0] + dx * from, a[0] + dx * to);
    Some([u.min(v) - reach, u.max(v) + reach])
}

/// The stretch of a row, `middle` down, that lies more than `depth` inside every edge of the
/// polygon `fill`, which `turn`s one way or the other.
fn fill_columns(fill: &[[f32; 2]], turn: f32, middle: f32, depth: f32) -> Option<[f32; 2]> {
    let mut span = [f32::MIN, f32::MAX];
    for (a, b) in fill.iter().zip(fill.iter().cycle().skip(1)) {
        let d = [b[0] - a[0], b[1] - a[1]];
        let length = (d[0] * d[0] + d[1] * d[1]).sqrt();
        if length <= 0.0 {
            continue;
        }
        // How far inside this edge a point of the row is: `at + slope * x`.
        let slope = -turn * d[1] / length;
        let at = turn * (d[0] * (middle - a[1]) + d[1] * a[0]) / length;
        if slope > 1e-6 {
            span[0] = span[0].max((depth - at) / slope);
        } else if slope < -1e-6 {
            span[1] = span[1].min((depth - at) / slope);
        } else if at + slope * a[0] <= depth {
            return None;
        }
    }
    (span[0] <= span[1]).then_some(span)
}

/// Draw the HUD's crisp shapes into `rect` of `target` (`width` pixels a row), above the console:
/// each stroke a round-ended line of its shape's width ([`HUD_LINE`] unless set) and each fill a
/// convex polygon, edges anti-aliased. A shape's strokes are covered together, so where they
/// cross the colour is laid down once. Each row is worked only where the shape reaches it, so
/// that a large outline costs by its length and not by the area it goes round.
pub(crate) fn draw_hud(
    shapes: &[HudShape],
    target: &mut [u32],
    width: usize,
    rect: Rect,
    layer: bool,
) {
    let (sx, sy) = (
        rect.width as f32 / LOGICAL_WIDTH as f32,
        rect.height as f32 / LOGICAL_HEIGHT as f32,
    );
    let bottom = rect.y + rect.height * VIEW_ROWS / LOGICAL_HEIGHT;
    let place = |p: &[f32; 2]| [rect.x as f32 + p[0] * sx, rect.y as f32 + p[1] * sy];
    // One row's coverage, and the columns of it that were written.
    let mut cover: Vec<f32> = Vec::new();
    let mut spans: Vec<(usize, usize)> = Vec::new();
    for shape in shapes {
        let half = (sx * shape.width).max(1.0) * 0.5;
        let strokes: Vec<Vec<[f32; 2]>> = shape
            .strokes
            .iter()
            .map(|stroke| stroke.iter().map(place).collect())
            .collect();
        let fill: Vec<[f32; 2]> = shape.fill.iter().map(place).collect();
        let mut low = [f32::MAX; 2];
        let mut high = [f32::MIN; 2];
        for p in strokes.iter().flatten().chain(&fill) {
            for k in 0..2 {
                low[k] = low[k].min(p[k]);
                high[k] = high[k].max(p[k]);
            }
        }
        let reach = half + 1.0;
        let left = ((low[0] - reach).floor().max(rect.x as f32)) as usize;
        let top = ((low[1] - reach).floor().max(rect.y as f32)) as usize;
        let right = ((high[0] + reach).ceil().max(0.0) as usize).min(rect.x + rect.width);
        let lower = ((high[1] + reach).ceil().max(0.0) as usize).min(bottom);
        if left >= right || top >= lower {
            continue;
        }
        let across = right - left;
        cover.clear();
        cover.resize(across, 0.0);
        let edges = || fill.iter().zip(fill.iter().cycle().skip(1));
        let turn: f32 = edges().map(|(a, b)| a[0] * b[1] - b[0] * a[1]).sum();
        let turn = turn.signum();
        let columns = |[from, to]: [f32; 2]| {
            let from = (from.floor().max(left as f32) as usize).min(right);
            let to = (to.ceil().max(0.0) as usize).min(right);
            (from, to.max(from))
        };
        let rgb = shape.rgb.map(f32::from);
        // The pixel last mixed: under it, the coverage and the result. A fill lays the same
        // coverage over long runs of the same pixel, mixed once for the run.
        let mut last = (0u32, f32::NAN.to_bits(), 0u32);
        for y in top..lower {
            let start = y * width + left;
            let Some(pixels) = target.get_mut(start..start + across) else {
                continue;
            };
            let middle = y as f32 + 0.5;
            spans.clear();
            for pair in strokes.iter().flat_map(|stroke| stroke.windows(2)) {
                let (a, b) = (pair[0], pair[1]);
                let Some(span) = stroke_columns(a, b, middle, reach) else {
                    continue;
                };
                let (from, to) = columns(span);
                let d = [b[0] - a[0], b[1] - a[1]];
                let length = d[0] * d[0] + d[1] * d[1];
                for x in from..to {
                    let p = [x as f32 + 0.5 - a[0], middle - a[1]];
                    let t = if length > 0.0 {
                        ((p[0] * d[0] + p[1] * d[1]) / length).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let (ex, ey) = (p[0] - d[0] * t, p[1] - d[1] * t);
                    let coverage = (half + 0.5 - (ex * ex + ey * ey).sqrt()).clamp(0.0, 1.0);
                    cover[x - left] = cover[x - left].max(coverage);
                }
                spans.push((from, to));
            }
            // A convex polygon covers a pixel by how far inside its nearest edge it is.
            let reached = (fill.len() >= 3)
                .then(|| fill_columns(&fill, turn, middle, -0.5))
                .flatten();
            if let Some([from, to]) = reached {
                let (from, to) = columns([from - 1.0, to + 1.0]);
                // Well inside every edge the cover is whole, and needs no working out.
                let (whole_from, whole_to) = fill_columns(&fill, turn, middle, 0.5)
                    .map_or((from, from), |[a, b]| columns([a + 1.0, b - 1.0]));
                let (whole_from, whole_to) = (whole_from.max(from), whole_to.min(to));
                let whole_to = whole_to.max(whole_from);
                cover[whole_from - left..whole_to - left].fill(1.0);
                for x in (from..whole_from).chain(whole_to..to) {
                    let p = [x as f32 + 0.5, middle];
                    let mut inside = f32::MAX;
                    for (a, b) in edges() {
                        let d = [b[0] - a[0], b[1] - a[1]];
                        let length = (d[0] * d[0] + d[1] * d[1]).sqrt();
                        if length <= 0.0 {
                            continue;
                        }
                        let side = d[0] * (p[1] - a[1]) - d[1] * (p[0] - a[0]);
                        inside = inside.min(turn * side / length);
                        if inside <= -0.5 {
                            break;
                        }
                    }
                    cover[x - left] = cover[x - left].max((inside + 0.5).clamp(0.0, 1.0));
                }
                spans.push((from, to));
            }
            // Lay the colour down once over each written column, and clear it for the next row.
            spans.sort_unstable();
            let mut done = left;
            for &(from, to) in &spans {
                for x in from.max(done)..to {
                    let c = std::mem::take(&mut cover[x - left]) * shape.alpha;
                    if c <= 0.0 {
                        continue;
                    }
                    let pixel = &mut pixels[x - left];
                    let under = *pixel;
                    if (under, c.to_bits()) == (last.0, last.1) {
                        *pixel = last.2;
                        continue;
                    }
                    let old = [(*pixel >> 16) & 0xff, (*pixel >> 8) & 0xff, *pixel & 0xff];
                    let mixed: [u32; 3] = std::array::from_fn(|k| {
                        (old[k] as f32 + (rgb[k] - old[k] as f32) * c) as u32
                    });
                    let alpha = if layer {
                        crate::display::layer_alpha(*pixel, (c * 65536.0) as u32)
                    } else {
                        0
                    };
                    *pixel = alpha | (mixed[0] << 16) | (mixed[1] << 8) | mixed[2];
                    last = (under, c.to_bits(), *pixel);
                }
                done = done.max(to);
            }
        }
    }
}

/// The generated sky for one frame: each flight-space axis in view space (how the camera is
/// turned), the colour the frame holds where the sky is to be seen (the original's space colour;
/// Modern never shows it, so the "Space colour" option does not change its space), and whether
/// the stars are on (the "Background stars" option).
#[derive(Clone, Debug, PartialEq)]
pub struct SkyView {
    pub rows: [[f32; 3]; 3],
    pub key: u32,
    pub stars: bool,
}

/// The sky's seed: one sky for the whole galaxy, the same every time (not the game's random
/// numbers).
const SKY_SEED: f32 = 17.0;

/// The system's star as the eye sees it: its view-space direction, its radius in the original's
/// pixels, its colour, and how much of its disc the eye sees past the bodies (0..1).
#[derive(Clone, Debug, PartialEq)]
pub struct Star {
    pub direction: [f32; 3],
    /// Angular radius in logical pixels at the centre of the view.
    pub radius: f32,
    pub rgb: [u8; 3],
    pub seen: f32,
    pub irradiance: f32,
    pub radiance: f32,
}

/// Solar-normalized irradiance from the Stefan–Boltzmann law and inverse-square dilution.
pub fn stellar_irradiance(radius: f64, distance: f64, temperature: Option<u16>) -> f32 {
    let solar_angle = 695_700.0 / 149_597_870.7;
    let relative_angle = radius / distance.max(radius).max(1.0) / solar_angle;
    let relative_temperature = f64::from(temperature.unwrap_or(5772)) / 5772.0;
    (relative_angle.powi(2) * relative_temperature.powi(4)) as f32
}

/// Photospheric intensity for the current HDR exposure, with a compressed temperature range.
pub fn stellar_radiance(temperature: Option<u16>) -> f32 {
    (2.8 * (f32::from(temperature.unwrap_or(5772)) / 5772.0).powf(1.25)).clamp(1.0, 7.0)
}

/// Approximate black-body chromaticity in the renderer's display colour space.
pub fn stellar_colour(temperature: u16) -> [u8; 3] {
    let t = f32::from(temperature.clamp(1000, 40_000)) / 100.0;
    let (r, g, b) = if t <= 66.0 {
        (
            255.0,
            99.4708 * t.ln() - 161.1196,
            if t <= 19.0 {
                0.0
            } else {
                138.5177 * (t - 10.0).ln() - 305.0448
            },
        )
    } else {
        (
            329.6987 * (t - 60.0).powf(-0.1332),
            288.1222 * (t - 60.0).powf(-0.0755),
            255.0,
        )
    };
    [r, g, b].map(|c| c.round().clamp(0.0, 255.0) as u8)
}

/// The local horizon as sine of elevation, together with the star's elevation.
fn atmospheric_horizon(world: &World, star: &Star) -> Option<(f32, f32)> {
    world.atmospheres.iter().find_map(|(_, shell)| {
        let centre = shell.centre.map(|v| v as f32);
        let distance = centre.iter().map(|v| v * v).sum::<f32>().sqrt();
        if (138..=148).contains(&shell.model) || distance >= shell.outer as f32 || distance <= 0.0 {
            return None;
        }
        let elevation = centre
            .iter()
            .zip(star.direction)
            .map(|(p, d)| -p * d / distance)
            .sum::<f32>()
            .clamp(-1.0, 1.0);
        let horizon = -(1.0_f32 - (shell.radius as f32 / distance).min(1.0).powi(2)).sqrt();
        Some((elevation, horizon))
    })
}

fn atmosphere_height(shell: &Shell) -> f32 {
    let distance = shell
        .centre
        .map(|c| (c as f64).powi(2))
        .iter()
        .sum::<f64>()
        .sqrt();
    ((distance - shell.radius as f64) / (shell.outer - shell.radius).max(1) as f64) as f32
}

// The upper atmosphere eases into the orbital shell pass. Keep the start
// and end in sync with the ground-ray blend in ffe-render's fs_shell.
const UPPER_AIR: f32 = 0.4;

/// A little diffuse twilight remains after the disc sets. Legacy material
/// colours already include their daytime lighting, so apply this at shading.
fn water_material(
    world: &World,
    climate: Option<&ffe_render::Clouds>,
    daylight: Option<f32>,
    glow: [f32; 3],
) -> ffe_render::Water {
    let mut water = ffe_render::Water {
        snow: world.snow,
        wet: world.wet,
        rain: world.precipitation.map_or(
            0.0,
            |fall| {
                if fall.snow() {
                    0.0
                } else {
                    fall.strength()
                }
            },
        ),
        up: world.up,
        ..ffe_render::Water::default()
    };
    let Some((index, scale)) = world.local_atmosphere else {
        return water;
    };
    let Some((_, shell)) = world.atmospheres.get(index) else {
        return water;
    };
    let day = daylight.unwrap_or(0.35);
    let (up, _) = crate::modern_weather::up(shell);
    let storm = climate.map_or(0.0, |climate| climate.storm);
    let cloud = climate.map_or(0.0, |climate| {
        crate::modern_weather::cloud_cover(climate, up)
    });
    let sky = if crate::modern_world::Kind::from_model(shell.model).blue_daylight() {
        [0.29, 0.51, 0.83]
    } else {
        shell.rgb.map(|channel| f32::from(channel) / 255.0)
    };
    water.sky = std::array::from_fn(|k| (0.06 + sky[k] * 0.52 * glow[k]) * (0.18 + day * 0.82));
    water.cloud = cloud;
    if let Some(climate) = climate {
        water.rows = climate.rows;
    }
    let density = atmosphere(shell, [1.0; 3], None, None, true).density;
    water.wind = ((0.23 + 0.77 * storm) * density.max(0.0).sqrt()).min(1.0);
    water.sun = world.star.as_ref().map_or([0.0; 4], |star| {
        let [x, y, z] = star.direction;
        [
            x,
            y,
            z,
            horizon_visibility(world, star) * (1.0 - cloud * 0.64),
        ]
    });
    let local = world.water_view.unwrap_or_default();
    let [x, y, z] = local.moon.map(|v| v as f32);
    water.moon = [
        x,
        y,
        z,
        local.moonlight * (1.0 - day * 0.89) * (1.0 - cloud * 0.75),
    ];
    water.tide = local.tide;
    water.gravity = local.gravity;
    water.centre = shell.centre.map(|v| v as f32);
    water.metres_per_unit = scale / 1000.0;
    water.liquid = climate.map_or(1.0, |weather| {
        1.0 - snow_cover(crate::modern_weather::dot(weather.rows[1], up), weather)
    });
    water
}

fn local_daylight(world: &World) -> Option<f32> {
    let (elevation, horizon) = atmospheric_horizon(world, world.star.as_ref()?)?;
    let angle = elevation.asin() - horizon.asin();
    let t = ((angle + 0.17) / 0.20).clamp(0.0, 1.0);
    Some(0.065 + 0.935 * t * t * (3.0 - 2.0 * t))
}

/// The lit share of a moon or planet's disc seen from the eye (0 new, 1 full, half lit at
/// quarter phase): the phase angle is between the star and the eye, seen from the body.
/// `sun` is the star's view-space direction and `centre` the body's, with the eye at the origin.
fn lit_fraction(sun: [f32; 3], centre: [f64; 3]) -> f32 {
    let length = centre.iter().map(|c| c * c).sum::<f64>().sqrt();
    let sun_length = sun.iter().map(|s| s * s).sum::<f32>().sqrt();
    if length <= 0.0 || sun_length <= 0.0 {
        return 1.0;
    }
    let towards_eye = centre.map(|c| (-c / length) as f32);
    let cosine = sun
        .iter()
        .zip(towards_eye)
        .map(|(s, e)| s / sun_length * e)
        .sum::<f32>();
    (1.0 + cosine) / 2.0
}

fn horizon_visibility(world: &World, star: &Star) -> f32 {
    let Some((elevation, horizon)) = atmospheric_horizon(world, star) else {
        return 1.0;
    };
    let angular = (star.radius / 256.0).atan().max(1.0e-6);
    let across = ((elevation.asin() - horizon.asin()) / angular).clamp(-1.0, 1.0);
    // Area above a locally straight horizon cutting the projected disc.
    (across.acos() - across * (1.0 - across * across).sqrt()) / -std::f32::consts::PI + 1.0
}

fn light_gain(star: &Star) -> f32 {
    // Exposure compresses irradiance for the legacy material response.
    star.irradiance.max(0.0).powf(0.25).min(2.4)
}

fn secondary_starlight(world: &World) -> Vec<ffe_render::StellarLight> {
    let Some(primary) = &world.star else {
        return Vec::new();
    };
    let mut others: Vec<_> = world
        .stellar_batches
        .iter()
        .map(|(_, star)| star)
        .filter(|star| star.direction != primary.direction && star.irradiance > 0.0)
        .collect();
    others.sort_unstable_by(|a, b| b.irradiance.total_cmp(&a.irradiance));
    others
        .into_iter()
        .take(2)
        .map(|star| {
            // Use one exposure reference for the system. Contributions add in
            // proportion to irradiance before the renderer applies its filmic grade.
            let gain =
                light_gain(primary) * (star.irradiance / primary.irradiance.max(1.0e-6)).min(1.0);
            ffe_render::StellarLight {
                direction: star.direction,
                colour: star.rgb.map(|c| f32::from(c) / 255.0 * gain),
                angular_radius: (star.radius / 256.0).atan(),
                visibility: star.seen * horizon_visibility(world, star),
            }
        })
        .collect()
}

fn surface_shadow(world: &World) -> Option<ffe_render::SurfaceShadow> {
    let star = world.star.as_ref()?;
    for (batch, meshes) in &world.terrain_meshes {
        let Some((_, scale)) = world
            .terrain_scales
            .iter()
            .find(|(index, _)| index == batch)
        else {
            continue;
        };
        if !meshes
            .iter()
            .any(|mesh| planet_dot(mesh.origin, mesh.origin).sqrt() * scale < 5_000_000.0)
        {
            continue;
        }
        let (_, basis) = world
            .ground_bases
            .iter()
            .find(|(index, _)| index == batch)?;
        let view = crate::model_viewer::invert(basis.rows)?;
        let origin = view.map(|row| {
            -row.into_iter()
                .zip(basis.eye)
                .map(|(a, b)| a * b)
                .sum::<f64>()
                * f64::from(*scale)
        });
        return Some(ffe_render::SurfaceShadow {
            origin,
            north: view.map(|row| row[1] as f32),
            east: view.map(|row| row[0] as f32),
            angular_radius: (star.radius / 256.0).atan(),
        });
    }
    None
}

fn daylight_spectrum(star: &Star, neutral: f32) -> [f32; 3] {
    let peak = f32::from(star.rgb.into_iter().max().unwrap_or(0));
    star.rgb
        .map(|c| (f32::from(c) * (1.0 - neutral) + peak * neutral) / 255.0 * light_gain(star))
}

fn surface_starlight(world: &World) -> [f32; 3] {
    world.star.as_ref().map_or([1.0; 3], |star| {
        let blue_air = world
            .local_atmosphere
            .and_then(|(index, _)| world.atmospheres.get(index))
            .is_some_and(|(_, shell)| {
                crate::modern_world::Kind::from_model(shell.model).blue_daylight()
            });
        let neutral = if blue_air {
            atmospheric_horizon(world, star).map_or(0.0, |(elevation, _)| {
                crate::modern_weather::smooth(0.02, 0.75, elevation)
            })
        } else {
            0.0
        };
        daylight_spectrum(star, neutral * 0.70)
    })
}

/// The GPU, opened on first use. A machine without one keeps the classic picture: the game only
/// sets faces aside when [`Gpu3d::available`] says they will be drawn.
#[derive(Default)]
pub struct Gpu3d {
    owner_art: Option<crate::art_source::ArtSource>,
    renderer: Option<Result<ffe_render::Renderer, String>>,
    maps: MapCache,
    /// FFED3D's 3-D console, read from its install and drawn behind the models.
    panel: Option<crate::ffed3d::Panel>,
    /// What went wrong reading the console, for the log.
    pub panel_problem: Option<String>,
    intro_banner: Option<([usize; 2], Vec<u32>)>,
    /// What plays on the station screens.
    screens: crate::enhancements::station_interiors::channel::Player,
    #[cfg(windows)]
    live_intro_banner: Option<([usize; 2], ffe_render::wgpu::TextureView)>,
    /// When the GPU view first drew, the clock its fire flickers by (presentation only).
    started: Option<std::time::Instant>,
    /// A fixed animation time for captures and tests, instead of the clock.
    time_override: Option<f32>,
    /// Each view row's and column's logical pixel, for the current view size.
    rows: Vec<usize>,
    columns: Vec<usize>,
}

/// A station's or ship's own art for the station screens: the model and its fittings,
/// unturned about the origin.
fn screen_craft(
    cache: &mut MapCache,
    model: u32,
) -> Option<crate::enhancements::station_interiors::welcome::Craft> {
    let models = cache.models.as_mut()?;
    let root = Replacement {
        model,
        animation_word: 0,
        facility: false,
        rows: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        origin: [0.0; 3],
    };
    let mut pieces = vec![root];
    if matches!(model, 72..=78 | 80) {
        pieces.extend(crate::modern_station::parts(root, 1.0, 0.0, 0.0));
    }
    let mut craft = crate::enhancements::station_interiors::welcome::Craft::default();
    for piece in pieces {
        let tris = models.tris(piece.model);
        let skin = models.skin(piece.model, 0);
        let Some(mesh) = models.mesh(piece.model) else {
            // Without the model itself there is nothing worth showing.
            if piece.model == model {
                return None;
            }
            continue;
        };
        let map = skin.map(|skin| {
            craft
                .colour_maps
                .iter()
                .position(|known| known.id == skin.id)
                .unwrap_or_else(|| {
                    craft.colour_maps.push(skin);
                    craft.colour_maps.len() - 1
                }) as u32
        });
        // Tens of thousands of faces are too many to rebuild for every picture.
        let kept = map
            .filter(|_| mesh.triangles.len() >= 512)
            .zip(retain_mesh(mesh, &piece, &tris, None, false));
        if let Some((map, kept)) = kept {
            craft.meshes.push(ffe_render::MeshInstance {
                mesh: kept,
                rows: piece.rows,
                origin: piece.origin,
                map,
                landscaping: None,
                woodland: None,
                geology: None,
                relief_weight: 0.0,
                windows: 0,
                opacity: 1.0,
                shadow_only: false,
                indices: None,
            });
            continue;
        }
        replacement_triangles_into(
            mesh,
            &piece,
            map,
            &tris,
            true,
            None,
            VIEW_ROWS,
            &mut Vec::new(),
            &mut craft.triangles,
        );
    }
    Some(craft)
}

/// The station screens' art, from the player's FFED3D models.
struct ScreenArt<'a>(&'a mut MapCache);

impl crate::enhancements::station_interiors::channel::Art for ScreenArt<'_> {
    fn has(&mut self, model: u32) -> bool {
        self.0
            .models
            .as_mut()
            .is_some_and(|models| models.mesh(model).is_some())
    }

    fn craft(
        &mut self,
        model: u32,
    ) -> Option<crate::enhancements::station_interiors::welcome::Craft> {
        screen_craft(self.0, model)
    }

    fn cargo(
        &mut self,
    ) -> Option<std::sync::Arc<crate::enhancements::station_interiors::cargo::Cargo>> {
        self.0.cargo()
    }
}

impl MapCache {
    /// The bought boxes and containers, read from the art when first asked for.
    fn cargo(
        &mut self,
    ) -> Option<std::sync::Arc<crate::enhancements::station_interiors::cargo::Cargo>> {
        use crate::enhancements::station_interiors::cargo::Cargo;
        if let Some(cargo) = &self.cargo {
            return cargo.clone();
        }
        let source = self.surface_art.clone()?;
        let load = move || match Cargo::load(&source)? {
            Ok(cargo) => Some(cargo),
            Err(error) => {
                eprintln!("Station interiors: {error}");
                None
            }
        };
        let cargo = if self.streaming {
            let pending = self.cargo_arriving.get_or_insert_with(|| {
                let (send, receive) = std::sync::mpsc::channel();
                std::thread::spawn(move || send.send(load()));
                receive
            });
            match pending.try_recv() {
                Ok(cargo) => cargo,
                Err(std::sync::mpsc::TryRecvError::Empty) => return None,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => None,
            }
        } else {
            load()
        };
        self.cargo_arriving = None;
        self.cargo = Some(cargo.clone());
        cargo
    }

    /// The signs of the station `channel` is for, lettered when it changes.
    fn signs(
        &mut self,
        channel: &crate::enhancements::station_interiors::Channel,
    ) -> ffe_render::ColourMap {
        use crate::enhancements::station_interiors::signs;
        let key = signs::key(channel);
        match &self.signs {
            Some((known, map)) if *known == key => map.clone(),
            _ => {
                let map = signs::picture(channel);
                self.signs = Some((key, map.clone()));
                map
            }
        }
    }
}

impl Gpu3d {
    /// Redraw the station screens' pictures when this frame shows them and they are due.
    fn update_screens(&mut self, world: &World, time: f32) {
        // Only the bay has screens: the lift's other stages leave the picture alone.
        let Some(channel) = world.facility_parts.iter().find_map(|(&index, parts)| {
            let bay = world
                .batch_models
                .get(index)
                .and_then(Option::as_ref)
                .is_some_and(|root| root.model == ffe_core::lift::BAY);
            match parts.geometry.as_ref() {
                Some(crate::modern_station::Geometry::Interior { channel, .. }) if bay => {
                    channel.as_ref()
                }
                _ => None,
            }
        }) else {
            return;
        };
        let live = self.maps.streaming;
        let pictures = self
            .screens
            .pictures(channel, time, &mut ScreenArt(&mut self.maps), live);
        if let Some(Ok(renderer)) = self.renderer.as_mut() {
            for (index, scene, art) in pictures {
                renderer.render_screen(index, &scene, Some(&art));
            }
        }
    }
}

/// The bitmaps' maps for the GPU, by bitmap id: the owner's upscaled art where the export has it
/// (read again when it changes), else the original indices enlarged with Scale2x.
#[derive(Default)]
pub struct MapCache {
    /// What the picture may cost (the launcher's Performance choices).
    pub quality: crate::quality::Quality,
    /// The size the picture is drawn at to hold the frame rate (see `Quality::dynamic`).
    dynamic: crate::quality::DynamicScale,
    foundations: crate::modern_station::FoundationCache,
    /// The port's paving, built once in its own space (see `PavementCache`).
    pavement: crate::modern_station::PavementCache,
    building_lights:
        std::collections::HashMap<(u32, i32), crate::modern_building_lights::BuildingLights>,
    retained_meshes:
        std::collections::HashMap<(u32, bool), Option<std::sync::Arc<ffe_render::StaticMesh>>>,
    original: Vec<(u32, ffe_render::IndexMap)>,
    pub art: crate::modern_art::Art,
    /// The player's FFED3D textures (`texNNN`), shown in full colour on the textured faces
    /// whose record FFED3D replaces.
    pub ffed3d: Option<crate::ffed3d::Textures>,
    /// The owner's replacements of FFED3D's textures (`Textures/texNNN.png` in `assets`),
    /// which win over FFED3D's.
    pub owner: Option<crate::ffed3d::Textures>,
    /// FFED3D's replacement models (`MODELS/<n>/model.x`) and their skins.
    pub models: Option<crate::ffed3d::Models>,
    /// FFED3D's terrain detail textures (`texN` for the original's terrain bitmap N), each
    /// brought to a mean brightness of one half so the face's own colour tints it.
    terrain: std::collections::HashMap<u32, Option<ffe_render::ColourMap>>,
    surface_art: Option<crate::art_source::ArtSource>,
    /// enhancement-27's door and surfaces, the owner's `assets/Interiors` over the game's.
    interior_art: Option<Vec<ffe_render::ColourMap>>,
    /// enhancement-27's bought boxes and containers, once looked for.
    cargo: Option<Option<std::sync::Arc<crate::enhancements::station_interiors::cargo::Cargo>>>,
    cargo_arriving: Option<
        std::sync::mpsc::Receiver<
            Option<std::sync::Arc<crate::enhancements::station_interiors::cargo::Cargo>>,
        >,
    >,
    /// enhancement-27's plants, once looked for.
    /// enhancement-27's signs for the station last seen, and what they were made from.
    signs: Option<(u64, ffe_render::ColourMap)>,
    /// enhancement-27's rooms as last built.
    interiors: crate::enhancements::station_interiors::Built,
    surfaces: std::collections::HashMap<usize, Option<[ffe_render::ColourMap; 2]>>,
    city_maps: std::collections::HashMap<(u32, u32), ffe_render::ColourMap>,
    /// City textures being read on their own threads while the window draws.
    city_arriving:
        std::collections::HashMap<(u32, u32), std::sync::mpsc::Receiver<ffe_render::ColourMap>>,
    /// Whether this frame is for the window, so city art may arrive over several.
    streaming: bool,
    scenery: Option<crate::modern_flora::Scenery>,
    terrain_tile_texture: Option<ffe_render::ColourMap>,
    orbital_meshes: crate::modern_terrain::OrbitalMeshes,
}

/// The largest city texture (pixels), from the player's Texture quality setting.
static TEXTURE_CAP: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(2048);

/// Texture budget by view-space distance in millimetres.
fn distance_texture_tier(origin: [f32; 3]) -> u32 {
    distance_texture_tier_uncapped(origin)
        .min(TEXTURE_CAP.load(std::sync::atomic::Ordering::Relaxed))
}

fn distance_texture_tier_uncapped(origin: [f32; 3]) -> u32 {
    let squared = planet_dot(origin, origin);
    // City art lives in the renderer's 2048-pixel large array, so a 4096 atlas was only ever
    // resampled down to 2048 on the render thread (about 100 ms each). Make it 2048 here.
    if squared <= 100_000.0_f32.powi(2) {
        2048
    } else if squared <= 200_000.0_f32.powi(2) {
        1024
    } else {
        512
    }
}

fn city_texture_key(mesh: &ffe_render::MeshInstance) -> (u32, u32) {
    let tier = if crate::modern_props::has_authored_texture(mesh.map) {
        let [low, high] = mesh.view_bounds();
        distance_texture_tier(std::array::from_fn(|axis| {
            low[axis].max(-high[axis]).max(0.0)
        }))
    } else {
        0
    };
    (mesh.map, tier)
}

/// The texture of a city mesh's slot, marked for the renderer's city layers.
/// For the window one not yet read is read on its own thread and left out until
/// it arrives, so that a new town does not stall a frame.
fn city_map(
    maps: &mut std::collections::HashMap<(u32, u32), ffe_render::ColourMap>,
    arriving: &mut std::collections::HashMap<
        (u32, u32),
        std::sync::mpsc::Receiver<ffe_render::ColourMap>,
    >,
    art: Option<&crate::art_source::ArtSource>,
    streaming: bool,
    key: (u32, u32),
) -> Option<ffe_render::ColourMap> {
    if let Some(map) = maps.get(&key) {
        return Some(map.clone());
    }
    let art = art.cloned();
    let read = move || {
        let (slot, tier) = key;
        if std::env::var_os("FFE_PROFILE_MODERN").is_some() {
            eprintln!("MODERN city art slot {slot} tier {tier} start");
        }
        let map = if tier == 0 {
            crate::modern_city::city_texture(slot, art.as_ref())
        } else {
            crate::modern_props::texture_at(slot, art.as_ref(), tier)
        };
        ffe_render::ColourMap {
            id: map.id | ffe_render::CITY_MAP,
            ..map
        }
    };
    let map = if streaming {
        let receive = arriving.entry(key).or_insert_with(|| {
            let (send, receive) = std::sync::mpsc::channel();
            std::thread::spawn(move || send.send(read()));
            receive
        });
        match receive.try_recv() {
            Ok(map) => map,
            Err(error) => {
                if error == std::sync::mpsc::TryRecvError::Disconnected {
                    arriving.remove(&key);
                }
                let (slot, budget) = key;
                return [512_u32, 1024, 2048, 4096]
                    .into_iter()
                    .filter_map(|tier| maps.get(&(slot, tier)).map(|map| (tier, map)))
                    .min_by_key(|(tier, _)| (tier.abs_diff(budget), *tier))
                    .map(|(_, map)| map.clone());
            }
        }
    } else {
        read()
    };
    arriving.remove(&key);
    maps.insert(key, map.clone());
    Some(map)
}

impl MapCache {
    fn surface(&mut self, material: usize) -> Option<[ffe_render::ColourMap; 2]> {
        if let Some(maps) = self.surfaces.get(&material) {
            return maps.clone();
        }
        let name = [
            "lift-metal",
            "pad-concrete",
            "forest-floor",
            "beach-sand",
            "snow",
            "rock",
            "port-grass",
            "port-pavers",
            "terrain-grass",
        ][material];
        let load = |index: usize, suffix: &str| {
            let bytes = self
                .surface_art
                .as_ref()?
                .read(&format!("Materials/{name}/{suffix}.png"))?;
            let (width, height, rgba) = crate::ffed3d::decode_png(&bytes).ok()?;
            Some(ffe_render::ColourMap {
                id: (12 << 40)
                    | (material as u64 * 2 + index as u64)
                    | match material {
                        0 | 1 => ffe_render::LARGE_MAP | ffe_render::SURFACE_DETAIL,
                        5 => {
                            ffe_render::LARGE_MAP
                                | ffe_render::SURFACE_DETAIL
                                | ffe_render::ROCK_DETAIL
                        }
                        8 => {
                            ffe_render::LARGE_MAP
                                | ffe_render::SURFACE_DETAIL
                                | ffe_render::GRASS_DETAIL
                        }
                        _ => 0,
                    },
                width,
                height,
                rgba: rgba.into(),
            })
        };
        let maps = load(0, "colour")
            .zip(load(1, "surface"))
            .map(|(colour, surface)| [colour, surface]);
        self.surfaces.insert(material, maps.clone());
        maps
    }

    fn map(&mut self, bitmap: &WorldBitmap) -> ffe_render::IndexMap {
        if let Some(map) = self.art.map(bitmap) {
            return map;
        }
        if let Some((_, map)) = self.original.iter().find(|(id, _)| *id == bitmap.bitmap) {
            return map.clone();
        }
        // Scale2x works on the indices as on colours: it only copies neighbours.
        let (mut width, mut height) = (bitmap.width as usize, bitmap.height as usize);
        let mut texels: Vec<u32> = bitmap
            .indices
            .iter()
            .map(|i| u32::from(*i) | 128 << 8)
            .collect();
        texels.resize(width * height, 128 << 8);
        while width < 256 && height < 1024 {
            texels = scale2x(&texels, width, height);
            (width, height) = (width * 2, height * 2);
        }
        let map = ffe_render::IndexMap {
            id: 1 << 40 | u64::from(bitmap.bitmap),
            width: width as u32,
            height: height as u32,
            texels: texels.iter().map(|t| *t as u16).collect(),
        };
        self.original.push((bitmap.bitmap, map.clone()));
        map
    }
}

impl Gpu3d {
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether the GPU opened (opening it on the first call).
    pub fn available(&mut self) -> bool {
        self.renderer().is_ok()
    }

    #[cfg(windows)]
    pub(crate) fn initialized(&self) -> bool {
        self.renderer.as_ref().is_some_and(Result::is_ok)
    }

    /// Whether FFED3D's 3-D console was read and will be drawn.
    pub fn has_panel(&self) -> bool {
        self.panel.is_some()
    }

    /// The adapter's name, or why there is none.
    pub fn describe(&mut self) -> String {
        match self.renderer() {
            Ok(renderer) => renderer.adapter.clone(),
            Err(error) => error.clone(),
        }
    }

    /// Read the owner's images (`asset.bin` or the `assets` folder): their replacements of
    /// FFED3D's textures and their upscales of the original bitmaps.
    pub fn set_art_source(&mut self, source: crate::art_source::ArtSource) {
        self.maps.retained_meshes.clear();
        self.screens = Default::default();
        self.owner_art = Some(source.clone());
        self.maps.art.set_source(source.clone());
        self.maps.surface_art = Some(source.clone());
        self.maps.interior_art = None;
        self.maps.cargo = None;
        self.maps.surfaces.clear();
        self.maps.city_maps = Default::default();
        self.maps.city_arriving = Default::default();
        self.maps.owner = Some(crate::ffed3d::Textures::from_source(source));
        if self.maps.models.is_none() {
            self.maps.models = self
                .owner_art
                .clone()
                .map(crate::ffed3d::Models::from_source);
        }
    }

    pub(crate) fn reload_model_art(&mut self) {
        if let Some(models) = &mut self.maps.models {
            models.reload();
        }
        self.maps.retained_meshes.clear();
    }

    /// Draw the textured faces with the `texNNN` textures of the FFED3D installed at `root`.
    /// Returns whether it has a texture folder. Also reads FFED3D's 3-D console
    /// ([`crate::ffed3d::Panel`]), reporting any failure through [`Self::panel_problem`].
    pub fn set_ffed3d_dir(&mut self, root: &std::path::Path) -> bool {
        self.maps.retained_meshes.clear();
        self.screens = Default::default();
        let textures = crate::ffed3d::Textures::new(root);
        let found = textures.found();
        self.maps.ffed3d = Some(textures);
        let source = crate::art_source::ArtSource::overlay(self.owner_art.iter().cloned().chain(
            std::iter::once(crate::art_source::ArtSource::Folder(root.to_path_buf())),
        ));
        self.maps.models = Some(crate::ffed3d::Models::from_source(source.clone()));
        match crate::ffed3d::Panel::from_source(&source) {
            Ok(Some(panel)) => self.panel = Some(panel),
            Ok(None) => {}
            Err(error) => self.panel_problem = Some(error),
        }
        found
    }

    /// What went wrong reading upscaled, FFED3D textures or FFED3D's console since the last call.
    pub fn take_art_problems(&mut self) -> Vec<String> {
        let mut problems = std::mem::take(&mut self.maps.art.problems);
        if let Some(ffed3d) = self.maps.ffed3d.as_mut() {
            problems.append(&mut ffed3d.problems);
        }
        if let Some(owner) = self.maps.owner.as_mut() {
            problems.append(&mut owner.problems);
        }
        if let Some(problem) = self.panel_problem.take() {
            problems.push(problem);
        }
        problems
    }

    /// Choose what the picture costs. The renderer's own choices (multisampling and the shadow
    /// map) are fixed when it opens, so a change to them reaches a renderer already open at the
    /// next start; the rest apply from the next frame.
    pub fn set_quality(&mut self, quality: crate::quality::Quality) {
        self.maps.quality = quality;
        TEXTURE_CAP.store(
            quality.textures.size(),
            std::sync::atomic::Ordering::Relaxed,
        );
    }

    /// Build the animated parts at a fixed time (seconds) instead of the clock since
    /// the view opened: a capture can then be compared byte for byte between runs.
    pub fn set_time(&mut self, time: Option<f32>) {
        self.time_override = time;
    }

    pub(crate) fn renderer(&mut self) -> &mut Result<ffe_render::Renderer, String> {
        let quality = self.maps.quality.renderer();
        self.renderer.get_or_insert_with(|| {
            let mut renderer = ffe_render::Renderer::with_quality(quality);
            // Modern only: a filmic shoulder and an adapting eye (`FFE_MODERN_GRADE=off`
            // draws the picture as before, for comparing). Presentation only.
            let graded = std::env::var_os("FFE_MODERN_GRADE").is_none_or(|value| value != "off");
            if let (Ok(renderer), true) = (&mut renderer, graded) {
                renderer.set_grade(ffe_render::Grade::filmic());
            }
            renderer
        })
    }

    /// The renderer's device is gone.
    // Only the Windows presenter asks.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub(crate) fn renderer_lost(&self) -> bool {
        matches!(&self.renderer, Some(Ok(renderer)) if renderer.lost())
    }

    pub(crate) fn reset_renderer(&mut self) {
        #[cfg(windows)]
        {
            self.live_intro_banner = None;
        }
        self.renderer = None;
    }

    /// Assemble the Modern scene for a view of this size, and its animation time.
    fn build_scene(
        &mut self,
        world: &World,
        view_width: usize,
        view_height: usize,
    ) -> (ffe_render::Scene, f32) {
        let time = self.time_override.unwrap_or_else(|| {
            self.started
                .get_or_insert_with(std::time::Instant::now)
                .elapsed()
                .as_secs_f32()
        });
        let scene = scene(
            world,
            self.panel.as_ref(),
            view_width,
            view_height,
            &mut self.maps,
            time,
        );
        if std::env::var_os("FFE_DEBUG_BODIES").is_some() {
            let landscaping = scene
                .batches
                .iter()
                .flat_map(|batch| &batch.triangles)
                .filter(|triangle| {
                    triangle
                        .texture
                        .is_some_and(|texture| texture.colour && texture.palette & 0x8000_0000 != 0)
                })
                .count();
            if landscaping > 0 {
                eprintln!("BODYDEBUG landscaped faces {landscaping}");
            }
            let panes = scene
                .batches
                .iter()
                .flat_map(|batch| &batch.triangles)
                .filter(|triangle| triangle.texture == Some(ffe_render::FaceTexture::glass()))
                .count();
            if panes != 0 || world.ship_preview {
                eprintln!(
                    "BODYDEBUG glass panes {panes}, ship preview {}",
                    world.ship_preview
                );
            }
        }
        (scene, time)
    }

    /// Draw `world` as the window does, without reading it back, and wait for
    /// the GPU: the time to build the scene, to encode and submit it, and the
    /// GPU's remaining time. For the city benchmark (`tests/city_bench.rs`).
    #[doc(hidden)]
    pub fn draw_unread(
        &mut self,
        world: &World,
        width: usize,
        height: usize,
    ) -> Result<[std::time::Duration; 3], String> {
        let started = std::time::Instant::now();
        self.maps.streaming = true;
        let (scene, time) = self.build_scene(world, width, height * world.rows() / LOGICAL_HEIGHT);
        self.renderer().as_mut().map_err(|error| error.clone())?;
        self.update_screens(world, time);
        let build = started.elapsed();
        let started = std::time::Instant::now();
        let renderer = self.renderer().as_mut().map_err(|error| error.clone())?;
        renderer.stream_city_art(true);
        renderer.set_reprojection(world.reprojection);
        let _ = renderer.render_texture(&scene);
        let encode = started.elapsed();
        let started = std::time::Instant::now();
        // FFE_BENCH_PIPELINED=1 judges a frame as the window does: the CPU goes on to the next
        // frame while the GPU draws, stopping only when two are still in flight (the
        // presentation queue's latency). The third time is then the wait for a free slot.
        if std::env::var_os("FFE_BENCH_PIPELINED").is_some() {
            use std::sync::atomic::{AtomicUsize, Ordering};
            static IN_FLIGHT: std::sync::LazyLock<std::sync::Arc<AtomicUsize>> =
                std::sync::LazyLock::new(Default::default);
            IN_FLIGHT.fetch_add(1, Ordering::SeqCst);
            let counter = IN_FLIGHT.clone();
            renderer.queue().on_submitted_work_done(move || {
                counter.fetch_sub(1, Ordering::SeqCst);
            });
            while IN_FLIGHT.load(Ordering::SeqCst) > 2 {
                let _ = renderer
                    .device()
                    .poll(ffe_render::wgpu::PollType::wait_indefinitely());
            }
        } else {
            let _ = renderer
                .device()
                .poll(ffe_render::wgpu::PollType::wait_indefinitely());
        }
        Ok([build, encode, started.elapsed()])
    }

    #[cfg(windows)]
    pub(crate) fn render_live(
        &mut self,
        world: &World,
        rect: Rect,
        stream_city_art: bool,
    ) -> Result<(ffe_render::wgpu::TextureView, f32), String> {
        self.maps.streaming = stream_city_art;
        let (scene, time) = self.build_scene(
            world,
            rect.width,
            rect.height * world.rows() / LOGICAL_HEIGHT,
        );
        self.renderer().as_mut().map_err(|error| error.clone())?;
        self.update_screens(world, time);
        let renderer = self.renderer().as_mut().map_err(|error| error.clone())?;
        renderer.stream_city_art(stream_city_art);
        renderer.set_reprojection(world.reprojection);
        let texture = if world.ship_preview {
            renderer.render_overlay_texture(&scene)
        } else {
            renderer.render_texture(&scene)
        };
        Ok((texture, time))
    }

    #[cfg(windows)]
    pub(crate) fn render_intro_banner_live(
        &mut self,
        world: &World,
        rect: Rect,
    ) -> Result<Option<ffe_render::wgpu::TextureView>, String> {
        let height = rect.height - rect.height * world.rows() / LOGICAL_HEIGHT;
        if !world.intro_wordmark || height == 0 {
            return Ok(None);
        }
        let size = [rect.width, height];
        if self
            .live_intro_banner
            .as_ref()
            .is_none_or(|(cached, _)| *cached != size)
        {
            let renderer = self.renderer().as_mut().map_err(|error| error.clone())?;
            renderer.set_reprojection(None);
            let view = renderer.render_art_texture(&intro_mesh::banner_scene(size));
            self.live_intro_banner = Some((size, view));
        }
        Ok(self
            .live_intro_banner
            .as_ref()
            .map(|(_, view)| view.clone()))
    }

    /// Draw `world` into the view part of `rect` in `target` (`width` pixels a row), which
    /// already holds the upscaled `logical` frame, keeping every pixel the game drew after
    /// the world phase.
    pub fn render(
        &mut self,
        logical: &[u32],
        world: &World,
        target: &mut [u32],
        width: usize,
        rect: Rect,
    ) -> Result<(), String> {
        let frame = LOGICAL_WIDTH * LOGICAL_HEIGHT;
        if logical.len() < frame || world.snapshot.len() < frame || rect.width == 0 {
            return Ok(());
        }
        let rows = world.rows();
        let (view_width, view_height) = (rect.width, rect.height * rows / LOGICAL_HEIGHT);
        if view_height == 0 {
            return Ok(());
        }
        let profile = std::env::var_os("FFE_PROFILE_MODERN")
            .is_some()
            .then(std::time::Instant::now);
        self.maps.streaming = false;
        let (scene, time) = self.build_scene(world, view_width, view_height);
        if self.renderer().is_err() {
            return Ok(());
        }
        self.update_screens(world, time);
        let Ok(renderer) = self.renderer() else {
            return Ok(());
        };
        let scene_ms = profile.map(|start| start.elapsed().as_secs_f64() * 1000.0);
        renderer.stream_city_art(false);
        renderer.set_reprojection(world.reprojection);
        let mut pixels = if world.ship_preview {
            renderer.render_overlay(&scene)?
        } else {
            renderer.render(&scene)?
        };
        if let (Some(start), Some(scene_ms)) = (profile, scene_ms) {
            eprintln!(
                "MODERN ms scene {:.2} gpu+readback {:.2} batches {} faces {}",
                scene_ms,
                start.elapsed().as_secs_f64() * 1000.0 - scene_ms,
                scene.batches.len(),
                scene
                    .batches
                    .iter()
                    .map(|batch| batch.triangles.len()
                        + batch
                            .meshes
                            .iter()
                            .map(|mesh| mesh.mesh.vertices.len() / 3)
                            .sum::<usize>())
                    .sum::<usize>()
            );
        }
        if let Some(rain) = world.precipitation {
            rain.draw(&mut pixels, view_width, view_height, time);
        }
        let last = (view_height - 1) * rows / view_height;
        if self.rows.len() != view_height
            || self.rows.last() != Some(&last)
            || self.columns.len() != view_width
        {
            self.rows = (0..view_height).map(|dy| dy * rows / view_height).collect();
            self.columns = (0..view_width)
                .map(|dx| dx * LOGICAL_WIDTH / view_width)
                .collect();
        }
        for (dy, &y) in self.rows.iter().enumerate() {
            let row = (rect.y + dy) * width + rect.x;
            let Some(destination) = target.get_mut(row..row + view_width) else {
                continue;
            };
            let source = &pixels[dy * view_width..][..view_width];
            let line = y * LOGICAL_WIDTH;
            let (drawn, before) = (
                &logical[line..line + LOGICAL_WIDTH],
                &world.snapshot[line..line + LOGICAL_WIDTH],
            );
            let crisp = world.crisp.get(line..line + LOGICAL_WIDTH);
            // Unchanged since the world phase: the 3-D view shows here.
            if drawn == before && crisp.is_none() && !world.ship_preview {
                destination.copy_from_slice(source);
                continue;
            }
            for ((pixel, &x), &shown) in destination.iter_mut().zip(&self.columns).zip(source) {
                if world.ship_preview && !world.preview_contains(x, y) {
                    continue;
                }
                if drawn[x] == before[x] || crisp.is_some_and(|crisp| crisp[x] == Some(drawn[x])) {
                    if world.ship_preview {
                        let alpha = shown >> 24;
                        if alpha != 0 {
                            let blend = |shift: u32| {
                                let model = (shown >> shift) & 255;
                                let cabin = (*pixel >> shift) & 255;
                                ((model * alpha + cabin * (255 - alpha) + 127) / 255) << shift
                            };
                            *pixel = blend(16) | blend(8) | blend(0);
                        }
                    } else {
                        *pixel = shown;
                    }
                }
            }
        }
        if world.intro_wordmark && rect.height > view_height {
            let size = [rect.width, rect.height - view_height];
            if self
                .intro_banner
                .as_ref()
                .is_none_or(|(cached, _)| *cached != size)
            {
                let banner = intro_mesh::banner_scene(size);
                if let Ok(renderer) = self.renderer() {
                    self.intro_banner = Some((size, renderer.render(&banner)?));
                }
            }
            if let Some((_, pixels)) = &self.intro_banner {
                for (y, source) in pixels.chunks_exact(size[0]).enumerate() {
                    let at = (rect.y + view_height + y) * width + rect.x;
                    if let Some(destination) = target.get_mut(at..at + size[0]) {
                        destination.copy_from_slice(source);
                    }
                }
            }
        }
        draw_hud(&world.hud, target, width, rect, false);
        Ok(())
    }
}

/// The Elite II intro's scorch where a laser bolt strikes the ground, which Modern draws as a
/// fireball in place of its flat-coloured rings.
fn exploding(model: u32) -> bool {
    matches!(model, 1118)
}

/// A point of light for the GPU: the original's dot sizes (particle diameters) in this view's
/// pixels, a one-pixel dot (and a star) a little over half an original pixel across, so it stays
/// a point at any resolution.
fn light(
    sprite: &crate::model_viewer::Sprite,
    position: [f32; 3],
    colour: [f32; 3],
    pixel: f32,
) -> ffe_render::Sprite {
    let across = |size: i32| (size.max(0) as f32).max(0.6) * pixel;
    let (halo_size, halo) = match sprite.halo {
        Some((size, rgb)) => (across(size), rgb.map(|c| f32::from(c) / 255.0)),
        None => (0.0, [0.0; 3]),
    };
    ffe_render::Sprite {
        position,
        size: across(sprite.size).max(1.2),
        colour,
        halo_size,
        halo,
        photosphere: false,
        streak: 0.0,
        depth_test_at_source: false,
    }
}

/// A model's light as a lamp: a bulb smaller than the original's flat disc, at least a few
/// original pixels of glow round it, and a glint.
fn lamp(light: ffe_render::Sprite, pixel: f32) -> ffe_render::Sprite {
    let across = (light.size * 0.3).clamp(1.2 * pixel, 3.5 * pixel);
    ffe_render::Sprite {
        size: across,
        halo_size: light
            .halo_size
            .max(light.size * 1.2)
            .max(across * 4.0)
            .min(20.0 * pixel),
        halo: if light.halo_size > 0.0 {
            light.halo
        } else {
            light.colour
        },
        // The streak only shows on a large (near, bright) light.
        streak: if light.size > 8.0 * pixel { 0.12 } else { 0.01 },
        ..light
    }
}

/// The outward unit normal of a face (towards the eye, since the original only draws faces
/// that face it) from its first three corners.
fn normal(views: &[[i32; 3]]) -> Option<[f32; 3]> {
    let [a, b, c] = [views.first()?, views.get(1)?, views.get(2)?].map(|v| v.map(|c| c as f32));
    let (u, v) = (
        [b[0] - a[0], b[1] - a[1], b[2] - a[2]],
        [c[0] - a[0], c[1] - a[1], c[2] - a[2]],
    );
    let mut n = [
        u[1] * v[2] - u[2] * v[1],
        u[2] * v[0] - u[0] * v[2],
        u[0] * v[1] - u[1] * v[0],
    ];
    let length = n.iter().map(|c| c * c).sum::<f32>().sqrt();
    // Also catches a degenerate face's NaN.
    if length.is_nan() || length <= 0.0 {
        return None;
    }
    n = n.map(|c| c / length);
    // Facing the eye at the origin: against the direction to the face.
    if n[0] * a[0] + n[1] * a[1] + n[2] * a[2] > 0.0 {
        n = n.map(|c| -c);
    }
    Some(n)
}

/// How much of the star a point sees past the bodies (0 none, 1 all). Everything is in one space
/// (camera space, flight units): the point, each body's centre and radius, and the star's. A body
/// between the point and the star covers the star's disc by how far their apparent discs overlap:
/// fully in the umbra, partly in the penumbra (in a straight line across it), and at most its own
/// share of the star's area when it looks smaller than the star.
pub fn sunlight(place: [f64; 3], bodies: &[([f64; 3], f64)], star: ([f64; 3], f64)) -> f32 {
    let toward = |at: [f64; 3]| -> ([f64; 3], f64) {
        let v = [at[0] - place[0], at[1] - place[1], at[2] - place[2]];
        let length = v.iter().map(|c| c * c).sum::<f64>().sqrt();
        (v, length)
    };
    let (to_star, star_distance) = toward(star.0);
    if star_distance <= star.1 {
        return 1.0;
    }
    let star_angle = (star.1 / star_distance).asin();
    let mut seen = 1.0f64;
    for &(centre, radius) in bodies {
        let (to_body, body_distance) = toward(centre);
        // Inside the body (landed, or the eye under the ground), or past the star: no shadow.
        if body_distance <= radius || body_distance >= star_distance {
            continue;
        }
        let body_angle = (radius / body_distance).asin();
        let cosine = (to_star
            .iter()
            .zip(&to_body)
            .map(|(a, b)| a * b)
            .sum::<f64>()
            / (star_distance * body_distance))
            .clamp(-1.0, 1.0);
        let apart = cosine.acos();
        let full = (body_angle / star_angle).powi(2).min(1.0);
        let covered = if apart >= body_angle + star_angle {
            0.0
        } else if apart <= (body_angle - star_angle).abs() {
            full
        } else {
            full * (body_angle + star_angle - apart) / (2.0 * body_angle.min(star_angle))
        };
        seen *= 1.0 - covered.clamp(0.0, 1.0);
    }
    seen as f32
}

/// The star's place on the screen (the projection's units, -1..1 across the view), and the view
/// space point a million units along its direction, when it is ahead and not far off the view.
fn star_screen(star: &Star, projection: &ffe_render::Projection) -> Option<[f32; 2]> {
    let [x, y, z] = star.direction;
    let screen = [
        x / z * projection.x_scale,
        y / z * projection.y_scale + projection.y_offset,
    ];
    (z > 0.0 && screen[0].abs() <= 1.6 && screen[1].abs() <= 1.6).then_some(screen)
}

/// A point a million view units out at screen position `s`.
fn screen_point(s: [f32; 2], projection: &ffe_render::Projection) -> [f32; 3] {
    [
        s[0] / projection.x_scale * 1.0e6,
        (s[1] - projection.y_offset) / projection.y_scale * 1.0e6,
        1.0e6,
    ]
}

/// A procedural HDR photosphere. Foreground geometry masks the disc before bloom.
fn core(star: &Star, pixel: f32, projection: &ffe_render::Projection) -> ffe_render::Batch {
    let mut batch = ffe_render::Batch::default();
    let Some(screen) = star_screen(star, projection).filter(|_| star.seen > 0.0) else {
        return batch;
    };
    let tint = star.rgb.map(|c| f32::from(c) / 255.0);
    let projected = star.radius * 2.0 * pixel;
    let footprint = projected.max(1.0);
    let coverage = (projected / footprint).powi(2);
    batch.sprites.push(ffe_render::Sprite {
        position: screen_point(screen, projection),
        size: footprint,
        // Disc radiance is independent of distance. Apparent area determines flux.
        colour: tint.map(|c| c * star.radiance * coverage),
        photosphere: true,
        ..ffe_render::Sprite::default()
    });
    batch
}

/// How much of the star's disc the objects in front of it leave uncovered (0..1): rays to 13
/// points across its disc (its middle and two rings of six), each tested against the faces of
/// every batch but the bodies' (whose share [`Star::seen`] already counts). A batch whose
/// bounding sphere no ray passes near is skipped.
/// Calls `visit` on each face of batch `index` in the order [`unblocked`] tests them,
/// stopping when it returns true: the original solids, then the FFED3D replacement's
/// triangles and meshes (a mesh whose bounding sphere no ray passes near is skipped).
#[allow(clippy::too_many_arguments)]
fn visit_batch_faces(
    world: &World,
    rendered: &[ffe_render::Batch],
    index: usize,
    solids: &[Solid],
    ahead: [f32; 3],
    angle: f32,
    visit: &mut impl FnMut(&[[f32; 3]]) -> bool,
) -> bool {
    let length = |v: [f32; 3]| v.iter().map(|c| c * c).sum::<f32>().sqrt();
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let mut scratch: smallvec::SmallVec<[[f32; 3]; 4]> = smallvec::SmallVec::new();
    for solid in solids
        .iter()
        .filter(|s| s.sprite.is_none() && s.flame.is_none() && !s.path && s.views.len() >= 3)
    {
        scratch.clear();
        scratch.extend(solid.views.iter().map(|v| v.map(|c| c as f32)));
        if visit(&scratch) {
            return true;
        }
    }
    let Some(batch) = rendered.get(index).filter(|_| {
        world
            .facility_parts
            .get(&index)
            .is_some_and(|parts| parts.geometry.is_some())
    }) else {
        return false;
    };
    for face in &batch.triangles {
        if visit(&face.positions) {
            return true;
        }
    }
    for mesh in &batch.meshes {
        let [lo, hi] = mesh.mesh.bounds;
        let centre = mesh.point(std::array::from_fn(|k| (lo[k] + hi[k]) * 0.5));
        let radius = length(hi) + length(lo);
        let along = dot(centre, ahead);
        let miss = length(std::array::from_fn(|k| centre[k] - ahead[k] * along));
        if along + radius <= 0.0 || miss > radius + along * angle * 1.5 {
            continue;
        }
        let mut points = [[0.0f32; 3]; 3];
        for vertices in mesh.mesh.vertices.chunks_exact(3) {
            for (slot, vertex) in points.iter_mut().zip(vertices) {
                *slot = mesh.point(mesh.vertex_position(vertex));
            }
            if visit(&points) {
                return true;
            }
        }
    }
    false
}

fn unblocked(world: &World, star: &Star, rendered: &[ffe_render::Batch]) -> f32 {
    let length = |v: [f32; 3]| v.iter().map(|c| c * c).sum::<f32>().sqrt();
    let cross = |a: [f32; 3], b: [f32; 3]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let unit = |v: [f32; 3]| {
        let l = length(v).max(1.0e-12);
        v.map(|c| c / l)
    };
    let ahead = unit(star.direction);
    if ahead[2] <= 0.0 {
        return 1.0;
    }
    // The star's angular radius: its radius in the original's pixels over the 256-pixel focal
    // length.
    let angle = (star.radius / 256.0).max(0.001);
    let side = unit(cross(ahead, [0.0, 1.0, 0.0]));
    let up = cross(side, ahead);
    let mut rays = vec![ahead];
    for (ring, count) in [(0.5f32, 6), (0.9, 6)] {
        for k in 0..count {
            let turn = (k as f32 + ring) * std::f32::consts::TAU / count as f32;
            let (sin, cos) = turn.sin_cos();
            rays.push(unit(std::array::from_fn(|i| {
                ahead[i] + (side[i] * cos + up[i] * sin) * angle * ring
            })));
        }
    }
    let mut blocked = vec![false; rays.len()];
    for (index, solids) in world.batches.iter().enumerate() {
        if world.bodies.contains(&index) {
            continue;
        }
        // The face points, summed in their order for the bounding sphere's centre,
        // then its radius: the same arithmetic as before, without a Vec per face.
        let mut count = 0usize;
        let mut sum = [0.0f32; 3];
        visit_batch_faces(world, rendered, index, solids, ahead, angle, &mut |face| {
            for point in face {
                for (total, value) in sum.iter_mut().zip(point) {
                    *total += *value;
                }
                count += 1;
            }
            false
        });
        let count = count.max(1) as f32;
        let centre = sum.map(|value| value / count);
        let mut radius = 0.0f32;
        visit_batch_faces(world, rendered, index, solids, ahead, angle, &mut |face| {
            for point in face {
                let away = std::array::from_fn(|i| point[i] - centre[i]);
                radius = radius.max(length(away));
            }
            false
        });
        // The nearest any ray passes to the centre, against the radius and the rays' spread.
        let along = dot(centre, ahead);
        if along + radius <= 0.0 {
            continue;
        }
        let miss = length(std::array::from_fn(|i| centre[i] - ahead[i] * along));
        if miss > radius + along.abs() * angle * 1.5 {
            continue;
        }
        visit_batch_faces(world, rendered, index, solids, ahead, angle, &mut |face| {
            // The face's own vectors are the same for every ray: work them out
            // once instead of once per ray.
            let a = face[0];
            let s = a.map(|v| -v);
            for pair in face[1..].windows(2) {
                let (b, c) = (pair[0], pair[1]);
                let e1 = std::array::from_fn(|i| b[i] - a[i]);
                let e2 = std::array::from_fn(|i| c[i] - a[i]);
                let q = cross(s, e1);
                let e2q = dot(e2, q);
                for (ray, hit) in rays.iter().zip(blocked.iter_mut()) {
                    if *hit {
                        continue;
                    }
                    // Moller-Trumbore from the eye along the ray.
                    let p = cross(*ray, e2);
                    let det = dot(e1, p);
                    if det.abs() < 1.0e-9 {
                        continue;
                    }
                    let inverse = 1.0 / det;
                    let u = dot(s, p) * inverse;
                    if !(0.0..=1.0).contains(&u) {
                        continue;
                    }
                    let v = dot(*ray, q) * inverse;
                    if v >= 0.0 && u + v <= 1.0 && e2q * inverse > 0.0 {
                        *hit = true;
                    }
                }
                if blocked.iter().all(|&hit| hit) {
                    return true;
                }
            }
            false
        });
        if blocked.iter().all(|&hit| hit) {
            return 0.0;
        }
    }
    blocked.iter().filter(|&&hit| !hit).count() as f32 / rays.len() as f32
}

/// Soft optical glare from the visible fraction of the photosphere.
fn flare(
    star: &Star,
    transmission: [f32; 3],
    width: usize,
    projection: &ffe_render::Projection,
) -> ffe_render::Batch {
    let mut batch = ffe_render::Batch::default();
    let Some(screen) = star_screen(star, projection).filter(|_| star.seen >= 0.02) else {
        return batch;
    };
    let flux = star.irradiance.max(0.0);
    let direct = (flux / (flux + 0.75)).sqrt() * star.seen;
    let clarity = transmission[0] * 0.21 + transmission[1] * 0.72 + transmission[2] * 0.07;
    let streak = ((direct * clarity - 0.63) / 0.37).clamp(0.0, 1.0);
    let tint = star.rgb.map(|c| f32::from(c) / 255.0);
    let brightness = tint.iter().copied().fold(0.0, f32::max);
    let intensity = direct * (0.12 + 0.70 * direct);
    batch.sprites.push(ffe_render::Sprite {
        position: screen_point(screen, projection),
        size: -1.0, // Optical halo without a separate sprite core.
        halo_size: width as f32 * (0.19 + 0.20 * direct),
        halo: tint.map(|c| (c * 0.76 + brightness * 0.24) * intensity),
        streak: streak * streak * 0.24,
        ..ffe_render::Sprite::default()
    });
    batch
}

/// How saturated a colour is (0 grey, 1 pure).
fn saturation([r, g, b]: [f32; 3]) -> f32 {
    let (high, low) = (r.max(g).max(b), r.min(g).min(b));
    if high > 0.0 {
        (high - low) / high
    } else {
        0.0
    }
}

/// The mean of a bitmap's warm colours (its fire), if it has any.
fn warm(slots: &[[u8; 3]]) -> Option<[f32; 3]> {
    let warm: Vec<[f32; 3]> = slots
        .iter()
        .map(|slot| slot.map(|c| f32::from(c) / 255.0))
        .filter(|rgb| saturation(*rgb) > 0.3 && rgb[0] >= rgb[2])
        .collect();
    (!warm.is_empty()).then(|| {
        std::array::from_fn(|k| warm.iter().map(|rgb| rgb[k]).sum::<f32>() / warm.len() as f32)
    })
}

/// A burning face (view space) as a flame: a round fireball over its middle when it is about as
/// long as it is wide, else a streak with rounded ends along its longest stretch, the ends kept
/// inside the face.
fn fire_flame(views: &[[i32; 3]], rgb: [f32; 3]) -> ffe_render::Flame {
    let points: Vec<[f32; 3]> = views.iter().map(|v| v.map(|c| c as f32)).collect();
    let sub = |a: [f32; 3], b: [f32; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let length = |v: [f32; 3]| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    let count = points.len().max(1) as f32;
    let middle: [f32; 3] =
        std::array::from_fn(|k| points.iter().map(|p| p[k]).sum::<f32>() / count);
    // The longest stretch: the corners farthest apart.
    let (mut a, mut b, mut long) = (middle, middle, 0.0f32);
    for (i, p) in points.iter().enumerate() {
        for q in &points[i + 1..] {
            let apart = length(sub(*q, *p));
            if apart > long {
                (a, b, long) = (*p, *q, apart);
            }
        }
    }
    // The width across it: the corners' spread off that line.
    let axis = if long > 0.0 {
        sub(b, a).map(|c| c / long)
    } else {
        [0.0; 3]
    };
    let off: Vec<[f32; 3]> = points
        .iter()
        .map(|p| {
            let v = sub(*p, a);
            let along = v[0] * axis[0] + v[1] * axis[1] + v[2] * axis[2];
            sub(v, axis.map(|c| c * along))
        })
        .collect();
    let mut wide = 0.0f32;
    for (i, p) in off.iter().enumerate() {
        for q in &off[i + 1..] {
            wide = wide.max(length(sub(*q, *p)));
        }
    }
    // Fire's own colours, from a deep red-orange edge to a yellow-white core that just blooms,
    // a quarter the face's hue. It has body: drawn over the debris and the other fireballs
    // behind it rather than added to them, so they never run together to white.
    let top = rgb.iter().copied().fold(1.0e-3, f32::max);
    let hue = rgb.map(|c| c / top);
    let tint = |fire: [f32; 3], k: f32| -> [f32; 3] {
        std::array::from_fn(|i| fire[i] * 0.75 + hue[i] * k * 0.25)
    };
    let edge = tint([0.55, 0.14, 0.02], 0.5);
    let core = tint([1.0, 0.68, 0.25], 1.0);
    let seed = (views[0][0] ^ views[0][1] ^ views[0][2]) as f32 * 0.001 % 97.0;
    if long < wide * 1.6 {
        let width = long.max(wide) * 0.9;
        ffe_render::Flame {
            a: middle,
            b: middle,
            width,
            end: width,
            core,
            edge,
            seed,
            body: true,
            ..Default::default()
        }
    } else {
        let inset = axis.map(|c| c * wide * 0.5);
        ffe_render::Flame {
            a: [a[0] + inset[0], a[1] + inset[1], a[2] + inset[2]],
            b: sub(b, inset),
            width: wide,
            end: wide * 0.7,
            core,
            edge,
            seed,
            body: true,
            ..Default::default()
        }
    }
}

/// A triangle of a filled outline: its corners in view space and their places across the outline.
type OutlineTriangle = ([[i32; 3]; 3], [[f32; 2]; 3]);

/// A complex polygon's loops (view space, one after another with `loops` their lengths) as
/// triangles on the polygon's plane, ear-clipped so concave shapes fill correctly, each corner
/// with its place across the whole outline (0..1 both ways, for fire). A shape with holes, or one
/// whose outline touches or crosses itself (as a marking the original has trimmed does), is
/// filled in spans as the original fills it.
fn fill_outline(views: &[[i32; 3]], loops: &[usize]) -> Vec<OutlineTriangle> {
    let points: Vec<[f64; 3]> = views.iter().map(|v| v.map(f64::from)).collect();
    let Some(&first) = points.first() else {
        return Vec::new();
    };
    let sub = |a: [f64; 3], b: [f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let cross = |a: [f64; 3], b: [f64; 3]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    // The plane's axes: its normal from the widest corner, and two directions in it.
    let mut normal = [0.0; 3];
    for window in points.windows(2) {
        let n = cross(sub(window[0], first), sub(window[1], first));
        if dot(n, n) > dot(normal, normal) {
            normal = n;
        }
    }
    let length = dot(normal, normal).sqrt();
    if length <= 0.0 {
        return Vec::new();
    }
    let normal = normal.map(|c| c / length);
    let helper = if normal[0].abs() < 0.9 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let across = cross(normal, helper);
    let across_length = dot(across, across).sqrt();
    let across = across.map(|c| c / across_length);
    let up = cross(normal, across);
    let flat: Vec<[f64; 2]> = points
        .iter()
        .map(|p| [dot(sub(*p, first), across), dot(sub(*p, first), up)])
        .collect();
    let (mut low, mut high) = ([f64::MAX; 2], [f64::MIN; 2]);
    for p in &flat {
        for k in 0..2 {
            low[k] = low[k].min(p[k]);
            high[k] = high[k].max(p[k]);
        }
    }
    let place = |p: [f64; 2]| {
        std::array::from_fn(|k| ((p[k] - low[k]) / (high[k] - low[k]).max(1.0e-9)) as f32)
    };
    if loops.len() > 1 || !simple_outline(&flat) {
        // The original fills alternate spans across all contours together.
        // Split at each contour vertex so the paired edges form trapezoids;
        // tessellating each ring on its own would fill the holes in letters.
        let mut levels: Vec<_> = flat.iter().map(|p| p[1]).collect();
        let mut edges = Vec::new();
        let mut start = 0;
        for &count in loops {
            let end = (start + count).min(flat.len());
            for a in start..end {
                let b = if a + 1 == end { start } else { a + 1 };
                if flat[a][1] != flat[b][1] {
                    edges.push([a, b]);
                }
            }
            start = end;
        }
        // Where edges cross, their order changes: a band ends there too.
        for (i, &[a, b]) in edges.iter().enumerate() {
            for &[c, d] in &edges[i + 1..] {
                if let Some(y) = crossing(flat[a], flat[b], flat[c], flat[d]) {
                    levels.push(y);
                }
            }
        }
        levels.sort_by(f64::total_cmp);
        levels.dedup();
        let ratio = |[a, b]: [usize; 2], y: f64| (y - flat[a][1]) / (flat[b][1] - flat[a][1]);
        let x_at =
            |[a, b]: [usize; 2], y| flat[a][0] + ratio([a, b], y) * (flat[b][0] - flat[a][0]);
        let corner = |edge @ [a, b]: [usize; 2], y| {
            let t = ratio(edge, y).clamp(0.0, 1.0);
            let position = std::array::from_fn(|k| {
                (points[a][k] + (points[b][k] - points[a][k]) * t).round() as i32
            });
            (position, place([x_at(edge, y), y]))
        };
        let mut out = Vec::new();
        let mut active = Vec::new();
        for band in levels.windows(2) {
            let [low, high] = [band[0], band[1]];
            let middle = (low + high) * 0.5;
            active.clear();
            active.extend(edges.iter().copied().filter(|&[a, b]| {
                let [a, b] = [flat[a][1], flat[b][1]];
                a.min(b) < middle && middle < a.max(b)
            }));
            active.sort_by(|&a, &b| x_at(a, middle).total_cmp(&x_at(b, middle)));
            for pair in active.chunks_exact(2) {
                let corners = [
                    corner(pair[0], low),
                    corner(pair[1], low),
                    corner(pair[1], high),
                    corner(pair[0], high),
                ];
                for indices in [[0, 1, 2], [0, 2, 3]] {
                    out.push((indices.map(|k| corners[k].0), indices.map(|k| corners[k].1)));
                }
            }
        }
        return out;
    }
    let mut out = Vec::new();
    let mut start = 0;
    for &count in loops {
        let ring: Vec<usize> = (start..start + count).filter(|&i| i < flat.len()).collect();
        start += count;
        for [a, b, c] in ear_clip(&ring.iter().map(|&i| flat[i]).collect::<Vec<_>>()) {
            let corners = [ring[a], ring[b], ring[c]];
            out.push((corners.map(|i| views[i]), corners.map(|i| place(flat[i]))));
        }
    }
    out
}

/// Where segments `a`-`b` and `c`-`d` cross inside both: the second coordinate of the point.
fn crossing(a: [f64; 2], b: [f64; 2], c: [f64; 2], d: [f64; 2]) -> Option<f64> {
    let side = |p: [f64; 2], q: [f64; 2], r: [f64; 2]| {
        (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0])
    };
    let (c_side, d_side) = (side(a, b, c), side(a, b, d));
    (c_side * d_side < 0.0 && side(c, d, a) * side(c, d, b) < 0.0)
        .then(|| c[1] + (d[1] - c[1]) * c_side / (c_side - d_side))
}

/// Whether a loop's edges meet only at the corners they share, as ear clipping needs.
fn simple_outline(points: &[[f64; 2]]) -> bool {
    let n = points.len();
    let size = points
        .iter()
        .flatten()
        .fold(1.0f64, |size, v| size.max(v.abs()));
    let near = size * 1.0e-6;
    // Whether `p` lies on the segment `a`-`b`.
    let on = |p: [f64; 2], a: [f64; 2], b: [f64; 2]| {
        let d = [b[0] - a[0], b[1] - a[1]];
        let long = d[0] * d[0] + d[1] * d[1];
        let t = ((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1]) / long.max(1.0e-12);
        let t = t.clamp(0.0, 1.0);
        (p[0] - a[0] - d[0] * t).hypot(p[1] - a[1] - d[1] * t) <= near
    };
    (0..n).all(|i| {
        let (a, b) = (points[i], points[(i + 1) % n]);
        // Doubling straight back on the next edge.
        let c = points[(i + 2) % n];
        let apart =
            (a[0] - b[0]).hypot(a[1] - b[1]) > near && (c[0] - b[0]).hypot(c[1] - b[1]) > near;
        if n > 3 && apart && (on(c, a, b) || on(a, b, c)) {
            return false;
        }
        (i + 2..n).filter(|&j| (j + 1) % n != i).all(|j| {
            let (c, d) = (points[j], points[(j + 1) % n]);
            crossing(a, b, c, d).is_none()
                && !on(c, a, b)
                && !on(d, a, b)
                && !on(a, c, d)
                && !on(b, c, d)
        })
    })
}

/// Give the original title contours real depth in their animated plane.
fn extrude_intro_outline(
    solid: &Solid,
    loops: &[usize],
    front: &[OutlineTriangle],
    rgba: [f32; 4],
    triangles: &mut Vec<ffe_render::Triangle>,
) {
    let Some(mut axis) = normal(&solid.views) else {
        return;
    };
    let Some(&origin) = solid.views.first() else {
        return;
    };
    if planet_dot(axis, origin.map(|v| v as f32)) < 0.0 {
        axis = axis.map(|v| -v);
    }
    let depth = (origin[2] as f32 * (1.45 / 256.0)).max(24.0);
    let back = |point: [f32; 3]| std::array::from_fn(|k| point[k] + axis[k] * depth);
    let mut face = |positions, shade| {
        triangles.push(ffe_render::Triangle {
            positions,
            colours: [[rgba[0] * shade, rgba[1] * shade, rgba[2] * shade, rgba[3]]; 3],
            texture: None,
            fire: None,
            normals: None,
        });
    };
    for (corners, _) in front {
        face(corners.map(|p| back(p.map(|v| v as f32))), 0.35);
    }
    let mut start = 0;
    for &count in loops {
        let end = (start + count).min(solid.views.len());
        let ring = &solid.views[start..end];
        start = end;
        for (&a, &b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
            let a = a.map(|v| v as f32);
            let b = b.map(|v| v as f32);
            let edge: [f32; 3] = std::array::from_fn(|k| b[k] - a[k]);
            let side = [
                edge[1] * axis[2] - edge[2] * axis[1],
                edge[2] * axis[0] - edge[0] * axis[2],
                edge[0] * axis[1] - edge[1] * axis[0],
            ];
            let length = planet_dot(side, side).sqrt().max(1.0);
            let shade = 0.29 + 0.31 * (side[1] / length).abs();
            face([a, b, back(b)], shade);
            face([a, back(b), back(a)], shade);
        }
    }
}

/// Ear clipping of a simple polygon (2-D points in order): triangles as index triples. A polygon
/// it cannot clip (crossing itself) is finished as a fan.
fn ear_clip(points: &[[f64; 2]]) -> Vec<[usize; 3]> {
    let n = points.len();
    if n < 3 {
        return Vec::new();
    }
    let area: f64 = (0..n)
        .map(|i| {
            let (a, b) = (points[i], points[(i + 1) % n]);
            a[0] * b[1] - b[0] * a[1]
        })
        .sum();
    let turn = |a: [f64; 2], b: [f64; 2], c: [f64; 2]| {
        (b[0] - a[0]) * (c[1] - b[1]) - (b[1] - a[1]) * (c[0] - b[0])
    };
    let inside = |p: [f64; 2], a: [f64; 2], b: [f64; 2], c: [f64; 2]| {
        let (x, y, z) = (turn(a, b, p), turn(b, c, p), turn(c, a, p));
        (x >= 0.0 && y >= 0.0 && z >= 0.0) || (x <= 0.0 && y <= 0.0 && z <= 0.0)
    };
    let mut ring: Vec<usize> = (0..n).collect();
    let mut out = Vec::with_capacity(n - 2);
    while ring.len() > 3 {
        let m = ring.len();
        let ear = (0..m).find(|&i| {
            let (a, b, c) = (ring[(i + m - 1) % m], ring[i], ring[(i + 1) % m]);
            let bend = turn(points[a], points[b], points[c]);
            // Convex the same way as the whole polygon, and no other corner inside.
            bend * area > 0.0
                && ring
                    .iter()
                    .filter(|&&k| k != a && k != b && k != c)
                    .all(|&k| !inside(points[k], points[a], points[b], points[c]))
        });
        let Some(i) = ear else {
            break;
        };
        out.push([ring[(i + m - 1) % m], ring[i], ring[(i + 1) % m]]);
        ring.remove(i);
    }
    for k in 1..ring.len().saturating_sub(1) {
        out.push([ring[0], ring[k], ring[k + 1]]);
    }
    out
}

/// The luminance of a colour (Rec. 601 weights), 0..255.
fn luma([r, g, b]: [u8; 3]) -> f32 {
    0.299 * f32::from(r) + 0.587 * f32::from(g) + 0.114 * f32::from(b)
}

/// Smooth shading for one batch: for each face, a brightness factor at each corner that brings
/// it to the mean brightness of the faces meeting there that belong with it (normals within
/// [`SMOOTH_EDGE`], and the same texture bitmap, or for untextured faces the same hue). The
/// original lights each face flat, in coarse steps; evening the steps out at the corners turns a
/// faceted sphere or hull round, while a different material next door (sea against land, a
/// stripe on a hull) keeps its own colour.
fn smooth(solids: &[Solid], terrain: bool) -> Vec<Option<Vec<f32>>> {
    let face = |solid: &Solid| {
        (solid.sprite.is_none()
            && !solid.path
            && solid.outline.is_none()
            && solid.flame.is_none()
            && solid.views.len() >= 3)
            .then(|| normal(&solid.views))
            .flatten()
    };
    let normals: Vec<Option<[f32; 3]>> = solids.iter().map(face).collect();
    let bright: Vec<f32> = solids
        .iter()
        .map(|solid| luma(solid.rgb).max(1.0))
        .collect();
    let hue = |solid: &Solid| {
        let sum = solid
            .rgb
            .iter()
            .map(|c| f32::from(*c))
            .sum::<f32>()
            .max(1.0);
        solid.rgb.map(|c| f32::from(c) / sum)
    };
    // The same surface lit differently: the same bitmap (or both untextured), the same hue, and
    // a brightness step no bigger than the original's lighting makes.
    let alike = |a: usize, b: usize| {
        let (x, y) = (&solids[a], &solids[b]);
        let same = match (&x.texture, &y.texture) {
            (Some(p), Some(q)) => p.bitmap & 0xfff == q.bitmap & 0xfff,
            (None, None) => true,
            _ => false,
        };
        let (p, q) = (hue(x), hue(y));
        let ratio = bright[b] / bright[a];
        let hue_distance = (0..3).map(|k| (p[k] - q[k]).abs()).sum::<f32>();
        same && if terrain {
            hue_distance < 0.15 && (0.47..2.1).contains(&ratio)
        } else {
            hue_distance < 0.08 && (0.7..1.43).contains(&ratio)
        }
    };
    let mut corners: std::collections::HashMap<[i32; 3], Vec<usize>> = Default::default();
    for (index, (solid, n)) in solids.iter().zip(&normals).enumerate() {
        if n.is_some() {
            for corner in &solid.views {
                corners.entry(*corner).or_default().push(index);
            }
        }
    }
    solids
        .iter()
        .zip(&normals)
        .enumerate()
        .map(|(index, (solid, n))| {
            let n = (*n)?;
            Some(
                solid
                    .views
                    .iter()
                    .map(|corner| {
                        let (mut sum, mut count) = (0.0f32, 0.0f32);
                        for &other in &corners[corner] {
                            let m = normals[other].unwrap_or(n);
                            if m[0] * n[0] + m[1] * n[1] + m[2] * n[2] >= SMOOTH_EDGE
                                && alike(index, other)
                            {
                                sum += bright[other];
                                count += 1.0;
                            }
                        }
                        (sum / count.max(1.0) / bright[index]).clamp(0.6, 1.6)
                    })
                    .collect(),
            )
        })
        .collect()
}

/// Session-only weather controls for Modern renderer debugging.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WeatherOverride {
    #[default]
    Auto,
    Clear,
    Rain,
    Storm,
    Snow,
    Fog,
    Polluted,
    PollutedStorm,
}

impl WeatherOverride {
    /// The modes `weather` and the debug cycle offer, in order.
    pub const ALL: [Self; 8] = [
        Self::Auto,
        Self::Clear,
        Self::Rain,
        Self::Storm,
        Self::Snow,
        Self::Fog,
        Self::Polluted,
        Self::PollutedStorm,
    ];

    /// The name the debug console takes, and the one the message shows.
    pub fn key(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Clear => "clear",
            Self::Rain => "rain",
            Self::Storm => "storm",
            Self::Snow => "snow",
            Self::Fog => "fog",
            Self::Polluted => "polluted",
            Self::PollutedStorm => "polluted-storm",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|mode| mode.key() == key)
    }

    pub fn cycle(&mut self) -> &'static str {
        let (next, label) = match self {
            Self::Auto => (Self::Clear, "Weather debug: clear"),
            Self::Clear => (Self::Rain, "Weather debug: rain"),
            Self::Rain => (Self::Storm, "Weather debug: storm"),
            Self::Storm => (Self::Snow, "Weather debug: snow"),
            Self::Snow => (Self::Fog, "Weather debug: fog"),
            Self::Fog => (Self::Polluted, "Weather debug: polluted"),
            Self::Polluted => (Self::PollutedStorm, "Weather debug: polluted storm"),
            Self::PollutedStorm => (Self::Auto, "Weather debug: automatic"),
        };
        *self = next;
        label
    }

    pub(crate) fn apply(self, clouds: &mut ffe_render::Clouds, model: u32) {
        if matches!(self, Self::Polluted | Self::PollutedStorm) {
            clouds.colour = POLLUTED_CLOUD;
        }
        let wet = supports_rain(model, clouds.vegetation);
        let snow = supports_snow(model, clouds.vegetation);
        (
            clouds.coverage,
            clouds.storm,
            clouds.rain,
            clouds.snow,
            clouds.mist,
        ) = match self {
            Self::Auto => return,
            Self::Clear => (0.0, 0.0, 0.0, 0.0, 0.0),
            Self::Rain => (0.93, 0.0, f32::from(wet), 0.0, 0.22),
            Self::Storm if wet => (0.94, 1.0, 1.0, 0.0, 0.6),
            Self::Storm => (0.94, 0.0, 0.0, f32::from(snow), 0.6),
            Self::Snow => (0.93, 0.0, 0.0, f32::from(snow), 0.38),
            Self::Fog => (0.70, 0.0, 0.0, 0.0, 1.0),
            Self::Polluted => (0.78, 0.0, 0.0, 0.0, 0.91),
            Self::PollutedStorm => (0.97, 1.0, 1.0, 0.0, 1.0),
        };
    }
}

fn supports_rain(model: u32, vegetation: bool) -> bool {
    // Nothing falls on ice (it snows there) or on a dry dust world.
    !matches!(model, 127 | 130 | 132 | 133)
        && (vegetation || temperate_surface(model) || matches!(model, 123 | 124 | 447))
}

fn supports_snow(model: u32, vegetation: bool) -> bool {
    !matches!(model, 123 | 124 | 447) && (model == 127 || supports_rain(model, vegetation))
}

/// Derive persistent visual weather from the generated body's model,
/// temperature and atmospheric extent. Dynamics depend only on simulation time.
pub fn weather(
    model: u32,
    system_type: Option<u16>,
    seed: u32,
    temperature: Option<u16>,
    air: f32,
    seconds: f64,
    rows: [[f32; 3]; 3],
) -> Option<ffe_render::Clouds> {
    let profile =
        crate::modern_world::WorldProfile::from_sim(model, system_type, seed, temperature, air);
    if profile.air < 0.005 {
        return None;
    }
    let (typical, colour) = match model {
        123 => (0.56, [0.94, 0.80, 0.42]),             // corrosive weather
        124 => (0.56, [0.70, 0.84, 0.58]),             // methane weather
        125 | 126 | 131 => (0.44, [0.98, 0.99, 1.0]),  // oxygen or terraformed
        127 => (0.40, [0.83, 0.91, 1.0]),              // ice
        128 | 129 => (0.64, [0.98, 0.99, 1.0]),        // water clouds
        447 => (0.78, POLLUTED_CLOUD),                 // polluted
        130 | 132 | 133 => (0.16, [0.98, 0.78, 0.57]), // thin, dry air
        _ => return None,
    };
    let key = profile.key;
    let phase = seconds / (35.0 * 60.0) + f64::from(key & 0xffff) / 4096.0;
    let cycle = (phase * 0.43).sin() * 0.50 + (phase * 1.08 + 2.2).sin() * 0.20;
    let vegetation = profile.vegetation;
    let wet = supports_rain(model, vegetation);
    let frozen = supports_snow(model, vegetation);
    let storm = if wet {
        ((cycle - 0.10) * 1.7).clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    let thermal =
        profile
            .temperature
            .map_or(1.0, |t| if (190..=410).contains(&t) { 1.0 } else { 0.71 });
    let coverage = (typical * thermal * (profile.air / 0.12).sqrt().clamp(0.55, 1.3)
        + storm * 0.21)
        .clamp(0.04, 0.82);
    use crate::modern_world::Kind;
    let (base_fraction, thickness_fraction) = match profile.kind {
        Kind::Wet => (0.065, 0.17),
        Kind::Oxygen | Kind::Terraformed => (0.075, 0.155),
        Kind::Ice => (0.16, 0.09),
        Kind::Dust => (0.055, 0.07),
        Kind::Polluted => (0.045, 0.30),
        Kind::Corrosive => (0.12, 0.28),
        Kind::Other => return None,
    };
    let precipitation = if wet || frozen {
        // Snow is more frequent on ice worlds. Bias ordinary falls towards
        // lighter intensities and give thunderstorms a separate rain floor.
        let shower = (phase * 1.91 + f64::from(key >> 16) / 1024.0).sin() as f32;
        let dry = if model == 127 { 0.42 } else { 0.63 };
        ((shower + coverage * 0.35 - dry) / 0.56)
            .clamp(0.0, 1.0)
            .powf(1.5)
            .max(storm.sqrt())
    } else {
        0.0
    };
    let rain = if wet { precipitation } else { 0.0 };
    let snow = if frozen && storm == 0.0 {
        precipitation
    } else {
        0.0
    };
    let mist = (precipitation * 0.45
        + storm * 0.25
        + (phase * 1.37 + 1.7).sin().max(0.0).powi(4) as f32 * coverage * 0.65)
        * if wet || model == 127 { 1.0 } else { 0.25 };
    let mut clouds = ffe_render::Clouds {
        vegetation,
        snowline: profile.snowline,
        rows,
        seed: (key >> 16) as f32 / 1024.0,
        phase: phase.rem_euclid(std::f64::consts::TAU) as f32,
        coverage: coverage + (0.94 - coverage) * precipitation.sqrt(),
        base_fraction,
        thickness_fraction,
        storm,
        rain,
        snow,
        mist,
        flash: 0.0,
        colour,
    };
    if model == 447 {
        let smog = if cycle > 0.25 {
            WeatherOverride::PollutedStorm
        } else {
            WeatherOverride::Polluted
        };
        smog.apply(&mut clouds, model);
    }
    Some(clouds)
}

/// FFED3D's AdTek billboard.
use crate::modern_station::WELCOME_BOARD as ADTEK_BOARD;

/// A lit picture just proud of each face of the AdTek board's screen.
fn board_faces(
    placement: &Replacement,
    tris: &crate::ffed3d::Tris,
    map: u32,
) -> Vec<ffe_render::Triangle> {
    let mut faces = Vec::new();
    for side in [-1.0_f32, 1.0] {
        // Bottom left, then round, as seen from that side.
        let corners = [(-1.0, 0.16), (1.0, 0.16), (1.0, 1.63), (-1.0, 1.63)].map(
            |(across, high): (f32, f32)| {
                replacement_point([-side * across * 3.36, high, side * 0.07], placement, tris)
            },
        );
        let uv = [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]];
        for face in [[0, 1, 2], [0, 2, 3]] {
            faces.push(ffe_render::Triangle {
                positions: face.map(|k| corners[k]),
                colours: [[1.0; 4]; 3],
                texture: Some(ffe_render::FaceTexture {
                    map,
                    palette: ffe_render::FaceTexture::LIT_SIGN,
                    uvs: face.map(|k| uv[k]),
                    colour: true,
                    field: [0.0; 3],
                    terrain_z: [0.0; 3],
                }),
                fire: None,
                normals: None,
            });
        }
    }
    faces
}

/// Let the world's loose cover blow over the edges of the landing pads, whose
/// coordinates run from one corner in metres.
fn drift_pads(faces: &mut [ffe_render::Triangle], cover: u8) {
    for face in faces {
        let Some(texture) = &mut face.texture else {
            continue;
        };
        // Pads alone are both depth-lifted and tens of metres across.
        let size: [f32; 2] =
            std::array::from_fn(|k| texture.uvs.iter().map(|uv| uv[k]).fold(0.0_f32, f32::max));
        if cover > 0
            && texture.field[0] > 0.0
            && texture.terrain_z[0] >= 0.0
            && size[0] > 100.0
            && size[1] > 100.0
        {
            let half = size.map(|v| (v * 0.5).round());
            texture.terrain_z = [f32::from(cover) * 1_048_576.0 + half[0] * 1024.0 + half[1]; 3];
        }
    }
}

/// Weathered concrete on the legacy open-air starport's broad, untextured pad.
fn pavement(placement: &Replacement, corners: [[f32; 3]; 3]) -> Option<ffe_render::FaceTexture> {
    let diff = |a: [f32; 3], b: [f32; 3]| std::array::from_fn(|k| a[k] - b[k]);
    let dot = |a: [f32; 3], b: [f32; 3]| a.into_iter().zip(b).map(|(a, b)| a * b).sum::<f32>();
    let [a, b, c] = corners;
    let u = diff(b, a);
    let v = diff(c, a);
    let normal = [
        u[1] * v[2] - u[2] * v[1],
        u[2] * v[0] - u[0] * v[2],
        u[0] * v[1] - u[1] * v[0],
    ];
    let area = dot(normal, normal).sqrt();
    let up = placement.rows[1];
    if area < 7.5e8 || dot(normal, up).abs() < 0.91 * area {
        return None;
    }
    Some(ffe_render::FaceTexture::pavement(corners.map(|p| {
        let local = diff(p, placement.origin);
        [
            dot(local, placement.rows[0]) * 0.001,
            dot(local, placement.rows[2]) * 0.001,
        ]
    })))
}

fn planet_dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// The original glass biodome (387) emits struts as line segments. Every
/// triangle of the geodesic frame is a pane bounded by three of those struts.
fn greenhouse_lamps(
    dome: &crate::modern_station::GlassDome,
    placement: Replacement,
    day: f32,
    lamps: &mut Vec<ffe_render::LocalLight>,
    batch: &mut ffe_render::Batch,
) {
    let [low, high] = dome.bounds.map(|p| p.map(|v| v as f32));
    let span = std::array::from_fn::<_, 3, _>(|k| high[k] - low[k]);
    let power = 0.10 + 0.90 * (1.0 - crate::modern_weather::smooth(0.22, 0.62, day));
    let up = placement.rows[1];
    let scale = planet_dot(up, up).sqrt();
    let radius = (span[0].max(span[2]) * scale * 0.66).clamp(10_000.0, 2_500_000.0);
    let down = up.map(|v| -v / scale.max(1.0e-6));
    let place = |p| crate::modern_station::point(placement, p);
    let z = (low[2] + high[2]) * 0.5;
    for column in [0.30, 0.50, 0.70] {
        let x = low[0] + span[0] * column;
        let roof = dome
            .panes
            .iter()
            .filter_map(|pane| {
                crate::modern_terrain::ray_triangle(
                    [f64::from(x), f64::from(low[1]), f64::from(z)],
                    [0.0, 1.0, 0.0],
                    pane.map(|p| p.map(f64::from)),
                )
                .filter(|&height| height > 0.0)
            })
            .max_by(f64::total_cmp)
            .map_or(span[1], |height| height as f32);
        let y = low[1] + roof * 0.65;
        let position = place([x, y, z]);
        lamps.push(ffe_render::LocalLight {
            position,
            radius,
            colour: [3.2, 2.70, 1.92].map(|c| c * power),
            direction: Some(down),
        });
        batch.lines.push(ffe_render::Line {
            positions: [position, place([x, low[1] + roof * 0.99, z])],
            colour: [0.16, 0.18, 0.17, 1.0],
            width: 0.85,
        });
        let half = (span[0] * 0.022).clamp(140.0, 950.0);
        let corners = [[-1.0, -1.0], [-1.0, 1.0], [1.0, 1.0], [1.0, -1.0]]
            .map(|[u, v]| place([x + u * half, y, z + v * half * 0.55]));
        let colour = [2.9 * power, 2.45 * power, 1.78 * power, 1.0];
        for indices in [[0, 1, 2], [0, 2, 3]] {
            batch.translucent_faces.push(ffe_render::Triangle {
                positions: indices.map(|k| corners[k]),
                colours: [colour; 3],
                texture: Some(ffe_render::FaceTexture::window_light()),
                fire: None,
                normals: None,
            });
        }
    }
}

/// A settlement's clear dome, in view space: the footing's middle and the
/// vectors to its rim east, its crown and its rim north.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlassShell {
    pub centre: [f32; 3],
    pub axes: [[f32; 3]; 3],
    /// Rings of panes (`modern_dome::rings_for`); unused for smoke.
    pub rings: u32,
    /// For a puff of smoke rather than a dome: its colour and opacity. Its
    /// axes are then the lump's three radii.
    pub smoke: Option<[f32; 4]>,
    /// A refinery's flare rather than a dome: a flame from `centre` along the
    /// second axis, as wide as the first axis is long.
    pub flare: bool,
}

/// The faces of a unit sphere of 80 triangles, for a puff of smoke.
fn puff_faces() -> &'static [[[f32; 3]; 3]] {
    static FACES: std::sync::OnceLock<Vec<[[f32; 3]; 3]>> = std::sync::OnceLock::new();
    FACES.get_or_init(|| {
        let t = (1.0 + 5.0_f32.sqrt()) * 0.5;
        let raw = [
            [-1.0, t, 0.0],
            [1.0, t, 0.0],
            [-1.0, -t, 0.0],
            [1.0, -t, 0.0],
            [0.0, -1.0, t],
            [0.0, 1.0, t],
            [0.0, -1.0, -t],
            [0.0, 1.0, -t],
            [t, 0.0, -1.0],
            [t, 0.0, 1.0],
            [-t, 0.0, -1.0],
            [-t, 0.0, 1.0],
        ];
        let unit = |v: [f32; 3]| {
            let length = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            v.map(|c| c / length)
        };
        let corners: Vec<[f32; 3]> = raw.iter().map(|&v| unit(v)).collect();
        let base = [
            [0, 11, 5],
            [0, 5, 1],
            [0, 1, 7],
            [0, 7, 10],
            [0, 10, 11],
            [1, 5, 9],
            [5, 11, 4],
            [11, 10, 2],
            [10, 7, 6],
            [7, 1, 8],
            [3, 9, 4],
            [3, 4, 2],
            [3, 2, 6],
            [3, 6, 8],
            [3, 8, 9],
            [4, 9, 5],
            [2, 4, 11],
            [6, 2, 10],
            [8, 6, 7],
            [9, 8, 1],
        ];
        let middle = |a: [f32; 3], b: [f32; 3]| unit([a[0] + b[0], a[1] + b[1], a[2] + b[2]]);
        let mut faces = Vec::new();
        for [a, b, c] in base {
            let (a, b, c) = (corners[a], corners[b], corners[c]);
            let (ab, bc, ca) = (middle(a, b), middle(b, c), middle(c, a));
            faces.extend([[a, ab, ca], [ab, b, bc], [ca, bc, c], [ab, bc, ca]]);
        }
        faces
    })
}

/// A puff of smoke: a lump whose edge fades to nothing, so it reads as a soft
/// cloud and not as a solid.
fn smoke_puff(
    puff: &GlassShell,
    [r, g, b, alpha]: [f32; 4],
    daylight: f32,
    batch: &mut ffe_render::Batch,
) {
    let light = 0.3 + 0.7 * daylight.clamp(0.0, 1.0);
    let toward = {
        let c = puff.centre;
        let length = (c[0] * c[0] + c[1] * c[1] + c[2] * c[2]).sqrt().max(1e-6);
        c.map(|v| -v / length)
    };
    let corner = |unit: [f32; 3]| -> ([f32; 3], [f32; 4]) {
        let at: [f32; 3] = std::array::from_fn(|k| {
            puff.centre[k]
                + (0..3)
                    .map(|axis| puff.axes[axis][k] * unit[axis])
                    .sum::<f32>()
        });
        let outward = {
            let d: [f32; 3] = std::array::from_fn(|k| at[k] - puff.centre[k]);
            let length = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(1e-9);
            d.map(|v| v / length)
        };
        let facing = (outward[0] * toward[0] + outward[1] * toward[1] + outward[2] * toward[2])
            .abs()
            .powf(1.4);
        (at, [r * light, g * light, b * light, alpha * facing])
    };
    for face in puff_faces() {
        let corners = face.map(corner);
        batch.translucent_faces.push(ffe_render::Triangle {
            positions: corners.map(|(at, _)| at),
            colours: corners.map(|(_, colour)| colour),
            texture: None,
            fire: None,
            normals: None,
        });
    }
}

/// The fire at the head of a flare stack: thick orange flame with a yellow
/// heart, flickering as the explosions' fire does.
fn flare_flame(flare: &GlassShell) -> ffe_render::Flame {
    let width = flare.axes[0].iter().map(|v| v * v).sum::<f32>().sqrt();
    ffe_render::Flame {
        a: flare.centre,
        b: std::array::from_fn(|k| flare.centre[k] + flare.axes[1][k]),
        width,
        end: width * 0.15,
        core: [1.0, 0.88, 0.55],
        edge: [0.95, 0.32, 0.05],
        seed: flare.axes[0][0].abs().fract() * 97.0,
        body: true,
        ..Default::default()
    }
}

/// A settlement's clear dome, or one of its puffs of smoke or flares.
fn glass_shell(
    dome: &GlassShell,
    daylight: f32,
    sun: Option<[f32; 3]>,
    batch: &mut ffe_render::Batch,
) {
    if dome.flare {
        batch.flames.push(flare_flame(dome));
        return;
    }
    if let Some(smoke) = dome.smoke {
        smoke_puff(dome, smoke, daylight, batch);
        return;
    }
    crate::modern_dome::draw(
        &crate::modern_dome::Dome {
            centre: dome.centre,
            axes: dome.axes,
            rings: dome.rings,
            daylight,
            sun,
        },
        batch,
    );
}

/// A starport's greenhouse: the same dome over the original's footing and height.
fn greenhouse(
    dome: &crate::modern_station::GlassDome,
    place: impl Fn([f32; 3]) -> [f32; 3],
    daylight: f32,
    sun: Option<[f32; 3]>,
    batch: &mut ffe_render::Batch,
) {
    let [low, high] = dome.bounds.map(|p| p.map(|v| v as f32));
    let [x, z] = [(low[0] + high[0]) * 0.5, (low[2] + high[2]) * 0.5];
    let centre = place([x, low[1], z]);
    let axis = |p: [f32; 3]| -> [f32; 3] {
        let end = place(p);
        std::array::from_fn(|k| end[k] - centre[k])
    };
    crate::modern_dome::draw(
        &crate::modern_dome::Dome {
            centre,
            axes: [
                axis([high[0], low[1], z]),
                axis([x, high[1], z]),
                axis([x, low[1], high[2]]),
            ],
            rings: crate::modern_dome::rings_for(f32::MAX),
            daylight,
            sun,
        },
        batch,
    );
}

fn temperate_surface(model: u32) -> bool {
    // The shipped Sol template uses model 129 for Earth.
    matches!(model, 125 | 126 | 128 | 129 | 131)
}

/// How land-like each drawn vertex is, for the shore (Modern only): +1 for a vertex of only land
/// faces, -1 for only sea faces and 0 where both meet, then relaxed over the vertices a few
/// times. The shoreline is where this crosses 0, which after relaxing is a rounded curve cutting
/// the corners of the original's jagged chain of triangle edges instead of following them.
fn smooth_coast(solids: &[Solid]) -> std::collections::HashMap<[i32; 3], f32> {
    let mut index = std::collections::HashMap::<[i32; 3], usize>::new();
    let mut value: Vec<f32> = Vec::new();
    let mut kinds: Vec<u8> = Vec::new();
    let mut edges: Vec<(usize, usize)> = Vec::new();
    for solid in solids {
        let kind = if sea_face(solid) {
            2
        } else if land_face(solid) {
            1
        } else {
            continue;
        };
        let ids: Vec<usize> = solid
            .views
            .iter()
            .map(|&vertex| {
                let at = *index.entry(vertex).or_insert_with(|| {
                    value.push(0.0);
                    kinds.push(0);
                    value.len() - 1
                });
                kinds[at] |= kind;
                at
            })
            .collect();
        for k in 0..ids.len() {
            edges.push((ids[k], ids[(k + 1) % ids.len()]));
        }
        // A fan's diagonals too, so the relaxing sees every neighbour.
        for k in 2..ids.len().saturating_sub(1) {
            edges.push((ids[0], ids[k]));
        }
    }
    for (at, kind) in kinds.iter().enumerate() {
        value[at] = match kind {
            1 => 1.0,
            2 => -1.0,
            _ => 0.0,
        };
    }
    let mut neighbours: Vec<Vec<usize>> = vec![Vec::new(); value.len()];
    for &(a, b) in &edges {
        if a != b {
            neighbours[a].push(b);
            neighbours[b].push(a);
        }
    }
    for _ in 0..6 {
        let before = value.clone();
        for (at, near) in neighbours.iter().enumerate() {
            if near.is_empty() {
                continue;
            }
            let mean = near.iter().map(|&n| before[n]).sum::<f32>() / near.len() as f32;
            value[at] = 0.5 * before[at] + 0.5 * mean;
        }
    }
    index
        .into_iter()
        .map(|(vertex, at)| (vertex, value[at]))
        .collect()
}

/// How far to move each vertex of the original's coast so the shore is a rounded curve instead
/// of a jagged chain (Modern only). The coast is the chain of edges that a land face and a sea
/// face share; each chain vertex with two chain neighbours is moved part of the way to their
/// middle a few times, which pulls sharp spikes in and fills sharp notches. Land and sea faces
/// share the vertices, so they move together and nothing opens between them.
fn shore_shift(solids: &[Solid]) -> std::collections::HashMap<[i32; 3], [f32; 3]> {
    use std::collections::HashMap;
    let mut kinds = HashMap::<([i32; 3], [i32; 3]), u8>::new();
    for solid in solids {
        let kind = if sea_face(solid) {
            2
        } else if land_face(solid) {
            1
        } else {
            continue;
        };
        let n = solid.views.len();
        for k in 0..n {
            let (a, b) = (solid.views[k], solid.views[(k + 1) % n]);
            if a != b {
                *kinds.entry((a.min(b), a.max(b))).or_default() |= kind;
            }
        }
    }
    let mut chain = HashMap::<[i32; 3], Vec<[i32; 3]>>::new();
    for (&(a, b), &kind) in &kinds {
        if kind == 3 {
            chain.entry(a).or_default().push(b);
            chain.entry(b).or_default().push(a);
        }
    }
    let start: HashMap<[i32; 3], [f32; 3]> =
        chain.keys().map(|&v| (v, v.map(|c| c as f32))).collect();
    let mut now = start.clone();
    for _ in 0..5 {
        let before = now.clone();
        for (vertex, near) in &chain {
            if near.len() != 2 {
                continue;
            }
            let (a, b) = (before[&near[0]], before[&near[1]]);
            let at = before[vertex];
            now.insert(
                *vertex,
                std::array::from_fn(|k| at[k] + 0.5 * ((a[k] + b[k]) * 0.5 - at[k])),
            );
        }
    }
    now.into_iter()
        .filter_map(|(vertex, moved)| {
            let was = start[&vertex];
            let delta: [f32; 3] = std::array::from_fn(|k| moved[k] - was[k]);
            (delta.iter().any(|d| d.abs() > 1.0e-3)).then_some((vertex, delta))
        })
        .collect()
}

fn sea_face(solid: &Solid) -> bool {
    solid
        .texture
        .as_ref()
        .is_some_and(|source| source.record.is_none() && source.bitmap & 0xfff == 0x121)
}

fn land_face(solid: &Solid) -> bool {
    solid.views.len() >= 3
        && !solid.path
        && solid.sprite.is_none()
        && solid.flame.is_none()
        && solid
            .texture
            .as_ref()
            .is_none_or(|t| t.record.is_none() && terrain_bitmap(t.bitmap & 0xfff))
}

fn surface_palette(solid: &Solid) -> [u8; 3] {
    solid
        .texture
        .as_ref()
        .and_then(|source| {
            source
                .slots
                .iter()
                .copied()
                .max_by_key(|[r, g, b]| u32::from(*r) * 2 + u32::from(*g) * 4 + u32::from(*b))
        })
        .unwrap_or(solid.rgb)
}

// The climate varies on the globe, independently of camera heading and time.
pub(crate) fn land_cover(direction: [f32; 3], seed: f32) -> ([f32; 3], f32) {
    let [x, y, z] = direction;
    let latitude = y.abs();
    let rain = ((x * 15.0 + z * 8.0 + seed).sin()
        + (z * 13.0 - y * 10.0 + seed * 1.7).sin() * 0.55
        + (x * 33.0 + y * 19.0 + z * 12.0).sin() * 0.22)
        * 0.27;
    let dry_belt = (1.0 - (latitude - 0.43).abs() * 4.0).clamp(0.0, 1.0);
    let wet = (0.67 + rain - dry_belt * 0.33).clamp(0.0, 1.0);
    let frost = ((latitude - 0.77 + rain * 0.09) / 0.16).clamp(0.0, 1.0);
    let sand = [0.48, 0.34, 0.19];
    let green = [0.10, 0.22, 0.075];
    let ice = [0.65, 0.76, 0.80];
    let growth = ((wet - 0.20) / 0.58).clamp(0.0, 1.0);
    let tint = std::array::from_fn(|k| {
        (sand[k] + (green[k] - sand[k]) * growth) * (1.0 - frost) + ice[k] * frost
    });
    (tint, wet * (1.0 - frost))
}

/// Planet-space metres in a precision-preserving window around the eye.
struct GroundFrame {
    rows: [[f64; 3]; 3],
    origin: [f64; 3],
    metres_per_unit: f64,
}

impl GroundFrame {
    fn new(centre: [f64; 3], rows: [[f32; 3]; 3], scale: f32, seed: f32) -> Self {
        // The shader wraps every octave at the same period, including across
        // negative coordinates. One origin per batch keeps shared edges exact.
        const PERIOD: f64 = 32768.0;
        let rows = rows.map(|row| row.map(f64::from));
        let metres_per_unit = f64::from(scale) / 1000.0;
        let origin = std::array::from_fn(|axis| {
            let phase = f64::from(seed) * [239.3, 361.9, 451.7][axis];
            let eye = -rows[axis]
                .into_iter()
                .zip(centre)
                .map(|(a, b)| a * b)
                .sum::<f64>()
                * metres_per_unit
                + phase;
            eye - (eye / PERIOD).round() * PERIOD
        });
        Self {
            rows,
            origin,
            metres_per_unit,
        }
    }

    /// [`Self::new`] from the unrounded basis: the same coordinates, without the rounding
    /// of the view-space centre and the `f32` axes (see [`GroundBasis`]).
    fn exact(basis: GroundBasis, scale: f32, seed: f32) -> Self {
        const PERIOD: f64 = 32768.0;
        let metres_per_unit = f64::from(scale) / 1000.0;
        let origin = std::array::from_fn(|axis| {
            let phase = f64::from(seed) * [239.3, 361.9, 451.7][axis];
            let eye = basis.eye[axis] * metres_per_unit + phase;
            eye - (eye / PERIOD).round() * PERIOD
        });
        Self {
            rows: basis.rows,
            origin,
            metres_per_unit,
        }
    }

    fn coordinates(&self, point: [f32; 3]) -> [f32; 3] {
        let point = point.map(f64::from);
        std::array::from_fn(|axis| {
            let relative = self.rows[axis]
                .into_iter()
                .zip(point)
                .map(|(a, b)| a * b)
                .sum::<f64>();
            (self.origin[axis] + relative * self.metres_per_unit) as f32
        })
    }

    fn material(
        &self,
        points: [[f32; 3]; 3],
        coast: Option<[f32; 3]>,
        sea: bool,
    ) -> ffe_render::FaceTexture {
        let coordinates = points.map(|point| self.coordinates(point));
        let uvs = coordinates.map(|[x, y, _]| [x, y]);
        let mut material = match coast {
            Some(field) => ffe_render::FaceTexture::coast(uvs, field, sea),
            None if sea => ffe_render::FaceTexture::ocean(uvs),
            None => ffe_render::FaceTexture::ground_cover(uvs),
        };
        material.terrain_z = coordinates.map(|[_, _, z]| z);
        material
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum FloraKind {
    Tree,
    Bush,
    Rock,
    Cactus,
    Grass,
}

const TREE_REACH: f32 = 5200.0;
/// How far out an airless world's stones are gathered, metres. With no plants
/// to spend the frame on, its rocks take the reach instead.
const AIRLESS_ROCK_REACH: f32 = 2200.0;

#[derive(Clone, Copy)]
struct Plant {
    base: [f32; 3],
    ground_normal: [f32; 3],
    distance: f32,
    key: u32,
    height: f32,
    opacity: f32,
    conifer: bool,
    colour: [f32; 3],
}

#[derive(Default)]
struct FloraScatter {
    cells: std::collections::HashMap<(FloraKind, i32, i32), Plant>,
}

struct FloraGround<'a> {
    ground: &'a GroundFrame,
    centre: [f64; 3],
    rows: [[f32; 3]; 3],
    basis: Option<GroundBasis>,
    axes: [usize; 2],
    units_per_metre: f32,
    sun: Option<[f32; 3]>,
    seed: u32,
    plants: bool,
    warm: bool,
    rocky: bool,
    /// What kind of world this is, which its grass cover follows.
    kind: crate::modern_world::Kind,
    /// The body is a barren, airless world, whose ground keeps its impacts.
    airless: bool,
    tree_reach: f32,
    /// The settlements' built ground, in this ground's units.
    built: Vec<Footprint>,
    /// The ports' own ground, where no stone lies.
    ports: Vec<PortGround>,
}

/// The ground a surface port holds, in this ground's units.
struct PortGround {
    origin: [f32; 3],
    /// The port's unit x and z axes in view space.
    axes: [[f32; 3]; 2],
    /// Rectangles along those axes, metres: low and high corners.
    holds: Vec<[[f64; 2]; 2]>,
}

impl PortGround {
    /// Whether the port holds ground within `margin` metres of `at`, which is
    /// metres from its origin along its axes.
    fn holds(&self, at: [f64; 2], margin: f64) -> bool {
        self.holds
            .iter()
            .any(|[low, high]| (0..2).all(|k| at[k] > low[k] - margin && at[k] < high[k] + margin))
    }
}

/// The ground a settlement has built on, where nothing grows.
#[derive(Clone, Debug, PartialEq)]
pub struct Footprint {
    /// The settlement's anchor (view millimetres).
    pub origin: [f32; 3],
    /// Unit east and north in view space.
    pub east: [f32; 3],
    pub north: [f32; 3],
    pub taken: std::sync::Arc<crate::modern_terrain::Taken>,
}

fn ground_axes(centre: [f32; 3], rows: [[f32; 3]; 3]) -> [usize; 2] {
    let vertical = (0..3)
        .max_by(|&a, &b| {
            planet_dot(centre, rows[a])
                .abs()
                .total_cmp(&planet_dot(centre, rows[b]).abs())
        })
        .unwrap_or(1);
    [(vertical + 1) % 3, (vertical + 2) % 3]
}

fn surface_metres(
    point: [f32; 3],
    centre: [f64; 3],
    rows: [[f32; 3]; 3],
    basis: Option<GroundBasis>,
    axes: [usize; 2],
    units_per_metre: f32,
) -> [f64; 2] {
    axes.map(|axis| {
        let local = if let Some(basis) = basis {
            basis.eye[axis]
                + (0..3)
                    .map(|k| f64::from(point[k]) * basis.rows[axis][k])
                    .sum::<f64>()
        } else {
            (0..3)
                .map(|k| (f64::from(point[k]) - centre[k]) * f64::from(rows[axis][k]))
                .sum()
        };
        local / f64::from(units_per_metre)
    })
}

struct SurfacePatch<'a> {
    shell: &'a Shell,
    climate: &'a ffe_render::Clouds,
    units_per_metre: f32,
    ground: GroundFrame,
    axes: [usize; 2],
    basis: Option<GroundBasis>,
}

impl<'a> SurfacePatch<'a> {
    fn new(
        shell: &'a Shell,
        climate: &'a ffe_render::Clouds,
        scale: f32,
        basis: Option<GroundBasis>,
    ) -> Self {
        let axes = ground_axes(shell.centre.map(|v| v as f32), climate.rows);
        Self {
            shell,
            climate,
            units_per_metre: 1000.0 / scale,
            ground: match basis {
                Some(basis) => GroundFrame::exact(basis, scale, climate.seed),
                None => GroundFrame::new(
                    shell.centre.map(|v| v as f64),
                    climate.rows,
                    scale,
                    climate.seed,
                ),
            },
            axes,
            basis,
        }
    }

    fn flora(&self) -> FloraGround<'_> {
        let toward = self.shell.light.map(|v| -(v as f32));
        let length = planet_dot(toward, toward).sqrt();
        FloraGround {
            ground: &self.ground,
            centre: self.shell.centre.map(|v| v as f64),
            rows: self.climate.rows,
            basis: self.basis,
            axes: self.axes,
            units_per_metre: self.units_per_metre,
            sun: (length > 1.0).then(|| toward.map(|v| v / length)),
            seed: self.climate.seed.to_bits(),
            plants: self.climate.vegetation
                && self.shell.model != 127
                && self.shell.model != POLLUTED_AIR,
            warm: self.climate.snowline >= 0.82,
            rocky: self.shell.model == 127
                || self.shell.model == POLLUTED_AIR
                || !self.climate.vegetation,
            kind: crate::modern_world::Kind::from_model(self.shell.model),
            airless: matches!(self.shell.model, 118..=122),
            tree_reach: TREE_REACH,
            built: Vec::new(),
            ports: Vec::new(),
        }
    }

    fn local_direction(&self, point: [f32; 3]) -> [f32; 3] {
        let radial = std::array::from_fn(|k| point[k] - self.shell.centre[k] as f32);
        let length = planet_dot(radial, radial).sqrt().max(1.0);
        self.climate
            .rows
            .map(|axis| planet_dot(axis, radial) / length)
    }

    fn radial(&self, point: [f32; 3]) -> [f32; 3] {
        std::array::from_fn(|i| point[i] - self.shell.centre[i] as f32)
    }

    fn height(&self, point: [f32; 3]) -> f32 {
        let radial = self.radial(point);
        (planet_dot(radial, radial).sqrt() - self.shell.radius as f32) / self.units_per_metre
    }

    /// The level sea surface over a seabed face and the depth below it at each corner, in
    /// metres: each corner is moved radially out to sea level, the radius the sea line has,
    /// and the depth is how far the seabed lies under it (never less than none).
    fn sea_surface(&self, seabed: [[f32; 3]; 3]) -> ([[f32; 3]; 3], [f32; 3]) {
        let centre = self.shell.centre.map(|v| v as f32);
        let sea_level = self.shell.radius as f32;
        let mut surface = seabed;
        let mut depth = [0.0; 3];
        for (corner, point) in seabed.into_iter().enumerate() {
            let radial: [f32; 3] = std::array::from_fn(|k| point[k] - centre[k]);
            let radius = planet_dot(radial, radial).sqrt().max(1.0e-6);
            surface[corner] = std::array::from_fn(|k| centre[k] + radial[k] * sea_level / radius);
            depth[corner] = ((sea_level - radius) / self.units_per_metre).max(0.0);
        }
        (surface, depth)
    }

    fn land_snow(&self, point: [f32; 3], latitude: f32) -> f32 {
        let limit = 4300.0 - latitude.abs() * 2600.0;
        let mountain = ((self.height(point) - limit) / 1050.0).clamp(0.0, 1.0);
        snow_cover(latitude, self.climate).max(mountain)
    }

    /// Preview drainage on the visible terrain graph. Cut edges and the sea drain freely.
    fn streams(
        &self,
        solids: &[Solid],
        coast: &std::collections::HashSet<[i32; 3]>,
        settlements: &[[f32; 3]],
        triangles: &mut Vec<ffe_render::Triangle>,
        lakes: bool,
    ) {
        use crate::modern_hydrology::{self, Edge, Node};
        if !self.climate.vegetation || self.height([0.0; 3]) > 16_000.0 {
            return;
        }
        let metre = self.units_per_metre;
        let reach_squared = (24_000.0 * metre).powi(2);
        let delta = |a: [f32; 3], b: [f32; 3]| std::array::from_fn(|i| a[i] - b[i]);
        let mut ids = std::collections::HashMap::new();
        let mut nodes = Vec::<Node>::new();
        let mut positions = Vec::new();
        let mut faces = Vec::new();
        let mut connections = std::collections::HashMap::<(usize, usize), u8>::new();
        for solid in solids.iter().filter(|s| land_face(s)) {
            let Some((&first, rest)) = solid.views.split_first() else {
                continue;
            };
            for pair in rest.windows(2) {
                let corners = [first, pair[0], pair[1]];
                let points = corners.map(|p| p.map(|v| v as f32));
                if points.iter().all(|&p| planet_dot(p, p) > reach_squared) {
                    continue;
                }
                let area = cross3(delta(points[1], points[0]), delta(points[2], points[0]));
                let rain = land_cover(self.local_direction(points[0]), self.climate.seed).1;
                let runoff =
                    planet_dot(area, area).sqrt() * (rain - 0.38).max(0.0) / (6.0 * metre * metre);
                let face = std::array::from_fn::<_, 3, _>(|i| {
                    let index = *ids.entry(corners[i]).or_insert_with(|| {
                        let index = nodes.len();
                        positions.push(points[i]);
                        nodes.push(Node {
                            height: self.height(points[i]),
                            runoff: 0.0,
                            outlet: coast.contains(&corners[i]),
                        });
                        index
                    });
                    nodes[index].runoff += runoff;
                    index
                });
                if face[0] == face[1] || face[1] == face[2] || face[2] == face[0] {
                    continue;
                }
                if lakes {
                    faces.push(face);
                }
                for k in 0..3 {
                    let [a, b] = [face[k], face[(k + 1) % 3]];
                    let count = connections.entry((a.min(b), a.max(b))).or_default();
                    *count = count.saturating_add(1);
                }
            }
        }
        let mut edges: Vec<_> = connections
            .into_iter()
            .map(|((a, b), count)| {
                let edge = delta(positions[a], positions[b]);
                Edge {
                    a,
                    b,
                    length: planet_dot(edge, edge).sqrt() / metre,
                    boundary: count == 1,
                }
            })
            .collect();
        edges.sort_unstable_by_key(|edge| (edge.a, edge.b));
        let drainage = modern_hydrology::solve(&nodes, &edges);
        let near_settlement = |point| {
            settlements.iter().any(|&site| {
                let d = delta(point, site);
                planet_dot(d, d) < (750.0 * metre).powi(2)
            })
        };
        let mut lake_faces = 0;
        for face in faces {
            if lake_faces >= 256 {
                break;
            }
            let filled = face
                .into_iter()
                .filter(|&i| {
                    drainage.level[i] - nodes[i].height >= 0.7 && drainage.flow[i] >= 40_000.0
                })
                .map(|i| drainage.level[i])
                .reduce(f32::min);
            let Some(level) = filled else {
                continue;
            };
            let points = face.map(|i| positions[i]);
            let centre =
                std::array::from_fn(|k| (points[0][k] + points[1][k] + points[2][k]) / 3.0);
            if centre[2] <= NEAR || near_settlement(centre) {
                continue;
            }
            let depth = face.map(|i| level - nodes[i].height);
            lake_faces += self.lake_face(points, depth, level, triangles);
        }

        let mut order: Vec<_> = (0..nodes.len()).collect();
        order.sort_unstable_by(|&a, &b| {
            drainage.flow[b]
                .total_cmp(&drainage.flow[a])
                .then(a.cmp(&b))
        });
        let mut count = 0;
        for i in order {
            let flow = drainage.flow[i];
            if flow < 130_000.0 || count >= 128 {
                break;
            }
            let Some(downstream) = drainage.downstream[i] else {
                continue;
            };
            if nodes[i].height <= nodes[downstream].height
                || drainage.level[i] - nodes[i].height > 0.7
            {
                continue;
            }
            let a = positions[i];
            let b = positions[downstream];
            let centre = std::array::from_fn(|k| (a[k] + b[k]) * 0.5);
            if centre[2] <= NEAR
                || planet_dot(centre, centre) > reach_squared
                || near_settlement(centre)
            {
                continue;
            }
            let segment = delta(b, a);
            let length = planet_dot(segment, segment).sqrt() / self.units_per_metre;
            self.river_ribbon(
                crate::modern_terrain::ViewRiver {
                    mapped: false,
                    points: [a, b],
                    width: (flow.sqrt() * 0.008).clamp(2.0, 21.0),
                    along: [0.0, length],
                    speed: 1.4,
                },
                triangles,
            );
            count += 1;
        }
    }

    fn river_ribbon(
        &self,
        river: crate::modern_terrain::ViewRiver,
        triangles: &mut Vec<ffe_render::Triangle>,
    ) {
        let [a, b] = river.points;
        let metre = self.units_per_metre;
        let delta = |a: [f32; 3], b: [f32; 3]| std::array::from_fn(|i| a[i] - b[i]);
        let centre = std::array::from_fn(|k| (a[k] + b[k]) * 0.5);
        let radial = self.radial(centre);
        let up = radial.map(|v| v / planet_dot(radial, radial).sqrt().max(1.0));
        let across = cross3(up, delta(b, a));
        let span = planet_dot(across, across).sqrt();
        if span <= f32::EPSILON {
            return;
        }
        let across = across.map(|v| v * (metre * river.width / span));
        let edge = |p: [f32; 3], side: f32| {
            std::array::from_fn(|k| p[k] + across[k] * side + up[k] * metre * 0.65)
        };
        let corners = [edge(a, -1.0), edge(b, -1.0), edge(b, 1.0), edge(a, 1.0)];
        let [start, end] = river.along;
        let uv = [[start, -1.0], [end, -1.0], [end, 1.0], [start, 1.0]];
        for face in [[0, 1, 2], [0, 2, 3]] {
            let positions = face.map(|k| corners[k]);
            triangles.push(ffe_render::Triangle {
                positions,
                colours: [[0.039, 0.118, 0.130, 0.94]; 3],
                texture: Some(ffe_render::FaceTexture::river(
                    face.map(|k| uv[k]),
                    river.speed,
                )),
                fire: None,
                normals: Some([up; 3]),
            });
        }
    }

    fn lake_face(
        &self,
        points: [[f32; 3]; 3],
        depth: [f32; 3],
        level: f32,
        triangles: &mut Vec<ffe_render::Triangle>,
    ) -> usize {
        let mut polygon = Vec::with_capacity(4);
        for a in 0..3 {
            let b = (a + 1) % 3;
            if depth[a] > 0.0 {
                polygon.push((points[a], depth[a]));
            }
            if (depth[a] > 0.0) != (depth[b] > 0.0) {
                let t = depth[a] / (depth[a] - depth[b]);
                polygon.push((
                    std::array::from_fn(|k| points[a][k] + (points[b][k] - points[a][k]) * t),
                    0.0,
                ));
            }
        }
        if polygon.len() < 3 {
            return 0;
        }
        let surface = self.shell.radius as f32 + (level + 0.12) * self.units_per_metre;
        let project = |(point, depth)| {
            let radial = self.radial(point);
            let up = radial.map(|v| v / planet_dot(radial, radial).sqrt().max(1.0));
            let at = std::array::from_fn(|k| self.shell.centre[k] as f32 + up[k] * surface);
            (at, up, self.ground.coordinates(at), depth)
        };
        for pair in polygon[1..].windows(2) {
            let corners = [polygon[0], pair[0], pair[1]].map(project);
            let mut material = ffe_render::FaceTexture::lake(
                corners.map(|(_, _, [x, y, _], _)| [x, y]),
                corners.map(|(_, _, _, depth)| depth),
            );
            material.terrain_z = corners.map(|(_, _, [_, _, z], _)| z);
            triangles.push(ffe_render::Triangle {
                positions: corners.map(|(point, _, _, _)| point),
                colours: [[0.035, 0.13, 0.15, 1.0]; 3],
                texture: Some(material),
                fire: None,
                normals: Some(corners.map(|(_, up, _, _)| up)),
            });
        }
        polygon.len() - 2
    }

    /// A sea-level backing under the drawn terrain, out to the horizon (Modern only). The
    /// original draws a limited patch of ground; without this the cracks between its triangles,
    /// and everything past its reach, show the black behind the picture. The cap lies a few
    /// metres under the sea, so every real face covers it, and fades from a dark ground colour
    /// near the eye to the horizon's haze colour at the limb.
    fn backing(
        &self,
        lowest: f32,
        near: [f32; 3],
        far: [f32; 3],
        solids: &[Solid],
        has_sea: bool,
        triangles: &mut Vec<ffe_render::Triangle>,
    ) {
        const RINGS: usize = 22;
        const SEGMENTS: usize = 48;
        let centre = self.shell.centre.map(|v| v as f32);
        let distance = planet_dot(centre, centre).sqrt();
        let radius = lowest;
        if distance <= radius * 1.000_001 || radius <= 0.0 {
            return;
        }
        // From the planet's middle towards the eye, and two axes across it.
        let up = centre.map(|v| -v / distance);
        let seed = if up[1].abs() < 0.9 {
            [0.0, 1.0, 0.0]
        } else {
            [1.0, 0.0, 0.0]
        };
        let side = cross3(up, seed);
        let side = side.map(|v| v / planet_dot(side, side).sqrt().max(1.0e-9));
        let front = cross3(up, side);
        // Extend the farthest visible land or sea in each direction into the horizon cap.
        let mut sectors = [(0.0, 0.0); SEGMENTS];
        if has_sea {
            for solid in solids.iter().step_by((solids.len() / 600).max(1)) {
                let sea = sea_face(solid);
                if !sea && !land_face(solid) {
                    continue;
                }
                let Some(point) = solid.views.first() else {
                    continue;
                };
                let point = point.map(|v| v as f32);
                let across = [planet_dot(point, side), planet_dot(point, front)];
                let reach = across[0].hypot(across[1]);
                if reach <= 0.0 {
                    continue;
                }
                let bin = (across[1].atan2(across[0]).rem_euclid(std::f32::consts::TAU)
                    * SEGMENTS as f32
                    / std::f32::consts::TAU)
                    .round() as usize
                    % SEGMENTS;
                if reach > sectors[bin].0 {
                    sectors[bin] = (reach, f32::from(sea));
                }
            }
        }
        let sea_at = std::array::from_fn::<_, SEGMENTS, _>(|segment| {
            let mut sea = 0.0;
            let mut weight = 0.0;
            for offset in -3_i32..=3 {
                let at = (segment as i32 + offset).rem_euclid(SEGMENTS as i32) as usize;
                let (reach, water) = sectors[at];
                if reach > 0.0 {
                    let w = (4 - offset.abs()) as f32;
                    sea += water * w;
                    weight += w;
                }
            }
            sea / weight.max(1.0)
        });
        let horizon = (radius / distance).clamp(-1.0, 1.0).acos();
        let point = |ring: usize, segment: usize| {
            let t = ring as f32 / RINGS as f32;
            let angle = horizon * t.powf(1.8);
            let turn = segment as f32 / SEGMENTS as f32 * std::f32::consts::TAU;
            let (sin, cos) = angle.sin_cos();
            let across: [f32; 3] =
                std::array::from_fn(|k| side[k] * turn.cos() + front[k] * turn.sin());
            let position: [f32; 3] =
                std::array::from_fn(|k| centre[k] + radius * (up[k] * cos + across[k] * sin));
            let fade = ((t - 0.12) / 0.7).clamp(0.0, 1.0);
            let fade = fade * fade * (3.0 - 2.0 * fade);
            let colour: [f32; 4] = [
                near[0] + (far[0] - near[0]) * fade,
                near[1] + (far[1] - near[1]) * fade,
                near[2] + (far[2] - near[2]) * fade,
                1.0,
            ];
            (position, colour, sea_at[segment])
        };
        for ring in 0..RINGS {
            for segment in 0..SEGMENTS {
                let next = (segment + 1) % SEGMENTS;
                let [a, b, c, d] = [
                    point(ring, segment),
                    point(ring, next),
                    point(ring + 1, next),
                    point(ring + 1, segment),
                ];
                for face in [[a, b, c], [a, c, d]] {
                    triangles.push(ffe_render::Triangle {
                        positions: face.map(|(p, _, _)| p),
                        colours: face.map(|(_, c, _)| c),
                        texture: Some(ffe_render::FaceTexture {
                            field: face.map(|(_, _, sea)| sea),
                            ..ffe_render::FaceTexture::backing()
                        }),
                        fire: None,
                        normals: None,
                    });
                }
            }
        }
    }
}

/// Attach seeded scenery to the stitched terrain that the GPU draws.
/// Scatter vegetation over the terrain tiles near the eye. The tiles are shared out over
/// the worker pool, since this is a frame's longest single job, and their finds are merged
/// in tile order, so the result is what one thread would give.
fn tile_features(
    ground: &FloraGround<'_>,
    surface: Option<&SurfacePatch>,
    settlements: &[[f32; 3]],
    meshes: &[ffe_render::MeshInstance],
    flora: &mut FloraScatter,
) {
    let reach = ground.flora_reach() * ground.units_per_metre;
    let near: Vec<_> = meshes
        .iter()
        .filter(|mesh| {
            if mesh.shadow_only || mesh.indices.is_none() {
                return false;
            }
            let [low, high] = mesh.mesh.bounds;
            let centre = mesh.point(std::array::from_fn(|k| (low[k] + high[k]) * 0.5));
            let extent: [f32; 3] = std::array::from_fn(|axis| {
                (0..3)
                    .map(|k| mesh.rows[k][axis].abs() * (high[k] - low[k]) * 0.5)
                    .sum()
            });
            !(0..3).any(|k| centre[k].abs() > reach + extent[k])
        })
        .collect();
    let scatter = |mesh: &ffe_render::MeshInstance, found: &mut FloraScatter| {
        let Some(indices) = mesh.indices else {
            return;
        };
        for face in indices.chunks_exact(3) {
            let vertices =
                [face[0], face[1], face[2]].map(|index| &mesh.mesh.vertices[usize::from(index)]);
            let field = vertices.map(|vertex| vertex.colour[3]);
            if field.iter().all(|&height| height <= 0.0) {
                continue;
            }
            let points = vertices.map(|vertex| mesh.point(mesh.vertex_position(vertex)));
            // With nothing growing, the colour is the stones': the ground's own.
            let colour = if ground.plants {
                [0.10, 0.22, 0.09]
            } else {
                std::array::from_fn(|k| vertices.iter().map(|v| v.colour[k]).sum::<f32>() / 3.0)
            };
            let greenness = vertices
                .iter()
                .map(|vertex| {
                    let [r, g, b, _] = vertex.colour;
                    (g - r.max(b)).max(0.0)
                })
                .sum::<f32>()
                / 3.0;
            let grass_wetness = (0.17 + 3.6 * greenness).min(0.82);
            ground.collect_flora(
                points,
                vertices.map(|vertex| vertex.relief.map(|v| v * mesh.relief_weight)),
                grass_wetness,
                field,
                settlements,
                colour,
                found,
                surface,
            );
        }
    };
    // The tiles are shared out over a pool of threads that already exist, and
    // their finds are merged in tile order. Starting threads here each frame left
    // the frame waiting on one that had not yet been scheduled.
    use rayon::prelude::*;
    let found: Vec<FloraScatter> = near
        .par_iter()
        .map(|mesh| {
            let mut found = FloraScatter::default();
            scatter(mesh, &mut found);
            found
        })
        .collect();
    for tile in found {
        for (cell, plant) in tile.cells {
            flora.cells.entry(cell).or_insert(plant);
        }
    }
}

impl FloraGround<'_> {
    fn flora_reach(&self) -> f32 {
        if self.plants {
            self.tree_reach
        } else if self.airless {
            AIRLESS_ROCK_REACH
        } else {
            560.0
        }
    }

    fn radial(&self, point: [f32; 3]) -> [f32; 3] {
        std::array::from_fn(|k| (f64::from(point[k]) - self.centre[k]) as f32)
    }

    /// The unit direction of `point` in the body's own frame.
    fn local_direction(&self, point: [f32; 3]) -> [f32; 3] {
        let radial = self.radial(point);
        let length = planet_dot(radial, radial).sqrt().max(1.0);
        self.rows.map(|axis| planet_dot(axis, radial) / length)
    }

    fn metres(&self, point: [f32; 3]) -> [f64; 2] {
        surface_metres(
            point,
            self.centre,
            self.rows,
            self.basis,
            self.axes,
            self.units_per_metre,
        )
    }

    /// Whether a plant or stone would touch a port's or a town's ground.
    fn reserved_ground(&self, point: [f32; 3]) -> bool {
        const CLEAR: f64 = 4.0;
        self.ports.iter().any(|port| {
            let offset = std::array::from_fn(|k| point[k] - port.origin[k]);
            let at = port
                .axes
                .map(|axis| f64::from(planet_dot(offset, axis) / self.units_per_metre));
            port.holds(at, CLEAR)
        }) || self.built_on(point)
    }

    fn built_on(&self, point: [f32; 3]) -> bool {
        self.built.iter().any(|footprint| {
            let offset = std::array::from_fn(|k| point[k] - footprint.origin[k]);
            let [x, z] = [footprint.east, footprint.north]
                .map(|axis| f64::from(planet_dot(offset, axis) / self.units_per_metre));
            footprint.taken.holds(x, z)
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn collect_flora(
        &self,
        points: [[f32; 3]; 3],
        // The ground's displacement at each point, in this ground's units:
        // positive where the drawn surface stands proud of the world's own.
        relief: [[f32; 3]; 3],
        wet: f32,
        landness: [f32; 3],
        settlements: &[[f32; 3]],
        colour: [f32; 3],
        scatter: &mut FloraScatter,
        climate: Option<&SurfacePatch>,
    ) {
        use crate::modern_flora::{
            rockiness, terrain_noise, tree_density, woodland, woodland_cell,
        };
        let metre = self.units_per_metre;
        let edge = self.flora_reach() * metre;
        if (0..3).any(|axis| {
            points.iter().all(|p| p[axis] > edge) || points.iter().all(|p| p[axis] < -edge)
        }) {
            return;
        }
        let delta = |a: [f32; 3], b: [f32; 3]| std::array::from_fn(|k| a[k] - b[k]);
        let [a, b, c] = points;
        let [u, v] = [delta(b, a), delta(c, a)];
        let normal = cross3(u, v);
        let radial = self.radial(a);
        let up = radial.map(|v| v / planet_dot(radial, radial).sqrt().max(1.0));
        let facing = planet_dot(normal, up);
        let normal_length = planet_dot(normal, normal).sqrt().max(1.0e-6);
        let slope = facing.abs() / normal_length;
        let ground_normal = normal.map(|v| v * facing.signum() / normal_length);
        if slope < 0.45 {
            return;
        }
        let uv = points.map(|p| self.metres(p));
        let [[ax, ay], [bx, by], [cx, cy]] = uv;
        let det = (bx - ax) * (cy - ay) - (by - ay) * (cx - ax);
        if det.abs() < 1.0 {
            return;
        }
        let eye = self.metres([0.0; 3]);
        // These nested grids select subsets of the same 14 m tree lattice.
        // A tree keeps its original cell, seed, position and model at every distance.
        let stone = if self.rocky { 11.0 } else { 33.0 };
        let mut layers = vec![
            (FloraKind::Tree, 14.0, 1, 1480.0, 0x2c1b_3c6d),
            (FloraKind::Tree, 14.0, 2, 3000.0, 0x2c1b_3c6d),
            (FloraKind::Tree, 14.0, 4, self.tree_reach, 0x2c1b_3c6d),
            (FloraKind::Bush, 8.0, 1, 245.0, 0x8637_4da1),
            (FloraKind::Grass, 1.15, 1, 30.0, 0x4d21_9287),
            (FloraKind::Grass, 1.15, 2, 100.0, 0x4d21_9287),
            (FloraKind::Grass, 1.15, 4, 250.0, 0x4d21_9287),
            (
                FloraKind::Rock,
                stone,
                1,
                if self.rocky { 560.0 } else { 340.0 },
                0xa16d_845b,
            ),
            (FloraKind::Cactus, 13.0, 1, 410.0, 0x46d2_d70b),
        ];
        if self.airless {
            // Airless ground spreads its stones thinner with distance: each
            // tier takes a quarter of the lattice the one before left, so the
            // near field keeps exactly its stones and the far field stays cheap.
            layers.push((FloraKind::Rock, stone, 2, 1_100.0, 0xa16d_845b));
            layers.push((FloraKind::Rock, stone, 4, AIRLESS_ROCK_REACH, 0xa16d_845b));
        }
        for (kind, spacing, stride, reach, salt) in layers {
            let suitable = match kind {
                FloraKind::Tree => self.plants && (climate.is_some() || slope >= 0.74),
                FloraKind::Bush => self.plants && slope >= 0.74,
                FloraKind::Grass => !self.airless && slope >= 0.78,
                FloraKind::Cactus => self.plants && self.warm && slope >= 0.69,
                FloraKind::Rock => true,
            };
            if !suitable
                || (0..3).any(|axis| {
                    points.iter().all(|p| p[axis] > reach * metre)
                        || points.iter().all(|p| p[axis] < -reach * metre)
                })
            {
                continue;
            }
            let cells = |k: usize| {
                let low = uv
                    .iter()
                    .map(|p| p[k])
                    .fold(f64::INFINITY, f64::min)
                    .max(eye[k] - f64::from(reach));
                let high = uv
                    .iter()
                    .map(|p| p[k])
                    .fold(f64::NEG_INFINITY, f64::max)
                    .min(eye[k] + f64::from(reach));
                let step = spacing * f64::from(stride);
                (low / step).floor() as i32..=(high / step).floor() as i32
            };
            for column in cells(0) {
                for row in cells(1) {
                    if (kind == FloraKind::Tree || (kind == FloraKind::Rock && self.airless))
                        && stride < 4
                        && column % 2 == 0
                        && row % 2 == 0
                    {
                        continue;
                    }
                    if kind == FloraKind::Grass && stride == 1 && column % 2 == 0 && row % 2 == 0 {
                        continue;
                    }
                    let (x, y) = (column * stride, row * stride);
                    let seed = self.seed ^ (self.axes[0] as u32).wrapping_mul(0x27d4_eb2f);
                    let key = crate::modern_world::pcg(
                        seed ^ salt
                            ^ (x as u32).wrapping_mul(0x9e37_79b9)
                            ^ (y as u32).wrapping_mul(0x85eb_ca6b),
                    );
                    let random = |feature: u32| {
                        (crate::modern_world::pcg(key ^ feature.wrapping_mul(0xc2b2_ae35)) >> 8)
                            as f32
                            / 16_777_216.0
                    };
                    let px = (f64::from(x) + f64::from(0.12 + 0.76 * random(1))) * spacing - ax;
                    let py = (f64::from(y) + f64::from(0.12 + 0.76 * random(2))) * spacing - ay;
                    let s = ((px * (cy - ay) - py * (cx - ax)) / det) as f32;
                    let t = ((py * (bx - ax) - px * (by - ay)) / det) as f32;
                    let land = landness[0]
                        + s * (landness[1] - landness[0])
                        + t * (landness[2] - landness[0]);
                    if s < 0.0 || t < 0.0 || s + t >= 1.0 || land < 0.27 {
                        continue;
                    }
                    let base = std::array::from_fn(|k| a[k] + s * u[k] + t * v[k]);
                    let distance = planet_dot(base, base) / (metre * metre);
                    let (margin, width, height) = if kind == FloraKind::Grass {
                        (0.8 * metre, 0.64, 0.33)
                    } else {
                        (26.0 * metre, 0.70, 0.48)
                    };
                    // Streamed terrain projects much nearer than the original model
                    // cutoff on which the older, taller scatter was based.
                    let near = if kind == FloraKind::Grass {
                        0.5 * metre
                    } else {
                        NEAR
                    };
                    if base[2] < near
                        || distance > reach * reach
                        || base[0].abs() > base[2] * width + margin
                        || base[1].abs() > base[2] * height + margin
                        || if kind == FloraKind::Rock && !self.plants && !self.ports.is_empty() {
                            self.reserved_ground(base)
                        } else {
                            settlements.iter().any(|&site| {
                                let offset = delta(base, site);
                                planet_dot(offset, offset) < (650.0 * metre).powi(2)
                            }) || self.reserved_ground(base)
                        }
                    {
                        continue;
                    }
                    let wet = climate.map_or(wet, |patch| {
                        let direction = patch.local_direction(base);
                        let climate_wet = land_cover(direction, patch.climate.seed).1;
                        let moisture = if kind == FloraKind::Grass {
                            climate_wet.max(wet)
                        } else {
                            climate_wet
                        };
                        moisture * (1.0 - patch.land_snow(base, direction[1]))
                    });
                    // Grass follows the biome: green on living worlds, straw on
                    // deserts, moss on ice, and none where the world has none.
                    let grass = (kind == FloraKind::Grass).then(|| {
                        crate::modern_zones::grass(
                            self.kind,
                            self.local_direction(base),
                            wet,
                            self.warm,
                            self.seed,
                        )
                    });
                    if (matches!(kind, FloraKind::Tree | FloraKind::Bush) && wet < 0.23)
                        || (kind == FloraKind::Cactus && wet > 0.56)
                        || grass.is_some_and(|cover| cover.density <= 0.0)
                    {
                        continue;
                    }
                    let cover = if matches!(kind, FloraKind::Tree | FloraKind::Bush) {
                        if climate.is_some() {
                            // The candidate owns this cell. Its canopy density
                            // must not change when a finer triangle moves its feet.
                            woodland_cell([px + ax, py + ay], self.seed, wet)
                        } else {
                            woodland(self.ground.coordinates(base), wet)
                        }
                    } else {
                        0.0
                    };
                    let radial = self.radial(base);
                    let latitude = (planet_dot(radial, self.rows[1])
                        / planet_dot(radial, radial).sqrt().max(1.0))
                    .abs();
                    if kind == FloraKind::Cactus && latitude > 0.68 {
                        continue;
                    }
                    let chance = match kind {
                        FloraKind::Tree => tree_density(cover, wet),
                        FloraKind::Bush => {
                            let patch = terrain_noise(self.ground.coordinates(base), 40);
                            crate::modern_flora::bush_chance(cover, wet)
                                * (1.0 + 1.3 * patch).clamp(0.42, 1.55)
                        }
                        FloraKind::Grass => {
                            let patch = terrain_noise(self.ground.coordinates(base), 16);
                            (0.65 + 0.95 * patch).clamp(0.18, 0.96)
                                * grass.map_or(0.0, |cover| cover.density)
                        }
                        FloraKind::Rock => crate::modern_flora::rock_chance(
                            rockiness(self.ground.coordinates(base)),
                            wet,
                            slope,
                            self.rocky,
                        ),
                        FloraKind::Cactus => {
                            let dry = ((0.56 - wet) / 0.25).clamp(0.0, 1.0);
                            (0.14 + 0.48 * rockiness(self.ground.coordinates(base))) * dry
                        }
                    };
                    if random(4) > chance {
                        continue;
                    }
                    let conifer = kind == FloraKind::Tree
                        && random(5) < (0.20 + (latitude - 0.32) * 1.85).clamp(0.12, 0.94);
                    let height = match kind {
                        FloraKind::Tree => {
                            (5.0 + 19.5 * random(6).powf(0.77)) * (0.76 + 0.24 * cover)
                        }
                        FloraKind::Bush => 0.62 + 2.65 * random(6).powi(2),
                        FloraKind::Grass => {
                            grass.map_or(0.0, |cover| cover.height)
                                * (0.35 + 0.9 * random(6).powi(2))
                        }
                        FloraKind::Rock if !self.rocky && wet >= 0.35 => {
                            0.80 + 2.40 * random(6).powi(2)
                        }
                        FloraKind::Rock => {
                            let size = 0.20 + 2.8 * random(6).powi(3) + 2.1 * random(9).powi(13);
                            size * if self.rocky { 1.55 } else { 1.0 }
                        }
                        FloraKind::Cactus => 0.38 + 5.25 * random(6).powi(2),
                    };
                    if kind == FloraKind::Rock && self.airless {
                        // The impacts leave the ground dipping under them: a stone
                        // on that floor would float, and one at its edge would hang
                        // over the hole. Keep stones out of both.
                        let dip: [f32; 3] = relief.map(|v| planet_dot(v, up));
                        let under = dip[0] + s * (dip[1] - dip[0]) + t * (dip[2] - dip[0]);
                        let radius = height * metre;
                        let over = dip.iter().enumerate().any(|(k, &d)| {
                            d < -0.2 && {
                                let offset = delta(points[k], base);
                                planet_dot(offset, offset).sqrt() < radius + 0.5 * metre
                            }
                        });
                        if under < -0.15 || over {
                            continue;
                        }
                    }
                    let richness = 0.77 + 0.51 * random(7);
                    let tint = match kind {
                        // Airless stones are broken from the ground they lie on.
                        FloraKind::Rock if !self.plants => colour.map(|v| v * 0.8 * richness),
                        FloraKind::Rock => {
                            let moss = wet * random(8) * 0.19;
                            [
                                0.30 * richness - moss * 0.23,
                                0.255 * richness + moss * 0.25,
                                0.215 * richness,
                            ]
                        }
                        FloraKind::Grass => {
                            let shade = 0.9 + 0.2 * random(8);
                            grass
                                .map_or([0.0; 3], |cover| cover.colour.map(|c| c * shade))
                                .map(|v| v * richness)
                        }
                        FloraKind::Cactus => [0.18, 0.30, 0.14].map(|v| v * richness),
                        FloraKind::Tree if conifer => {
                            [colour[0] * 0.70, colour[1] * 0.94, colour[2] * 1.18]
                                .map(|v| v * richness)
                        }
                        _ => [colour[0] * (0.81 + 0.47 * random(8)), colour[1], colour[2]]
                            .map(|v| v * richness),
                    };
                    let metres = distance.sqrt();
                    let fade_width = if matches!(kind, FloraKind::Tree | FloraKind::Grass) {
                        0.30
                    } else {
                        0.12
                    };
                    let fade = ((reach - metres) / (fade_width * reach)).clamp(0.0, 1.0);
                    let fade = fade * fade * (3.0 - 2.0 * fade);
                    let (height, opacity) = if kind == FloraKind::Tree {
                        (height, fade)
                    } else {
                        (height * fade, 1.0)
                    };
                    if height > 0.08 && opacity > 0.01 {
                        scatter.cells.entry((kind, x, y)).or_insert(Plant {
                            base,
                            ground_normal,
                            distance,
                            key,
                            height,
                            opacity,
                            conifer,
                            colour: tint,
                        });
                    }
                }
            }
        }
    }

    #[allow(clippy::type_complexity)]
    fn draw_flora(
        &self,
        scatter: FloraScatter,
        triangles: &mut Vec<ffe_render::Triangle>,
        budget: [usize; 7],
        mut scenery: Option<(
            &crate::modern_flora::Scenery,
            [Option<u32>; 2],
            &mut Vec<ffe_render::MeshInstance>,
        )>,
    ) -> Vec<ffe_render::Triangle> {
        use crate::modern_flora;
        // See-through, so drawn after the ground: drawn first, they cut holes in it.
        let mut shadows = Vec::new();
        let mut bands: [Vec<(FloraKind, Plant)>; 7] = Default::default();
        for ((kind, _, _), plant) in scatter.cells {
            let band = match kind {
                FloraKind::Tree if plant.distance < 165.0f32.powi(2) => 0,
                FloraKind::Tree if plant.distance < 420.0f32.powi(2) => 1,
                FloraKind::Tree => 2,
                FloraKind::Bush => 3,
                FloraKind::Rock => 4,
                FloraKind::Cactus => 5,
                FloraKind::Grass => 6,
            };
            bands[band].push((kind, plant));
        }
        for (band, (mut plants, limit)) in bands.into_iter().zip(budget).enumerate() {
            plants.sort_unstable_by(|a, b| {
                a.1.distance
                    .total_cmp(&b.1.distance)
                    .then(a.1.key.cmp(&b.1.key))
                    .then(a.1.base[0].total_cmp(&b.1.base[0]))
                    .then(a.1.base[1].total_cmp(&b.1.base[1]))
                    .then(a.1.base[2].total_cmp(&b.1.base[2]))
            });
            // Every visible tree uses its seeded model when the pack is
            // available. The crown budgets apply only to procedural fallbacks.
            let count = if band < 3 { plants.len() } else { limit };
            for (rank, (kind, plant)) in plants.into_iter().take(count).enumerate() {
                let detailed_tree = band < 2 && rank < limit;
                let Plant {
                    base,
                    ground_normal,
                    key,
                    height,
                    opacity,
                    conifer,
                    colour,
                    distance,
                } = plant;
                let radial = self.radial(base);
                let up = radial.map(|v| v / planet_dot(radial, radial).sqrt().max(1.0));
                let east = self.rows[self.axes[0]];
                let east: [f32; 3] =
                    std::array::from_fn(|k| east[k] - up[k] * planet_dot(east, up));
                let east = east.map(|v| v / planet_dot(east, east).sqrt().max(1.0e-5));
                let north = cross3(up, east);
                let place = |[x, y, z]: [f32; 3]| {
                    std::array::from_fn(|k| {
                        base[k] + self.units_per_metre * (east[k] * x + north[k] * y + up[k] * z)
                    })
                };
                if kind != FloraKind::Grass && distance < 175.0f32.powi(2) {
                    const RIM: [[f32; 2]; 6] = [
                        [1.0, 0.0],
                        [0.5, 0.866],
                        [-0.5, 0.866],
                        [-1.0, 0.0],
                        [-0.5, -0.866],
                        [0.5, -0.866],
                    ];
                    let radius = height
                        * match kind {
                            FloraKind::Tree => 0.30,
                            FloraKind::Cactus => 0.23,
                            _ => 0.78,
                        };
                    let at_ground = |x: f32, y: f32| {
                        let z = 0.08
                            - (x * planet_dot(ground_normal, east)
                                + y * planet_dot(ground_normal, north))
                                / planet_dot(ground_normal, up).max(0.40);
                        place([x, y, z])
                    };
                    let shade = 0.37 * (1.0 - distance / 175.0f32.powi(2));
                    let rim = RIM.map(|[x, y]| at_ground(x * radius, y * radius));
                    for k in 0..rim.len() {
                        shadows.push(ffe_render::Triangle {
                            positions: [at_ground(0.0, 0.0), rim[k], rim[(k + 1) % rim.len()]],
                            colours: [
                                [0.025, 0.020, 0.016, shade],
                                [0.025, 0.020, 0.016, 0.0],
                                [0.025, 0.020, 0.016, 0.0],
                            ],
                            texture: None,
                            fire: None,
                            normals: None,
                        });
                    }
                }
                let authored = match kind {
                    FloraKind::Tree => Some(modern_flora::SceneryKind::Tree),
                    FloraKind::Bush if rank < 16 && distance < 90.0f32.powi(2) => {
                        Some(modern_flora::SceneryKind::Bush)
                    }
                    FloraKind::Rock
                        if (self.rocky || key & 1 == 0)
                            && rank < 24
                            && distance < 70.0f32.powi(2) =>
                    {
                        Some(modern_flora::SceneryKind::Rock)
                    }
                    _ => None,
                };
                if let Some((kind, (models, maps, meshes))) = authored.zip(scenery.as_mut()) {
                    let yaw = (key >> 8) as f32 * (std::f32::consts::TAU / 16_777_216.0);
                    let (sin, cos) = yaw.sin_cos();
                    let size = self.units_per_metre * height;
                    let rows = [
                        std::array::from_fn(|k| (east[k] * cos + north[k] * sin) * size),
                        up.map(|v| v * size),
                        std::array::from_fn(|k| (east[k] * sin - north[k] * cos) * size),
                    ];
                    let origin = if matches!(kind, modern_flora::SceneryKind::Rock) {
                        std::array::from_fn(|k| base[k] - up[k] * size * 0.18)
                    } else {
                        base
                    };
                    if let Some(mut instance) = models.instance(kind, key, rows, origin, *maps) {
                        instance.opacity = opacity;
                        meshes.push(instance);
                        continue;
                    }
                }
                let bark = [0.23, 0.16, 0.10];
                let faces = match kind {
                    FloraKind::Tree => modern_flora::distant_tree(
                        key,
                        height,
                        conifer,
                        colour,
                        bark,
                        detailed_tree,
                    ),
                    FloraKind::Bush => modern_flora::bush(key, height, colour),
                    FloraKind::Grass => modern_flora::GrassLod::at(distance.sqrt())
                        .map_or_else(Vec::new, |lod| {
                            modern_flora::grass_tuft(key, height, colour, lod)
                        }),
                    FloraKind::Cactus => modern_flora::cactus(key, height, colour),
                    FloraKind::Rock => modern_flora::rock(
                        key,
                        height,
                        colour,
                        u32::from(distance < 55.0f32.powi(2)),
                    ),
                };
                let light = modern_flora::Light::from_sun(
                    self.sun
                        .map(|s| [planet_dot(s, east), planet_dot(s, north), planet_dot(s, up)]),
                );
                triangles.extend(faces.into_iter().map(|face| {
                    let is_leaf =
                        kind == FloraKind::Bush || (kind == FloraKind::Tree && face.albedo != bark);
                    let texture = if kind == FloraKind::Grass {
                        // The blade's height above its root, and its place in the gust pattern.
                        Some(ffe_render::FaceTexture::grass(
                            face.points.map(|p| p[2].max(0.0) * self.units_per_metre),
                            (key & 1023) as f32 / 1024.0,
                        ))
                    } else if kind == FloraKind::Rock {
                        let normal = face.normals[0].map(f32::abs);
                        let [u, v] = if normal[0] > normal[1].max(normal[2]) {
                            [1, 2]
                        } else if normal[1] > normal[2] {
                            [0, 2]
                        } else {
                            [0, 1]
                        };
                        Some(ffe_render::FaceTexture::cliff(
                            face.points.map(|p| [p[u] * 2.8, p[v] * 2.8]),
                        ))
                    } else if is_leaf && band != 2 {
                        let phase = (key & 1023) as f32 * 0.3125;
                        Some(ffe_render::FaceTexture::foliage(
                            face.points.map(|[x, y, z]| [x + phase, y - phase, z]),
                        ))
                    } else {
                        None
                    };
                    ffe_render::Triangle {
                        positions: face.points.map(place),
                        colours: face.colours(&light).map(|mut colour| {
                            colour[3] *= opacity;
                            colour
                        }),
                        texture,
                        fire: None,
                        normals: None,
                    }
                }));
            }
        }
        shadows
    }
}

fn cross3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn snow_cover(latitude: f32, climate: &ffe_render::Clouds) -> f32 {
    let blend = ((latitude.abs() - climate.snowline) / 0.09).clamp(0.0, 1.0);
    blend * blend * (3.0 - 2.0 * blend)
}

// The original terrain's palette identifies broad bands of sea, ice and land.
// At orbital distances use less saturated materials over that same geometry.
fn orbital_material(
    shell: &Shell,
    clouds: &ffe_render::Clouds,
    palette: [[f32; 3]; 3],
    sea: bool,
    beach: [bool; 3],
    corners: [[f32; 3]; 3],
) -> (ffe_render::FaceTexture, [[f32; 4]; 3]) {
    let dot = |a: [f32; 3], b: [f32; 3]| a.into_iter().zip(b).map(|(a, b)| a * b).sum::<f32>();
    let light = shell.light.map(|v| -(v as f32));
    let len = dot(light, light).sqrt().max(1.0);
    let light = light.map(|v| v / len);
    let points = corners
        .map(|p| std::array::from_fn(|k| (p[k] - shell.centre[k] as f32) / shell.radius as f32));
    let uv = points.map(|p| {
        [
            dot(p, clouds.rows[0]) + dot(p, clouds.rows[1]) * 0.37,
            dot(p, clouds.rows[2]) + dot(p, clouds.rows[1]) * 0.53,
        ]
    });
    let colours = std::array::from_fn(|index| {
        let p = points[index];
        let radius = dot(p, p).sqrt().max(1.0e-6);
        let day = (dot(p, light) / radius).max(0.0);
        let strength = 0.08 + 0.92 * day.sqrt();
        let local = clouds.rows.map(|axis| dot(p, axis));
        let colour = if shell.model == 127 {
            let ice = if sea {
                [0.31, 0.50, 0.60]
            } else {
                [0.56, 0.60, 0.62]
            };
            std::array::from_fn(|k| ice[k] * 0.72 + palette[index][k] * 0.28)
        } else if beach[index] && !sea && local[1].abs() < 0.78 {
            [0.38, 0.31, 0.18]
        } else if sea {
            let frozen = snow_cover(local[1], clouds);
            let deep = [0.024, 0.103, 0.175];
            std::array::from_fn(|k| deep[k] * (1.0 - frozen) + [0.57, 0.68, 0.74][k] * frozen)
        } else {
            let biome = land_cover(local.map(|v| v / radius), clouds.seed).0;
            let [r, _, b] = palette[index];
            // Warm areas of the source terrain mark deserts. Interpolating
            // their shared vertex colours avoids painting one solid per face.
            let desert = ((r - b - 0.055) * 7.0).clamp(0.0, 1.0);
            let sand = [0.52, 0.38, 0.24];
            std::array::from_fn(|k| {
                let land = if clouds.vegetation {
                    biome[k] * 0.66 + palette[index][k] * 0.34
                } else {
                    palette[index][k]
                };
                let ground = land + (sand[k] - land) * desert;
                ground + ([0.72, 0.79, 0.85][k] - ground) * snow_cover(local[1], clouds)
            })
        };
        let relief = if sea {
            1.0
        } else {
            (1.0 + (radius - 1.0) * 11.0).clamp(0.82, 1.22)
        };
        let [r, g, b] = colour.map(|c| c * strength * relief);
        [r, g, b, 1.0]
    });
    (ffe_render::FaceTexture::orbital_ground(uv), colours)
}

/// The haze near the ground and the lamp light it throws back, for the air the eye
/// is in. `scale` turns the shell's units into millimetres, `lamps` is how much
/// settlement light is below, and `daylight` is the light at the eye.
fn ground_air(
    shell: &Shell,
    scale: f32,
    weather: Option<&ffe_render::Clouds>,
    daylight: f32,
    lamps: f32,
    space: f32,
) -> ffe_render::GroundAir {
    use crate::modern_weather::smooth;
    let air = atmosphere(shell, [1.0; 3], None, None, true);
    let (coverage, mist, rain, storm, snow) = weather.map_or((0.0, 0.0, 0.0, 0.0, 0.0), |w| {
        (w.coverage, w.mist, w.rain, w.storm, w.snow)
    });
    // Extinction per metre: a clear day fades the far skyline, fog closes it in.
    let haze = 1.0 / 17_000.0 + mist / 1_300.0 + (rain + storm) / 9_000.0 + snow / 5_000.0;
    let night = 1.0 - smooth(0.12, 0.5, daylight);
    let glow = lamps * night * (1.0 + mist) * (1.0 - space);
    // Blown dust, snow and fumes thicken the air near the ground.
    let haze = if air_tint(shell.model).is_some() {
        haze * 2.4
    } else {
        haze
    };
    ffe_render::GroundAir {
        outer_metres: shell.outer as f32 * scale / 1000.0,
        haze: haze * air.density.min(1.5) * (1.0 - space),
        height: 1_100.0 + (380.0 - 1_100.0) * mist.clamp(0.0, 1.0),
        sky_density: air.density * weather.map_or(1.0, crate::modern_weather::fog_density),
        overcast: smooth(0.55, 0.95, coverage) * 0.75 + storm * 0.2,
        glow: [0.075, 0.047, 0.026].map(|channel| channel * glow),
    }
}

/// Whether a batch is part of the Elite II intro's surface scene, which has a
/// starport's sky light and lit windows without being one.
fn intro_town(world: &World, index: usize) -> bool {
    world.local_atmosphere.is_some()
        && world
            .batch_models
            .get(index)
            .and_then(Option::as_ref)
            .is_some_and(|root| root.model >= crate::model_viewer::ELITE_II_BANK)
}

/// The model number a shell takes over a world drawn as dry red desert, whose
/// air is full of its dust. No planet model has it.
pub(crate) const DUSTY_AIR: u32 = 1_125;
/// The dust's colour in the air.
pub(crate) const DUST_RGB: [u8; 3] = [190, 116, 76];
/// The model number a shell takes over a polluted world: no planet model has
/// it, and the air and ground read it as their own kind.
pub(crate) const POLLUTED_AIR: u32 = 1_126;
/// Olive-brown air and cloud colours over the works.
pub(crate) const POLLUTED_RGB: [u8; 3] = [119, 123, 75];
const POLLUTED_CLOUD: [f32; 3] = [0.50, 0.52, 0.30];
/// The ice worlds' model, whose air carries snow.
const SNOW_AIR: u32 = 127;

/// The colour of the air on the worlds whose haze is not clear sky: snow, dust,
/// sulphur, methane and smog.
fn air_tint(model: u32) -> Option<[f32; 3]> {
    match model {
        SNOW_AIR => Some([0.84, 0.87, 0.92]),
        DUSTY_AIR | 130 | 132 | 133 => Some([0.75, 0.46, 0.30]),
        POLLUTED_AIR | 447 => Some([0.47, 0.48, 0.29]),
        123 => Some([0.80, 0.69, 0.34]),
        124 => Some([0.52, 0.68, 0.42]),
        _ => None,
    }
}

/// A planet's atmosphere for the GPU: the shell between the surface and F1877's ring radius,
/// in the haze colour, lit from the star (against the light vector).
fn atmosphere(
    shell: &Shell,
    glow: [f32; 3],
    skin: Option<&(f32, ffe_render::AtmosphereSkin)>,
    star: Option<&Star>,
    scattering: bool,
) -> ffe_render::Atmosphere {
    let light = shell.light.map(|c| c as f32);
    let length = light.iter().map(|c| c * c).sum::<f32>().sqrt().max(1.0);
    let blue_daylight = shell.model != SNOW_AIR
        && crate::modern_world::Kind::from_model(shell.model).blue_daylight();
    ffe_render::Atmosphere {
        centre: shell.centre.map(|c| c as f32),
        radius: shell.radius as f32,
        // FFED3D's atmosphere is a thin sphere (`atmosphereRatio`, 1.02 to 1.05 of the planet's
        // radius); the original's haze reaches much farther.
        outer: if scattering {
            shell.outer as f32
        } else {
            skin.map_or(shell.outer as f32, |(ratio, _)| shell.radius as f32 * ratio)
        },
        colour: if let Some(tinted) = air_tint(shell.model) {
            tinted
        } else if blue_daylight {
            [0.68, 0.73, 0.80]
        } else {
            shell.rgb.map(|c| f32::from(c) / 255.0)
        },
        sun: light.map(|c| -c / length),
        // The original's haze extent is the available proxy for column density.
        density: if scattering {
            (((shell.outer - shell.radius) as f32 / (shell.radius as f32).max(1.0)) / 0.018)
                .sqrt()
                .clamp(0.15, if blue_daylight { 1.2 } else { 3.0 })
        } else {
            1.0
        },
        absorption: match shell.model {
            123 => [0.025, 0.075, 0.16],
            124 => [0.16, 0.055, 0.025],
            DUSTY_AIR => [0.02, 0.07, 0.15],
            POLLUTED_AIR | 447 => [0.045, 0.038, 0.14],
            130 | 132 | 133 => [0.018, 0.043, 0.085],
            _ => [0.0; 3],
        },
        glow: star.map_or(glow, |star| {
            daylight_spectrum(star, if blue_daylight { 0.92 } else { 0.0 })
        }),
        scattering,
        blue_daylight,
        ground_backdrop: false,
        clouds: None,
        ground_air: None,
        skin: skin.map(|(_, skin)| skin.clone()),
    }
}

/// How much of the sky's own haze the ground takes on over distance, from inside the air.
const GROUND_HAZE: f32 = 0.07;

/// `planet.fx`'s `fogIntensity` (the engine leaves the shader's default).
const FOG_INTENSITY: f32 = 0.6;

/// How far an eye at distance `eye` from a planet of radius `radius` is from FFED3D AJ's surface
/// fog being at full strength: its `AtmosphereDepthToSurface`. The readme says the fog is at full
/// strength at `fogEffectRatio` planet radii (about the atmosphere's edge) and lessens as the eye
/// descends, ending at 1.005 radii (AJ's code is not in the source, so this follows the readme).
pub fn fog_depth(eye: f32, radius: f32, ratio: f32) -> f32 {
    if radius <= 0.0 || ratio <= 1.005 {
        return 0.0;
    }
    (((eye / radius) - 1.005) / (ratio - 1.005)).clamp(0.0, 1.0)
}

/// The colour `planet.fx` adds to a planet's land for its surface fog, before the land's own
/// light: `AtmosphereDepthToSurface * fogColor * fogIntensity * fogColor.a`. `None` for a planet
/// without fog (`fogEffectRatio` 0) or an eye inside it.
fn surface_fog(cache: &mut MapCache, shell: &Shell) -> Option<[f32; 3]> {
    let skin = cache
        .owner
        .as_mut()
        .and_then(|owner| owner.skin(shell.model))
        .or_else(|| {
            cache
                .ffed3d
                .as_mut()
                .and_then(|ffed3d| ffed3d.skin(shell.model))
        })?;
    let (rgba, ratio) = skin.fog?;
    let centre = shell.centre.map(|c| c as f32);
    let eye = (centre[0] * centre[0] + centre[1] * centre[1] + centre[2] * centre[2]).sqrt();
    let depth = fog_depth(eye, shell.radius as f32, ratio);
    let strength = depth * FOG_INTENSITY * f32::from(rgba[3]) / 255.0;
    (strength > 0.0).then(|| [0, 1, 2].map(|k| f32::from(rgba[k]) / 255.0 * strength))
}

/// Add `fog` to the untextured faces of a planet's batch, lightened by each face's own light
/// (`planet.fx` multiplies the land's colour and its fog by `max(0.1, N.L)` together).
/// `toward_star` is the unit vector from the planet to the star in view space.
fn fog_faces(batch: &mut ffe_render::Batch, fog: [f32; 3], toward_star: Option<[f32; 3]>) {
    for triangle in &mut batch.triangles {
        if triangle.texture.is_some() || triangle.fire.is_some() {
            continue;
        }
        let [a, b, c] = triangle.positions;
        let (u, v) = (
            [b[0] - a[0], b[1] - a[1], b[2] - a[2]],
            [c[0] - a[0], c[1] - a[1], c[2] - a[2]],
        );
        let mut n = [
            u[1] * v[2] - u[2] * v[1],
            u[2] * v[0] - u[0] * v[2],
            u[0] * v[1] - u[1] * v[0],
        ];
        let length = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        let light = match (toward_star, length > 0.0) {
            (Some(l), true) => {
                // The face's normal towards the eye (at the origin).
                if n[0] * a[0] + n[1] * a[1] + n[2] * a[2] > 0.0 {
                    n = n.map(|c| -c);
                }
                ((n[0] * l[0] + n[1] * l[1] + n[2] * l[2]) / length).max(0.1)
            }
            _ => 1.0,
        };
        for colour in &mut triangle.colours {
            for k in 0..3 {
                colour[k] = (colour[k] + fog[k] * light).min(1.0);
            }
        }
    }
}

/// FFED3D's atmosphere shading for the planet in model slot `model` (its `textures.cfg` section
/// and `atmosphereN.png` gradient; the owner's files first): its `atmosphereRatio` and the
/// shader's inputs, lit in `light`'s colour. `None` without FFED3D's files, or for a planet the
/// config gives no atmosphere (the haze then stays the original's).
fn atmosphere_skin(
    cache: &mut MapCache,
    model: u32,
    light: [f32; 3],
) -> Option<(f32, ffe_render::AtmosphereSkin)> {
    let skin = cache
        .owner
        .as_mut()
        .and_then(|owner| owner.skin(model))
        .or_else(|| cache.ffed3d.as_mut().and_then(|ffed3d| ffed3d.skin(model)))?;
    if skin.atmosphere_ratio <= 1.0 || skin.atmosphere_texture == 0 {
        return None;
    }
    let gradient = cache
        .owner
        .as_mut()
        .and_then(|owner| owner.gradient(skin.atmosphere_texture))
        .or_else(|| {
            cache
                .ffed3d
                .as_mut()
                .and_then(|ffed3d| ffed3d.gradient(skin.atmosphere_texture))
        })?;
    Some((
        skin.atmosphere_ratio,
        ffe_render::AtmosphereSkin {
            opacity: skin.atmosphere_opacity,
            stretch: skin.atmosphere_stretch.unwrap_or(0.15),
            g: skin.atmosphere_g.unwrap_or(-0.95),
            surface_tweak: skin.surface_tweak.unwrap_or(1.0),
            sun_glow: skin.sun_glow,
            shade: skin.shade_atmosphere,
            light,
            gradient_size: [gradient.width, gradient.height],
            gradient: gradient.texels,
        },
    ))
}

/// The light of the sky and ground round the buildings and craft of a settlement: bluish sky
/// light from above that follows the planet's light level (and reddens with a low star), and
/// from below the ground's bounce by day and a city's lamps by night. `daylight` is the level at
/// the eye (0.065 at night to 1), `space` how far the eye is out of the air (0 in it, 1 out),
/// and `flood` the lamps' strength after dark. None in space or without a star.
fn ambient_environment(
    world: &World,
    daylight: Option<f32>,
    dusk: [f32; 3],
    space: f32,
    flood: f32,
) -> Option<ffe_render::Environment> {
    let day = daylight?;
    let air = 1.0 - space;
    if air <= 0.0 {
        return None;
    }
    let (_, shell) = world.atmospheres.get(world.local_atmosphere?.0)?;
    let (up, distance) = crate::modern_weather::up(shell);
    if distance <= 0.0 {
        return None;
    }
    let tint = if crate::modern_world::Kind::from_model(shell.model).blue_daylight() {
        [0.29, 0.51, 0.83]
    } else {
        shell.rgb.map(|channel| f32::from(channel) / 255.0)
    };
    let peak = tint.into_iter().fold(0.05, f32::max);
    // A low star reddens the sky it lights; the moon and stars leave a faint floor.
    let level = (0.03 + 0.30 * day) * air;
    let sky = std::array::from_fn(|k| {
        tint[k] / peak * level * (0.5 + 0.5 * dusk[k]) + [0.24, 0.17, 0.105][k] * flood * 0.2
    });
    let ground = std::array::from_fn(|k| {
        [0.30, 0.27, 0.22][k] * 0.12 * day * air + [0.24, 0.17, 0.105][k] * flood * 0.7
    });
    Some(ffe_render::Environment { up, sky, ground })
}

/// The GPU scene for a `width` by `height` view: the edge-upscaled frame behind, then the
/// batches in order. A texture is its bitmap's index map (upscaled art, or the original enlarged
/// with Scale2x) coloured per face from the face's slots, as the original colours it; the GPU
/// maps it with perspective correction, where the original maps it linearly across the screen.
/// Sample window materials on the actual facade geometry and keep a small,
/// spatially separated set of light sources for the local scene.
fn window_lights(
    batches: &[ffe_render::Batch],
    maps: &[ffe_render::ColourMap],
    daylight: Option<f32>,
) -> Vec<ffe_render::LocalLight> {
    let night = ((0.62 - daylight.unwrap_or(0.0)) / 0.57).clamp(0.0, 1.0);
    if night <= 0.0 {
        return Vec::new();
    }
    let mut candidates = Vec::new();
    for batch in batches {
        let Some(facility) = batch.facility else {
            continue;
        };
        if batch.shadow_scale <= 0.0 {
            continue;
        }
        let mut best = None;
        let retained_count: usize = batch.meshes.iter().map(|m| m.mesh.vertices.len() / 3).sum();
        let stride = ((batch.triangles.len() + retained_count) / 384).max(1);
        let [low, high] = batch.triangles.iter().flat_map(|face| face.positions).fold(
            [[f32::INFINITY; 3], [f32::NEG_INFINITY; 3]],
            |[low, high], p| {
                [
                    std::array::from_fn(|k| low[k].min(p[k])),
                    std::array::from_fn(|k| high[k].max(p[k])),
                ]
            },
        );
        let centre = std::array::from_fn(|k| (low[k] + high[k]) * 0.5);
        let dynamic_faces = batch.triangles.iter().step_by(stride).filter_map(|face| {
            let texture = face.texture.filter(|t| t.colour)?;
            Some((face.positions, texture.map, texture.uvs, centre))
        });
        let retained_faces = batch.meshes.iter().flat_map(|instance| {
            let [low, high] = instance.mesh.bounds;
            let centre = instance.point(std::array::from_fn(|k| (low[k] + high[k]) * 0.5));
            instance
                .mesh
                .vertices
                .chunks_exact(3)
                .step_by(stride)
                .map(move |face| {
                    let positions = std::array::from_fn(|i| instance.point(face[i].position));
                    let uvs = std::array::from_fn(|i| face[i].uv);
                    (positions, instance.map, uvs, centre)
                })
        });
        let authored = facility.emission_map.is_some();
        for (positions, texture_map, uvs, centre) in dynamic_faces.chain(retained_faces) {
            let Some(map) = maps.get(facility.emission_map.unwrap_or(texture_map) as usize) else {
                continue;
            };
            if map.width == 0 || map.height == 0 {
                continue;
            }
            let [a, b, c] = positions;
            let u = std::array::from_fn::<_, 3, _>(|k| b[k] - a[k]);
            let v = std::array::from_fn::<_, 3, _>(|k| c[k] - a[k]);
            let cross = [
                u[1] * v[2] - u[2] * v[1],
                u[2] * v[0] - u[0] * v[2],
                u[0] * v[1] - u[1] * v[0],
            ];
            let area = cross.iter().map(|n| n * n).sum::<f32>().sqrt();
            if area < 4.0 {
                continue;
            }
            let radius = (area.sqrt() * 1.6).clamp(8_000.0, 48_000.0);
            for w in [
                [0.33, 0.33, 0.34],
                [0.6, 0.2, 0.2],
                [0.2, 0.6, 0.2],
                [0.2, 0.2, 0.6],
            ] {
                let uv = std::array::from_fn::<_, 2, _>(|k| {
                    (0..3).map(|j| uvs[j][k] * w[j]).sum::<f32>()
                });
                let x =
                    (uv[0].clamp(0.0, 1.0) * map.width.saturating_sub(1) as f32).round() as usize;
                let y =
                    (uv[1].clamp(0.0, 1.0) * map.height.saturating_sub(1) as f32).round() as usize;
                let evaluate = |pixel: &[u8]| {
                    let rgb = [pixel[0], pixel[1], pixel[2]].map(|c| f32::from(c) / 255.0);
                    let warm = rgb[0].min(rgb[1]) - rgb[2];
                    let energy = if authored {
                        rgb.iter().copied().fold(0.0, f32::max)
                    } else {
                        (warm * 4.0).clamp(0.0, 1.0)
                            * ((rgb[0].min(rgb[1]) - 0.48) * 3.0).clamp(0.0, 1.0)
                    } * f32::from(pixel[3])
                        / 255.0;
                    (energy, rgb)
                };
                let dx = (map.width as usize / 60).max(1);
                let dy = (map.height as usize / 60).max(1);
                let mut sample = (0.0, [0.0; 3]);
                for sy in [
                    y.saturating_sub(dy),
                    y,
                    (y + dy).min(map.height as usize - 1),
                ] {
                    for sx in [
                        x.saturating_sub(dx),
                        x,
                        (x + dx).min(map.width as usize - 1),
                    ] {
                        let offset = (sy * map.width as usize + sx) * 4;
                        if let Some(pixel) = map.rgba.get(offset..offset + 4) {
                            let candidate = evaluate(pixel);
                            if candidate.0 > sample.0 {
                                sample = candidate;
                            }
                        }
                    }
                }
                let (energy, rgb) = sample;
                if energy < 0.16 {
                    continue;
                }
                let at = std::array::from_fn::<_, 3, _>(|k| {
                    (0..3).map(|j| positions[j][k] * w[j]).sum::<f32>()
                });
                let distance = at.iter().map(|p| p * p).sum::<f32>().sqrt();
                if distance > 650_000.0 {
                    continue;
                }
                let outward = std::array::from_fn(|k| at[k] - centre[k]);
                let flip = if planet_dot(cross, outward) < 0.0 {
                    -1.0
                } else {
                    1.0
                };
                let direction = cross.map(|v| v / area * flip);
                let position = std::array::from_fn(|k| at[k] + direction[k] * 500.0);
                let score = energy * radius / (radius + distance);
                let lamp = ffe_render::LocalLight {
                    position,
                    radius,
                    colour: rgb.map(|c| c * night * energy * 2.8),
                    direction: Some(direction),
                };
                if best.as_ref().is_none_or(|(old, _)| score > *old) {
                    best = Some((score, lamp));
                }
            }
        }
        candidates.extend(best);
    }
    candidates.sort_by(|a, b| b.0.total_cmp(&a.0));
    candidates
        .into_iter()
        .take(8)
        .map(|(_, light)| light)
        .collect()
}

/// The objects' batches with their extra layers woven in: each `before` layer
/// precedes its object's batch and each `after` layer follows it.
///
/// `ground` is the batch of the planet whose air the eye is in. The ground and
/// everything standing on it must be adjacent to share depth, so what has none
/// is taken out from between them: every other body is far beyond and is drawn
/// before the ground and its sky, so that cloud and haze lie over it, and combat `effects` (beams, blasts) are drawn after.
fn arrange_batches(
    batches: Vec<ffe_render::Batch>,
    before: Vec<(usize, ffe_render::Batch)>,
    after: Vec<(usize, ffe_render::Batch)>,
    ground: Option<usize>,
    bodies: &[usize],
    effects: &[usize],
) -> Vec<ffe_render::Batch> {
    use std::collections::HashMap;
    let count = batches.len();
    let without_depth = |wanted: &dyn Fn(usize) -> bool| -> Vec<usize> {
        ground.map_or_else(Vec::new, |ground| {
            (ground + 1..count)
                .filter(|&i| wanted(i) && batches[i].depth_scale == 0.0)
                .collect()
        })
    };
    let beyond = without_depth(&|i| bodies.contains(&i));
    let above = without_depth(&|i| effects.contains(&i) && !bodies.contains(&i));
    // Layers bucketed by the object they follow or precede, each bucket in its
    // own order and the buckets in first-appearance order for the leftovers.
    // Taking one used to re-partition the whole remaining list, which is
    // O(objects x layers) in a city.
    let bucket = |layers: Vec<(usize, ffe_render::Batch)>| {
        let mut buckets: HashMap<usize, Vec<ffe_render::Batch>> = HashMap::new();
        let mut order = Vec::new();
        for (index, batch) in layers {
            if !buckets.contains_key(&index) {
                order.push(index);
            }
            buckets.entry(index).or_default().push(batch);
        }
        (buckets, order)
    };
    let layered = before.len() + after.len();
    let (mut before, before_order) = bucket(before);
    // The old arrangement dropped any after-layer whose object was never
    // reached; keep that.
    let (mut after, _after_order) = bucket(after);
    let take = |buckets: &mut HashMap<usize, Vec<ffe_render::Batch>>, at: usize| {
        buckets.remove(&at).unwrap_or_default()
    };
    let mut skipped = vec![false; count];
    for &index in beyond.iter().chain(&above) {
        if let Some(slot) = skipped.get_mut(index) {
            *slot = true;
        }
    }
    let mut batches: Vec<Option<ffe_render::Batch>> = batches.into_iter().map(Some).collect();
    let mut arranged = Vec::with_capacity(count + layered);
    for index in (0..count).filter(|index| !skipped[*index]) {
        if Some(index) == ground {
            // Under the ground's sky backdrop, so that its cloud and haze lie
            // over the moons and planets, and under the ground.
            for &body in &beyond {
                arranged.extend(take(&mut before, body));
                arranged.extend(batches[body].take());
                arranged.extend(take(&mut after, body));
            }
        }
        arranged.extend(take(&mut before, index));
        arranged.extend(batches[index].take());
        arranged.extend(take(&mut after, index));
    }
    for index in above {
        arranged.extend(take(&mut before, index));
        arranged.extend(batches[index].take());
        arranged.extend(take(&mut after, index));
    }
    for index in before_order {
        if let Some(layer) = before.remove(&index) {
            arranged.extend(layer);
        }
    }
    arranged
}

/// Times the stretches of [`scene`] under `FFE_PROFILE_MODERN`; costs nothing otherwise.
struct SectionClock {
    on: bool,
    last: std::cell::Cell<std::time::Instant>,
    marks: std::cell::RefCell<Vec<(&'static str, f32)>>,
    objects: std::cell::RefCell<Vec<(usize, usize, f32)>>,
}

impl SectionClock {
    fn new() -> Self {
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        Self {
            on: *ON.get_or_init(|| std::env::var_os("FFE_PROFILE_MODERN").is_some()),
            last: std::cell::Cell::new(std::time::Instant::now()),
            marks: Default::default(),
            objects: Default::default(),
        }
    }

    fn mark(&self, name: &'static str) {
        if self.on {
            let now = std::time::Instant::now();
            let took = now.duration_since(self.last.replace(now)).as_secs_f32() * 1000.0;
            let mut marks = self.marks.borrow_mut();
            match marks.iter_mut().find(|(known, _)| *known == name) {
                Some((_, total)) => *total += took,
                None => marks.push((name, took)),
            }
        }
    }

    fn object(&self, index: usize, solids: usize, started: std::time::Instant) {
        if self.on {
            let ms = started.elapsed().as_secs_f32() * 1000.0;
            self.objects.borrow_mut().push((index, solids, ms));
        }
    }

    fn report(&self) {
        if self.on {
            let mut objects = self.objects.borrow().clone();
            objects.sort_by(|a, b| b.2.total_cmp(&a.2));
            let top: Vec<String> = objects
                .iter()
                .take(4)
                .map(|(index, solids, ms)| format!("#{index}({solids} solids) {ms:.2}"))
                .collect();
            eprintln!(
                "MODERN scene objects {} | slowest {}",
                objects.len(),
                top.join(" | ")
            );
            let marks = self.marks.borrow();
            let line: Vec<String> = marks
                .iter()
                .map(|(name, ms)| format!("{name} {ms:.2}"))
                .collect();
            eprintln!("MODERN scene sections ms | {}", line.join(" | "));
        }
    }
}

pub fn scene(
    world: &World,
    panel: Option<&crate::ffed3d::Panel>,
    width: usize,
    height: usize,
    cache: &mut MapCache,
    time: f32,
) -> ffe_render::Scene {
    let quality = cache.quality;
    let section_clock = SectionClock::new();
    // The picture's size follows the frame rate when the player asked for that.
    let dynamic_scale = cache
        .dynamic
        .frame(std::time::Instant::now(), quality.dynamic.target_ms());
    // The frame behind the models: Scale2x once, then the GPU's smooth filtering.
    let rows = world.rows();
    let background = &world.snapshot[..LOGICAL_WIDTH * rows];
    let local_air = world
        .star
        .as_ref()
        .and_then(|star| atmospheric_horizon(world, star))
        .map(|(elevation, _)| ((-elevation - 0.08) / 0.24).clamp(0.0, 1.0));
    let air_height = world
        .local_atmosphere
        .and_then(|(index, _)| world.atmospheres.get(index))
        .map_or(1.0, |(_, shell)| atmosphere_height(shell));
    let space = crate::modern_weather::smooth(UPPER_AIR, 1.0, air_height);
    let background = if world.ship_preview || (local_air.is_some() && world.sky.is_none()) {
        ffe_render::Image {
            width: 1,
            height: 1,
            pixels: vec![0],
        }
    } else if background.iter().all(|pixel| *pixel == background[0]) {
        ffe_render::Image {
            width: 1,
            height: 1,
            pixels: vec![background[0]],
        }
    } else {
        let mut pixels = scale2x(background, LOGICAL_WIDTH, rows);
        pixels.truncate(LOGICAL_WIDTH * BACKGROUND_SCALE * rows * BACKGROUND_SCALE);
        ffe_render::Image {
            width: (LOGICAL_WIDTH * BACKGROUND_SCALE) as u32,
            height: (rows * BACKGROUND_SCALE) as u32,
            pixels,
        }
    };
    // One of the original's pixels in this view's pixels.
    let pixel = width as f32 / LOGICAL_WIDTH as f32;
    // F1479 projects around row 79 in both the flight viewport and full screen.
    let projection = flight_projection(rows);
    let maps: Vec<ffe_render::IndexMap> = world.bitmaps.iter().map(|b| cache.map(b)).collect();
    // One palette per distinct set of slot colours: masked bitmaps make slot 0 a hole, and
    // indices past the slots are black, as the original's lookup gives them.
    let mut palettes: Vec<ffe_render::Palette> = Vec::new();
    let mut palette_of: Vec<(Vec<[u8; 3]>, bool, u32)> = Vec::new();
    let mut colour_maps: Vec<ffe_render::ColourMap> = Vec::new();
    // enhancement-27's doors and surfaces carry the game's own textures.
    let has_cargo = world.facility_parts.values().any(|parts| {
        matches!(
            parts.geometry,
            Some(
                crate::modern_station::Geometry::Interior { .. }
                    | crate::modern_station::Geometry::Surface {
                        pavement: Some(_),
                        ..
                    }
            )
        )
    });
    let interior_cargo = has_cargo.then(|| cache.cargo()).flatten().map(|cargo| {
        let first = colour_maps.len() as u32;
        // The hall's own array takes every one of them: an interior face cannot sample
        // the ordinary layers, and the large array has too few for all the models.
        colour_maps.extend(cargo.maps.iter().map(|map| ffe_render::ColourMap {
            id: map.id & !ffe_render::LARGE_MAP | ffe_render::FINE_MAP,
            ..map.clone()
        }));
        (cargo, first)
    });
    let mut interior_signs = None;
    let interior_maps =
        world
            .facility_parts
            .values()
            .any(|parts| {
                matches!(
                    parts.geometry,
                    Some(crate::modern_station::Geometry::Interior { .. })
                )
            })
            .then(|| {
                use crate::enhancements::station_interiors::art;
                let door = colour_maps.len() as u32;
                let owner = cache.surface_art.as_ref();
                let kept = cache
                    .interior_art
                    .get_or_insert_with(|| art::with_owner_art(owner));
                // The door is drawn as authored art; the surfaces after it are the interiors' own.
                colour_maps.extend(kept.first().cloned());
                colour_maps.extend(kept.iter().skip(1).map(art::surface_map));
                // The station these rooms are in, where it is known.
                let here = world.facility_parts.values().find_map(|parts| {
                    match parts.geometry.as_ref()? {
                        crate::modern_station::Geometry::Interior { channel, .. } => {
                            channel.clone()
                        }
                        _ => None,
                    }
                });
                interior_signs = here.map(|channel| {
                    let index = colour_maps.len() as u32;
                    colour_maps.push(art::surface_map(&cache.signs(&channel)));
                    index
                });
                [door, door + 1]
            });
    // Plain Modern's wait frame draws a shut door itself.
    let wait_door = (interior_maps.is_none()
        && world.batch_models.iter().flatten().any(|root| {
            root.facility
                && root.model == ffe_core::lift::INTERIOR
                && root.animation_word == u16::MAX
        }))
    .then(|| {
        colour_maps.push(crate::modern_door_art::dim_door());
        (colour_maps.len() - 1) as u32
    });
    let local_weather = world.local_atmosphere.and_then(|(local, _)| {
        world
            .clouds
            .iter()
            .find_map(|(index, weather)| (*index == local).then_some(weather))
    });
    let cloud_dim = local_weather.map_or(1.0, |weather| {
        1.0 - (0.16 + weather.storm * 0.54) * weather.coverage * (1.0 - space)
    });
    // The part of the sky that cloud leaves open: the stars and a moon show only through it.
    let clear_sky = local_weather.map_or(1.0, |weather| {
        1.0 - weather.coverage.clamp(0.0, 1.0) * (1.0 - space)
    });
    let attenuate_star = |star: &Star| Star {
        seen: star.seen.min(horizon_visibility(world, star)) * cloud_dim,
        ..star.clone()
    };
    let stellar_batches: Vec<_> = world
        .stellar_batches
        .iter()
        .map(|(index, star)| (*index, attenuate_star(star)))
        .collect();
    // The owner's upscales of the original bitmaps, which win over FFED3D's textures.
    let owner_upscaled: Vec<u32> = world
        .bitmaps
        .iter()
        .filter(|bitmap| cache.art.has(bitmap))
        .map(|bitmap| bitmap.bitmap)
        .collect();
    // FFED3D's atmosphere shading for each shell whose planet has it, in the light's colour
    // (`GetStarLightColor`: the star's colour lightened by `0.75 c + 0.25`; white without one).
    let light_colour: [f32; 3] = world.star.as_ref().map_or([1.0; 3], |star| {
        star.rgb.map(|c| f32::from(c) / 255.0 * 0.75 + 0.25)
    });
    let scattering = world.star.is_some() || world.sky.is_some();
    let skins: Vec<Option<(f32, ffe_render::AtmosphereSkin)>> = world
        .atmospheres
        .iter()
        .map(|(_, shell)| {
            (!scattering)
                .then(|| atmosphere_skin(cache, shell.model, light_colour))
                .flatten()
        })
        .collect();
    // Each planet batch's surface fog (`planet.fx`), and the direction to its star.
    let fogs: Vec<(usize, [f32; 3])> = world
        .atmospheres
        .iter()
        .filter(|_| !scattering)
        .filter_map(|(over, shell)| surface_fog(cache, shell).map(|fog| (*over, fog)))
        .collect();
    let mut replacements = Vec::new();
    let mut available = vec![Vec::new(); world.batches.len()];
    if let Some(models) = cache.models.as_mut() {
        for (batch, root) in world
            .batch_models
            .iter()
            .take(world.batches.len())
            .enumerate()
        {
            let Some(root) = root else { continue };
            if world.bodies.contains(&batch) {
                continue;
            }
            let parts = world.facility_parts.get(&batch);
            let children = parts.into_iter().flat_map(|parts| &parts.children);
            let generated_lots = match parts.and_then(|parts| parts.geometry.as_ref()) {
                Some(crate::modern_station::Geometry::Surface { generated_lots, .. }) => {
                    *generated_lots
                }
                _ => 0,
            };
            let new_pavement = matches!(
                parts.and_then(|parts| parts.geometry.as_ref()),
                Some(crate::modern_station::Geometry::Surface {
                    pavement: Some(_),
                    ..
                })
            );
            for (owner, placement) in std::iter::once(root).chain(children).enumerate() {
                // Intro layers share a child table, but only draw the owners in this layer.
                if !root.facility && parts.is_some_and(|parts| !parts.owners.contains(&owner)) {
                    continue;
                }
                // FFED3D uses these poses to draw a separately textured galaxy
                // background. Drawing their raw meshes here would cover the sky.
                if matches!(placement.model, 315 | 444) {
                    continue;
                }
                if owner == 0
                    && (new_pavement
                        || (generated_lots > 0
                            && placement.model == crate::modern_station::LEGACY_APRON))
                {
                    continue;
                }
                if placement.model == crate::modern_station::TOWER_HILL
                    && matches!(
                        parts.and_then(|parts| parts.geometry.as_ref()),
                        Some(crate::modern_station::Geometry::Surface { pads, .. }) if pads.is_empty()
                    )
                {
                    continue;
                }
                let tris = models.tris(placement.model);
                let Some(bounds) = models.bounds(placement.model).filter(|bounds| {
                    !tris.skip
                        && bounds
                            .iter()
                            .flatten()
                            .all(|coordinate| coordinate.is_finite())
                }) else {
                    continue;
                };
                let mut placement = *placement;
                if owner > 0 && owner <= generated_lots {
                    let up = root.rows[1];
                    let up_squared = planet_dot(up, up).max(f32::MIN_POSITIVE);
                    let model_bottom = bounds[usize::from(tris.scale[1] < 0.0)][1];
                    let bottom = replacement_point([0.0, model_bottom, 0.0], &placement, &tris);
                    let from_root = std::array::from_fn(|k| bottom[k] - root.origin[k]);
                    let rise = crate::modern_station::GENERATED_APRON_HEIGHT_MM
                        - planet_dot(up, from_root) / up_squared;
                    for (axis, up) in up.into_iter().enumerate() {
                        placement.origin[axis] += up * rise;
                    }
                }
                available[batch].push(owner);
                let visible = replacement_visible(bounds, &placement, &tris, rows);
                let nearby_lamps = root.facility
                    && parts.is_some_and(|parts| {
                        matches!(
                            parts.geometry,
                            Some(crate::modern_station::Geometry::Surface { .. })
                        )
                    })
                    && crate::modern_station::above_ground_structure(placement.model)
                    && planet_dot(placement.origin, placement.origin) < 160_000.0_f32.powi(2);
                if visible || nearby_lamps {
                    replacements.push((batch, owner, placement, tris, visible));
                }
            }
        }
    }
    let mut replaced = vec![Vec::new(); world.batches.len()];
    for (batch, owner, _, _, visible) in &replacements {
        if *visible {
            replaced[*batch].push(*owner);
        }
    }
    // A curved body carries its resolved pose whether it came from flight or a
    // scripted model. Both use the same authored surface material when available.
    let planet_maps: Vec<_> = world
        .batches
        .iter()
        .enumerate()
        .map(|(index, _)| {
            if !world.bodies.contains(&index) {
                return None;
            }
            let pose = world.batch_models.get(index)?.as_ref()?;
            let skin = cache
                .owner
                .as_mut()
                .and_then(|art| art.skin(pose.model))
                .or_else(|| cache.ffed3d.as_mut().and_then(|art| art.skin(pose.model)))?;
            if skin.texture == 0 {
                return None;
            }
            cache
                .owner
                .as_mut()
                .and_then(|art| art.texture(skin.texture))
                .or_else(|| {
                    cache
                        .ffed3d
                        .as_mut()
                        .and_then(|art| art.texture(skin.texture))
                })
                .map(|map| {
                    let index = colour_maps
                        .iter()
                        .position(|known| known.id == map.id)
                        .unwrap_or_else(|| {
                            colour_maps.push(map);
                            colour_maps.len() - 1
                        });
                    (*pose, index as u32, skin)
                })
        })
        .collect();
    let mut orbital_meshes: std::collections::HashMap<_, _> = world
        .orbital_bodies
        .iter()
        .map(|&(batch, body)| {
            let model = world
                .batch_models
                .get(batch)
                .and_then(|pose| *pose)
                .map_or(0, |pose| pose.model);
            let (map, tint) = if let Some((_, map, skin)) = &planet_maps[batch] {
                let tint = if skin.colourise {
                    let channels = body.colour.map(|channel| {
                        (i64::from(channel >> 4) * i64::from(skin.col_mult)
                            / i64::from(skin.col_div.max(1))
                            + i64::from(skin.col_add))
                        .max(0)
                    });
                    // The gas-giant skins use greyscale cloud maps with high
                    // colourise gains. Scale their tint together to retain hue.
                    let peak = channels.into_iter().fold(255, i64::max);
                    channels.map(|channel| {
                        if (134..=137).contains(&model) {
                            (channel * 255 / peak) as u8
                        } else {
                            channel.min(255) as u8
                        }
                    })
                } else {
                    [255; 3]
                };
                (*map, tint)
            } else {
                const WHITE: u64 = 15 << 40;
                let map = colour_maps
                    .iter()
                    .position(|map| map.id == WHITE)
                    .unwrap_or_else(|| {
                        colour_maps.push(ffe_render::ColourMap {
                            id: WHITE,
                            width: 1,
                            height: 1,
                            rgba: vec![255; 4].into(),
                        });
                        colour_maps.len() - 1
                    });
                (map as u32, body.colour)
            };
            let stellar_tint = world.star.as_ref().map_or([1.0; 3], |star| {
                star.rgb
                    .map(|channel| 0.25 + 0.75 * f32::from(channel) / 255.0)
            });
            let rings = crate::modern_rings::draw(body, model, stellar_tint, &mut colour_maps);
            (
                batch,
                (
                    cache.orbital_meshes.draw(body, map, tint, model),
                    body.light,
                    rings,
                ),
            )
        })
        .collect();
    section_clock.mark("to scenery");
    let scenery = cache
        .surface_art
        .as_ref()
        .filter(|_| !world.terrain_scales.is_empty())
        .map(|source| {
            let models = cache
                .scenery
                .get_or_insert_with(|| crate::modern_flora::Scenery::load(source));
            let maps = models.maps(&mut colour_maps);
            (&*models, maps)
        });
    let mut tile_batches: std::collections::HashMap<_, _> =
        world.terrain_meshes.iter().cloned().collect();
    if !tile_batches.is_empty() {
        let texture = cache
            .terrain_tile_texture
            .get_or_insert_with(crate::modern_scatter::ground_grain);
        let map = colour_maps
            .iter()
            .position(|known| known.id == texture.id)
            .unwrap_or_else(|| {
                colour_maps.push(texture.clone());
                colour_maps.len() - 1
            });
        for meshes in tile_batches.values_mut() {
            for mesh in meshes {
                mesh.map = map as u32;
            }
        }
    }
    let mut city_maps = std::collections::HashMap::new();
    for (_, meshes) in &world.city_geometry {
        for mesh in meshes {
            let key = city_texture_key(mesh);
            if city_maps.contains_key(&key) {
                continue;
            }
            if let Some(map) = city_map(
                &mut cache.city_maps,
                &mut cache.city_arriving,
                cache.surface_art.as_ref(),
                cache.streaming,
                key,
            ) {
                city_maps.insert(key, colour_maps.len() as u32);
                colour_maps.push(map);
            }
        }
    }
    let (ffed3d, owner, terrain) = (&mut cache.ffed3d, &mut cache.owner, &mut cache.terrain);
    // A planet's terrain face: FFED3D's grey detail texture for its bitmap, tinted by the face's
    // own colour (`colourise`), and the colour that tint takes.
    let mut texture_of = |solid: &Solid, planet: bool| {
        let texture = solid.texture.as_ref()?;
        // `tex(400 + record)` in its own colours, its image stretched corner to corner over
        // the original bitmap (`gfx.cpp` gives a quad 0..1): the owner's replacement, else
        // (unless the owner upscaled the bitmap itself) FFED3D's.
        let record = texture.record;
        let number = texture.bitmap & 0xfff;
        let detail = (planet && record.is_none() && terrain_bitmap(number))
            .then(|| {
                terrain
                    .entry(number)
                    .or_insert_with(|| {
                        owner
                            .as_mut()
                            .and_then(|store| store.texture(number))
                            .or_else(|| ffed3d.as_mut().and_then(|store| store.texture(number)))
                            .and_then(|map| detail_map(&map))
                    })
                    .clone()
            })
            .flatten();
        let colour = detail.or_else(|| {
            record.and_then(|record| {
                let number = crate::ffed3d::texture_number(record);
                owner
                    .as_mut()
                    .and_then(|store| store.texture(number))
                    .or_else(|| {
                        if owner_upscaled.contains(&(texture.bitmap & 0xfff)) {
                            return None;
                        }
                        ffed3d.as_mut().and_then(|store| store.texture(number))
                    })
            })
        });
        {
            if let Some(map) = colour {
                let index = match colour_maps.iter().position(|known| known.id == map.id) {
                    Some(index) => index,
                    None => {
                        colour_maps.push(map);
                        colour_maps.len() - 1
                    }
                };
                let [width, height] = texture.image.map(|v| v.saturating_sub(1).max(1) as f32);
                let uv: Vec<[f32; 2]> = texture
                    .uv
                    .iter()
                    .map(|[u, v]| [f32::from(*u) / width, f32::from(*v) / height])
                    .collect();
                return (uv.len() == solid.views.len()).then_some((index as u32, 0, uv, true));
            }
        }
        let map = world
            .bitmaps
            .iter()
            .position(|known| known.bitmap == texture.bitmap & 0xfff)?;
        let masked = world.bitmaps[map].masked;
        let palette = match palette_of
            .iter()
            .find(|(slots, hole, _)| *hole == masked && *slots == texture.slots)
        {
            Some((_, _, index)) => *index,
            None => {
                let mut palette = [[0.0, 0.0, 0.0, 1.0]; ffe_render::PALETTE_SIZE];
                for (entry, [r, g, b]) in palette.iter_mut().zip(&texture.slots) {
                    let [r, g, b] = [r, g, b].map(|c| f32::from(*c) / 255.0);
                    *entry = [r, g, b, 1.0];
                }
                if masked {
                    palette[0] = [0.0; 4];
                }
                palettes.push(palette);
                let index = palettes.len() as u32 - 1;
                palette_of.push((texture.slots.clone(), masked, index));
                index
            }
        };
        // Texel centres: the original's corner 0 and corner 63 (or 127) are whole texels.
        let (width, height) = (texture.width as f32, texture.height as f32);
        let uv: Vec<[f32; 2]> = texture
            .uv
            .iter()
            .map(|[u, v]| {
                [
                    (f32::from(*u) + 0.5) / width,
                    (f32::from(*v) + 0.5) / height,
                ]
            })
            .collect();
        (uv.len() == solid.views.len()).then_some((map as u32, palette, uv, false))
    };
    let dusk_factor = dusk(world);
    // The glow round the star through the haze: the star's colour (half way to white), dimmed and
    // reddened as a low star is.
    let haze_glow: [f32; 3] = {
        let tint = world.star.as_ref().map_or([1.0; 3], |star| {
            star.rgb.map(|c| 0.5 + 0.5 * f32::from(c) / 255.0)
        });
        std::array::from_fn(|k| tint[k] * dusk_factor[k])
    };
    let daylight = local_daylight(world).map(|day| {
        let flash = local_weather.map_or(0.0, |weather| weather.flash * 0.2);
        (day * cloud_dim + flash).min(1.0) * (1.0 - space) + space
    });
    // How far a moon or planet seen from the ground shines: fully after dark.
    let night_shine = world.local_atmosphere.map_or(0.0, |_| {
        1.0 - crate::modern_weather::smooth(0.05, 0.35, daylight.unwrap_or(1.0))
    });
    // A sky contribution for shaded city and station materials. Orbiting
    // stations get their authored lights but have no atmospheric fill.
    // With the ambient light on, the hemisphere below carries the sky's share.
    let sky_share = if quality.ambient_light { 0.4 } else { 1.0 };
    let facility_fill = daylight.map_or([0.0; 3], |day| {
        [0.12, 0.18, 0.27]
            .map(|channel| channel * sky_share * (0.09 + 0.91 * day.sqrt()) * (1.0 - space))
    });
    // A starport adds its own lamps to those of the settlements round it.
    let lamps = world.settlement_glow
        + if world.facility_parts.values().any(|parts| {
            matches!(
                parts.geometry,
                Some(crate::modern_station::Geometry::Surface { .. })
            )
        }) {
            0.35
        } else {
            0.0
        };
    let near_air = world.local_atmosphere.and_then(|(index, scale)| {
        let (_, shell) = world.atmospheres.get(index)?;
        let light = daylight.unwrap_or(1.0);
        Some(ground_air(shell, scale, local_weather, light, lamps, space))
    });
    // After dark a starport floods its own walls and aprons with light.
    let night = 1.0 - crate::modern_weather::smooth(0.15, 0.6, daylight.unwrap_or(1.0));
    let flood = lamps.min(1.0) * night * (1.0 - space);
    // The lamps' flat wash gives way to the hemisphere's, which has them lighting the
    // ground side of walls most.
    let facility_fill: [f32; 3] =
        std::array::from_fn(|k| facility_fill[k] + [0.24, 0.17, 0.105][k] * flood * sky_share);
    section_clock.mark("scenery");
    let environment = quality
        .ambient_light
        .then(|| ambient_environment(world, daylight, dusk_factor, space, flood))
        .flatten();
    let object_fog = world.local_atmosphere.and_then(|(index, scale)| {
        let (_, shell) = world.atmospheres.get(index)?;
        let star = world.star.as_ref()?;
        let mut fog = atmosphere(shell, haze_glow, None, Some(star), true);
        if let Some(weather) = local_weather {
            fog.density *= crate::modern_weather::fog_density(weather);
        }
        fog.centre = fog.centre.map(|v| v * scale);
        fog.radius *= scale;
        fog.outer *= scale;
        fog.ground_air = near_air;
        Some(fog)
    });
    let opening = |index: usize| {
        world
            .batch_models
            .get(index)
            .and_then(Option::as_ref)
            .is_some_and(|pose| pose.model == crate::front_end::MODEL_FIRST)
    };
    let mut credit = world
        .batches
        .iter()
        .enumerate()
        .find_map(|(index, _)| {
            if !opening(index) {
                return None;
            }
            let child = world
                .facility_parts
                .get(&index)?
                .children
                .iter()
                .find(|child| matches!(child.model, 362 | 363))?;
            Some((index, child.model))
        })
        .map(|(index, model)| {
            let outlines: Vec<_> = world
                .batches
                .iter()
                .enumerate()
                .filter(|(index, _)| opening(*index))
                .flat_map(|(_, solids)| solids.iter().filter(|solid| solid.views.len() >= 3))
                .cloned()
                .collect();
            (
                index,
                intro_mesh::animated_credit(model, &outlines).unwrap_or_default(),
            )
        });
    let mut ground_layers: Vec<(usize, ffe_render::Batch)> = Vec::new();
    let foundation_ground = world
        .facility_parts
        .values()
        .any(|parts| {
            matches!(
                parts.geometry,
                Some(crate::modern_station::Geometry::Surface { .. })
            )
        })
        .then(|| crate::modern_station::FoundationGround::new(world));
    let mut local_lights = Vec::new();
    section_clock.mark("setup");
    let mut batches: Vec<ffe_render::Batch> = world
        .batches
        .iter()
        .enumerate()
        .map(|(index, solids)| {
            let object_clock = std::time::Instant::now();
            if let Some((_, star)) = stellar_batches
                .iter()
                .find(|(batch, _)| *batch == Some(index))
            {
                return core(star, pixel, &projection);
            }
            let mut local_sky = None;
            let mut batch = ffe_render::Batch {
                volumes: world
                    .volumes
                    .iter()
                    .filter(|(over, _)| *over == index)
                    .flat_map(|(_, volumes)| volumes.iter().copied())
                    .collect(),
                atmospheres: world
                    .atmospheres
                    .iter()
                    .zip(&skins)
                    .enumerate()
                    .filter(|(_, ((over, _), _))| *over == index)
                    .filter(|(_, ((_, shell), _))| !(138..=148).contains(&shell.model))
                    .filter_map(|(shell_index, ((_, shell), skin))| {
                        let mut air = atmosphere(
                            shell,
                            haze_glow,
                            skin.as_ref(),
                            world.star.as_ref(),
                            scattering,
                        );
                        air.clouds = world
                            .clouds
                            .iter()
                            .find(|(index, _)| *index == shell_index)
                            .map(|(_, weather)| *weather)
                            .filter(|weather| weather.coverage > 0.0);
                        if let Some(weather) = air.clouds {
                            air.density *= crate::modern_weather::fog_density(&weather);
                        }
                        if world
                            .local_atmosphere
                            .is_some_and(|(local, _)| local == shell_index)
                            && air_height <= UPPER_AIR
                        {
                            air.ground_backdrop = true;
                            air.ground_air = near_air;
                            local_sky = Some(air);
                            None
                        } else {
                            Some(air)
                        }
                    })
                    .collect(),
                ..ffe_render::Batch::default()
            };
            if let Some(air) = local_sky {
                // The analytic sky's spherical horizon does not include mountains.
                // Put it behind the real surface, which gets its own distance haze.
                ground_layers.push((
                    index,
                    ffe_render::Batch {
                        atmospheres: vec![air],
                        ..ffe_render::Batch::default()
                    },
                ));
            }
            let indexed_globe = orbital_meshes.remove(&index);
            let has_indexed_globe = indexed_globe.is_some();
            if let Some((meshes, direction, rings)) = indexed_globe {
                if let Some((faces, shadow)) = rings {
                    batch.translucent_faces.extend(faces);
                    batch.ring_shadow = Some(shadow);
                }
                if let Some(relief) = tile_batches.remove(&index) {
                    batch.meshes = relief;
                    batch.light = terrain_light(world, index);
                } else {
                    batch.meshes = meshes;
                    // From the ground after dark, a moon or planet in the sky
                    // shines, with a faint halo round it.
                    let shine = night_shine;
                    // The surface shader brightens it by the same measure.
                    if shine > 0.0 {
                        batch.daylight = daylight;
                    }
                    // Cloud hides a moon or planet in the sky: its light and glow fade with it.
                    batch.light = Some(ffe_render::Light {
                        direction,
                        colour: [if shine > 0.0 { clear_sky } else { 1.0 }; 3],
                        ambient: 0.24,
                        ship: false,
                        building: false,
                        hull: None,
                    });
                    if let Some((_, body)) = world
                        .orbital_bodies
                        .iter()
                        .find(|(over, _)| *over == index)
                        .filter(|(_, body)| shine > 0.0 && body.centre[2] > 0.0)
                    {
                        let across = (body.radius / body.centre[2]) as f32
                            * projection.x_scale
                            * width as f32;
                        // Only the lit part of the disc glows: a new moon shows no halo.
                        let lit = world
                            .star
                            .as_ref()
                            .map_or(1.0, |star| lit_fraction(star.direction, body.centre));
                        batch.sprites.push(ffe_render::Sprite {
                            position: body.centre.map(|v| v as f32),
                            size: 0.0,
                            colour: [0.0; 3],
                            // A small moon still gets a glow the eye can find.
                            halo_size: (across * 1.8).max(26.0 * pixel).min(width as f32 * 0.9),
                            halo: [0.30, 0.36, 0.52]
                                .map(|c| c * (0.4 + 0.6 * shine) * lit * clear_sky),
                            photosphere: false,
                            streak: 0.0,
                            depth_test_at_source: true,
                        });
                    }
                }
                if solids.is_empty() {
                    return batch;
                }
            }
            section_clock.mark("atmosphere");
            let orbital =
                world
                    .atmospheres
                    .iter()
                    .enumerate()
                    .find_map(|(shell_index, (over, shell))| {
                        if *over != index || !(temperate_surface(shell.model) || shell.model == 127)
                        {
                            return None;
                        }
                        let distance_squared = shell
                            .centre
                            .iter()
                            .map(|p| (*p as f64).powi(2))
                            .sum::<f64>();
                        if distance_squared < (shell.radius as f64 * 1.004).powi(2) {
                            return None;
                        }
                        world
                            .clouds
                            .iter()
                            .find(|(i, _)| *i == shell_index)
                            .map(|(_, climate)| (shell, climate))
                    });
            section_clock.mark("orbital");
            let near_surface =
                world
                    .terrain_scales
                    .iter()
                    .find(|(over, _)| *over == index && orbital.is_none())
                    .and_then(|(_, scale)| {
                        world
                            .atmospheres
                            .iter()
                            .enumerate()
                            .find_map(|(i, (over, shell))| {
                                if *over != index
                                    || !(temperate_surface(shell.model) || shell.model == 127)
                                {
                                    return None;
                                }
                                world.clouds.iter().find(|(over, _)| *over == i).map(
                                    |(_, climate)| {
                                        let basis = world
                                            .ground_bases
                                            .iter()
                                            .find(|(over, _)| *over == index)
                                            .map(|(_, basis)| *basis);
                                        SurfacePatch::new(shell, climate, *scale, basis)
                                    },
                                )
                            })
                    });
            section_clock.mark("near_surface");
            let bare_ground = if near_surface.is_none() && orbital.is_none() {
                world
                    .terrain_scales
                    .iter()
                    .find(|(over, _)| *over == index)
                    .and_then(|(_, scale)| {
                        let pose = world.batch_models.get(index).and_then(|pose| *pose)?;
                        (!(134..=148).contains(&pose.model)).then(|| {
                            let basis = world
                                .ground_bases
                                .iter()
                                .find_map(|(over, basis)| (*over == index).then_some(*basis));
                            let ground = match basis {
                                Some(basis) => GroundFrame::exact(basis, *scale, pose.model as f32),
                                None => GroundFrame::new(
                                    pose.origin.map(f64::from),
                                    pose.rows,
                                    *scale,
                                    pose.model as f32,
                                ),
                            };
                            (ground, pose, basis)
                        })
                    })
            } else {
                None
            };
            section_clock.mark("bare_ground");
            let mut flora_ground = near_surface.as_ref().map(SurfacePatch::flora).or_else(|| {
                let (ground, pose, basis) = bare_ground.as_ref()?;
                let climate = world
                    .atmospheres
                    .iter()
                    .enumerate()
                    .find(|(_, (over, _))| *over == index)
                    .and_then(|(shell, _)| {
                        world
                            .clouds
                            .iter()
                            .find_map(|(over, c)| (*over == shell).then_some(c))
                    });
                let dry_life = crate::modern_world::Kind::from_model(pose.model)
                    == crate::modern_world::Kind::Dust
                    && climate.is_some_and(|c| c.vegetation);
                Some(FloraGround {
                    ground,
                    centre: pose.origin.map(f64::from),
                    rows: pose.rows,
                    basis: *basis,
                    axes: ground_axes(pose.origin, pose.rows),
                    units_per_metre: ground.metres_per_unit.recip() as f32,
                    sun: world.star.as_ref().map(|star| star.direction),
                    seed: climate.map_or(pose.model, |c| c.seed.to_bits()),
                    plants: dry_life,
                    warm: climate.is_some_and(|c| c.snowline >= 0.82),
                    rocky: true,
                    kind: crate::modern_world::Kind::from_model(pose.model),
                    airless: matches!(pose.model, 118..=122),
                    tree_reach: TREE_REACH,
                    built: Vec::new(),
                    ports: Vec::new(),
                })
            });
            if let Some(ground) = &mut flora_ground {
                let units = ground.units_per_metre / 1000.0;
                ground.built = world
                    .footprints
                    .iter()
                    .map(|footprint| Footprint {
                        origin: footprint.origin.map(|v| v * units),
                        ..footprint.clone()
                    })
                    .collect();
                ground.ports = world
                    .facility_parts
                    .iter()
                    .filter_map(|(&batch, parts)| {
                        let Some(crate::modern_station::Geometry::Surface { holds, .. }) =
                            &parts.geometry
                        else {
                            return None;
                        };
                        let root = world.batch_models.get(batch)?.as_ref()?;
                        Some(PortGround {
                            origin: root.origin.map(|v| v * units),
                            axes: [root.rows[0], root.rows[2]].map(|axis| {
                                let length = planet_dot(axis, axis).sqrt().max(1.0e-12);
                                axis.map(|v| v / length)
                            }),
                            holds: holds.clone(),
                        })
                    })
                    .collect();
            }
            section_clock.mark("flora_ground");
            let shore: std::collections::HashSet<_> = if near_surface.is_some() || orbital.is_some()
            {
                solids
                    .iter()
                    .filter(|solid| sea_face(solid))
                    .flat_map(|solid| solid.views.iter().copied())
                    .collect()
            } else {
                Default::default()
            };
            let mut terrain_palette = std::collections::HashMap::<_, ([u32; 3], u32)>::new();
            if near_surface.is_some() || orbital.is_some() || bare_ground.is_some() {
                for solid in solids
                    .iter()
                    .filter(|s| s.views.len() >= 3 && s.sprite.is_none() && !s.path)
                {
                    let rgb = surface_palette(solid);
                    let sea = sea_face(solid);
                    for &vertex in &solid.views {
                        let (sum, count) = terrain_palette.entry((vertex, sea)).or_default();
                        for k in 0..3 {
                            sum[k] += u32::from(rgb[k]);
                        }
                        *count += 1;
                    }
                }
            }
            let shift = if near_surface.is_some() {
                shore_shift(solids)
            } else {
                Default::default()
            };
            let coast_field = if near_surface.is_some() {
                smooth_coast(solids)
            } else {
                Default::default()
            };
            let vertex_colour = |vertex, sea, fallback: [u8; 3]| {
                terrain_palette.get(&(vertex, sea)).map_or_else(
                    || fallback.map(|v| f32::from(v) / 255.0),
                    |(sum, count)| sum.map(|v| v as f32 / (*count as f32 * 255.0)),
                )
            };
            section_clock.mark("shore_to_coast");
            let settlements: Vec<_> = flora_ground.as_ref().map_or_else(Vec::new, |patch| {
                world
                    .batch_models
                    .iter()
                    .flatten()
                    .filter(|placement| placement.facility)
                    .map(|placement| placement.origin)
                    .chain(world.clearings.iter().copied())
                    .map(|point| point.map(|v| v * (patch.units_per_metre / 1000.0)))
                    .collect()
            });
            let mut flora = FloraScatter::default();
            let facility_parts = world.facility_parts.get(&index);
            let mut dome_edges =
                std::collections::BTreeMap::<_, std::collections::BTreeSet<_>>::new();
            let root = world.batch_models.get(index).and_then(Option::as_ref);
            if let Some((first, mesh)) = credit.as_mut() {
                if opening(index) {
                    if index == *first {
                        batch.triangles = std::mem::take(mesh);
                    }
                    return batch;
                }
            }
            let inside = root.is_some_and(|model| model.facility && station_interior(model.model));
            let town = intro_town(world, index);
            if world.ship_preview || town || root.is_some_and(|model| model.facility) {
                batch.facility = Some(ffe_render::FacilityLighting {
                    sky: if world.ship_preview {
                        [0.62, 0.64, 0.68]
                    } else if inside {
                        [0.25, 0.29, 0.35]
                    } else {
                        facility_fill
                    },
                    emission_map: None,
                });
                if let Some(placement) =
                    root.filter(|p| (p.facility || town) && !inside && !world.ship_preview)
                {
                    batch.light = replacement_light(world, index, placement.model);
                }
            }
            let pad = world
                .batch_models
                .get(index)
                .and_then(Option::as_ref)
                .filter(|placement| matches!(placement.model, 29 | 86));
            let terrain_tint = world
                .star
                .as_ref()
                .filter(|_| {
                    world.bodies.contains(&index)
                        && !world.atmospheres.iter().any(|(over, shell)| {
                            *over == index && (138..=148).contains(&shell.model)
                        })
                })
                .map_or([1.0; 3], |star| {
                    star.rgb
                        .map(|c| (0.18 + 0.82 * f32::from(c) / 255.0) * light_gain(star))
                });
            let snow_light = terrain_tint.into_iter().fold(1.0, f32::max);
            // An object in a planet's shadow keeps only part of its light.
            let shadow = world
                .eclipses
                .iter()
                .find(|(over, _)| *over == index)
                .map_or(1.0, |(_, seen)| {
                    SHADOW_AMBIENT + (1.0 - SHADOW_AMBIENT) * seen
                });
            // An object that gives off light is lit by itself, not the star.
            let glowing = world.glowing.contains(&index);
            let burning = world.burning.contains(&index);
            if !glowing && !burning && !world.bodies.contains(&index) {
                if !inside {
                    batch.fog = object_fog.clone();
                }
                batch.shadow_scale = 1.0;
                if world.local_atmosphere.is_some() {
                    batch.depth_scale = 1.0;
                }
                batch.daylight = if inside { Some(0.86) } else { daylight };
            } else if world.local_atmosphere.is_some()
                && world.volumes.iter().any(|(over, _)| *over == index)
            {
                // A cloud or blast near a world shares the ground's depth, so that hills
                // and buildings in front of it hide it.
                batch.depth_scale = 1.0;
            } else if let Some((_, scale)) =
                world.terrain_scales.iter().find(|(over, _)| *over == index)
            {
                batch.shadow_scale = -*scale;
                // The air the eye is in hazes the ground with distance (Modern only), so the
                // far land and sea fade into the horizon instead of ending in a band.
                let local_shell = world
                    .local_atmosphere
                    .and_then(|(local, _)| world.atmospheres.get(local))
                    .filter(|(over, _)| *over == index);
                if let Some((_, shell)) = local_shell {
                    batch.depth_scale = *scale;
                    batch.daylight = daylight;
                    batch.fog = world.star.as_ref().map(|star| {
                        let mut fog = atmosphere(shell, haze_glow, None, Some(star), true);
                        fog.density *= GROUND_HAZE * (1.0 - space);
                        fog.ground_air = near_air;
                        if let Some(weather) = local_weather {
                            fog.density *= crate::modern_weather::fog_density(weather);
                        }
                        fog
                    });
                }
            }
            if world.shared_depth.contains(&index) {
                batch.depth_scale = 1.0;
            }
            if let (Some(ground), Some(fog)) = (&mut flora_ground, &batch.fog) {
                // Use the same weather-adjusted haze density as the ground shader.
                ground.tree_reach =
                    TREE_REACH / (fog.density / GROUND_HAZE).sqrt().clamp(0.87, 1.55);
            }
            section_clock.mark("lights_to_fog");
            let streamed_land = if let Some(meshes) = tile_batches.remove(&index) {
                batch.meshes = meshes;
                batch.light = terrain_light(world, index);
                true
            } else {
                false
            };
            for (_, meshes) in world
                .city_geometry
                .iter()
                .filter(|(over, _)| *over == index)
            {
                batch.meshes.extend(meshes.iter().filter_map(|mesh| {
                    let map = *city_maps.get(&city_texture_key(mesh))?;
                    let mut instance = ffe_render::MeshInstance {
                        map,
                        ..mesh.clone()
                    };
                    if mesh.map == crate::modern_props::LANDMARK_SLOT {
                        if let Some(ground) = &foundation_ground {
                            ground.seat_landmark(&mut instance);
                        }
                    }
                    Some(instance)
                }));
                batch.light = replacement_light(world, index, 0);
            }
            for (_, dome) in world.glass_shells.iter().filter(|(over, _)| *over == index) {
                let sun = world.star.as_ref().map(|star| star.direction);
                glass_shell(dome, daylight.unwrap_or(1.0), sun, &mut batch);
            }
            let lamps = world
                .lamps
                .iter()
                .find(|(over, _)| *over == index)
                .map(|(_, lamps)| lamps);
            section_clock.mark("streamed_land_to_lamps");
            let shading = smooth(
                solids,
                world.terrain_scales.iter().any(|(over, _)| *over == index),
            );
            section_clock.mark("smooth");
            let mut nozzle = 0;
            for (solid_index, (solid, shade)) in solids.iter().zip(&shading).enumerate() {
                let owner = facility_parts
                    .and_then(|parts| parts.owners.get(solid_index))
                    .copied()
                    .unwrap_or(0);
                // An art model replaces the shape, not what the original draws
                // about it: its engine flames and lamps.
                if replaced[index].contains(&owner)
                    && solid.flame.is_none()
                    && solid.sprite.is_none()
                {
                    continue;
                }
                let owner_model = facility_parts
                    .and_then(|parts| parts.children.get(owner.checked_sub(1)?))
                    .map(|placement| placement.model);
                let blast = owner_model.is_some_and(exploding);
                let [r, g, b] =
                    std::array::from_fn(|k| f32::from(solid.rgb[k]) / 255.0 * terrain_tint[k]);
                // In an object that gives off light, its coloured parts (fire, a beam) glow by
                // how saturated they are; grey debris stays as it is. It is lit by itself, so a
                // planet's shadow does not darken it.
                let glow = if glowing {
                    1.0 + (EMISSIVE - 1.0) * saturation([r, g, b])
                } else {
                    1.0
                };
                let shadow = if glowing { glow } else { shadow };
                let rgba = [r * shadow, g * shadow, b * shadow, 1.0];
                let point = |v: [i32; 3]| {
                    let p = v.map(|c| c as f32);
                    // Most batches have no coast to round: do not hash every corner.
                    if shift.is_empty() {
                        return p;
                    }
                    shift
                        .get(&v)
                        .map_or(p, |d| std::array::from_fn(|k| p[k] + d[k]))
                };
                if let (Some(sprite), [at]) = (&solid.sprite, &solid.views[..]) {
                    let is_star_direction = world.star.as_ref().is_some_and(|star| {
                        let a = point(*at);
                        let length = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt().max(1.0);
                        let dot = a[0] * star.direction[0]
                            + a[1] * star.direction[1]
                            + a[2] * star.direction[2];
                        dot / length > 0.9999
                    });
                    if blast {
                        // A fireball, not one more flat ring: the rings of the intro's blast
                        // are drawn as overlapping, soft-edged fire.
                        let place = point(*at);
                        // The sprite's size is in the original's pixels, each `z / 256` view units across.
                        let width =
                            (sprite.size.max(1) as f32 * at[2].max(256) as f32 / 256.0).max(1.0);
                        batch.flames.push(ffe_render::Flame {
                            a: place,
                            b: place,
                            width,
                            end: width,
                            core: [1.0, 0.7, 0.28],
                            edge: [0.6, 0.15, 0.03],
                            seed: (at[0] ^ at[1] ^ at[2]) as f32 * 0.001 % 97.0,
                            body: true,
                            ..Default::default()
                        });
                        // The fireball's own light, in HDR: it blooms and
                        // brightens whatever stands behind it.
                        batch.volumes.push(ffe_render::Volume {
                            kind: ffe_render::VolumeKind::Glow,
                            centre: place,
                            radius: width * 0.8,
                            colour: [1.0, 0.6, 0.22],
                            params: [0.0, 0.0, 1.4, 0.0],
                            ..Default::default()
                        });
                        // Thrown sparks, each worked out on the GPU.
                        batch.sparks.push(ffe_render::Sparks {
                            centre: place,
                            reach: width * 1.8,
                            colour: [1.0, 0.62, 0.2],
                            count: 64,
                            seed: (at[0] ^ at[1] ^ at[2]) as u32,
                            strength: 1.5,
                            life: 1.1,
                            gravity: [0.0; 3],
                        });
                        continue;
                    }
                    let glow_sprite =
                        light(sprite, point(*at), [r * glow, g * glow, b * glow], pixel);
                    if sprite.size == 0 && sprite.halo.is_some() && is_star_direction {
                        continue;
                    }
                    // A dot on a model with a size, a halo or a strong colour is a ship's
                    // or station's lamp; a plain pale pixel stays a point (a star).
                    let on_model = world.batch_models.get(index).is_some_and(Option::is_some);
                    let is_lamp = on_model
                        && !glowing
                        && (sprite.size > 0
                            || sprite.halo.is_some()
                            || saturation([r, g, b]) > 0.5);
                    batch.sprites.push(if is_lamp {
                        lamp(glow_sprite, pixel)
                    } else {
                        glow_sprite
                    });
                    continue;
                }
                // An engine plume: a flame from the nozzle, shaped by the air it exhausts into.
                if let (Some(plume), [a, b]) = (&solid.flame, &solid.views[..]) {
                    // Keep the turbulence phase attached to the nozzle as the camera moves.
                    let seed = ((index * 97 + nozzle * 19) % 101) as f32 * 0.97;
                    nozzle += 1;
                    let warm = |c: [u8; 3], k: f32| c.map(|v| f32::from(v) / 255.0 * k);
                    // The original's quads include their dark soft edges: the flame's bright body
                    // is narrower (the round glow at the nozzle more so).
                    let round = a == b;
                    let width = plume.widths[0] as f32
                        * if plume.body {
                            1.0
                        } else if round {
                            0.5
                        } else {
                            0.65
                        };
                    // Thick air near a planet's surface: 1 in the lower atmosphere, 0 in space.
                    let air = world
                        .local_atmosphere
                        .and_then(|(index, _)| world.atmospheres.get(index))
                        .map_or(0.0, |(_, shell)| {
                            let height = atmosphere_height(shell).clamp(0.0, 1.0);
                            (1.0 - height) * (1.0 - height)
                        });
                    let engine = plume.engine.with_pressure(air);
                    batch.flames.push(ffe_render::Flame {
                        a: point(*a),
                        b: point(*b),
                        width,
                        end: if round { width } else { plume.widths[1] as f32 },
                        core: warm(plume.core, if plume.body { 1.0 } else { 1.1 }),
                        edge: warm(plume.edge, if plume.body { 1.0 } else { 0.9 }),
                        seed,
                        body: plume.body,
                        engine,
                    });
                    // The engine's own light on the hull: a small local light at the nozzle,
                    // for the lit faces beside it (the plume's additive glow lights them too).
                    let thrust = ffe_render::Engine::fraction(engine.throttle);
                    let lit = matches!(
                        engine.state,
                        ffe_render::EngineState::Full
                            | ffe_render::EngineState::Boost
                            | ffe_render::EngineState::Damaged
                    );
                    if lit && !plume.body && !round && thrust > 0.0 {
                        let strength = (0.5 + thrust * 1.1) * (0.7 + air * 0.3);
                        let emission = if engine.state == ffe_render::EngineState::Boost {
                            [1.0, 0.38, 0.07]
                        } else {
                            [0.18, 0.48, 1.0]
                        };
                        local_lights.push(ffe_render::LocalLight {
                            position: point(*a),
                            radius: (width * 6.0).max(1.0),
                            colour: emission.map(|c| c * strength),
                            direction: None,
                        });
                    }
                    continue;
                }
                // A burning object's coloured faces and polygons are flames, and so are its
                // textured faces (the original's dithered fire-cloud bitmaps, whose holes would
                // show as square speckles), in their bitmap's warm colours: no straight edge or
                // texel of the original's shapes shows.
                if (burning || blast) && solid.views.len() >= 3 {
                    let fire = match &solid.texture {
                        Some(texture) => warm(&texture.slots),
                        None => (blast || saturation([r, g, b]) > 0.4).then_some([r, g, b]),
                    };
                    if let Some(fire) = fire {
                        batch.flames.push(fire_flame(&solid.views, fire));
                        continue;
                    }
                }
                // A complex polygon: each loop filled on its plane.
                if let Some(loops) = &solid.outline {
                    let front = fill_outline(&solid.views, loops);
                    if root.is_some_and(|model| model.model == crate::front_end::MODEL_FIRST) {
                        extrude_intro_outline(solid, loops, &front, rgba, &mut batch.triangles);
                    }
                    for (corners, _) in front {
                        let positions = corners.map(point);
                        batch.triangles.push(ffe_render::Triangle {
                            positions,
                            colours: [rgba; 3],
                            texture: pad.and_then(|placement| pavement(placement, positions)),
                            fire: None,
                            normals: None,
                        });
                    }
                    continue;
                }
                // Lines and curves about one of the original's pixels wide.
                if solid.path || solid.views.len() == 2 {
                    if owner
                        .checked_sub(1)
                        .and_then(|child| facility_parts?.children.get(child))
                        .is_some_and(|placement| {
                            placement.model == crate::modern_station::GLASS_DOME
                        })
                    {
                        let edges = dome_edges.entry(owner - 1).or_default();
                        for pair in solid.views.windows(2) {
                            let mut edge = [pair[0], pair[1]];
                            edge.sort_unstable();
                            if edge[0] != edge[1] {
                                edges.insert(edge);
                            }
                        }
                        continue;
                    }
                    for pair in solid.views.windows(2) {
                        let ends = [point(pair[0]), point(pair[1])];
                        batch.lines.push(ffe_render::Line {
                            positions: ends,
                            colour: rgba,
                            width: pixel,
                        });
                    }
                    continue;
                }
                // A face: a fan from its first corner. With smooth shading each corner's colour
                // (or, for a texture, its brightness) takes the corner's factor.
                if let [first, rest @ ..] = &solid.views[..] {
                    let texture = texture_of(solid, world.bodies.contains(&index));
                    // A terrain detail texture is tinted by the face's colour (twice it: the
                    // texture's mean is one half); every other texture shows as it is.
                    let terrain_detail = texture.as_ref().is_some_and(|(_, _, _, colour)| *colour)
                        && solid.texture.as_ref().is_some_and(|t| t.record.is_none())
                        && world.bodies.contains(&index)
                        && solid
                            .texture
                            .as_ref()
                            .is_some_and(|t| terrain_bitmap(t.bitmap & 0xfff));
                    let base = if terrain_detail {
                        // The hillside texture is lightest where the faces mostly sample it
                        // (its beach and snow bands), so it takes a lower gain than the plains.
                        let gain = match solid.texture.as_ref().map(|t| t.bitmap & 0xfff) {
                            Some(94) => 1.5,
                            _ => 2.0,
                        };
                        [rgba[0] * gain, rgba[1] * gain, rgba[2] * gain, 1.0]
                    } else if texture.is_some() {
                        [shadow, shadow, shadow, 1.0]
                    } else {
                        rgba
                    };
                    let corner = |k: usize| match shade {
                        Some(factors) => {
                            let f = factors[k];
                            [base[0] * f, base[1] * f, base[2] * f, 1.0]
                        }
                        None => base,
                    };
                    for (k, pair) in rest.windows(2).enumerate() {
                        let mut positions = [point(*first), point(pair[0]), point(pair[1])];
                        let material = texture
                            .as_ref()
                            .map(|(map, palette, uv, colour)| ffe_render::FaceTexture {
                                map: *map,
                                palette: *palette,
                                uvs: [uv[0], uv[k + 1], uv[k + 2]],
                                colour: *colour,
                                field: [0.0; 3],
                                terrain_z: [0.0; 3],
                            })
                            .or_else(|| pad.and_then(|placement| pavement(placement, positions)));
                        let mut colours = [corner(0), corner(k + 1), corner(k + 2)];
                        let mut material = material;
                        let mut normals = None;
                        // Legacy terrain bitmap coordinates are assigned per
                        // face. Their pattern follows the tessellation as the
                        // camera turns. Keep Modern's fallback in planet space.
                        if world.bodies.contains(&index)
                            && solid.texture.as_ref().is_some_and(|t| {
                                t.record.is_none() && terrain_bitmap(t.bitmap & 0xfff)
                            })
                        {
                            if let Some(pose) = world.batch_models.get(index).and_then(|pose| *pose)
                            {
                                material = Some(ffe_render::FaceTexture::orbital_ground(
                                    positions.map(|point| terrain_detail_uv(pose, point)),
                                ));
                                colours = colours.map(|c| [c[0], c[1], c[2], 1.0]);
                                if texture.is_some() {
                                    let [r, g, b] =
                                        surface_palette(solid).map(|c| f32::from(c) / 255.0);
                                    colours = [[
                                        r * terrain_tint[0],
                                        g * terrain_tint[1],
                                        b * terrain_tint[2],
                                        1.0,
                                    ]; 3];
                                }
                            }
                        }
                        if let Some((pose, map, skin)) =
                            planet_maps[index].as_ref().filter(|_| !has_indexed_globe)
                        {
                            let (uvs, shades) = planet_material(
                                *pose,
                                positions,
                                world
                                    .lights
                                    .iter()
                                    .find(|(batch, _)| *batch == index)
                                    .map(|(_, light)| *light),
                            );
                            material = Some(ffe_render::FaceTexture {
                                map: *map,
                                palette: 0,
                                uvs,
                                colour: true,
                                field: [0.0; 3],
                                terrain_z: [0.0; 3],
                            });
                            // FFED3D's colourise settings act on the terrain's RGB nibbles.
                            let tint = if skin.colourise {
                                solid.rgb.map(|channel| {
                                    let nibble = f32::from(channel >> 4);
                                    ((nibble * skin.col_mult as f32 / skin.col_div.max(1) as f32
                                        + skin.col_add as f32)
                                        / 255.0)
                                        .clamp(0.0, 1.0)
                                })
                            } else {
                                [1.0; 3]
                            };
                            colours = shades.map(|shade| {
                                [tint[0] * shade, tint[1] * shade, tint[2] * shade, 1.0]
                            });
                        }
                        if let Some(patch) = &near_surface {
                            let land = land_face(solid);
                            let vertices = [*first, pair[0], pair[1]];
                            let rgb = surface_palette(solid);
                            // Near the shore the face shows both land and sea, split where its
                            // corners' smoothed landness crosses zero.
                            let field = vertices.map(|v| {
                                coast_field.get(&v).copied().unwrap_or(if sea_face(solid) {
                                    -1.0
                                } else {
                                    1.0
                                })
                            });
                            let coast_face = field.iter().any(|f| f.abs() < 0.9);
                            if sea_face(solid) {
                                colours = std::array::from_fn(|k| {
                                    let [_, green, blue] = vertex_colour(vertices[k], true, rgb);
                                    let shallow = green.max(blue);
                                    let frozen = snow_cover(
                                        patch.local_direction(positions[k])[1],
                                        patch.climate,
                                    );
                                    let water = [
                                        0.025 + 0.047 * shallow,
                                        0.09 + 0.22 * shallow,
                                        0.16 + 0.19 * shallow,
                                    ];
                                    let tint: [f32; 3] = std::array::from_fn(|i| {
                                        (water[i] + ([0.52, 0.66, 0.73][i] - water[i]) * frozen)
                                            * terrain_tint[i]
                                    });
                                    [tint[0], tint[1], tint[2], 1.0 - frozen]
                                });
                                // The original's sea is bathymetry, with no level surface.
                                // Keep the seabed drawn under the water so the coast stays
                                // closed where the two meet, then draw the sea itself at sea
                                // level, carrying its depth over that bed to the shader.
                                if !streamed_land {
                                    batch.triangles.push(ffe_render::Triangle {
                                        positions,
                                        colours: colours
                                            .map(|c| [c[0] * 0.5, c[1] * 0.5, c[2] * 0.5, 1.0]),
                                        texture: None,
                                        fire: None,
                                        normals: None,
                                    });
                                }
                                let (surface, depth) = patch.sea_surface(positions);
                                positions = surface;
                                let centre = patch.shell.centre.map(|v| v as f32);
                                normals = Some(positions.map(|p| {
                                    let outward = std::array::from_fn(|i| p[i] - centre[i]);
                                    let length = planet_dot(outward, outward).sqrt().max(1.0);
                                    outward.map(|v| v / length)
                                }));
                                let mut water = patch.ground.material(
                                    positions,
                                    coast_face.then_some(field),
                                    true,
                                );
                                if !coast_face {
                                    water.field = depth;
                                }
                                material = Some(water);
                            } else if land {
                                let coast = vertices.map(|p| shore.contains(&p));
                                colours = std::array::from_fn(|k| {
                                    let source = vertex_colour(vertices[k], false, rgb);
                                    let local = patch.local_direction(positions[k]);
                                    let (mut tint, wet) = land_cover(local, patch.climate.seed);
                                    if !patch.climate.vegetation {
                                        tint = source;
                                    }
                                    let snow = patch.land_snow(positions[k], local[1]);
                                    let beach = coast[k] && !coast_face;
                                    if beach && tint[2] < 0.40 {
                                        tint = [0.59, 0.48, 0.30];
                                    }
                                    let relief = source.into_iter().fold(0.0, f32::max);
                                    let gain = 0.64 + 0.55 * relief.clamp(0.18, 0.85);
                                    // Snow is reflective, but the legacy light gain can
                                    // push its entire palette above display white. Keep
                                    // the star's colour and the terrain's relief in it.
                                    let snow_gain = (0.50 + 0.43 * relief) / snow_light;
                                    let tint: [f32; 3] = std::array::from_fn(|i| {
                                        let soil = tint[i] * gain;
                                        let ice = [0.59, 0.64, 0.69][i] * snow_gain;
                                        (soil + (ice - soil) * snow) * terrain_tint[i]
                                    });
                                    let growth = if patch.climate.vegetation && !beach {
                                        let green = (source[1] - source[0].max(source[2])).max(0.0);
                                        wet.max((green * 2.8).min(0.9)) * (1.0 - snow)
                                    } else {
                                        0.0
                                    };
                                    [tint[0], tint[1], tint[2], growth]
                                });
                                material = Some(patch.ground.material(
                                    positions,
                                    coast_face.then_some(field),
                                    false,
                                ));
                                let foliage = std::array::from_fn(|i| {
                                    [0.093, 0.21, 0.073][i] * terrain_tint[i]
                                });
                                if !streamed_land {
                                    flora_ground.as_ref().unwrap().collect_flora(
                                        positions,
                                        [[0.0; 3]; 3],
                                        colours.iter().map(|c| c[3]).sum::<f32>() / 3.0,
                                        field,
                                        &settlements,
                                        foliage,
                                        &mut flora,
                                        None,
                                    );
                                }
                            }
                        }
                        if let Some((ground, _, _)) = &bare_ground {
                            if land_face(solid) {
                                let rgb = surface_palette(solid);
                                colours = [*first, pair[0], pair[1]].map(|v| {
                                    let [r, g, b] = vertex_colour(v, false, rgb);
                                    [
                                        r * terrain_tint[0],
                                        g * terrain_tint[1],
                                        b * terrain_tint[2],
                                        0.0,
                                    ]
                                });
                                material = Some(ground.material(positions, None, false));
                                if !streamed_land && !sea_face(solid) {
                                    let scatter = flora_ground.as_ref().unwrap();
                                    let stone = if scatter.plants {
                                        [0.12, 0.23, 0.11]
                                    } else {
                                        std::array::from_fn(|k| {
                                            colours.iter().map(|c| c[k]).sum::<f32>() / 3.0
                                        })
                                    };
                                    scatter.collect_flora(
                                        positions,
                                        [[0.0; 3]; 3],
                                        0.17,
                                        [1.0; 3],
                                        &settlements,
                                        stone,
                                        &mut flora,
                                        None,
                                    );
                                }
                            }
                        }
                        if let Some((shell, climate)) = orbital {
                            let custom = texture.as_ref().is_some_and(|(_, _, _, colour)| *colour);
                            if (!custom || terrain_detail)
                                && solid
                                    .texture
                                    .as_ref()
                                    .is_none_or(|source| source.record.is_none())
                            {
                                let rgb = surface_palette(solid);
                                let vertices = [*first, pair[0], pair[1]];
                                let (ground, tint) = orbital_material(
                                    shell,
                                    climate,
                                    vertices.map(|p| vertex_colour(p, sea_face(solid), rgb)),
                                    sea_face(solid),
                                    vertices.map(|p| shore.contains(&p)),
                                    positions,
                                );
                                material = Some(ground);
                                colours = tint;
                            }
                        }
                        if std::env::var_os("FFE_KIND_DEBUG").is_some() && near_surface.is_some() {
                            let paint = match &material {
                                None => [0.0, 1.0, 1.0, 1.0],
                                Some(f) if f.map == u32::MAX - 7 => [1.0, 0.0, 0.0, 1.0],
                                Some(f) if f.map == u32::MAX - 3 => match f.palette {
                                    2 => [0.0, 0.6, 0.0, 1.0],
                                    3 => [1.0, 1.0, 0.0, 1.0],
                                    4 => [1.0, 1.0, 1.0, 1.0],
                                    _ => [0.0, 0.0, 1.0, 1.0],
                                },
                                Some(f) if f.map >= u32::MAX - 11 && f.map <= u32::MAX - 10 => {
                                    [1.0, 0.0, 1.0, 1.0]
                                }
                                Some(_) => [0.5, 0.5, 0.5, 1.0],
                            };
                            colours = [paint; 3];
                            material = None;
                        }
                        // A settlement face carries its own lamps and windows.
                        if let Some(face) = lamps.and_then(|lamps| lamps.get(solid_index)?.as_ref())
                        {
                            let at = |i: usize| face.coordinates[i];
                            material = Some(ffe_render::FaceTexture::settlement(
                                face.kind,
                                [at(0), at(k + 1), at(k + 2)],
                                face.seed,
                            ));
                        }
                        if !streamed_land {
                            batch.triangles.push(ffe_render::Triangle {
                                positions,
                                colours,
                                texture: material,
                                fire: None,
                                normals,
                            });
                        }
                    }
                }
            }
            section_clock.mark("solids_loop");
            if let Some(root) = root.filter(|placement| placement.facility) {
                if let Some((parts, geometry)) = facility_parts
                    .and_then(|parts| parts.geometry.as_ref().map(|geometry| (parts, geometry)))
                {
                    let start = batch.triangles.len();
                    if matches!(geometry, crate::modern_station::Geometry::Surface { .. }) {
                        batch.daylight = world
                            .star
                            .as_ref()
                            .map(|star| {
                                let up = root.rows[1];
                                let elevation = planet_dot(up, star.direction)
                                    / planet_dot(up, up).sqrt().max(1e-6);
                                crate::modern_weather::smooth(-0.14, 0.21, elevation)
                            })
                            .or(batch.daylight);
                    }
                    let night = 1.0
                        - crate::modern_weather::smooth(0.04, 0.42, batch.daylight.unwrap_or(1.0));
                    section_clock.mark("facility_prep");
                    crate::modern_station::draw(
                        *root,
                        geometry,
                        &parts.children,
                        &available[index],
                        &mut batch.triangles,
                        &mut batch.meshes,
                        &mut cache.pavement,
                        interior_cargo
                            .as_ref()
                            .map(|(cargo, first)| (cargo.as_ref(), *first)),
                        &mut local_lights,
                        night,
                    );
                    section_clock.mark("station_draw");
                    drift_pads(&mut batch.triangles[start..], parts.cover);
                    section_clock.mark("drift_pads");
                    if let crate::modern_station::Geometry::Surface {
                        pads,
                        pavement: Some(pavement),
                        ..
                    } = geometry
                    {
                        crate::modern_station::pad_lights(
                            *root,
                            pads,
                            pavement.hexagonal,
                            night,
                            &mut local_lights,
                        );
                    }
                    if matches!(geometry, crate::modern_station::Geometry::Orbital { .. }) {
                        if let Some(entrance) = parts
                            .children
                            .iter()
                            .find(|child| child.model == crate::modern_station::ENTRANCE)
                        {
                            crate::modern_station::docking_lights(
                                *entrance,
                                &mut batch.triangles,
                                &mut local_lights,
                            );
                        }
                    }
                    section_clock.mark("pad_lights");
                    if let (
                        Some(ground),
                        crate::modern_station::Geometry::Surface {
                            pads, structures, ..
                        },
                    ) = (&foundation_ground, geometry)
                    {
                        for &(owner, bounds) in structures {
                            if available[index].contains(&owner) {
                                continue;
                            }
                            let placement = if owner == 0 {
                                *root
                            } else {
                                parts.children[owner - 1]
                            };
                            if crate::modern_station::foundation_model(placement.model) {
                                crate::modern_station::draw_foundation(
                                    *root,
                                    placement,
                                    bounds,
                                    pads,
                                    ground,
                                    &mut cache.foundations,
                                    &mut batch.triangles,
                                );
                            }
                        }
                    }
                }
                section_clock.mark("foundations");
                if let (
                    Some(maps),
                    Some(crate::modern_station::Geometry::Interior {
                        style,
                        alone,
                        channel,
                        way_out,
                    }),
                ) = (
                    interior_maps,
                    facility_parts.and_then(|parts| parts.geometry.as_ref()),
                ) {
                    cache.interiors.draw(
                        *root,
                        style,
                        *alone,
                        maps,
                        crate::enhancements::station_interiors::Extras {
                            cargo: interior_cargo
                                .as_ref()
                                .map(|(cargo, first)| (&**cargo, *first)),
                            signs: interior_signs,
                            live: channel.is_some(),
                        },
                        *way_out,
                        time,
                        &mut batch.triangles,
                        &mut batch.translucent_faces,
                        &mut local_lights,
                    );
                } else if root.model == ffe_core::lift::INTERIOR {
                    lift_cabin(root, wait_door, &mut batch);
                } else if root.model == ffe_core::lift::CAGE {
                    lift_cabin(
                        &Replacement {
                            animation_word: 0,
                            ..*root
                        },
                        None,
                        &mut batch,
                    );
                }
            }
            section_clock.mark("facility_root");
            if streamed_land {
                if let Some(ground) = &flora_ground {
                    tile_features(
                        ground,
                        near_surface.as_ref(),
                        &settlements,
                        &batch.meshes,
                        &mut flora,
                    );
                }
                if let (Some(patch), Some((_, rivers))) = (
                    &near_surface,
                    world.terrain_rivers.iter().find(|(over, _)| *over == index),
                ) {
                    for river in rivers {
                        let centre: [f32; 3] = std::array::from_fn(|k| {
                            (river.points[0][k] + river.points[1][k]) * 0.5
                        });
                        // A channel passes under a settlement's streets,
                        // yards and fields, not over them.
                        let built = !river.mapped
                            && flora_ground.as_ref().is_some_and(|ground| {
                                (0..=16).any(|step| {
                                    let along = step as f32 / 16.0;
                                    let [a, b] = river.points;
                                    ground.built_on(std::array::from_fn(|k| {
                                        a[k] + (b[k] - a[k]) * along
                                    }))
                                })
                            });
                        if centre[2] <= NEAR
                            || built
                            || (!river.mapped
                                && settlements.iter().any(|site| {
                                    let offset = std::array::from_fn(|k| centre[k] - site[k]);
                                    planet_dot(offset, offset)
                                        < (750.0 * patch.units_per_metre).powi(2)
                                }))
                        {
                            continue;
                        }
                        patch.river_ribbon(*river, &mut batch.triangles);
                    }
                }
            } else if let Some(patch) = &near_surface {
                patch.streams(solids, &shore, &settlements, &mut batch.triangles, true);
            }
            section_clock.mark("streamed_land_block");
            if let Some(ground) = &flora_ground {
                // An airless world has no plants to draw, so its stones take
                // the frame's room: the nearest 1,600 instead of 134.
                let rock_budget = if ground.airless {
                    1_600
                } else if ground.rocky {
                    134
                } else {
                    32
                };
                let scenery = scenery.map(|(models, maps)| (models, maps, &mut batch.meshes));
                let shadows = ground.draw_flora(
                    flora,
                    &mut batch.triangles,
                    [44, 48, 0, 112, rock_budget, 58, 480],
                    scenery,
                );
                batch.translucent_faces.extend(shadows);
                if !batch.meshes.is_empty() && batch.light.is_none() {
                    batch.light = replacement_light(world, index, 0);
                }
            }
            section_clock.mark("flora_block");
            if let Some(patch) = near_surface.as_ref().filter(|_| !streamed_land) {
                // The backing is its own batch, drawn just before the planet's, so every real
                // face is drawn over it whatever the depths.
                let near = [0.06, 0.16, 0.15];
                let day = daylight.unwrap_or(1.0);
                let far = std::array::from_fn(|k| {
                    f32::from(patch.shell.rgb[k]) / 255.0 * haze_glow[k] * (0.3 + 0.7 * day)
                });
                // At the radius the sky puts the horizon at (the original's sea is bathymetry, with
                // no level surface); the drawn ground covers it wherever it reaches.
                let lowest = patch.shell.radius as f32;
                let mut backing = Vec::new();
                if lowest.is_finite() {
                    patch.backing(lowest, near, far, solids, !shore.is_empty(), &mut backing);
                }
                if !backing.is_empty() {
                    ground_layers.push((
                        index,
                        ffe_render::Batch {
                            triangles: backing,
                            // The sky's own density: the backing meets the sky at the horizon.
                            fog: batch.fog.clone().map(|mut fog| {
                                fog.density /= GROUND_HAZE;
                                fog
                            }),
                            shadow_scale: batch.shadow_scale,
                            daylight: batch.daylight,
                            ..ffe_render::Batch::default()
                        },
                    ));
                }
            }
            section_clock.mark("near_surface_block");
            if let Some(parts) = facility_parts {
                use crate::modern_station::{Geometry, GlassDome, GLASS_DOME};
                if let Some(Geometry::Surface {
                    dome: Some(dome), ..
                }) = &parts.geometry
                {
                    for (child, &placement) in parts.children.iter().enumerate() {
                        if placement.model != GLASS_DOME {
                            continue;
                        }
                        let place = |p| crate::modern_station::point(placement, p);
                        let corners = std::array::from_fn(|i| {
                            place(std::array::from_fn(|k| dome.bounds[(i >> k) & 1][k] as f32))
                        });
                        let visible = view_bounds_visible(&corners, rows);
                        let span = std::array::from_fn(|k| corners[7][k] - corners[0][k]);
                        if visible
                            || planet_dot(placement.origin, placement.origin)
                                < planet_dot(span, span)
                        {
                            let day = world.star.as_ref().map_or(0.0, |star| {
                                let up = placement.rows[1];
                                crate::modern_weather::smooth(
                                    -0.12,
                                    0.12,
                                    planet_dot(up, star.direction)
                                        / planet_dot(up, up).sqrt().max(1.0e-6),
                                )
                            });
                            greenhouse_lamps(dome, placement, day, &mut local_lights, &mut batch);
                        }
                        if available[index].contains(&(child + 1)) {
                            continue;
                        }
                        if visible {
                            greenhouse(
                                dome,
                                place,
                                daylight.unwrap_or(1.0),
                                world.star.as_ref().map(|star| star.direction),
                                &mut batch,
                            );
                        }
                    }
                }
                for (child, edges) in dome_edges {
                    let sun = world.star.as_ref().map(|star| star.direction);
                    let day = daylight.unwrap_or(1.0);
                    let placement = parts.children[child];
                    match &parts.geometry {
                        Some(Geometry::Surface {
                            dome: Some(dome), ..
                        }) => greenhouse(
                            dome,
                            |p| crate::modern_station::point(placement, p),
                            day,
                            sun,
                            &mut batch,
                        ),
                        _ => greenhouse(&GlassDome::from_edges(edges), |p| p, day, sun, &mut batch),
                    }
                }
            }
            if let Some((_, fog)) = fogs.iter().find(|(over, _)| *over == index) {
                let toward_star = world
                    .lights
                    .iter()
                    .find(|(over, _)| *over == index)
                    .and_then(|(_, v)| {
                        let v = v.map(|c| c as f32);
                        let length = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
                        (length > 0.0).then(|| v.map(|c| -c / length))
                    });
                fog_faces(&mut batch, *fog, toward_star);
            }
            section_clock.object(index, solids.len(), object_clock);
            batch
        })
        .collect();
    section_clock.mark("world batches");
    // FFED3D's replacement models: replace an object's batch with its `.X` mesh in the same
    // view-space placement. One `.X` unit is 10,000 of the original's (scaled) model units.
    let mut authored_batches = Vec::new();
    for (index, owner, placement, tris, visible) in replacements {
        let Some(models) = cache.models.as_mut() else {
            continue;
        };
        let lift = world.facility_parts.get(&index).is_some_and(|parts| {
            matches!(parts.geometry, Some(crate::modern_station::Geometry::Lift))
        });
        // enhancement-27 builds the whole interior itself.
        if world.facility_parts.get(&index).is_some_and(|parts| {
            matches!(
                parts.geometry,
                Some(crate::modern_station::Geometry::Interior { .. })
            )
        }) {
            continue;
        }
        // The lift's door leaves have a texture of the game's own.
        let door = lift
            && matches!(
                placement.model,
                crate::modern_doors::CAGE | crate::modern_doors::INNER_DOOR
            );
        let ship_skin = world.batch_ship_skins.get(&index).filter(|_| owner == 0);
        let ship = owner == 0
            && !placement.facility
            && (crate::ships::FIRST_SHIP..=crate::ships::LAST_SHIP).contains(&placement.model);
        let (skin, ship_material) = if ship {
            use crate::ffed3d::ShipSkin;
            let choice = ship_skin.copied().unwrap_or(ShipSkin::PreviewSlot(0));
            let limit = if matches!(choice, ShipSkin::Player(_) | ShipSkin::PlayerSlot(_))
                || world.ship_preview
            {
                4096
            } else {
                distance_texture_tier(placement.origin)
            };
            models.ship_surface(placement.model, choice, limit)
        } else {
            (
                models.skin(
                    placement.model,
                    if placement.model == 235 {
                        u32::from(placement.animation_word)
                    } else {
                        0
                    },
                ),
                None,
            )
        };
        let skin = if door {
            Some(crate::modern_door_art::dim_door())
        } else {
            skin
        };
        let emission = (placement.facility || intro_town(world, index))
            .then(|| models.emission(placement.model))
            .flatten();
        if let (
            Some(ground),
            Some(root),
            Some(batch),
            Some(crate::modern_station::Geometry::Surface { pads, .. }),
        ) = (
            &foundation_ground,
            world.batch_models[index].filter(|root| root.facility && !world.ship_preview),
            batches.get_mut(index).filter(|_| visible),
            world
                .facility_parts
                .get(&index)
                .and_then(|parts| parts.geometry.as_ref()),
        ) {
            if crate::modern_station::foundation_model(placement.model) {
                if let Some(bounds) = models.foundation_bounds(placement.model, tris) {
                    crate::modern_station::draw_foundation(
                        root,
                        placement,
                        bounds,
                        pads,
                        ground,
                        &mut cache.foundations,
                        &mut batch.triangles,
                    );
                }
            }
        }
        let Some(mesh) = models.mesh(placement.model) else {
            continue;
        };
        let fitted = lift
            .then(|| crate::modern_doors::lift_mesh(placement.model, mesh))
            .flatten();
        let mesh = fitted.as_ref().unwrap_or(mesh);
        let port = world
            .batch_models
            .get(index)
            .and_then(Option::as_ref)
            .filter(|root| {
                root.facility
                    && !world.ship_preview
                    && world.facility_parts.get(&index).is_some_and(|parts| {
                        matches!(
                            parts.geometry,
                            Some(crate::modern_station::Geometry::Surface { .. })
                        )
                    })
                    && crate::modern_station::above_ground_structure(placement.model)
            });
        if let (Some(port), Some(batch)) = (port, batches.get_mut(index)) {
            // Child meshes can be scaled by powers of two. Size the lights in
            // site units and ignore fixed-point error in the orientation rows.
            let exponent = planet_dot(placement.rows[1], placement.rows[1])
                .sqrt()
                .log2()
                .round() as i32;
            let scale = 2.0_f32.powi(exponent.clamp(-16, 16));
            let layout = cache
                .building_lights
                .entry((placement.model, exponent))
                .or_insert_with(|| {
                    crate::modern_building_lights::BuildingLights::new(
                        mesh,
                        tris.scale.map(|v| v * scale),
                        tris.offset.map(|v| v * scale),
                        skin.as_ref(),
                        emission.is_some(),
                    )
                });
            let night = world.star.as_ref().map_or(1.0, |star| {
                let elevation = planet_dot(port.rows[1], star.direction);
                ((0.15 - elevation) / 0.24).clamp(0.0, 1.0)
            });
            layout.draw(
                batch,
                &mut local_lights,
                placement.origin,
                placement.rows.map(|row| row.map(|v| v / scale)),
                placement.model.wrapping_mul(0x9e3779b9) ^ owner as u32,
                night,
                time,
            );
        }
        if !visible {
            continue;
        }
        // The AdTek boards by a port's pads welcome the traveller to it.
        if placement.model == ADTEK_BOARD {
            let banner = world
                .facility_parts
                .get(&index)
                .and_then(|parts| parts.banner.as_ref());
            if let (Some(banner), Some(batch)) = (banner, batches.get_mut(index)) {
                let at = colour_maps
                    .iter()
                    .position(|known| known.id == banner.id)
                    .unwrap_or_else(|| {
                        colour_maps.push(banner.clone());
                        colour_maps.len() - 1
                    });
                batch
                    .translucent_faces
                    .extend(board_faces(&placement, &tris, at as u32));
            }
        }
        let landscaping = world
            .batch_models
            .get(index)
            .and_then(Option::as_ref)
            .filter(|port| {
                port.facility && port.model == 86 && matches!(placement.model, 273..=280 | 282)
            });
        // Keep authored skins eligible for close-view sampling. Landscaping
        // combines its own colour atlas with separately tiled materials.
        let skin = skin.map(|mut skin| {
            if landscaping.is_none() && skin.width.max(skin.height) > ffe_render::MAP_SIZE {
                skin.id |= ffe_render::LARGE_MAP;
                if matches!(
                    ship_skin,
                    Some(
                        crate::ffed3d::ShipSkin::Player(_) | crate::ffed3d::ShipSkin::PlayerSlot(_)
                    )
                ) {
                    skin.id |= ffe_render::PLAYER_SHIP_MAP;
                }
            }
            skin
        });
        let map = skin.map(
            |skin| match colour_maps.iter().position(|known| known.id == skin.id) {
                Some(index) => index as u32,
                None => {
                    colour_maps.push(skin);
                    (colour_maps.len() - 1) as u32
                }
            },
        );
        let emission =
            emission.map(
                |map| match colour_maps.iter().position(|known| known.id == map.id) {
                    Some(index) => index as u32,
                    None => {
                        colour_maps.push(map);
                        (colour_maps.len() - 1) as u32
                    }
                },
            );
        let ship_material = ship_material.map(|maps| {
            maps.map(|map| {
                if let Some(index) = colour_maps.iter().position(|known| known.id == map.id) {
                    index
                } else {
                    colour_maps.push(map);
                    colour_maps.len() - 1
                }
            })
        });
        // Animated, translucent and separately emissive models retain the
        // existing draw path. City tiles are opaque, fixed authored meshes
        // and stay on the GPU: a starport city places hundreds of small ones,
        // far too many to rebuild face by face each frame. Small ones join
        // them only once the batch has used up the renderer's draw-order
        // layers, so overlapping surfaces resolve as they do face by face.
        if let (Some(map), Some(batch)) = (map, batches.get_mut(index)) {
            if placement.facility
                && !world.ship_preview
                && !matches!(placement.model, 227 | 234 | 236)
                && emission.is_none()
                && (mesh.triangles.len() >= 512 || batch.triangles.len() >= ffe_render::LAYERS)
            {
                let key = (placement.model, landscaping.is_some());
                if let Some(mesh) = cache.retained_meshes.entry(key).or_insert_with(|| {
                    retain_mesh(mesh, &placement, &tris, landscaping, quality.occlusion)
                }) {
                    batch.meshes.push(ffe_render::MeshInstance {
                        mesh: mesh.clone(),
                        rows: placement.rows,
                        origin: placement.origin,
                        map,
                        landscaping: landscaping.map(|_| [0; 2]),
                        opacity: 1.0,
                        shadow_only: false,
                        woodland: None,
                        geology: None,
                        relief_weight: 0.0,
                        windows: 0,
                        indices: None,
                    });
                    if owner == 0 || batch.light.is_none() {
                        batch.light = replacement_light(world, index, placement.model);
                    }
                    continue;
                }
            }
        }
        let mut offscreen = Vec::new();
        // The Elite II intro's buildings are painted over its ground: stand them on it.
        let intro = intro_town(world, index)
            && crate::modern_station::above_ground_structure(placement.model);
        let authored = emission.is_some()
            && batches
                .get(index)
                .is_some_and(|batch| batch.facility.is_some());
        if authored {
            // A facility's emission map gets a batch of its own: collect the
            // new faces there, not in the object's own list.
            let mut triangles = Vec::with_capacity(mesh.triangles.len());
            replacement_triangles_into(
                mesh,
                &placement,
                map,
                &tris,
                world.ship_preview,
                landscaping,
                rows,
                &mut offscreen,
                &mut triangles,
            );
            let triangles = if intro {
                intro_mesh::above_ground(triangles, placement.origin, placement.rows[1])
            } else {
                triangles
            };
            if let Some(batch) = batches.get_mut(index) {
                batch.shadow_geometry.extend(offscreen);
                if let (Some(emission_map), Some(mut facility)) = (emission, batch.facility) {
                    facility.emission_map = Some(emission_map);
                    authored_batches.push((
                        index,
                        ffe_render::Batch {
                            triangles,
                            light: replacement_light(world, index, placement.model),
                            fog: batch.fog.clone(),
                            shadow_scale: batch.shadow_scale,
                            depth_scale: batch.depth_scale,
                            daylight: batch.daylight,
                            facility: Some(facility),
                            ..ffe_render::Batch::default()
                        },
                    ));
                }
            }
        } else {
            // The common path: build straight into the object's own list, so the
            // faces are not made in one Vec and then copied into another.
            let mut triangles = batches
                .get_mut(index)
                .map_or_else(Vec::new, |batch| std::mem::take(&mut batch.triangles));
            triangles.reserve(mesh.triangles.len());
            let start = triangles.len();
            replacement_triangles_into(
                mesh,
                &placement,
                map,
                &tris,
                world.ship_preview,
                landscaping,
                rows,
                &mut offscreen,
                &mut triangles,
            );
            if let Some([surface, glow]) = ship_material {
                for texture in triangles[start..]
                    .iter_mut()
                    .filter_map(|face| face.texture.as_mut())
                {
                    *texture = texture.with_ship_material(surface, glow);
                }
            }
            if intro {
                let fresh = triangles.split_off(start);
                triangles.extend(intro_mesh::above_ground(
                    fresh,
                    placement.origin,
                    placement.rows[1],
                ));
            }
            let had_offscreen = !offscreen.is_empty();
            if let Some(batch) = batches.get_mut(index) {
                batch.triangles = triangles;
                batch.shadow_geometry.extend(offscreen);
                if (batch.triangles.len() > start || had_offscreen)
                    && (owner == 0 || batch.light.is_none())
                {
                    batch.light = replacement_light(world, index, placement.model);
                }
            }
        }
    }
    section_clock.mark("replacements");
    let flare_visibility = |star: &Star| {
        if star.seen >= 0.02 && star_screen(star, &projection).is_some() {
            unblocked(world, star, &batches)
        } else {
            0.0
        }
    };
    section_clock.mark("batches");
    let primary_glare = stellar_batches
        .is_empty()
        .then(|| {
            world.star.as_ref().map(attenuate_star).map(|star| {
                let visibility = flare_visibility(&star);
                (star, visibility)
            })
        })
        .flatten();
    let stellar_glare: Vec<_> = stellar_batches
        .iter()
        .map(|(_, star)| flare_visibility(star))
        .collect();
    // The planet whose air the eye is in: its ground, plants, ports and towns
    // share one depth buffer, so nothing without depth may be drawn between them.
    let ground = world
        .local_atmosphere
        .and_then(|(local, _)| world.atmospheres.get(local))
        .map(|(over, _)| *over)
        .filter(|&over| batches.get(over).is_some_and(|b| b.depth_scale > 0.0));
    let mut batches = arrange_batches(
        batches,
        ground_layers,
        authored_batches,
        ground,
        &world.bodies,
        &[world.glowing.as_slice(), &world.burning].concat(),
    );
    let mut pad_numbers = batches
        .iter_mut()
        .flat_map(|batch| &mut batch.triangles)
        .filter_map(|face| face.texture.as_mut())
        .filter(|texture| texture.map == ffe_render::FaceTexture::PAD_NUMBER)
        .peekable();
    if pad_numbers.peek().is_some() {
        static NUMBERS: std::sync::OnceLock<ffe_render::ColourMap> = std::sync::OnceLock::new();
        let atlas = NUMBERS.get_or_init(|| {
            // Signed-distance masks for 00–99 and BAY, baked from AllertaStencil-Regular.ttf.
            let (width, height, rgba) =
                crate::ffed3d::decode_png(include_bytes!("../assets/pad-numbers.png"))
                    .expect("embedded pad number atlas");
            ffe_render::ColourMap {
                id: (16 << 40) | ffe_render::LARGE_MAP,
                width,
                height,
                rgba: rgba.into(),
            }
        });
        colour_maps.push(atlas.clone());
        let palette = colour_maps.len() as u32;
        for texture in pad_numbers {
            texture.palette = palette;
        }
    }
    let preview_layers = world.port_preview.as_ref().and_then(|preview| {
        let maps = preview.concrete.as_ref()?;
        let first = u16::try_from(colour_maps.len()).ok()?;
        let second = first.checked_add(1)?;
        colour_maps.extend(maps.iter().cloned());
        Some((first, second))
    });
    let imperfections = batches
        .iter()
        .flat_map(|batch| &batch.triangles)
        .any(|face| {
            face.texture.is_some_and(|texture| {
                ffe_render::FaceTexture::is_concrete(texture.map) && texture.terrain_z[0] < 0.0
            })
        })
        .then(|| {
            static ATLAS: std::sync::OnceLock<ffe_render::ColourMap> = std::sync::OnceLock::new();
            let index = colour_maps.len();
            colour_maps.push(
                ATLAS
                    .get_or_init(|| {
                        let (width, height, rgba) = crate::ffed3d::decode_png(include_bytes!(
                            "../assets/port-imperfections.png"
                        ))
                        .expect("embedded port imperfections");
                        ffe_render::ColourMap {
                            id: (0x505 << 40) | ffe_render::LARGE_MAP | ffe_render::SURFACE_DETAIL,
                            width,
                            height,
                            rgba: rgba.into(),
                        }
                    })
                    .clone(),
            );
            ((index + 1) * 1024) as f32
        });
    let mut surface_layers = [None; 9];
    let mut layers_for = |material: usize| {
        surface_layers[material].or_else(|| {
            let first = u16::try_from(colour_maps.len()).ok()?;
            let second = first.checked_add(1)?;
            colour_maps.extend(cache.surface(material)?);
            surface_layers[material] = Some((first, second));
            Some((first, second))
        })
    };
    if !world.terrain_meshes.is_empty() {
        let _ = layers_for(5);
        let _ = layers_for(8);
    }
    for batch in &mut batches {
        for mesh in &mut batch.meshes {
            if mesh.landscaping.is_some() {
                mesh.landscaping = layers_for(6)
                    .zip(layers_for(7))
                    .map(|((grass, _), (paving, _))| [grass, paving]);
            }
        }
        for triangle in &mut batch.triangles {
            let Some(texture) = &mut triangle.texture else {
                continue;
            };
            if texture.colour && texture.palette == u32::MAX {
                texture.palette = 0;
                if let (Some((grass, _)), Some((paving, _))) = (layers_for(6), layers_for(7)) {
                    *texture = texture.with_landscaping(grass, paving);
                }
                continue;
            }
            let material = match texture.map {
                n if n == u32::MAX - 5 => 0,
                u32::MAX => 1,
                n if n == u32::MAX - 7 => 5,
                // A concrete finish wears the same maps as plain pavement.
                n if ffe_render::FaceTexture::is_concrete(n) => 1,
                _ => continue,
            };
            texture.palette = 0;
            let preview = world
                .port_preview
                .as_ref()
                .filter(|_| material == 1 && texture.field[0] > 0.0);
            if let Some(preview) = preview {
                let scale = PORT_CONCRETE_TILE_METRES / preview.tile_metres;
                texture.uvs = texture.uvs.map(|uv| uv.map(|v| v * scale));
            }
            if material == 1 && texture.terrain_z[0] < 0.0 {
                if let Some(atlas) = imperfections {
                    texture.terrain_z = [texture.terrain_z[0] - atlas; 3];
                }
            }
            if let Some((colour, data)) =
                preview.and(preview_layers).or_else(|| layers_for(material))
            {
                *texture = texture.with_surface_maps(colour, data);
            }
        }
    }
    for (batch, root) in world.batch_models.iter().enumerate() {
        let parts = world.facility_parts.get(&batch);
        // The game's own interior has lamps of its own.
        if parts.is_some_and(|parts| {
            matches!(
                parts.geometry,
                Some(crate::modern_station::Geometry::Interior { .. })
            )
        }) {
            continue;
        }
        let children = parts.into_iter().flat_map(|parts| &parts.children);
        for placement in root.iter().chain(children) {
            if !placement.facility || !matches!(placement.model, 227 | 233 | 234 | 236) {
                continue;
            }
            if planet_dot(placement.origin, placement.origin) > 510_000.0_f32.powi(2) {
                continue;
            }
            for side in [-1.0, 1.0] {
                let position = std::array::from_fn(|i| {
                    placement.origin[i]
                        + placement.rows[0][i] * side * 20_000.0
                        + placement.rows[1][i] * 33_000.0
                        + placement.rows[2][i] * 42_000.0
                });
                local_lights.push(ffe_render::LocalLight {
                    position,
                    radius: 105_000.0,
                    colour: [0.28, 0.46, 0.64],
                    direction: None,
                });
            }
        }
    }
    local_lights.extend(window_lights(&batches, &colour_maps, daylight));
    let importance = |light: &ffe_render::LocalLight| {
        let distance = planet_dot(light.position, light.position).sqrt();
        light.colour.into_iter().fold(0.0, f32::max) * light.radius / (light.radius + distance)
    };
    local_lights.sort_by(|a, b| importance(b).total_cmp(&importance(a)));
    local_lights.truncate(ffe_render::MAX_LOCAL_LIGHTS);
    if let Some(bolt) = world.precipitation.and_then(|weather| weather.bolt(pixel)) {
        batches.push(bolt);
    }
    if !world.dust.is_empty() && world.local_atmosphere.is_none() {
        batches.push(dust(&world.dust, pixel));
    }
    let mut add_glare = |star: &Star, visible: f32| {
        if star.seen < 0.02 || star_screen(star, &projection).is_none() {
            return;
        }
        let low = stellar_transmission(world, star);
        let open = Star {
            seen: star.seen * visible,
            rgb: scaled(star.rgb, low),
            ..star.clone()
        };
        batches.push(flare(&open, low, width, &projection));
    };
    if stellar_batches.is_empty() {
        // Worlds that supply only a light retain the unlayered photosphere.
        if let Some((star, visible)) = primary_glare {
            add_glare(&star, visible);
            batches.insert(0, core(&star, pixel, &projection));
        }
    } else {
        for ((_, star), visible) in stellar_batches.iter().zip(stellar_glare) {
            add_glare(star, visible);
        }
    }
    // FFED3D's 3-D console, drawn last but depth-tested against the models: it is nearer than
    // the world, so it hides what is behind it and the models in front of it stay visible, and
    // its transparent parts (the texture's holes, and the mesh's gaps) let the world through.
    if world.panel {
        if let Some(panel) = panel {
            if !panel.faces.is_empty() {
                let map = match colour_maps
                    .iter()
                    .position(|known| known.id == panel.texture.id)
                {
                    Some(index) => index as u32,
                    None => {
                        colour_maps.push(panel.texture.clone());
                        (colour_maps.len() - 1) as u32
                    }
                };
                batches.push(ffe_render::Batch {
                    triangles: panel
                        .faces
                        .iter()
                        .map(|face| ffe_render::Triangle {
                            positions: face.positions,
                            colours: [face.colour; 3],
                            texture: Some(ffe_render::FaceTexture {
                                map,
                                palette: 0,
                                uvs: face.uvs,
                                colour: true,
                                field: [0.0; 3],
                                terrain_z: [0.0; 3],
                            }),
                            fire: None,
                            normals: None,
                        })
                        .collect(),
                    ..ffe_render::Batch::default()
                });
            }
        }
    }
    // The buildings and craft take the sky's and the city's light, not only the star's.
    if let Some(environment) = environment {
        for batch in &mut batches {
            if batch
                .light
                .is_some_and(|light| (light.ship || light.building) && light.hull.is_none())
            {
                batch.environment = Some(environment);
            }
        }
    }
    batches.extend(world.title.iter().cloned());
    if !world.overlay.lines.is_empty() || !world.overlay.glows.is_empty() {
        batches.push(view_overlay(&world.overlay, pixel));
    }
    section_clock.mark("glare to end");
    section_clock.report();
    ffe_render::Scene {
        width: width as u32,
        height: height as u32,
        background: Some(background),
        projection,
        batches,
        maps,
        palettes,
        colour_maps,
        local_lights,
        secondary_stars: secondary_starlight(world),
        surface_shadow: surface_shadow(world),
        water: water_material(world, local_weather, daylight, haze_glow),
        shadow_sun: world
            .star
            .as_ref()
            .filter(|star| horizon_visibility(world, star) > 0.02)
            .map(|star| star.direction),
        bloom: if quality.bloom { BLOOM } else { 0.0 },
        time,
        sky: world.sky.as_ref().map(|sky| ffe_render::Sky {
            rows: sky.rows,
            key: sky.key,
            stars: sky.stars,
            seed: SKY_SEED,
            star_motion: world.overlay.star_motion,
            lenses: crate::modern_rift::lenses(
                world.volumes.iter().flat_map(|(_, volumes)| volumes),
            ),
            strength: local_air.map_or(1.0, |night| {
                // A clear night shows the stars well; cloud hides them where it
                // lies, and haze is drawn over them.
                let low_sky = if sky.stars {
                    night * 0.85 * clear_sky
                } else {
                    0.0
                };
                low_sky * (1.0 - space) + space
            }),
        }),
        supersample: SUPERSAMPLE * quality.detail.factor() * dynamic_scale,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_puff_of_smoke_is_a_closed_unit_sphere_of_eighty_faces() {
        let faces = super::puff_faces();
        assert_eq!(faces.len(), 80);
        for corner in faces.iter().flatten() {
            let length = corner.iter().map(|v| v * v).sum::<f32>().sqrt();
            assert!((length - 1.0).abs() < 1e-4, "{corner:?}");
        }
    }

    use super::*;

    #[test]
    fn the_reprojection_maps_this_view_onto_the_last() {
        let projection = flight_projection(VIEW_ROWS);
        let eye = crate::camera::Camera {
            position: [0.0; 3],
            axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        };
        let still = reprojection((eye, projection), (eye, projection));
        assert_eq!(
            still.rotation,
            [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
        );
        assert_eq!(still.translation, [0.0; 3]);
        assert_eq!(still.previous_projection, projection);
        // Moving forward: a point at this eye sits ten ahead in the last frame's view.
        let ahead = crate::camera::Camera {
            position: [0.0, 0.0, 10.0],
            ..eye
        };
        let moved = reprojection((eye, projection), (ahead, projection));
        assert_eq!(moved.translation, [0.0, 0.0, 10.0]);
        // A quarter turn: what is ahead now was to the right before.
        let turned = crate::camera::Camera {
            position: [0.0; 3],
            axes: [[0.0, 0.0, -1.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]],
        };
        let turn = reprojection((eye, projection), (turned, projection));
        let mapped = |p: [f32; 3]| {
            std::array::from_fn(|i| (0..3).map(|j| turn.rotation[i][j] * p[j]).sum::<f32>())
        };
        assert_eq!(mapped([0.0, 0.0, 1.0]), [1.0, 0.0, 0.0]);
    }

    #[test]
    #[ignore = "Local-only: needs a GPU"]
    fn modern_orbital_lights_illuminate_the_docking_hull() {
        let root = Replacement {
            model: 74,
            animation_word: 0,
            facility: true,
            origin: [55_000.0, 13_000.0, 880_000.0],
            rows: [[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, -1.0]],
        };
        let geometry = crate::modern_station::Geometry::Orbital {
            radius: 380_000.0,
            front: 190_000.0,
        };
        let world = World {
            batches: vec![Vec::new()],
            batch_models: vec![Some(root)],
            facility_parts: [(
                0,
                FacilityParts {
                    owners: Vec::new(),
                    children: crate::modern_station::parts(root, 1.0, 0.0, 190_000.0),
                    geometry: Some(geometry),
                    cover: 0,
                    banner: None,
                },
            )]
            .into(),
            lights: vec![(0, [7_000, 28_000, 12_000])],
            full_screen: true,
            snapshot: vec![0; LOGICAL_WIDTH * LOGICAL_HEIGHT],
            ..World::default()
        };
        let mut gpu = Gpu3d::new();
        assert!(gpu.available());
        let art = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../ffed3d");
        if art.is_dir() {
            assert!(gpu.set_ffed3d_dir(&art));
        }
        let (frame, _) = gpu.build_scene(&world, 960, 600);
        assert_eq!(frame.local_lights.len(), 4);
        let mut unlit = frame.clone();
        unlit.local_lights.clear();
        let renderer = gpu.renderer().as_mut().unwrap();
        let lit = renderer.render(&frame).unwrap();
        let unlit = renderer.render(&unlit).unwrap();
        assert!(
            lit.iter().zip(&unlit).filter(|(a, b)| a != b).count() > 100,
            "the local lights must illuminate the hull with the emitter meshes still present"
        );
        if let Some(directory) = std::env::var_os("FFE_SHOT_DIR") {
            let path = std::path::PathBuf::from(directory).join("orbital-docking-lights.png");
            let mut encoder = png::Encoder::new(
                std::fs::File::create(path).unwrap(),
                frame.width,
                frame.height,
            );
            encoder.set_color(png::ColorType::Rgb);
            encoder.set_depth(png::BitDepth::Eight);
            let rgb: Vec<_> = lit
                .iter()
                .flat_map(|pixel| [(pixel >> 16) as u8, (pixel >> 8) as u8, *pixel as u8])
                .collect();
            encoder
                .write_header()
                .unwrap()
                .write_image_data(&rgb)
                .unwrap();
        }
    }

    #[test]
    fn the_ground_and_what_stands_on_it_stay_adjacent() {
        let batch = |name: f32, depth_scale: f32| ffe_render::Batch {
            depth_scale,
            shadow_scale: name,
            ..ffe_render::Batch::default()
        };
        // A moon, the ground, another moon, a building, a third moon, a blast
        // and another building.
        let batches = vec![
            batch(0.0, 0.0),
            batch(1.0, 512.0),
            batch(2.0, 0.0),
            batch(3.0, 1.0),
            batch(4.0, 0.0),
            batch(5.0, 0.0),
            batch(6.0, 1.0),
        ];
        let before = vec![(1, batch(10.0, 0.0))];
        let after = vec![(3, batch(13.0, 1.0))];
        let names = |batches: Vec<ffe_render::Batch>| -> Vec<f32> {
            batches.into_iter().map(|b| b.shadow_scale).collect()
        };
        let bodies = [0, 1, 2, 4];
        assert_eq!(
            names(arrange_batches(
                batches.clone(),
                before.clone(),
                after.clone(),
                Some(1),
                &bodies,
                &[5]
            )),
            [0.0, 2.0, 4.0, 10.0, 1.0, 3.0, 13.0, 6.0, 5.0]
        );
        // Out of the air, the original's order stands.
        assert_eq!(
            names(arrange_batches(batches, before, after, None, &bodies, &[5])),
            [0.0, 10.0, 1.0, 2.0, 3.0, 13.0, 4.0, 5.0, 6.0]
        );
    }

    #[test]
    #[ignore = "Local-only: needs a prepared Scenery pack in FFE_SCENERY_PACK"]
    fn a_planted_tree_keeps_its_packed_mesh_through_all_distance_bands() {
        use crate::modern_flora::{Scenery, SceneryKind};
        let path = std::path::PathBuf::from(std::env::var_os("FFE_SCENERY_PACK").unwrap());
        let pack = ffe_content::art_pack::read_pack(&std::fs::read(&path).unwrap()).unwrap();
        let source = crate::art_source::ArtSource::Pack {
            path,
            files: std::sync::Arc::new(
                pack.files
                    .into_iter()
                    .map(|(name, bytes)| (name.to_ascii_lowercase(), bytes))
                    .collect(),
            ),
        };
        let scenery = Scenery::load(&source);
        let mut textures = Vec::new();
        let maps = scenery.maps(&mut textures);
        let rows = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let centre = [0.0, -1_000_000.0, 0.0];
        let ground = GroundFrame::new(centre, rows, 1000.0, 0.0);
        let flora = FloraGround {
            ground: &ground,
            centre,
            rows,
            basis: None,
            axes: [2, 0],
            units_per_metre: 1.0,
            sun: None,
            seed: 0,
            plants: true,
            warm: false,
            rocky: false,
            kind: crate::modern_world::Kind::Oxygen,
            airless: false,
            tree_reach: TREE_REACH,
            built: Vec::new(),
            ports: Vec::new(),
        };
        let key = 7;
        let expected = scenery
            .instance(SceneryKind::Tree, key, rows, [0.0; 3], maps)
            .unwrap();
        for (metres, conifer, opacity) in [
            (100.0_f32, false, 1.0),
            (300.0, false, 1.0),
            (950.0, true, 1.0),
            (4500.0, true, 0.6),
        ] {
            let mut scatter = FloraScatter::default();
            scatter.cells.insert(
                (FloraKind::Tree, 0, 0),
                Plant {
                    base: [0.0, 0.0, metres],
                    ground_normal: [0.0, 1.0, 0.0],
                    distance: metres.powi(2),
                    key,
                    height: 12.0,
                    opacity,
                    conifer,
                    colour: [0.1, 0.2, 0.1],
                },
            );
            let mut triangles = Vec::new();
            let mut meshes = Vec::new();
            flora.draw_flora(
                scatter,
                &mut triangles,
                [44, 48, 0, 64, 48, 58, 0],
                Some((&scenery, maps, &mut meshes)),
            );
            assert_eq!(meshes.len(), 1, "tree at {metres} m");
            assert!(std::sync::Arc::ptr_eq(&meshes[0].mesh, &expected.mesh));
            assert_eq!(meshes[0].map, expected.map);
            assert_eq!(meshes[0].opacity, opacity);
        }
    }

    #[test]
    #[ignore = "Local-only: needs FFE_WORLD_CACHE, FFED3D_DIR and Vulkan"]
    fn hope_streamed_terrain_covers_the_pad() {
        streamed_terrain_approach(0, "Hope", false);
    }

    #[test]
    #[ignore = "Local-only: needs FFE_WORLD_CACHE, FFED3D_DIR and a Vulkan GPU"]
    fn merlin_streamed_terrain_covers_the_pad() {
        streamed_terrain_approach(1, "Merlin", false);
    }

    #[test]
    #[ignore = "Local-only: profiles the Hope woodland at 1280 pixels with FFE_WORLD_CACHE, FFED3D_DIR and Vulkan"]
    fn profile_hope_woodland() {
        streamed_terrain_approach(0, "Hope", true);
    }

    fn streamed_terrain_approach(start: u8, world_name: &str, profile: bool) {
        use crate::camera::ViewState;
        use crate::flight::{Flight, Mode};
        use crate::model_viewer::ModelViewer;
        use crate::navigation::{Kind, Navigator};
        use crate::original_flight::UNITS_PER_FLIGHT_UNIT as UNIT;
        use crate::screen::{Disc, Screen, SystemStation};
        use std::time::{Duration, Instant};

        let bytes = std::fs::read(std::env::var_os("FFE_WORLD_CACHE").unwrap()).unwrap();
        let content = std::sync::Arc::new(ffe_content::read(&bytes).unwrap());
        let viewer = ModelViewer::new(&content).unwrap();
        let nav = Navigator::new_game(&content, start).unwrap();
        let port = &nav.bodies[nav.docked.unwrap()];
        let planet = &nav.bodies[port.parent.unwrap()];
        assert_eq!(planet.name, world_name);
        let star = nav
            .bodies
            .iter()
            .find(|body| body.kind == Kind::Star)
            .unwrap();
        let seat = nav.new_game.unwrap().seat.map(|v| v as f64 / UNIT);
        let mut screen = Screen::new(&content).unwrap();
        screen.enable_streamed_terrain(content.clone());
        screen.set_terrain_bodies(
            nav.current_system_code(),
            &nav.bodies,
            ffe_core::surface::DEFAULT_DETAIL,
        );
        screen.set_terrain_approach(Some(&nav));
        screen.stations = vec![SystemStation {
            surface: Some(crate::screen::SurfacePort {
                pads: std::array::from_fn(|bay| {
                    (bay as u16 <= port.bays)
                        .then(|| nav.precise_pad_point(nav.docked.unwrap(), bay as u16))
                        .flatten()
                }),
            }),
            model: port.model,
            centre: port.position.map(|v| v as f64 / UNIT),
            orientation: port.orientation,
            speed: port.spin,
            door: nav.door(nav.docked.unwrap()),
            tics: ffe_core::model_animation::START_TICS,
            seed: port.seed,
        }];
        let unit = |v: [f64; 3]| {
            let length = v.into_iter().map(|x| x * x).sum::<f64>().sqrt();
            v.map(|x| x / length)
        };
        let cross = |a: [f64; 3], b: [f64; 3]| {
            std::array::from_fn(|k| {
                a[(k + 1) % 3] * b[(k + 2) % 3] - a[(k + 2) % 3] * b[(k + 1) % 3]
            })
        };
        let outward: [f64; 3] =
            std::array::from_fn(|k| port.orientation[1][k] + 0.65 * port.orientation[0][k]);
        let forward = unit(outward.map(|v| -v));
        let right = unit(cross(port.orientation[1], forward));
        let vertical = cross(forward, right);
        screen.discs = [planet, star]
            .map(|body| Disc {
                system_type: Some(body.system_type),
                polluted: body.polluted,
                centre: body.position.map(|v| v as f64 / UNIT),
                radius: body.inner_radius as f64 / UNIT,
                light: if body.kind == Kind::Star {
                    [0.0; 3]
                } else {
                    unit(std::array::from_fn(|k| {
                        (body.position[k] - star.position[k]) as f64
                    }))
                },
                colours: if body.kind == Kind::Star {
                    (17, 17)
                } else {
                    (12, 4)
                },
                star: body.kind == Kind::Star,
                temperature: u16::try_from(body.temperature).ok(),
                model: Some((body.model, body.seed)),
                orientation: body.orientation,
            })
            .to_vec();
        let mut gpu = Gpu3d::new();
        let scenery_assets = std::env::var_os("FFE_SCENERY_DIR");
        if let Some(path) = &scenery_assets {
            gpu.set_art_source(crate::art_source::ArtSource::Folder(path.into()));
        }
        let ffed3d_dir = std::env::var_os("FFED3D_DIR").unwrap();
        gpu.set_ffed3d_dir(std::path::Path::new(&ffed3d_dir));
        assert!(gpu.available(), "Vulkan is required for this route");
        if !profile {
            let (up, forward) = (unit(port.orientation[1]), port.orientation[1].map(|v| -v));
            let right = unit(port.orientation[0]);
            let state = Flight {
                mode: Mode::Flight,
                system_flight: true,
                ship: nav.new_game.unwrap().ship,
                position: std::array::from_fn(|k| seat[k] + 35_000.0 / UNIT * up[k]),
                axes: Some([right, cross(forward, right), forward]),
                ..Flight::default()
            };
            screen.capture = true;
            screen.draw(&state, ViewState::default(), Some(&viewer), false, "");
            let world = screen.world().unwrap();
            let (frame, _) = gpu.build_scene(world, 640, 316);
            let pixels = gpu.renderer().as_mut().unwrap().render(&frame).unwrap();
            let at = (frame.height / 2 * frame.width + frame.width / 2) as usize;
            let colour = pixels[at];
            assert!(
                [0, 8, 16]
                    .into_iter()
                    .all(|shift| (colour >> shift) & 255 >= 40),
                "{world_name}'s pad is obscured: #{colour:06x}"
            );
            if let Some(dir) = std::env::var_os("FFE_SHOT_DIR") {
                let dir = std::path::PathBuf::from(dir);
                let path = dir.join(format!("{world_name}-pad-scene.png"));
                let mut encoder = png::Encoder::new(
                    std::fs::File::create(path).unwrap(),
                    frame.width,
                    frame.height,
                );
                encoder.set_color(png::ColorType::Rgb);
                let rgb: Vec<_> = pixels
                    .into_iter()
                    .flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, p as u8])
                    .collect();
                encoder
                    .write_header()
                    .unwrap()
                    .write_image_data(&rgb)
                    .unwrap();
                let along = unit(port.orientation[2]);
                let mut verified = false;
                for (side, distance, altitude) in [
                    (along, 330_000.0, 270_000.0),
                    (along.map(|v| -v), 950_000.0, 480_000.0),
                    (right, 1_500_000.0, 380_000.0),
                    (right.map(|v| -v), 1_500_000.0, 380_000.0),
                    (along, 1_500_000.0, 380_000.0),
                    (along.map(|v| -v), 1_500_000.0, 380_000.0),
                ] {
                    let offset = std::array::from_fn(|k| up[k] * altitude - side[k] * distance);
                    let forward = unit(offset.map(|v| -v));
                    let right = unit(cross(up, forward));
                    let state = Flight {
                        position: std::array::from_fn(|k| {
                            (port.position[k] as f64 + offset[k]) / UNIT
                        }),
                        axes: Some([right, cross(forward, right), forward]),
                        ..state.clone()
                    };
                    screen.draw(&state, ViewState::default(), Some(&viewer), false, "");
                    let (scene, _) = gpu.build_scene(screen.world().unwrap(), 960, 474);
                    let renderer = gpu.renderer().as_mut().unwrap();
                    renderer.set_grade(ffe_render::Grade::default());
                    let pixels = renderer.render(&scene).unwrap();
                    let mut comparison = scene.clone();
                    for face in comparison
                        .batches
                        .iter_mut()
                        .flat_map(|batch| &mut batch.triangles)
                    {
                        if crate::modern_station::foundation_face(face) {
                            face.positions = [face.positions[0]; 3];
                        }
                    }
                    let baseline = renderer.render(&comparison).unwrap();
                    renderer.set_grade(ffe_render::Grade::filmic());
                    let changed = pixels.iter().zip(&baseline).filter(|(a, b)| a != b).count();
                    eprintln!("{world_name} foundation GPU difference: {changed} pixels");
                    if changed == 0 {
                        continue;
                    }
                    let path = dir.join(format!("{world_name}-settlement.png"));
                    let mut encoder = png::Encoder::new(
                        std::fs::File::create(path).unwrap(),
                        scene.width,
                        scene.height,
                    );
                    encoder.set_color(png::ColorType::Rgb);
                    let rgb: Vec<_> = pixels
                        .into_iter()
                        .flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, p as u8])
                        .collect();
                    encoder
                        .write_header()
                        .unwrap()
                        .write_image_data(&rgb)
                        .unwrap();
                    verified = true;
                    break;
                }
                assert!(
                    verified,
                    "{world_name} foundations must affect the rendered image"
                );
            }
        }
        if start == 1 && !profile {
            let layout = viewer.surface_layout(port.model, port.seed);
            let dome = layout
                .iter()
                .find(|part| part.model == crate::modern_station::GLASS_DOME as u16)
                .expect("Sirocco has an original glass dome");
            let scale = crate::screen::model_scale(&viewer).unwrap();
            let radius = 25_000.0 * 2.0_f64.powi(dome.scale_delta) / scale;
            let up = unit(port.orientation[1]);
            let along = unit(port.orientation[2]);
            let eye_offset: [f64; 3] =
                std::array::from_fn(|k| radius * (1.7 * up[k] - 4.0 * along[k]));
            let forward = unit(eye_offset.map(|v| -v));
            let right = unit(cross(up, forward));
            let state = Flight {
                mode: Mode::Flight,
                system_flight: true,
                ship: nav.new_game.unwrap().ship,
                position: std::array::from_fn(|k| {
                    port.position[k] as f64 / UNIT
                        + eye_offset[k]
                        + (0..3)
                            .map(|axis| {
                                f64::from(dome.position[axis]) * port.orientation[axis][k] / scale
                            })
                            .sum::<f64>()
                }),
                axes: Some([right, cross(forward, right), forward]),
                ..Flight::default()
            };
            screen.capture = true;
            // Preserve the star's distance and spectrum while putting this
            // test site on the night side for the lighting comparison.
            let discs = screen.discs.clone();
            let planet_centre = planet.position.map(|v| v as f64 / UNIT);
            for disc in screen.discs.iter_mut().filter(|disc| disc.star) {
                let distance =
                    std::array::from_fn::<_, 3, _>(|k| disc.centre[k] - planet_centre[k])
                        .iter()
                        .map(|v| v * v)
                        .sum::<f64>()
                        .sqrt();
                disc.centre = std::array::from_fn(|k| planet_centre[k] - up[k] * distance);
            }
            screen.draw(&state, ViewState::default(), Some(&viewer), false, "");
            screen.discs = discs;
            let world = screen.world().unwrap();
            let (frame, _) = gpu.build_scene(world, 640, 316);
            let mut without_glass = frame.clone();
            let glass = ffe_render::FaceTexture::dome_glass([[0.0; 2]; 3], 0).map;
            for batch in &mut without_glass.batches {
                batch
                    .translucent_faces
                    .retain(|pane| pane.texture.is_none_or(|texture| texture.map != glass));
            }
            let renderer = gpu.renderer().as_mut().unwrap();
            renderer.set_grade(ffe_render::Grade::default());
            let pixels = renderer.render(&frame).unwrap();
            let bare = renderer.render(&without_glass).unwrap();
            assert!(
                pixels
                    .iter()
                    .zip(bare)
                    .filter(|(glass, bare)| **glass != *bare)
                    .count()
                    > 50,
                "Sirocco's native glass panes must be visible"
            );
            let mut without_lamps = frame.clone();
            without_lamps.local_lights.retain(|lamp| {
                lamp.direction.is_none()
                    || (lamp.colour[1] - lamp.colour[0] * (2.70 / 3.2)).abs() > 0.0001
            });
            assert!(
                without_lamps.local_lights.len() < frame.local_lights.len(),
                "Sirocco's dome fixtures must submit lights"
            );
            let unlit = renderer.render(&without_lamps).unwrap();
            assert!(
                pixels
                    .iter()
                    .zip(&unlit)
                    .filter(|(lit, unlit)| lit != unlit)
                    .count()
                    > 50,
                "dome lights must illuminate visible surfaces"
            );
            renderer.set_grade(ffe_render::Grade::filmic());
            if let Some(dir) = std::env::var_os("FFE_SHOT_DIR") {
                let dir = std::path::PathBuf::from(dir);
                for (name, image) in [
                    ("sirocco-glass.png", pixels),
                    ("sirocco-glass-unlit.png", unlit),
                ] {
                    let mut encoder = png::Encoder::new(
                        std::fs::File::create(dir.join(name)).unwrap(),
                        frame.width,
                        frame.height,
                    );
                    encoder.set_color(png::ColorType::Rgb);
                    let rgb: Vec<_> = image
                        .into_iter()
                        .flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, p as u8])
                        .collect();
                    encoder
                        .write_header()
                        .unwrap()
                        .write_image_data(&rgb)
                        .unwrap();
                }
            }
        }
        if !profile {
            // A shallow pitch still leaves terrain in the bottom of the flight view.
            // Exercise a full turn sequence with the flight disc's collision radius.
            let up = unit(port.orientation[1]);
            let level = unit(port.orientation[2]);
            let right = unit(cross(up, level));
            let mut camera = Flight {
                mode: Mode::Flight,
                system_flight: true,
                ship: nav.new_game.unwrap().ship,
                position: std::array::from_fn(|k| seat[k] + 900_000.0 / UNIT * up[k]),
                ..Flight::default()
            };
            screen.capture = true;
            screen.delay_terrain_tiles(true);
            for pitch in [0.0_f64, 9.0, 12.0, 0.0] {
                let (sin, cos) = pitch.to_radians().sin_cos();
                let forward = unit(std::array::from_fn(|k| cos * level[k] + sin * up[k]));
                camera.axes = Some([right, cross(forward, right), forward]);
                screen.draw(&camera, ViewState::default(), Some(&viewer), false, "");
                let world = screen.world().unwrap();
                assert!(
                    world
                        .terrain_meshes
                        .iter()
                        .any(|(_, meshes)| !meshes.is_empty()),
                    "{world_name} lost the ground at {pitch} degrees above the horizon"
                );
                assert!(world
                    .orbital_bodies
                    .iter()
                    .all(|(_, body)| body.seed != planet.seed));
            }
            screen.delay_terrain_tiles(false);
        }
        if start == 0 && !profile {
            let up = unit(port.orientation[1]);
            let forward = unit(std::array::from_fn(|k| {
                up[k] + 0.3 * port.orientation[2][k]
            }));
            let right = unit(cross(up, forward));
            let state = Flight {
                mode: Mode::Flight,
                system_flight: true,
                ship: nav.new_game.unwrap().ship,
                position: std::array::from_fn(|k| seat[k] + 377_000.0 / UNIT * up[k]),
                axes: Some([right, cross(forward, right), forward]),
                ..Flight::default()
            };
            screen.capture = true;
            screen.draw(&state, ViewState::default(), Some(&viewer), false, "");
            let world = screen.world().unwrap();
            let (frame, _) = gpu.build_scene(world, 640, 316);
            let pixels = gpu.renderer().as_mut().unwrap().render(&frame).unwrap();
            let centre = pixels[(frame.height / 2 * frame.width + frame.width / 2) as usize];
            eprintln!("Hope zenith: #{centre:06x}");
            assert!(
                world.local_atmosphere.is_some(),
                "Hope must retain its atmosphere when looking up"
            );
            assert!(
                world
                    .orbital_bodies
                    .iter()
                    .all(|(_, body)| body.seed != planet.seed),
                "Hope's fallback globe must not cover the local sky"
            );
            let [r, g, b] = [(centre >> 16) & 255, (centre >> 8) & 255, centre & 255];
            assert!(g <= r.max(b) + 4, "Hope's zenith is green: {centre:06x}");

            let (_, shell) = &world.atmospheres[world.local_atmosphere.unwrap().0];
            let air = (shell.outer - shell.radius) as f64 / shell.radius as f64;
            let radius = viewer.surface_radius(planet.model)
                * viewer.world_units_per_model_unit(planet.model).unwrap()
                / UNIT;
            let planet_centre = planet.position.map(|v| v as f64 / UNIT);
            let mut camera = state;
            screen.delay_terrain_tiles(true);
            let mut strengths = Vec::new();
            for fraction in [0.2, 0.7, 0.995, 1.005] {
                camera.position = std::array::from_fn(|k| {
                    planet_centre[k] + up[k] * radius * (1.0 + air * fraction)
                });
                screen.draw(&camera, ViewState::default(), Some(&viewer), false, "");
                let world = screen.world().unwrap();
                let (frame, _) = gpu.build_scene(world, 640, 316);
                strengths.push(frame.sky.unwrap().strength);
            }
            assert!(
                strengths.windows(2).all(|pair| pair[0] < pair[1]),
                "{strengths:?}"
            );
            assert!(strengths[3] - strengths[2] < 0.01, "{strengths:?}");

            let down = Some([right, cross(right, forward), forward.map(|v| -v)]);
            for axes in [camera.axes, down] {
                camera.axes = axes;
                let edge = [0.995, 1.005].map(|fraction| {
                    camera.position = std::array::from_fn(|k| {
                        planet_centre[k] + up[k] * radius * (1.0 + air * fraction)
                    });
                    screen.draw(&camera, ViewState::default(), Some(&viewer), false, "");
                    let (frame, _) = gpu.build_scene(screen.world().unwrap(), 640, 316);
                    let pixels = gpu.renderer().as_mut().unwrap().render(&frame).unwrap();
                    pixels[(frame.height / 2 * frame.width + frame.width / 2) as usize]
                });
                for shift in [0, 8, 16] {
                    let [inside, outside] = edge.map(|pixel| (pixel >> shift) & 255);
                    assert!(
                        inside.abs_diff(outside) < 12,
                        "Hope's upper air jumped: {edge:06x?}"
                    );
                }
            }
            camera.axes = down;
            for ratio in [1.199, 1.201] {
                camera.position =
                    std::array::from_fn(|k| planet_centre[k] + up[k] * radius * ratio);
                screen.draw(&camera, ViewState::default(), Some(&viewer), false, "");
                let world = screen.world().unwrap();
                assert!(
                    world
                        .terrain_meshes
                        .iter()
                        .any(|(_, meshes)| !meshes.is_empty()),
                    "Hope needs sampled relief with cold tiles at {ratio} radii"
                );
                assert!(world
                    .orbital_bodies
                    .iter()
                    .all(|(_, body)| body.seed != planet.seed));
            }
        }
        if profile {
            let library = crate::navigation::Library(&content);
            let tools = ffe_core::surface::SurfaceTools {
                shapes: &library,
                terrain_table: content.asset("base:terrain/tables").unwrap(),
                terrain_maps: content.asset("base:terrain/maps").unwrap(),
                detail: ffe_core::surface::DEFAULT_DETAIL,
            };
            let mut surface = crate::modern_terrain::RadialSurface::new(planet, &tools).unwrap();
            let centre = planet.position.map(|v| v as f64 / UNIT);
            let direction_at = |east: f64, north: f64| {
                unit(std::array::from_fn(|k| {
                    seat[k] - centre[k]
                        + (east * port.orientation[0][k] + north * port.orientation[2][k]) * 1000.0
                            / UNIT
                }))
            };
            let local = |direction: [f64; 3]| {
                planet.orientation.map(|axis| {
                    axis.into_iter()
                        .zip(direction)
                        .map(|(a, b)| a * b)
                        .sum::<f64>()
                })
            };
            let climate = (planet.seed.wrapping_mul(0x9e37_79b9) >> 16) as f32 / 1024.0;
            let (east, north, _) = (-4..=4)
                .flat_map(|x| (-4..=4).map(move |y| (x, y)))
                .filter(|&(x, y)| x * x + y * y >= 4)
                .filter_map(|(x, y)| {
                    let (east, north) = (f64::from(x) * 1200.0, f64::from(y) * 1200.0);
                    let ray = local(direction_at(east, north));
                    let radius = surface.radius(ray)?;
                    let wet = land_cover(ray.map(|v| v as f32), climate).1;
                    let up = (0..3)
                        .max_by(|&a, &b| ray[a].abs().total_cmp(&ray[b].abs()))
                        .unwrap();
                    let cover = crate::modern_flora::woodland_cell(
                        [ray[(up + 1) % 3] * radius, ray[(up + 2) % 3] * radius],
                        climate.to_bits(),
                        wet,
                    );
                    Some((east, north, crate::modern_flora::tree_density(cover, wet)))
                })
                .max_by(|a, b| a.2.total_cmp(&b.2))
                .unwrap();
            eprintln!("WOODLAND Hope route offset {east:.0}, {north:.0} m");
            screen.capture = true;
            screen.terrain_view_width = 1280;
            let shots = std::env::var_os("FFE_SHOT_DIR").map(std::path::PathBuf::from);
            let mut tree_faces = 0;
            let mut farthest_tree = 0.0_f32;
            for height in [30.0, 377.0, 1080.0, 1350.0, 2500.0] {
                let mut samples = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
                let mut peak_faces = 0;
                let mut peak_rivers = 0;
                for tick in 0..48 {
                    let up = direction_at(east, north + f64::from(tick) * 7.0);
                    let radius = surface.radius(local(up)).unwrap();
                    let across = unit(cross(up, port.orientation[2]));
                    let along = cross(across, up);
                    let pitch = if height > 1150.0 { 0.9 } else { 0.43 };
                    let forward = unit(std::array::from_fn(|k| along[k] - pitch * up[k]));
                    let state = Flight {
                        mode: Mode::Flight,
                        system_flight: true,
                        ship: nav.new_game.unwrap().ship,
                        position: std::array::from_fn(|k| {
                            centre[k] + up[k] * (radius + height) * 1000.0 / UNIT
                        }),
                        axes: Some([across, cross(forward, across), forward]),
                        ..Flight::default()
                    };
                    let t0 = Instant::now();
                    screen.draw(&state, ViewState::default(), Some(&viewer), false, "");
                    let t1 = Instant::now();
                    let world = screen.world().unwrap();
                    let (frame, _) = gpu.build_scene(world, 1280, 632);
                    let t2 = Instant::now();
                    let pixels = gpu.renderer().as_mut().unwrap().render(&frame).unwrap();
                    let t3 = Instant::now();
                    if tick >= 12 {
                        for (stage, elapsed) in
                            samples.iter_mut().zip([t1 - t0, t2 - t1, t3 - t2, t3 - t0])
                        {
                            stage.push(elapsed.as_secs_f64() * 1000.0);
                        }
                        peak_faces = peak_faces.max(
                            frame
                                .batches
                                .iter()
                                .map(|batch| batch.triangles.len())
                                .sum(),
                        );
                        peak_rivers = peak_rivers.max(
                            world
                                .terrain_rivers
                                .iter()
                                .map(|(_, rivers)| rivers.len())
                                .sum(),
                        );
                        tree_faces += frame
                            .batches
                            .iter()
                            .flat_map(|batch| &batch.triangles)
                            .filter(|face| {
                                face.texture
                                    .as_ref()
                                    .is_some_and(|tex| tex.map == u32::MAX - 13)
                            })
                            .count();
                        for batch in &frame.batches {
                            for mesh in batch.meshes.iter().filter(|mesh| mesh.opacity < 1.0) {
                                let distance = planet_dot(mesh.origin, mesh.origin).sqrt();
                                farthest_tree =
                                    farthest_tree.max(distance * batch.shadow_scale.abs() / 1000.0);
                            }
                        }
                    }
                    if let Some(dir) = shots.as_ref().filter(|_| tick == 36) {
                        let file =
                            std::fs::File::create(dir.join(format!("hope-{height:.0}m.png")))
                                .unwrap();
                        let mut encoder = png::Encoder::new(file, frame.width, frame.height);
                        encoder.set_color(png::ColorType::Rgb);
                        let rgb: Vec<_> = pixels
                            .into_iter()
                            .flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, p as u8])
                            .collect();
                        encoder
                            .write_header()
                            .unwrap()
                            .write_image_data(&rgb)
                            .unwrap();
                    }
                }
                let percentiles = samples.map(|mut sample| {
                    sample.sort_unstable_by(f64::total_cmp);
                    (
                        sample[sample.len() / 2],
                        sample[(sample.len() * 95).div_ceil(100) - 1],
                    )
                });
                eprintln!(
                    "WOODLAND {height:4.0} m p50/p95 ms screen/scene/GPU+readback/total {percentiles:.2?}, peak faces {peak_faces}, river segments {peak_rivers}"
                );
            }
            if scenery_assets.is_some() {
                eprintln!("WOODLAND farthest fading tree model {farthest_tree:.0} m");
                assert!(
                    farthest_tree > 1150.0,
                    "the route must show authored trees beyond the old cutoff"
                );
            } else {
                assert!(tree_faces > 0, "the route must sample visible foliage");
            }
            return;
        }
        let mut legacy_screen = Screen::new(&content).unwrap();
        legacy_screen.capture = true;
        legacy_screen.discs = screen.discs.clone();
        legacy_screen.stations = screen.stations.clone();
        let mut legacy_gpu = Gpu3d::new();
        legacy_gpu.set_ffed3d_dir(std::path::Path::new(&ffed3d_dir));
        let facility_positions = |scene: &ffe_render::Scene| {
            let facilities = scene
                .batches
                .iter()
                .filter(|batch| batch.facility.is_some());
            let faces = facilities
                .clone()
                .flat_map(|batch| batch.triangles.iter())
                .filter(|face| !crate::modern_station::foundation_face(face))
                .map(|face| face.positions)
                .collect::<Vec<_>>();
            let meshes = facilities
                .flat_map(|batch| {
                    batch
                        .meshes
                        .iter()
                        .map(|mesh| (mesh.rows, mesh.origin, mesh.mesh.bounds))
                })
                .collect::<Vec<_>>();
            (faces, meshes)
        };
        for (height, delayed) in [
            (0.0, true),
            (12.0, true),
            (7_500_000.0, false),
            (250_000.0, false),
            (25_000.0, false),
            (3_500.0, false),
            (700.0, false),
            (377.0, false),
            (25.0, false),
            (12.0, false),
            (1.0, false),
            (0.0, false),
        ] {
            let state = Flight {
                mode: Mode::Flight,
                system_flight: true,
                ship: nav.new_game.unwrap().ship,
                position: std::array::from_fn(|k| seat[k] + height * 1000.0 / UNIT * outward[k]),
                axes: Some([right, vertical, forward]),
                ..Flight::default()
            };
            let state = if delayed && height == 0.0 {
                let temp = tempfile::tempdir().unwrap();
                let path = temp.path().join("pad.json");
                let save =
                    crate::saves::SaveGame::new(Default::default(), state, Some(nav.save_state()));
                crate::saves::save_atomic(&path, &save).unwrap();
                let restored = crate::saves::load_game(&path).unwrap();
                let restored_nav =
                    Navigator::from_save(&content, restored.navigation.as_ref().unwrap()).unwrap();
                assert_eq!(
                    restored_nav.bodies[nav.docked.unwrap()].position,
                    port.position
                );
                screen.set_terrain_bodies(
                    restored_nav.current_system_code(),
                    &restored_nav.bodies,
                    ffe_core::surface::DEFAULT_DETAIL,
                );
                restored.state
            } else {
                state
            };
            screen.capture = true;
            screen.delay_terrain_tiles(delayed);
            let deadline = Instant::now() + Duration::from_secs(25);
            let mut matching_frames = 0;
            let began = Instant::now();
            let frame = loop {
                screen.draw(&state, ViewState::default(), Some(&viewer), false, "");
                let world = screen.world().unwrap();
                if delayed {
                    assert!(
                        world.terrain_meshes.iter().any(|(_, meshes)| meshes
                            .iter()
                            .any(|mesh| mesh.mesh.vertices.len() == 9 + 12)),
                        "{world_name} must have indexed ground on the first frame with the tile worker held"
                    );
                    eprintln!(
                        "{world_name} delayed tiles at {height} m: {:?}",
                        began.elapsed()
                    );
                }
                for (batch, _) in &world.terrain_meshes {
                    assert!(
                        world.batches[*batch].is_empty(),
                        "streamed land must bypass old tessellation"
                    );
                }
                let (frame, _) = gpu.build_scene(world, 640, 316);
                let drawing = frame.batches.iter().any(|batch| {
                    batch.meshes.iter().any(|mesh| {
                        mesh.mesh.vertices[0].landscape == -2.0
                            && mesh.mesh.vertices.len() == if delayed { 9 + 12 } else { 289 + 68 }
                    })
                });
                matching_frames = if drawing { matching_frames + 1 } else { 0 };
                if delayed || matching_frames == 3 {
                    break frame;
                }
                assert!(
                    Instant::now() < deadline,
                    "no streamed terrain at {world_name}, {height} m"
                );
                std::thread::sleep(Duration::from_millis(2));
            };
            if height < 2_000.0 {
                legacy_screen.draw(&state, ViewState::default(), Some(&viewer), false, "");
                let (legacy, _) = legacy_gpu.build_scene(legacy_screen.world().unwrap(), 640, 316);
                let placements = facility_positions(&frame);
                assert!(
                    !placements.0.is_empty() || !placements.1.is_empty(),
                    "{} should be visible at {height} m",
                    port.name
                );
                assert_eq!(placements, facility_positions(&legacy));
            }
            let pixels = gpu.renderer().as_mut().unwrap().render(&frame).unwrap();
            assert!(pixels.iter().any(|&pixel| pixel != pixels[0]));
            if height == 377.0 {
                let lake = ffe_render::FaceTexture::lake([[0.0; 2]; 3], [0.0; 3]).map;
                assert!(frame
                    .batches
                    .iter()
                    .flat_map(|batch| &batch.triangles)
                    .all(|triangle| triangle
                        .texture
                        .as_ref()
                        .is_none_or(|texture| texture.map != lake)));
            }
            if height == 12.0 || height == 0.0 {
                // Draw only the new terrain over a distinctive clear colour.
                // Atmosphere and facility meshes must not hide a hole here.
                let mut coverage = frame.clone();
                coverage.background = Some(ffe_render::Image {
                    width: 1,
                    height: 1,
                    pixels: vec![0xff00ff],
                });
                coverage.sky = None;
                coverage.bloom = 0.0;
                for batch in &mut coverage.batches {
                    batch
                        .meshes
                        .retain(|mesh| mesh.mesh.vertices[0].landscape == -2.0);
                    batch.triangles.clear();
                    batch.sprites.clear();
                    batch.fog = None;
                    batch.atmospheres.clear();
                }
                coverage.batches.retain(|batch| !batch.meshes.is_empty());
                let renderer = gpu.renderer().as_mut().unwrap();
                renderer.set_grade(ffe_render::Grade::default());
                let pixels = renderer.render(&coverage).unwrap();
                let center = (coverage.height / 2 * coverage.width + coverage.width / 2) as usize;
                assert_ne!(
                    pixels[center], 0xff00ff,
                    "the streamed ground must cover the approach"
                );
                renderer.set_grade(ffe_render::Grade::filmic());
            }
            eprintln!("{world_name} approach {height:.0} m: streamed");
        }
        if start == 0 {
            use crate::original_flight::{Keys, OriginalFlight};
            let records = content.asset("base:model/records").unwrap();
            let stats = content.asset("base:ship/stats").unwrap();
            let info = |id| ffe_core::objects::ModelInfo::read(records, stats, id).unwrap();
            let ship = nav.new_game.unwrap().ship;
            let ship_info = info(ship);
            let planet_collision = crate::navigation::landing_body(planet, &info(planet.model));
            let port_collision = crate::navigation::landing_body(port, &info(port.model));
            let library = crate::navigation::Library(&content);
            let tools = ffe_core::surface::SurfaceTools {
                shapes: &library,
                terrain_table: content.asset("base:terrain/tables").unwrap(),
                terrain_maps: content.asset("base:terrain/maps").unwrap(),
                detail: ffe_core::surface::DEFAULT_DETAIL,
            };
            let up = port.orientation[1];
            let mut state = Flight {
                mode: Mode::Flight,
                system_flight: true,
                ship,
                axes: Some(port.orientation),
                position: std::array::from_fn(|k| seat[k] + up[k] * 12_000.0 / UNIT),
                velocity: up.map(|v| -v * 3000.0 / UNIT),
                ..Flight::default()
            };
            let mut model = OriginalFlight::from_flight(&state, None);
            model.set_collision_radius(ship_info.radii().1);
            let mut touched = false;
            let mut streamed_ticks = 0;
            for tick in 0..400 {
                let contact = model
                    .step_starport_landing(
                        0.05,
                        &Keys::default(),
                        &planet_collision,
                        planet.position,
                        &port_collision,
                        port.position,
                        &ship_info,
                        Some(&tools),
                    )
                    .unwrap();
                assert_eq!(contact.flags & 0x80, 0, "the approach hit the port");
                touched = contact.flags & 0x60 == 0x60;
                if touched {
                    model.settle_starport_landing();
                    model.set_mode(ffe_core::traffic::state::LANDED);
                }
                model.apply(&mut state);
                screen.draw(&state, ViewState::default(), Some(&viewer), false, "");
                let world = screen.world().unwrap();
                assert!(
                    !world.terrain_meshes.is_empty(),
                    "the approach must keep indexed cover through pad contact"
                );
                streamed_ticks += 1;
                assert!(world
                    .terrain_meshes
                    .iter()
                    .all(|(batch, _)| world.batches[*batch].is_empty()));
                if tick % 5 == 0 || touched {
                    let (frame, _) = gpu.build_scene(world, 640, 316);
                    gpu.renderer().as_mut().unwrap().render(&frame).unwrap();
                }
                if touched {
                    break;
                }
            }
            assert!(
                touched,
                "the physics-driven descent must reach a soft pad contact"
            );
            assert!(
                streamed_ticks > 0,
                "the flown descent must exercise the indexed terrain"
            );
            eprintln!("{world_name} soft pad contact after {streamed_ticks} streamed ticks");
        }
    }

    #[test]
    fn streams_flow_downhill_on_untextured_terrain() {
        let shell = Shell {
            model: 131,
            centre: [0, -1_000_000, 0],
            radius: 1_000_000,
            outer: 1_020_000,
            rgb: [0; 3],
            light: [0; 3],
        };
        let rows = [[1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]];
        let mut climate = weather(131, Some(9), 7, Some(290), 0.12, 0.0, rows).unwrap();
        let first = [-1500, 360, 800];
        let seed = (0..100)
            .find(|&seed| land_cover([0.0, 0.0, 1.0], seed as f32).1 > 0.92)
            .unwrap();
        climate.seed = seed as f32;
        let patch = SurfacePatch::new(&shell, &climate, 1000.0, None);
        let low = [0, 0, 2900];
        let ground = Solid {
            views: vec![first, [1500, 215, 800], low].into(),
            rgb: [38, 80, 20],
            texture: None,
            path: false,
            outline: None,
            flame: None,
            sprite: None,
        };
        let mut channels = Vec::new();
        patch.streams(
            &[ground],
            &[low].into_iter().collect(),
            &[],
            &mut channels,
            false,
        );
        assert!(!channels.is_empty());
        for segment in channels.chunks_exact(2) {
            let [a, b, _] = segment[0].positions;
            assert!(patch.height(a) > patch.height(b));
        }
    }

    #[test]
    fn a_lake_fills_only_the_submerged_part_of_a_triangle() {
        let shell = Shell {
            model: 129,
            centre: [0, -1_000_000, 0],
            radius: 1_000_000,
            outer: 1_020_000,
            rgb: [0; 3],
            light: [0; 3],
        };
        let rows = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let climate = weather(129, Some(9), 7, Some(290), 0.12, 0.0, rows).unwrap();
        let patch = SurfacePatch::new(&shell, &climate, 1000.0, None);
        let points = [[-10.0, -2.0, 80.0], [10.0, 4.0, 80.0], [0.0, 4.0, 100.0]];
        let mut faces = Vec::new();
        assert_eq!(
            patch.lake_face(points, [2.0, -4.0, -4.0], 0.0, &mut faces),
            1
        );
        assert_eq!(faces[0].texture.unwrap().field, [2.0, 0.0, 0.0]);
        for point in faces[0].positions {
            assert!((patch.height(point) - 0.12).abs() < 0.15);
        }
    }

    #[test]
    fn terrain_detail_coordinates_do_not_follow_camera_rotation() {
        let pose = Replacement {
            model: 127,
            animation_word: 0,
            facility: false,
            rows: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            origin: [100.0, 0.0, 300.0],
        };
        let point = [120.0, 70.0, 340.0];
        let turn = |[x, y, z]: [f32; 3]| [z, y, -x];
        let rotated = Replacement {
            rows: pose.rows.map(turn),
            origin: turn(pose.origin),
            ..pose
        };
        assert_eq!(
            terrain_detail_uv(pose, point),
            terrain_detail_uv(rotated, turn(point))
        );
    }

    #[test]
    fn ground_coordinates_keep_metre_detail_after_rotation_and_rebasing() {
        let axes = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let centre = [-6_406_143.75, 0.0, 0.0];
        let point = [12.5, -100.25, 250.0];
        let first = GroundFrame::new(centre, axes, 1000.0, 0.0).coordinates(point);
        let turn = |[x, y, z]: [f32; 3]| [z, y, -x];
        let turned_centre = [centre[2], centre[1], -centre[0]];
        let turned =
            GroundFrame::new(turned_centre, axes.map(turn), 1000.0, 0.0).coordinates(turn(point));
        assert_eq!(first, turned);

        // The eye crosses the rebasing boundary, but the point only changes
        // by a whole material period.
        let moved_centre = [centre[0] - 0.5, 0.0, 0.0];
        let moved = GroundFrame::new(moved_centre, axes, 1000.0, 0.0).coordinates([
            point[0] - 0.5,
            point[1],
            point[2],
        ]);
        assert_eq!(first[0] - moved[0], 32768.0);
        assert_eq!(&first[1..], &moved[1..]);
    }

    #[test]
    fn ground_coordinates_do_not_swim_as_the_view_turns() {
        // A ground point 380 m below the eye of a 6,200 km planet, at 7.8 view units a metre
        // (Merlin from Sirocco), seen through views turned by small arbitrary angles.
        let scale = 128.0;
        let centre = [0.0, -48_400_000.0, 1_250_000.0];
        let ground = [93.0, -2_964.0, 41.0];
        let turned = |angle: f64, v: [f64; 3]| -> [f64; 3] {
            let (s, c) = angle.sin_cos();
            let (s2, c2) = (angle * 0.37).sin_cos();
            let a = [v[0] * c + v[2] * s, v[1], v[2] * c - v[0] * s];
            [a[0], a[1] * c2 - a[2] * s2, a[1] * s2 + a[2] * c2]
        };
        let (mut exact, mut rounded) = (Vec::new(), Vec::new());
        for step in 0..40 {
            let angle = 0.9 + f64::from(step) * 0.0041;
            let rows: [[f64; 3]; 3] = std::array::from_fn(|k| {
                let mut axis = [0.0; 3];
                axis[k] = 1.0;
                turned(angle, axis)
            });
            let view_centre = turned(angle, centre);
            let point = turned(angle, ground).map(|v| v as f32);
            let basis = GroundBasis {
                rows,
                eye: rows.map(|row| -(0..3).map(|k| row[k] * view_centre[k]).sum::<f64>()),
            };
            exact.push(GroundFrame::exact(basis, scale, 0.0).coordinates(point));
            // The old construction: the view-space centre as the frame rounds it, `f32` axes.
            rounded.push(
                GroundFrame::new(
                    view_centre.map(|v| v.trunc()),
                    rows.map(|row| row.map(|v| v as f32)),
                    scale,
                    0.0,
                )
                .coordinates(point),
            );
        }
        let spread = |all: &[[f32; 3]]| {
            (0..3)
                .map(|k| {
                    let values = all.iter().map(|c| f64::from(c[k]));
                    values.clone().fold(f64::MIN, f64::max) - values.fold(f64::MAX, f64::min)
                })
                .fold(0.0, f64::max)
        };
        assert!(spread(&exact) < 0.002, "exact spread {} m", spread(&exact));
        assert!(
            spread(&rounded) > 0.1,
            "rounded spread {} m",
            spread(&rounded)
        );
    }

    #[test]
    fn original_body_type_controls_vegetation_and_ice() {
        let climate = |model, kind, kelvin| {
            weather(
                model,
                Some(kind),
                724,
                Some(kelvin),
                0.12,
                0.0,
                [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            )
            .unwrap()
        };
        assert!(!climate(128, 8, 290).vegetation);
        assert!(climate(128, 10, 290).vegetation);
        assert!(climate(126, 11, 290).vegetation);
        assert_eq!(snow_cover(0.0, &climate(127, 9, 250)), 1.0);
        assert!(snow_cover(0.8, &climate(126, 11, 236)) > 0.5);
        assert_eq!(snow_cover(1.0, &climate(126, 11, 350)), 0.0);
    }

    #[test]
    fn surface_vegetation_is_repeatable_bounded_and_excludes_settlements() {
        let shell = Shell {
            model: 125,
            centre: [0, -1_000_000, 0],
            radius: 1_000_000,
            outer: 1_020_000,
            rgb: [0; 3],
            light: [0; 3],
        };
        let climate = weather(
            shell.model,
            None,
            724,
            Some(290),
            0.12,
            0.0,
            [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        )
        .unwrap();
        let patch = SurfacePatch::new(&shell, &climate, 1000.0, None);
        let ground = [
            [-100.0, -10.0, 160.0],
            [100.0, -10.0, 160.0],
            [0.0, -10.0, 380.0],
        ];
        let scatter = |settlements: &[[f32; 3]], wet| {
            let mut triangles = Vec::new();
            let mut flora = FloraScatter::default();
            patch.flora().collect_flora(
                ground,
                [[0.0; 3]; 3],
                wet,
                [1.0; 3],
                settlements,
                [0.1, 0.2, 0.07],
                &mut flora,
                None,
            );
            patch
                .flora()
                .draw_flora(flora, &mut triangles, [2; 7], None);
            triangles
        };
        let trees = scatter(&[], 0.95);
        assert!(!trees.is_empty() && trees.len() <= 10 * crate::modern_flora::MAX_FACES);
        assert_eq!(trees, scatter(&[], 0.95));
        assert!(scatter(&[[0.0, 0.0, 200.0]], 0.95).is_empty());

        // The streamed meadow can sit entirely in front of the legacy model cutoff.
        let close = SurfacePatch::new(&shell, &climate, 512.0, None);
        let meadow = close.flora();
        let grass = |wet, landness| {
            let mut scatter = FloraScatter::default();
            meadow.collect_flora(
                [[-30.0, -4.0, 12.0], [30.0, -4.0, 12.0], [0.0, -4.0, 54.0]],
                [[0.0; 3]; 3],
                wet,
                [landness; 3],
                &[],
                [0.1, 0.2, 0.07],
                &mut scatter,
                None,
            );
            scatter
                .cells
                .retain(|(kind, _, _), _| *kind == FloraKind::Grass);
            scatter
        };
        assert!(grass(0.12, 1.0).cells.is_empty());
        assert!(grass(0.95, 0.0).cells.is_empty());
        let mut blades = Vec::new();
        meadow.draw_flora(grass(0.95, 1.0), &mut blades, [0, 0, 0, 0, 0, 0, 4], None);
        assert!((18..=4 * 27).contains(&blades.len()));
        // Every blade carries its height above the root, so the shader can bend it.
        for blade in &blades {
            let face = blade.texture.expect("a grass material");
            assert_eq!(face.map, u32::MAX - 20);
            assert!(
                face.field.iter().all(|height| *height >= -0.1),
                "{:?}",
                face.field
            );
        }
        assert!(
            blades
                .iter()
                .flat_map(|blade| blade.texture.unwrap().field)
                .fold(0.0_f32, f32::max)
                > 0.0
        );

        let collect_distant = |depth| {
            let mut flora = FloraScatter::default();
            patch.flora().collect_flora(
                [
                    [-500.0, -10.0, depth],
                    [500.0, -10.0, depth],
                    [0.0, -10.0, depth + 700.0],
                ],
                [[0.0; 3]; 3],
                0.95,
                [1.0; 3],
                &[],
                [0.10, 0.22, 0.09],
                &mut flora,
                None,
            );
            flora.cells
        };
        let distant = collect_distant(4100.0);
        assert!(!distant.is_empty());
        assert!(distant.iter().all(|(&(kind, x, y), plant)| {
            kind == FloraKind::Tree && x % 4 == 0 && y % 4 == 0 && plant.opacity < 1.0
        }));
        assert!(collect_distant(TREE_REACH).is_empty());
        let silhouette = |distance: f32, conifer, budget| {
            let mut flora = FloraScatter::default();
            flora.cells.insert(
                (FloraKind::Tree, 0, 0),
                Plant {
                    base: [0.0, -10.0, 200.0],
                    ground_normal: [0.0, 1.0, 0.0],
                    distance: distance.powi(2),
                    key: 42,
                    height: 16.0,
                    opacity: 1.0,
                    conifer,
                    colour: [0.10, 0.22, 0.09],
                },
            );
            let mut faces = Vec::new();
            patch
                .flora()
                .draw_flora(flora, &mut faces, [budget; 7], None);
            faces
                .into_iter()
                .map(|face| face.positions)
                .collect::<Vec<_>>()
        };
        for conifer in [false, true] {
            let distant = silhouette(520.0, conifer, 0);
            assert!(!distant.is_empty());
            assert!(distant.len() < silhouette(200.0, conifer, 1).len());
            assert_eq!(distant, silhouette(200.0, conifer, 0));
        }
        let rocks = scatter(&[], 0.0);
        assert!(!rocks.is_empty());
        assert_eq!(rocks, scatter(&[], 0.0));
        assert!(rocks
            .iter()
            .all(|face| face.colours[0][0] > face.colours[0][1]));
    }

    #[test]
    fn warm_deserts_have_succulents_and_barren_ground_has_more_rocks() {
        let shell = Shell {
            model: 125,
            centre: [0, -1_000_000, 0],
            radius: 1_000_000,
            outer: 1_020_000,
            rgb: [0; 3],
            light: [0; 3],
        };
        let climate = weather(
            125,
            Some(9),
            724,
            Some(290),
            0.12,
            0.0,
            [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        )
        .unwrap();
        let patch = SurfacePatch::new(&shell, &climate, 1000.0, None);
        let mut ground = patch.flora();
        // Rotate the pole off the patch to exercise the low-latitude dryland gate.
        ground.rows.swap(0, 1);
        ground.axes = ground_axes(ground.centre.map(|v| v as f32), ground.rows);
        let points = [
            [-230.0, -10.0, 72.0],
            [230.0, -10.0, 72.0],
            [0.0, -10.0, 520.0],
        ];
        let collect = |ground: &FloraGround<'_>, wet| {
            let mut scatter = FloraScatter::default();
            ground.collect_flora(
                points,
                [[0.0; 3]; 3],
                wet,
                [1.0; 3],
                &[],
                [0.12, 0.24, 0.11],
                &mut scatter,
                None,
            );
            scatter
        };
        let count = |scatter: &FloraScatter, species| {
            scatter
                .cells
                .keys()
                .filter(|(kind, _, _)| *kind == species)
                .count()
        };
        let dry = collect(&ground, 0.16);
        assert!(count(&dry, FloraKind::Cactus) > 4);
        assert_eq!(count(&collect(&ground, 0.85), FloraKind::Cactus), 0);
        ground.warm = false;
        assert_eq!(count(&collect(&ground, 0.16), FloraKind::Cactus), 0);
        ground.plants = false;
        ground.rocky = true;
        let barren = collect(&ground, 0.0);
        assert!(barren
            .cells
            .keys()
            .all(|(kind, _, _)| *kind == FloraKind::Rock));
        assert!(count(&barren, FloraKind::Rock) > 2 * count(&dry, FloraKind::Rock));
    }

    #[test]
    fn stones_keep_out_of_airless_craters() {
        let centre = [0.0, -1_000_000.0, 0.0];
        let rows = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let ground = GroundFrame::new(centre, rows, 1000.0, 0.0);
        let airless = FloraGround {
            ground: &ground,
            centre,
            rows,
            basis: None,
            axes: [2, 0],
            units_per_metre: 1.0,
            sun: None,
            seed: 0,
            plants: false,
            warm: false,
            rocky: true,
            kind: crate::modern_world::Kind::Other,
            airless: true,
            tree_reach: TREE_REACH,
            built: Vec::new(),
            ports: Vec::new(),
        };
        let points = [
            [-200.0, -10.0, 40.0],
            [200.0, -10.0, 40.0],
            [0.0, -10.0, 300.0],
        ];
        let collect = |relief| {
            let mut found = FloraScatter::default();
            airless.collect_flora(
                points,
                relief,
                0.0,
                [1.0; 3],
                &[],
                [0.5; 3],
                &mut found,
                None,
            );
            found
        };
        // The ground's relief here is radial, and up is nearly +y.
        let flat = collect([[0.0; 3]; 3]);
        assert!(flat
            .cells
            .keys()
            .any(|(kind, _, _)| *kind == FloraKind::Rock));
        let pocked = collect([[0.0, -2.0, 0.0]; 3]);
        assert!(pocked.cells.is_empty(), "{} stones", pocked.cells.len());
    }

    #[test]
    fn airless_stones_keep_their_near_field_and_reach_farther() {
        let centre = [0.0, -1_000_000.0, 0.0];
        let rows = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let ground = GroundFrame::new(centre, rows, 1000.0, 0.0);
        let stones = |airless: bool, points| {
            let field = FloraGround {
                ground: &ground,
                centre,
                rows,
                basis: None,
                axes: [2, 0],
                units_per_metre: 1.0,
                sun: None,
                seed: 0,
                plants: false,
                warm: false,
                rocky: true,
                kind: crate::modern_world::Kind::Other,
                airless,
                tree_reach: TREE_REACH,
                built: Vec::new(),
                ports: Vec::new(),
            };
            let mut found = FloraScatter::default();
            field.collect_flora(
                points,
                [[0.0; 3]; 3],
                0.0,
                [1.0; 3],
                &[],
                [0.5; 3],
                &mut found,
                None,
            );
            let mut keys: Vec<_> = found
                .cells
                .into_keys()
                .filter(|(kind, _, _)| *kind == FloraKind::Rock)
                .map(|(_, x, y)| (x, y))
                .collect();
            keys.sort_unstable();
            keys
        };
        let near = [
            [-100.0, -10.0, 80.0],
            [100.0, -10.0, 80.0],
            [0.0, -10.0, 280.0],
        ];
        let far = [
            [-100.0, -10.0, 900.0],
            [100.0, -10.0, 900.0],
            [0.0, -10.0, 1_100.0],
        ];
        // The distance tiers only take over where the near lattice leaves
        // off, so the stones close by are exactly the same ones.
        assert!(!stones(true, near).is_empty());
        assert_eq!(stones(true, near), stones(false, near));
        // A world with air stops at its near reach; an airless one goes on.
        assert!(stones(false, far).is_empty());
        assert!(!stones(true, far).is_empty());
    }

    #[test]
    fn the_sea_is_level_with_its_depth_over_the_seabed() {
        let shell = Shell {
            model: 129,
            centre: [0, -1_000_000, 0],
            radius: 1_000_000,
            outer: 1_020_000,
            rgb: [0; 3],
            light: [0, -1_000_000, 0],
        };
        let climate = weather(
            shell.model,
            Some(9),
            7,
            Some(290),
            0.12,
            0.0,
            [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        )
        .unwrap();
        // One unit is one metre here. The centre is a million units below the origin:
        // a corner 120 m under the sea line, one 200 m over it, one just at it.
        let patch = SurfacePatch::new(&shell, &climate, 1000.0, None);
        let seabed = [[0.0, -120.0, 0.0], [0.0, 200.0, 0.0], [400.0, 0.0, 0.0]];
        let (surface, depth) = patch.sea_surface(seabed);
        let radius = |p: [f32; 3]| {
            let radial = [p[0], p[1] + 1_000_000.0, p[2]];
            planet_dot(radial, radial).sqrt()
        };
        for corner in surface {
            assert!((radius(corner) - 1_000_000.0).abs() < 0.5, "{corner:?}");
        }
        assert!((depth[0] - 120.0).abs() < 0.5, "{}", depth[0]);
        assert_eq!(depth[1], 0.0);
        assert!(depth[2] < 0.5, "{}", depth[2]);
    }

    #[test]
    fn near_plants_and_rocks_are_real_shapes_shaded_by_the_star() {
        let mut shell = Shell {
            model: 125,
            centre: [0, -1_000_000, 0],
            radius: 1_000_000,
            outer: 1_020_000,
            rgb: [0; 3],
            light: [0, -1_000_000, 0],
        };
        let climate = weather(
            shell.model,
            None,
            724,
            Some(290),
            0.12,
            0.0,
            [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        )
        .unwrap();
        let ground = [
            [-200.0, -10.0, 40.0],
            [200.0, -10.0, 40.0],
            [0.0, -10.0, 300.0],
        ];
        let brightness = |shell: &Shell, wet| {
            let patch = SurfacePatch::new(shell, &climate, 1000.0, None);
            let mut triangles = Vec::new();
            let mut flora = FloraScatter::default();
            patch.flora().collect_flora(
                ground,
                [[0.0; 3]; 3],
                wet,
                [1.0; 3],
                &[],
                [0.1, 0.2, 0.07],
                &mut flora,
                None,
            );
            patch
                .flora()
                .draw_flora(flora, &mut triangles, [4; 7], None);
            let sum: f32 = triangles.iter().map(|t| t.colours[0][1]).sum();
            let mean = sum / triangles.len().max(1) as f32;
            (triangles, mean)
        };
        // Overhead sun: each tree is dozens of faces, not the old handful, and varies in shade.
        let (trees, noon) = brightness(&shell, 0.95);
        assert!(trees.len() > 4 * 12, "{} faces", trees.len());
        let (lowest, highest) = trees
            .iter()
            .map(|t| t.colours[0][1])
            .fold((f32::MAX, f32::MIN), |(low, high), v| {
                (low.min(v), high.max(v))
            });
        assert!(highest > lowest * 1.5, "shading varies: {lowest} {highest}");
        let (rocks, _) = brightness(&shell, 0.0);
        assert!(rocks.len() >= 20, "{} faces", rocks.len());
        // The same place with the sun on the far side of the planet is much darker.
        shell.light = [0, 1_000_000, 0];
        let (_, night) = brightness(&shell, 0.95);
        assert!(night < noon * 0.5, "night {night} noon {noon}");
    }

    fn shore_land(views: Vec<[i32; 3]>) -> Solid {
        Solid {
            views: views.into(),
            rgb: [60, 120, 40],
            texture: None,
            sprite: None,
            path: false,
            outline: None,
            flame: None,
        }
    }

    fn shore_sea(views: Vec<[i32; 3]>) -> Solid {
        Solid {
            texture: Some(crate::model_viewer::SolidTexture {
                bitmap: 0x121,
                slots: vec![],
                uv: vec![],
                width: 64,
                height: 64,
                image: [64, 64],
                record: None,
            }),
            rgb: [0, 40, 90],
            ..shore_land(views)
        }
    }

    /// Land to the right of x = 0 with a one-vertex spike jutting into the sea at the middle:
    /// the coast runs down x = 0 through `(0, y)` and out to the tip `(-30, 0)`.
    fn spiked_coast() -> Vec<Solid> {
        let v = |x: i32, y: i32| [x, y, 1000];
        vec![
            // Land: the main block, and the spike's triangle.
            shore_land(vec![v(0, -60), v(60, -60), v(60, 60), v(0, 60)]),
            shore_land(vec![v(0, -10), v(-30, 0), v(0, 10)]),
            // Sea: the water above and below the spike, and on its far side.
            shore_sea(vec![v(-60, -60), v(0, -60), v(0, -10), v(-30, 0)]),
            shore_sea(vec![v(-60, 60), v(-60, -60), v(-30, 0), v(0, 10), v(0, 60)]),
        ]
    }

    #[test]
    fn the_shore_chain_is_rounded_without_moving_anything_else() {
        let solids = spiked_coast();
        let shift = shore_shift(&solids);
        // The spike's tip is pulled back towards the land.
        let tip = shift.get(&[-30, 0, 1000]).expect("the tip moves");
        assert!(tip[0] > 1.0, "the tip comes in: {tip:?}");
        assert!(tip[2].abs() < 1.0e-3, "and stays level: {tip:?}");
        // Vertices that are not on the coast chain do not move.
        assert!(!shift.contains_key(&[60, 60, 1000]));
        assert!(!shift.contains_key(&[-60, 60, 1000]));
        // Repeatable.
        assert_eq!(shift, shore_shift(&solids));
        // No solids: nothing to move.
        assert!(shore_shift(&[]).is_empty());
    }

    #[test]
    fn the_coast_field_is_land_inland_sea_offshore_and_zero_at_most_on_the_shore() {
        let solids = spiked_coast();
        let field = smooth_coast(&solids);
        let at = |x: i32, y: i32| field[&[x, y, 1000]];
        assert!(at(60, 60) > 0.0 && at(60, -60) > 0.0, "inland is land");
        assert!(at(-60, 60) < 0.0 && at(-60, -60) < 0.0, "offshore is sea");
        // The coast vertices sit between, and the spike's tip (a coast vertex of a thin
        // spike) is pulled to the sea side so the shoreline cuts across it.
        assert!(
            at(60, 60) > at(0, 60) && at(0, 60) > at(-60, 60),
            "land, shore, sea in order"
        );
        assert!(
            at(-30, 0) < 0.5,
            "the spike's tip is mostly sea: {}",
            at(-30, 0)
        );
        assert_eq!(field, smooth_coast(&solids));
    }

    #[test]
    fn a_planet_between_an_object_and_the_star_eclipses_it() {
        // The star 1000 away along +x, radius 10 (an angle of 0.01); a planet of radius 1 at 10
        // along +x (an angle of 0.1): far bigger than the star, so a full shadow behind it.
        let star = ([1000.0, 0.0, 0.0], 10.0);
        let planet = [([10.0, 0.0, 0.0], 1.0)];
        assert_eq!(sunlight([0.0; 3], &planet, star), 0.0);
        // Well off to the side: full sun.
        assert_eq!(sunlight([0.0, 5.0, 0.0], &planet, star), 1.0);
        // On the star's side of the planet: full sun.
        assert_eq!(sunlight([20.0, 0.0, 0.0], &planet, star), 1.0);
        // At the shadow's edge (the planet's limb against the star's centre): about half.
        let edge = sunlight([0.0, 1.005, 0.0], &planet, star);
        assert!(edge > 0.2 && edge < 0.8, "penumbra {edge}");
        // A small moon in front of the star covers only its share of the disc.
        let moon = [([500.0, 0.0, 0.0], 1.0)];
        let annular = sunlight([0.0; 3], &moon, star);
        assert!((annular - 0.96).abs() < 0.01, "annular {annular}");
    }

    /// The faces in front of the star hide it, ray by ray across its disc; a body's batch does
    /// not count (its share is [`Star::seen`]).
    #[test]
    fn objects_in_front_of_the_star_hide_it() {
        let face = |views: Vec<[i32; 3]>| Solid {
            views: views.into(),
            rgb: [128; 3],
            texture: None,
            path: false,
            outline: None,
            flame: None,
            sprite: None,
        };
        // A star straight ahead, 20 of the original's pixels in radius (about 4.5 degrees).
        let star = Star {
            direction: [0.0, 0.0, 1.0],
            radius: 20.0,
            rgb: [255, 200, 120],
            seen: 1.0,
            irradiance: 1.0,
            radiance: 1.8,
        };
        let square = |left: i32| {
            vec![
                face(vec![
                    [left, -500, 1000],
                    [500, -500, 1000],
                    [500, 500, 1000],
                ]),
                face(vec![
                    [left, -500, 1000],
                    [500, 500, 1000],
                    [left, 500, 1000],
                ]),
            ]
        };
        let mut world = World::default();
        assert_eq!(unblocked(&world, &star, &[]), 1.0, "nothing in front");
        world.batches = vec![square(-500)];
        assert_eq!(
            unblocked(&world, &star, &[]),
            0.0,
            "a ship over the whole disc"
        );
        // Covering only the right half of the disc (x from 0): the middle ray and the right-hand
        // ones are blocked.
        world.batches = vec![square(0)];
        let half = unblocked(&world, &star, &[]);
        assert!(half > 0.3 && half < 0.7, "half covered: {half}");
        // The same face as a body's batch: left to `seen`.
        world.batches = vec![square(-500)];
        world.bodies = vec![0];
        assert_eq!(unblocked(&world, &star, &[]), 1.0);
        // Behind the eye, nothing is hidden.
        world.bodies.clear();
        world.batches = vec![vec![face(vec![
            [-500, -500, -1000],
            [500, -500, -1000],
            [0, 500, -1000],
        ])]];
        assert_eq!(unblocked(&world, &star, &[]), 1.0);
    }

    #[test]
    fn letter_outline_keeps_its_cutout() {
        let views = [
            [0, 0, 100],
            [10, 0, 100],
            [10, 10, 100],
            [0, 10, 100],
            [3, 3, 100],
            [7, 3, 100],
            [7, 7, 100],
            [3, 7, 100],
        ];
        let area: i32 = fill_outline(&views, &[4, 4])
            .iter()
            .map(|(points, _)| {
                let [a, b, c] = points;
                ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])).abs()
            })
            .sum();
        assert_eq!(area, 2 * (100 - 16));
    }

    #[test]
    fn a_trimmed_outline_that_doubles_back_is_filled_in_spans() {
        // Two prongs under one bar, as a marking trimmed at the far edge: the top edge runs
        // out and back over itself.
        let flat = [
            [0, 100],
            [10, 0],
            [20, 0],
            [30, 100],
            [40, 0],
            [50, 0],
            [60, 100],
            [80, 100],
            [30, 100],
        ];
        let points: Vec<[f64; 2]> = flat.iter().map(|p| p.map(f64::from)).collect();
        assert!(!simple_outline(&points));
        assert!(simple_outline(&[
            [0.0, 0.0],
            [2.0, 0.0],
            [2.0, 2.0],
            [0.0, 2.0]
        ]));
        let views: Vec<[i32; 3]> = flat.iter().map(|p| [p[0], p[1], 500]).collect();
        let area: i64 = fill_outline(&views, &[views.len()])
            .iter()
            .map(|([a, b, c], _)| {
                let cross = i64::from(b[0] - a[0]) * i64::from(c[1] - a[1])
                    - i64::from(c[0] - a[0]) * i64::from(b[1] - a[1]);
                cross.abs()
            })
            .sum::<i64>()
            / 2;
        // Two trapezoids, each 30 wide at the top and 10 at the foot.
        assert!((area - 4_000).abs() <= 20, "{area}");
    }

    #[test]
    fn ear_clipping_fills_a_concave_outline() {
        // An L: six corners, four triangles, none outside it.
        let l = [
            [0.0, 0.0],
            [2.0, 0.0],
            [2.0, 1.0],
            [1.0, 1.0],
            [1.0, 2.0],
            [0.0, 2.0],
        ];
        let triangles = ear_clip(&l);
        assert_eq!(triangles.len(), 4);
        let area: f64 = triangles
            .iter()
            .map(|[a, b, c]| {
                let (a, b, c) = (l[*a], l[*b], l[*c]);
                ((b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1])).abs() / 2.0
            })
            .sum();
        assert!((area - 3.0).abs() < 1.0e-9, "the L's area is 3, got {area}");
    }

    #[test]
    fn faces_become_fans_and_two_point_faces_lines() {
        let world = World {
            port_preview: None,
            batches: vec![vec![
                Solid {
                    views: vec![[0, 0, 100], [10, 0, 100], [10, 10, 100], [0, 10, 100]].into(),
                    rgb: [255, 0, 0],
                    outline: None,
                    flame: None,
                    sprite: None,
                    path: false,
                    texture: Some(crate::model_viewer::SolidTexture {
                        bitmap: 7,
                        slots: vec![[1, 2, 3]],
                        uv: vec![[0, 0], [63, 0], [63, 63], [0, 63]],
                        width: 64,
                        height: 64,
                        image: [64, 64],
                        record: None,
                    }),
                },
                Solid {
                    views: vec![[0, 0, 100], [5, 5, 100]].into(),
                    rgb: [0, 255, 0],
                    texture: None,
                    outline: None,
                    flame: None,
                    sprite: None,
                    path: false,
                },
            ]],
            bitmaps: vec![WorldBitmap {
                bitmap: 7,
                width: 64,
                height: 64,
                indices: vec![0; 64 * 64].into(),
                masked: true,
            }],
            batch_models: Vec::new(),
            batch_ship_skins: Default::default(),
            city_geometry: Vec::new(),
            glass_shells: Vec::new(),
            lamps: Vec::new(),
            settlement_glow: 0.0,
            clearings: Vec::new(),
            footprints: Vec::new(),
            facility_parts: Default::default(),
            atmospheres: vec![],
            local_atmosphere: None,
            terrain_scales: Vec::new(),
            ground_bases: Vec::new(),
            terrain_meshes: Vec::new(),
            terrain_rivers: Vec::new(),
            clouds: Vec::new(),
            lights: vec![],
            eclipses: vec![],
            star: None,
            stellar_batches: Vec::new(),
            orbital_bodies: Vec::new(),
            glowing: vec![],
            shared_depth: vec![],
            volumes: vec![],
            burning: vec![],
            sky: None,
            snapshot: vec![0; LOGICAL_WIDTH * LOGICAL_HEIGHT],
            dust: Vec::new(),
            precipitation: None,
            overlay: Default::default(),
            water_view: None,
            bodies: Vec::new(),
            hud: Vec::new(),
            crisp: Vec::new(),
            full_screen: false,
            intro_wordmark: false,
            title: Vec::new(),
            ship_preview: false,
            panel: false,
            reprojection: None,
            snow: 0.0,
            wet: 0.0,
            up: [0.0, 1.0, 0.0],
        };
        let scene = scene(&world, None, 640, 316, &mut MapCache::default(), 0.0);
        assert_eq!(scene.batches.len(), 1);
        assert_eq!(scene.batches[0].triangles.len(), 2);
        assert_eq!(scene.batches[0].lines.len(), 1);
        let background = scene.background.unwrap();
        assert_eq!((background.width, background.height), (1, 1));
        assert_eq!(background.pixels.len(), 1);
        // The quad's map is the bitmap's indices enlarged to 256, coloured from its own
        // palette (slot 0 a hole, as the bitmap is masked), and its fan keeps the corners'
        // coordinates.
        assert_eq!((scene.maps[0].width, scene.maps[0].height), (256, 256));
        assert_eq!(scene.palettes.len(), 1);
        assert_eq!(scene.palettes[0][0][3], 0.0);
        let half = 0.5 / 64.0;
        assert_eq!(
            scene.batches[0].triangles[1].texture,
            Some(ffe_render::FaceTexture {
                map: 0,
                palette: 0,
                uvs: [[half, half], [1.0 - half, 1.0 - half], [half, 1.0 - half]],
                colour: false,
                field: [0.0; 3],
                terrain_z: [0.0; 3],
            })
        );
        // With FFED3D installed, a face whose texture record is 7 shows `tex407` in its own
        // colours, stretched corner to corner over the original bitmap.
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("Textures")).unwrap();
        let mut png_bytes = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut png_bytes, 1, 1);
            encoder.set_color(png::ColorType::Rgb);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().unwrap();
            writer.write_image_data(&[0, 200, 0]).unwrap();
        }
        std::fs::write(dir.path().join("Textures/tex407.png"), png_bytes).unwrap();
        let mut with_record = world.clone();
        if let Some(texture) = with_record.batches[0][0].texture.as_mut() {
            texture.record = Some(7);
        }
        let mut cache = MapCache {
            ffed3d: Some(crate::ffed3d::Textures::new(dir.path())),
            ..MapCache::default()
        };
        let coloured = super::scene(&with_record, None, 640, 316, &mut cache, 0.0);
        assert_eq!(coloured.colour_maps.len(), 1);
        assert_eq!(coloured.colour_maps[0].rgba[..], [0, 200, 0, 255]);
        assert_eq!(
            coloured.batches[0].triangles[1].texture,
            Some(ffe_render::FaceTexture {
                map: 0,
                palette: 0,
                uvs: [[0.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
                colour: true,
                field: [0.0; 3],
                terrain_z: [0.0; 3],
            })
        );
        // The owner's `assets/Textures/tex407.png` wins over FFED3D's.
        let owner = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(owner.path().join("assets/Textures")).unwrap();
        let mut red = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut red, 1, 1);
            encoder.set_color(png::ColorType::Rgb);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().unwrap();
            writer.write_image_data(&[200, 0, 0]).unwrap();
        }
        std::fs::write(owner.path().join("assets/Textures/tex407.png"), red).unwrap();
        let (source, _) = crate::art_source::ArtSource::open(owner.path());
        cache.owner = Some(crate::ffed3d::Textures::from_source(source.unwrap()));
        let overridden = super::scene(&with_record, None, 640, 316, &mut cache, 0.0);
        assert_eq!(overridden.colour_maps.len(), 1);
        assert_eq!(overridden.colour_maps[0].rgba[..], [200, 0, 0, 255]);
    }

    #[test]
    fn the_gpu_view_lands_where_the_original_projects_and_the_hud_stays_on_top() {
        let mut gpu = Gpu3d::new();
        if !gpu.available() {
            eprintln!("no GPU adapter; skipped");
            return;
        }
        // A white square centred ahead at z = 1000: the original puts its corners at
        // 160 +- 256*100/1000 (134.4..185.6) and 79 -+ 25.6 (53.4..104.6).
        let mut snapshot = vec![0x000010u32; LOGICAL_WIDTH * LOGICAL_HEIGHT];
        snapshot[150 * LOGICAL_WIDTH..].fill(0x404040);
        let world = World {
            port_preview: None,
            batches: vec![vec![Solid {
                views: vec![
                    [-100, -100, 1000],
                    [100, -100, 1000],
                    [100, 100, 1000],
                    [-100, 100, 1000],
                ]
                .into(),
                rgb: [255, 255, 255],
                texture: None,
                outline: None,
                flame: None,
                sprite: None,
                path: false,
            }]],
            bitmaps: vec![],
            batch_models: Vec::new(),
            batch_ship_skins: Default::default(),
            city_geometry: Vec::new(),
            glass_shells: Vec::new(),
            lamps: Vec::new(),
            settlement_glow: 0.0,
            clearings: Vec::new(),
            footprints: Vec::new(),
            facility_parts: Default::default(),
            atmospheres: vec![],
            local_atmosphere: None,
            terrain_scales: Vec::new(),
            ground_bases: Vec::new(),
            terrain_meshes: Vec::new(),
            terrain_rivers: Vec::new(),
            clouds: Vec::new(),
            lights: vec![],
            eclipses: vec![],
            star: None,
            stellar_batches: Vec::new(),
            orbital_bodies: Vec::new(),
            glowing: vec![],
            shared_depth: vec![],
            volumes: vec![],
            burning: vec![],
            sky: None,
            snapshot: snapshot.clone(),
            dust: Vec::new(),
            precipitation: None,
            overlay: Default::default(),
            water_view: None,
            bodies: Vec::new(),
            hud: Vec::new(),
            crisp: Vec::new(),
            full_screen: false,
            intro_wordmark: false,
            title: Vec::new(),
            ship_preview: false,
            panel: false,
            reprojection: None,
            snow: 0.0,
            wet: 0.0,
            up: [0.0, 1.0, 0.0],
        };
        // The HUD drew one pixel at the square's centre after the world phase.
        let mut logical = snapshot;
        logical[79 * LOGICAL_WIDTH + 160] = 0x00ff00;
        let (width, height) = (1280usize, 800usize);
        let rect = Rect {
            x: 0,
            y: 0,
            width,
            height,
        };
        let mut target = vec![0x123456u32; width * height];
        gpu.render(&logical, &world, &mut target, width, rect)
            .unwrap();
        let at = |x: usize, y: usize| target[y * width + x];
        // 4x the logical frame: the square spans columns 538..742 and rows 214..418.
        // Pure white sits just inside the filmic shoulder (about 0.95 of white), not clipped.
        let near_white = |pixel: u32| [16, 8, 0].iter().all(|&s| (pixel >> s & 0xff) >= 0xe8);
        assert!(near_white(at(560, 240)), "{:06x}", at(560, 240));
        assert!(near_white(at(720, 400)), "{:06x}", at(720, 400));
        // Beyond the white square's bloom (about 30 pixels), the sky as it was.
        assert_eq!(at(490, 240), 0x000010);
        assert_eq!(at(790, 300), 0x000010);
        // Just outside the square its glow lightens the sky.
        assert!(at(545 - 12, 300) & 0xff > 0x10);
        // The HUD pixel and the rows below the view are left as they were.
        assert_eq!(at(642, 318), 0x123456);
        assert_eq!(at(640, 700), 0x123456);
    }

    #[test]
    fn the_ffed3d_console_is_drawn_behind_the_models_as_a_full_colour_batch() {
        let mut world = World {
            panel: true,
            snapshot: vec![0; LOGICAL_WIDTH * LOGICAL_HEIGHT],
            ..World::default()
        };
        world.batches = vec![vec![Solid {
            views: vec![[0, 0, 1000], [10, 0, 1000], [0, 10, 1000]].into(),
            rgb: [128, 128, 128],
            texture: None,
            outline: None,
            flame: None,
            sprite: None,
            path: false,
        }]];
        let panel = crate::ffed3d::Panel {
            faces: vec![crate::ffed3d::PanelFace {
                colour: [1.0; 4],
                normals: [[0.0, 0.0, -1.0]; 3],
                positions: [
                    [-3500.0, -10850.0, 39500.0],
                    [3500.0, -10850.0, 39500.0],
                    [0.0, -850.0, 39500.0],
                ],
                uvs: [[0.0, 0.0], [1.0, 0.0], [0.5, 1.0]],
            }],
            texture: ffe_render::ColourMap {
                id: 4 << 40,
                width: 2,
                height: 1,
                rgba: vec![255, 0, 0, 255, 0, 0, 255, 255].into(),
            },
        };
        let scene = scene(
            &world,
            Some(&panel),
            640,
            316,
            &mut MapCache::default(),
            0.0,
        );
        // The console batch is appended after the models.
        let console = scene.batches.last().unwrap();
        assert_eq!(console.triangles.len(), 1);
        let triangle = &console.triangles[0];
        assert_eq!(triangle.positions[0], [-3500.0, -10850.0, 39500.0]);
        assert_eq!(triangle.colours, [[1.0, 1.0, 1.0, 1.0]; 3]);
        let texture = triangle.texture.expect("full colour");
        assert!(texture.colour);
        assert_eq!(texture.uvs, [[0.0, 0.0], [1.0, 0.0], [0.5, 1.0]]);
        assert_eq!(scene.colour_maps[texture.map as usize].id, 4 << 40);

        // Normal flight keeps the interactive 2-D dashboard. Even with an installed
        // panel mesh, opting out must leave the view free of the inert 3-D console.
        world.panel = false;
        let without = super::scene(
            &world,
            Some(&panel),
            640,
            316,
            &mut MapCache::default(),
            0.0,
        );
        assert_eq!(without.batches.len() + 1, scene.batches.len());
        assert!(without
            .colour_maps
            .iter()
            .all(|map| map.id != panel.texture.id));
    }

    #[test]
    fn an_ffed3d_replacement_uses_the_objects_view_placement() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("MODELS/14")).unwrap();
        std::fs::write(
            dir.path().join("MODELS/14/model.x"),
            b"xof 0303txt 0032\nFrame Root { Mesh Tri { 3; 0.0;0.0;0.0;, 1.0;0.0;0.0;, 0.0;1.0;0.0;; 1; 3;0,1,2;; } }",
        )
        .unwrap();
        let mut cache = MapCache {
            models: Some(crate::ffed3d::Models::new(dir.path())),
            ..MapCache::default()
        };
        let mut world = World {
            batches: vec![vec![Solid {
                views: vec![[0, 0, 100], [1, 0, 100], [0, 1, 100]].into(),
                rgb: [255, 0, 0],
                texture: None,
                outline: None,
                flame: None,
                sprite: None,
                path: false,
            }]],
            batch_models: vec![Some(Replacement {
                model: 14,
                animation_word: 0,
                facility: false,
                rows: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
                origin: [100.0, 20.0, 300.0],
            })],
            snapshot: vec![0; LOGICAL_WIDTH * LOGICAL_HEIGHT],
            ..World::default()
        };
        let rendered = scene(&world, None, 320, 158, &mut cache, 0.0);
        let triangle = &rendered.batches[0].triangles[0];
        // One `.X` unit is 10,000 model units, placed by the object's rows and origin.
        assert_eq!(triangle.positions[0], [100.0, 20.0, 300.0]);
        assert_eq!(triangle.positions[1], [10_100.0, 20.0, 300.0]);
        assert_eq!(triangle.positions[2], [100.0, 10_020.0, 300.0]);
        // The original face is replaced, not drawn as well.
        assert_eq!(rendered.batches[0].triangles.len(), 1);

        // One city draw contains two child instances. The authored turbine
        // replaces its own face and the power line keeps its legacy geometry.
        let mut turbine = world.batch_models[0].unwrap();
        turbine.facility = true;
        turbine.origin = [0.0, 0.0, 30_000.0];
        let wire = Replacement {
            model: 418,
            ..turbine
        };
        world.batch_models[0] = Some(Replacement {
            model: 86,
            ..turbine
        });
        let wire_face = world.batches[0][0].clone();
        world.batches[0].push(wire_face);
        world.facility_parts.insert(
            0,
            FacilityParts {
                geometry: None,
                owners: vec![1, 2],
                children: vec![turbine, wire],
                cover: 0,
                banner: None,
            },
        );
        let rendered = scene(&world, None, 320, 158, &mut cache, 0.0);
        assert_eq!(rendered.batches[0].triangles.len(), 2);
        assert_eq!(
            rendered.batches[0].triangles[0].positions[0],
            [0.0, 0.0, 100.0]
        );
        assert_eq!(
            rendered.batches[0].triangles[1].positions[0],
            turbine.origin
        );
    }

    #[test]
    fn a_replacement_rotates_by_the_objects_axes() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("MODELS/14")).unwrap();
        std::fs::write(
            dir.path().join("MODELS/14/model.x"),
            b"xof 0303txt 0032\nFrame Root { Mesh Tri { 3; 1.0;0.0;0.0;, 0.0;1.0;0.0;, 0.0;0.0;1.0;; 1; 3;0,1,2;; } }",
        )
        .unwrap();
        let mut cache = MapCache {
            models: Some(crate::ffed3d::Models::new(dir.path())),
            ..MapCache::default()
        };
        let world = World {
            batches: vec![vec![Solid {
                views: vec![[0, 0, 100], [1, 0, 100], [0, 1, 100]].into(),
                rgb: [255, 0, 0],
                texture: None,
                outline: None,
                flame: None,
                sprite: None,
                path: false,
            }]],
            batch_models: vec![Some(Replacement {
                model: 14,
                animation_word: 0,
                facility: false,
                // 90 degrees about y: axis 0 -> z, axis 1 -> y, axis 2 -> -x.
                rows: [[0.0, 0.0, 1.0], [0.0, 1.0, 0.0], [-1.0, 0.0, 0.0]],
                origin: [0.0, 0.0, 0.0],
            })],
            snapshot: vec![0; LOGICAL_WIDTH * LOGICAL_HEIGHT],
            ..World::default()
        };
        let scene = scene(&world, None, 320, 158, &mut cache, 0.0);
        let triangle = &scene.batches[0].triangles[0];
        // A local vertex is the weighted sum of the object's axes (10,000 model units each), not
        // the transposed frame: (1,0,0) -> axis 0 = (0,0,1), (0,1,0) -> axis 1 = (0,1,0), and
        // (0,0,1) -> axis 2 = (-1,0,0).
        assert_eq!(triangle.positions[0], [0.0, 0.0, 10_000.0]);
        assert_eq!(triangle.positions[1], [0.0, 10_000.0, 0.0]);
        assert_eq!(triangle.positions[2], [-10_000.0, 0.0, 0.0]);
    }

    #[test]
    fn a_replacement_is_lit_towards_the_star_in_its_colour() {
        let mut world = World {
            lights: vec![(2, [0, 0, 2_000_000])],
            ..World::default()
        };
        // No light vector for the batch: it is left as the original drew it.
        assert!(replacement_light(&world, 0, 20).is_none());
        // The vector runs from the star to the observer, so the light is on the near side.
        let light = replacement_light(&world, 2, 20).unwrap();
        assert_eq!(light.direction, [0.0, 0.0, -1.0]);
        assert_eq!(light.colour, [1.0; 3], "white with no star in sight");
        assert!(light.ship, "model 20 is a ship (15..=69)");
        assert!(!replacement_light(&world, 2, 74).unwrap().ship);
        // The simulated star overrides the legacy light vector and sets the tint.
        world.star = Some(Star {
            direction: [0.0, 0.0, 1.0],
            radius: 1.0,
            rgb: [255, 0, 0],
            seen: 1.0,
            irradiance: 1.0,
            radiance: 2.8,
        });
        let tinted = replacement_light(&world, 2, 20).unwrap();
        assert_eq!(tinted.colour, [1.0, 0.0, 0.0]);
        assert_eq!(tinted.direction, [0.0, 0.0, 1.0]);
        // A zero vector gives no direction.
        world.lights = vec![(2, [0, 0, 0])];
        assert!(replacement_light(&world, 2, 20).is_none());
    }

    #[test]
    fn the_sky_and_city_light_follow_the_planets_light_level() {
        let world = World {
            atmospheres: vec![(
                0,
                Shell {
                    model: 0,
                    // The planet's centre is 1,000 units straight down.
                    centre: [0, -1000, 0],
                    radius: 990,
                    outer: 1100,
                    rgb: [90, 140, 255],
                    light: [0, 0, 0],
                },
            )],
            local_atmosphere: Some((0, 1.0)),
            ..World::default()
        };
        let lit = |day: Option<f32>, space: f32, flood: f32| {
            ambient_environment(&world, day, [1.0; 3], space, flood)
        };
        let noon = lit(Some(1.0), 0.0, 0.0).unwrap();
        let midnight = lit(Some(0.065), 0.0, 0.0).unwrap();
        assert_eq!(noon.up, [0.0, 1.0, 0.0]);
        // The sky is much dimmer at night, blue by day, and the ground bounce goes with the sun.
        assert!(noon.sky[2] > 4.0 * midnight.sky[2], "{noon:?} {midnight:?}");
        assert!(noon.sky[2] > noon.sky[0]);
        assert!(noon.ground[0] > 4.0 * midnight.ground[0]);
        // A lit city at night glows warm below, more than the sky above does.
        let city = lit(Some(0.065), 0.0, 1.0).unwrap();
        assert!(city.ground[0] > midnight.ground[0] + 0.1);
        assert!(city.ground[0] > city.ground[2] && city.ground[0] > city.sky[0]);
        // In space, or with no star, there is none.
        assert!(lit(Some(1.0), 1.0, 0.0).is_none());
        assert!(lit(None, 0.0, 0.0).is_none());
        assert!(ambient_environment(&World::default(), Some(1.0), [1.0; 3], 0.0, 0.0).is_none());
    }

    #[test]
    fn a_moons_lit_share_follows_its_phase() {
        let sun = [0.0, 0.0, 1.0];
        // The eye at the origin, the sun behind the moon: the moon is new.
        assert!(lit_fraction(sun, [0.0, 0.0, 100.0]) < 0.01);
        // The sun behind the eye: the moon is full.
        assert!((lit_fraction(sun, [0.0, 0.0, -100.0]) - 1.0).abs() < 1e-6);
        // Quarter phase: the sun at a right angle to the eye's line of sight.
        assert!((lit_fraction([1.0, 0.0, 0.0], [0.0, 0.0, 100.0]) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn a_low_star_seen_through_air_is_dimmer_and_redder() {
        let shell = |centre: [i32; 3]| Shell {
            model: 0,
            centre,
            radius: 1_000,
            outer: 1_100,
            rgb: [96, 32, 0],
            light: [0, 0, 0],
        };
        let star = |direction: [f32; 3]| Star {
            direction,
            radius: 5.0,
            rgb: [255, 200, 100],
            seen: 1.0,
            irradiance: 1.0,
            radiance: 1.8,
        };
        // The eye on the surface (the planet's centre 1,000 below it).
        let world = |direction| World {
            atmospheres: vec![(0, shell([0, -1_000, 0]))],
            star: Some(star(direction)),
            ..World::default()
        };
        let overhead = dusk(&world([0.0, 1.0, 0.0]));
        let setting = dusk(&world([0.0, 0.0, 1.0]));
        for k in 0..3 {
            assert!(setting[k] < overhead[k], "channel {k}");
        }
        assert!(
            setting[2] < setting[1] && setting[1] < setting[0],
            "redder: {setting:?}"
        );
        assert!(overhead[0] > 0.9, "overhead is nearly clear: {overhead:?}");
        assert!(
            setting[0] < 0.7 && setting[2] < 0.2,
            "at the horizon it nearly sets: {setting:?}"
        );
        // Outside the air (the eye past the shell), or with no star, nothing is dimmed.
        let mut space = world([0.0, 0.0, 1.0]);
        space.atmospheres = vec![(0, shell([0, -5_000, 0]))];
        assert_eq!(dusk(&space), [1.0; 3]);
        assert_eq!(dusk(&World::default()), [1.0; 3]);
    }

    #[test]
    fn surface_fog_is_full_at_its_ratio_and_gone_at_the_surface() {
        // Full strength from `fogEffectRatio` out, none by 1.005 radii.
        assert_eq!(fog_depth(5.0, 1.0, 1.02), 1.0);
        assert_eq!(fog_depth(1.02, 1.0, 1.02), 1.0);
        assert_eq!(fog_depth(1.004, 1.0, 1.02), 0.0);
        let half = fog_depth(1.0125, 1.0, 1.02);
        assert!((half - 0.5).abs() < 1.0e-4, "{half}");
        // No fog without a ratio past the end point.
        assert_eq!(fog_depth(5.0, 1.0, 0.0), 0.0);
        assert_eq!(fog_depth(5.0, 0.0, 1.02), 0.0);
        // The fog lightens untextured faces by their light and leaves textured ones alone.
        let face = |texture: Option<ffe_render::FaceTexture>| ffe_render::Triangle {
            positions: [[0.0, 0.0, 10.0], [1.0, 0.0, 10.0], [0.0, 1.0, 10.0]],
            colours: [[0.2, 0.2, 0.2, 1.0]; 3],
            texture,
            fire: None,
            normals: None,
        };
        let textured = Some(ffe_render::FaceTexture {
            map: 0,
            palette: 0,
            uvs: [[0.0; 2]; 3],
            colour: true,
            field: [0.0; 3],
            terrain_z: [0.0; 3],
        });
        let mut batch = ffe_render::Batch {
            triangles: vec![face(None), face(textured)],
            ..ffe_render::Batch::default()
        };
        // The face looks at the eye; the star is straight behind the eye: fully lit.
        fog_faces(&mut batch, [0.1, 0.0, 0.0], Some([0.0, 0.0, -1.0]));
        assert!((batch.triangles[0].colours[0][0] - 0.3).abs() < 1.0e-5);
        assert_eq!(batch.triangles[0].colours[0][1], 0.2);
        assert_eq!(batch.triangles[1].colours[0], [0.2, 0.2, 0.2, 1.0]);
        // Facing away from the star the light floors at 0.1.
        let mut dark = ffe_render::Batch {
            triangles: vec![face(None)],
            ..ffe_render::Batch::default()
        };
        fog_faces(&mut dark, [0.1, 0.0, 0.0], Some([0.0, 0.0, 1.0]));
        assert!((dark.triangles[0].colours[0][0] - 0.21).abs() < 1.0e-5);
    }

    #[test]
    fn a_terrain_detail_texture_keeps_the_faces_colour() {
        let map = ffe_render::ColourMap {
            id: 7,
            width: 2,
            height: 1,
            rgba: vec![40, 40, 40, 255, 120, 120, 120, 255].into(),
        };
        let detail = detail_map(&map).unwrap();
        // Mean 80 -> 127: the dark texel darker than half, the light one lighter, alpha kept.
        assert_eq!(detail.id, 7 | 1 << 60);
        assert_eq!(&detail.rgba[..], &[63, 63, 63, 255, 191, 191, 191, 255]);
        let black = ffe_render::ColourMap {
            id: 8,
            width: 1,
            height: 1,
            rgba: vec![0, 0, 0, 255].into(),
        };
        assert!(detail_map(&black).is_none());
    }

    #[test]
    fn the_head_up_painter_covers_every_pixel_a_shape_reaches() {
        let (width, height) = (640, 480);
        let rect = Rect {
            x: 0,
            y: 0,
            width,
            height,
        };
        let white = [255; 3];
        let shapes = [
            HudShape::disc([160.0, 79.0], 60.0, white, 1.0),
            HudShape::circle((300, 20), 55.0, white),
            HudShape::filled(
                white,
                1.0,
                vec![[-20.0, 10.0], [200.0, 30.0], [40.0, 190.0]],
            ),
            HudShape::lines(
                white,
                vec![vec![[3.0, 150.0], [310.0, 4.0], [310.0, 100.0]]],
            ),
        ];
        for shape in shapes {
            let mut drawn = vec![0u32; width * height];
            draw_hud(std::slice::from_ref(&shape), &mut drawn, width, rect, false);
            // The same cover, worked out for each pixel of the view on its own.
            let (sx, sy) = (2.0f32, 2.4f32);
            let place = |p: &[f32; 2]| [p[0] * sx, p[1] * sy];
            let half = (sx * shape.width).max(1.0) * 0.5;
            let fill: Vec<[f32; 2]> = shape.fill.iter().map(place).collect();
            let edges = || fill.iter().zip(fill.iter().cycle().skip(1));
            let turn: f32 = edges().map(|(a, b)| a[0] * b[1] - b[0] * a[1]).sum();
            for (index, &pixel) in drawn.iter().enumerate() {
                let (x, y) = (index % width, index / width);
                let at = [x as f32 + 0.5, y as f32 + 0.5];
                let mut cover = 0.0f32;
                for stroke in &shape.strokes {
                    for pair in stroke.windows(2) {
                        let (a, b) = (place(&pair[0]), place(&pair[1]));
                        let p = [at[0] - a[0], at[1] - a[1]];
                        let d = [b[0] - a[0], b[1] - a[1]];
                        let length = d[0] * d[0] + d[1] * d[1];
                        let t = ((p[0] * d[0] + p[1] * d[1]) / length.max(1e-9)).clamp(0.0, 1.0);
                        let away = (p[0] - d[0] * t).hypot(p[1] - d[1] * t);
                        cover = cover.max((half + 0.5 - away).clamp(0.0, 1.0));
                    }
                }
                if !fill.is_empty() {
                    let inside = edges()
                        .map(|(a, b)| {
                            let d = [b[0] - a[0], b[1] - a[1]];
                            let side = d[0] * (at[1] - a[1]) - d[1] * (at[0] - a[0]);
                            turn.signum() * side / d[0].hypot(d[1])
                        })
                        .fold(f32::MAX, f32::min);
                    cover = cover.max((inside + 0.5).clamp(0.0, 1.0));
                }
                if y >= height * VIEW_ROWS / LOGICAL_HEIGHT {
                    cover = 0.0;
                }
                let wanted = (255.0 * cover) as i32;
                let got = (pixel & 0xff) as i32;
                assert!((got - wanted).abs() <= 1, "{x},{y}: {got} for {wanted}");
            }
        }
    }

    #[test]
    fn only_the_widest_targeting_box_has_no_tinted_pane() {
        let panes = |half: f32, strength: f32| {
            HudShape::reticle([160.5, 79.5], half, [255; 3], strength)
                .iter()
                .filter(|shape| !shape.fill.is_empty())
                .count()
        };
        // F1100's widest boxes, at the strength the display gives them.
        assert_eq!(panes(64.0, 0.45), 0);
        assert_eq!(panes(127.0, 0.45), 0);
        for half in [32.0, 63.0] {
            assert_eq!(panes(half, 0.72), 1, "{half}");
        }
        assert_eq!(panes(8.0, 0.93), 1);
    }
}

#[path = "intro_logo.rs"]
pub(crate) mod intro_logo;
#[path = "intro_mesh.rs"]
mod intro_mesh;
