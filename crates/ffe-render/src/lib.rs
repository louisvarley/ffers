//! The modern GPU renderer.
//!
//! This crate knows nothing about the game. It draws a [`Scene`]: a presentation-only description
//! of what the camera sees (view-space triangles and lines, and an image to show behind them),
//! built by the caller from the frame the game has already decided, and returns the picture. The
//! game's rules, state and original renderer never depend on it, so it can be switched on and off
//! at any time.
//!
//! The renderer uses Vulkan through wgpu offscreen: 4x multisampling, a reversed-Z
//! 32-bit depth buffer (precise from a docking bay to a planet) and perspective-correct clipping by
//! the GPU, so geometry passing behind the eye is cut cleanly. The image is read back to the caller.
//! See `docs/notes/modern-graphics.md`.

mod exposure;
mod thread_priority;
pub use thread_priority::lower_thread_priority;
mod gpu_timer;
mod prepare;
mod space;
mod streetlights;
pub use space::DEEP_SPACE;
mod volumes;
pub use volumes::{Volume, VolumeKind};

pub use wgpu;

use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;

/// An RGB image, one `0x00RRGGBB` word a pixel, row after row.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u32>,
}

/// How view space maps to the picture: a point `(x, y, z)` (x right, y up, z ahead of the eye)
/// lands at `x * x_scale / z` and `y * y_scale / z + y_offset` in normalised coordinates
/// (-1..1). `near` is the nearest depth drawn. A non-zero `y_offset` moves the projection's
/// centre off the picture's middle (an off-axis view, such as the original's full screen, whose
/// centre stays on row 79 of 200).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Projection {
    pub x_scale: f32,
    pub y_scale: f32,
    pub near: f32,
    pub y_offset: f32,
}

/// How the eye moved between the last frame and this one, for temporal anti-aliasing:
/// a point of this frame's view space maps to the last frame's by `rotation * p +
/// translation`, and the last frame's picture used `previous_projection`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reprojection {
    /// Rows of the rotation from this frame's view space to the last frame's.
    pub rotation: [[f32; 3]; 3],
    /// The eye's movement, in the last frame's view space.
    pub translation: [f32; 3],
    pub previous_projection: Projection,
}

/// A texture as the original keeps it: a map of colour indices (row after row), coloured per
/// face from a palette, so one map serves every face that uses it in any colours. Each texel is
/// `index | detail << 8`: the palette index, and a brightness detail (128 is 1, 255 nearly 2) an
/// enlarged map can carry from finer art. Every map is resampled to a [`MAP_SIZE`] square layer
/// if it is not one already (coordinates are 0..1 either way).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct IndexMap {
    /// Equal non-zero ids promise equal texels, so a map already on the GPU is not uploaded
    /// again; 0 uploads it every time.
    pub id: u64,
    pub width: u32,
    pub height: u32,
    /// Shared, so a caller's map is handed over without a copy.
    pub texels: std::sync::Arc<[u16]>,
}

/// A full-colour texture (FFED3D's `texNNN` art): RGBA bytes, row after row, resampled to a
/// [`MAP_SIZE`] square layer like the index maps. Equal non-zero ids promise equal pixels.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ColourMap {
    pub id: u64,
    pub width: u32,
    pub height: u32,
    pub rgba: std::sync::Arc<[u8]>,
}

mod large_maps;
pub use large_maps::{FINE_MAP, LARGE_MAP, LARGE_MAP_SIZE, PLAYER_SHIP_MAP, SHIP_PREVIEW_MAP};
/// Optional ship material data, uploaded after the scene's base textures.
pub const SHIP_MATERIAL_MAP: u64 = 1 << 53;
/// A pair of outdoor surface maps. The low bit distinguishes colour from packed normal/roughness.
pub const ROCK_DETAIL: u64 = 1 << 54;
pub const GRASS_DETAIL: u64 = 1 << 55;
/// Optional high-resolution exterior material detail.
pub const SURFACE_DETAIL: u64 = 1 << 56;

mod screens;
pub use screens::{SCREENS, SCREEN_SIZE};

/// The side of the GPU's map layers.
pub const MAP_SIZE: u32 = 512;
/// The maps kept on the GPU at once (about 215 MiB with their mip levels).
pub const MAP_LAYERS: u32 = 160;
/// Set in a [`ColourMap`] id for the art of city meshes: it has [`CITY_LAYERS`] of its own, so
/// a city does not push the rest out, and may arrive over several frames
/// ([`Renderer::stream_city_art`]). Only for retained meshes, whose layer is not packed.
pub const CITY_MAP: u64 = 1 << 58;
/// The layers kept for city art, after the [`MAP_LAYERS`] (about 85 MiB with mip levels).
pub const CITY_LAYERS: u32 = 64;
/// The first large-array layer: after the ordinary and city layers. Large layers take at most
/// eight, so every index stays under 256 (the shader packs three of them into 8-bit fields).
pub const LARGE_BASE: u32 = MAP_LAYERS + CITY_LAYERS;
const _: () = assert!(LARGE_BASE + large_maps::MAX_LAYERS <= 256);
/// While streaming, the most city textures sent to the GPU a frame. Their meshes follow them,
/// so those are spread too.
const CITY_TEXTURES_A_FRAME: usize = 4;
/// While streaming, the most retained-mesh vertex data sent to the GPU in a frame (about
/// 4 ms at the measured 5 GB/s); one mesh larger than this may still go alone.
const MESH_UPLOAD_BYTES_A_FRAME: u64 = 24 << 20;
/// Layers below this hold the maps whose layer numbers are packed into 6-bit fields (the grass
/// and paving detail of landscaped meshes and faces). They are placed first and kept there.
const PACKED_DETAIL_LAYERS: usize = 64;
/// A city map that is not on the GPU yet; what uses it is left out of the frame.
const NOT_YET: u32 = u32::MAX;
/// The colours of one palette (a face's slots); an index past them reads the last.
pub const PALETTE_SIZE: usize = 64;

/// A triangle in view space, its corners' colours (RGBA, 0..1), and optionally a texture, which
/// the corners' colours then shade (white shows it as it is). Textures are mapped with perspective correction, filtered smoothly in
/// colour (each of the four nearest texels looked up in the palette, then blended) and blended
/// between mip levels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Triangle {
    pub positions: [[f32; 3]; 3],
    pub colours: [[f32; 4]; 3],
    pub texture: Option<FaceTexture>,
    /// Burning: animated fire over the face instead of its texture, in the corners' colours,
    /// with `fire` coordinates (0..1 across the burning shape) at the corners.
    pub fire: Option<[[f32; 2]; 3]>,
    /// The corners' unit normals in view space. With them and the batch's [`Light`] the face is
    /// lit per pixel as FFED3D lights its models; without, it is shown as coloured.
    pub normals: Option<[[f32; 3]; 3]>,
}

/// A directional light for a batch's lit faces (FFED3D's `ships.fx`/`models.fx` inputs).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Light {
    /// The unit vector from the object towards the light, in view space.
    pub direction: [f32; 3],
    /// The light's colour (0..1).
    pub colour: [f32; 3],
    /// The ambient level `models.fx` adds (FFED3D passes 32/255).
    pub ambient: f32,
    /// `ships.fx`'s lighting (a ship) rather than `models.fx`'s (every other model).
    pub ship: bool,
    /// Light an exterior building using the geometric face normal.
    pub building: bool,
    /// A space station's hull (with `building`): painted metal that mirrors the sky and
    /// the planet it circles, and takes that planet's light on its dark side.
    pub hull: Option<Surroundings>,
}

/// The light of the air and the ground round a lit building or craft, which the sun's direct
/// light leaves out: open sky overhead, and the ground and a city's lamps below. A surface takes
/// the sky on its upward side and the ground on its downward side, so shaded walls and hulls
/// follow the planet's light level instead of staying one flat shade.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Environment {
    /// The unit vector away from the planet's centre, in view space.
    pub up: [f32; 3],
    /// What a surface facing straight up receives (linear, 0..1).
    pub sky: [f32; 3],
    /// What a surface facing straight down receives.
    pub ground: [f32; 3],
}

/// What a station's hull has around it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Surroundings {
    /// The unit vector towards the nearest planet's centre, in view space.
    pub planet: [f32; 3],
    /// The sine of the planet's angular radius: 0 with no planet, towards 1 in a low orbit.
    pub size: f32,
    /// The colour of the planet's sunlit side (0..1).
    pub colour: [f32; 3],
}

/// The finish and weathering of a paved concrete surface. The shader varies
/// its aggregate, staining, joints, cracks and cover by this, so a spaceport,
/// a mining colony and a desert outpost do not wear the same grey.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Concrete {
    /// Smooth polished slabs: high-technology spaceports.
    Polished = 0,
    /// Coarse stained pours: mining and industry.
    Industrial = 1,
    /// Reinforced slabs with saw-cut joints: landing pads.
    Slabs = 2,
    /// Patched cracked ground: older settlements.
    Cracked = 3,
    /// Sooted, oil-marked yards: industrial areas.
    Dirty = 4,
    /// Pale and rimed: cold worlds.
    Frosted = 5,
    /// Grit and dust over warm stone: dry worlds.
    Dusty = 6,
}

impl Concrete {
    /// How many there are.
    pub const COUNT: u32 = 7;
}

/// The first sentinel map a [`Concrete`] style takes: `u32::MAX - CONCRETE_FIRST - style`.
const CONCRETE_FIRST: u32 = 24;

/// Which of the scene's [`Scene::maps`] a triangle shows, in which of its
/// [`Scene::palettes`], and the corners' coordinates in the map (0..1). With `colour` the map
/// is one of [`Scene::colour_maps`] instead, shown in its own colours (no palette).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FaceTexture {
    pub map: u32,
    pub palette: u32,
    pub uvs: [[f32; 2]; 3],
    pub colour: bool,
    /// A value at each corner the material reads (the coast's landness: above 0 is land,
    /// below 0 sea, and the shore runs where it crosses 0).
    pub field: [f32; 3],
    /// Third planet-space coordinate for the procedural terrain materials.
    pub terrain_z: [f32; 3],
}

impl FaceTexture {
    const SHIP_MATERIAL: u32 = 1 << 28;
    /// As the `palette` of a full-colour face: a sign that shines after dark.
    pub const LIT_SIGN: u32 = 0x4000_0000;
    /// A pad-number decal. The palette carries its colour-map index plus one.
    pub const PAD_NUMBER: u32 = u32::MAX - 21;
    pub const PAD_GUIDANCE: u32 = u32::MAX - 22;

    /// Whether `map` is one of the concrete finishes ([`FaceTexture::concrete`]).
    pub fn is_concrete(map: u32) -> bool {
        (u32::MAX - CONCRETE_FIRST - Concrete::COUNT + 1..=u32::MAX - CONCRETE_FIRST).contains(&map)
    }

    /// A radial ring profile sampled in planet-radius units. The field is
    /// the signed distance along the sun direction, in the same units.
    pub fn planet_ring(uvs: [[f32; 2]; 3], profile: u32, sunward: [f32; 3]) -> Self {
        Self {
            map: u32::MAX - 15,
            palette: profile,
            uvs,
            colour: true,
            field: sunward,
            terrain_z: [0.0; 3],
        }
    }

    /// A settlement face that lights up at night. `uvs` are metres across and up
    /// the face and `seed` sets one building's pattern of lamps apart.
    pub fn settlement(kind: SettlementFace, uvs: [[f32; 2]; 3], seed: u16) -> Self {
        Self {
            map: u32::MAX - 16,
            palette: kind as u32,
            uvs,
            colour: true,
            field: [f32::from(seed); 3],
            terrain_z: [0.0; 3],
        }
    }

    /// A fogged, self-lit decal on a building facade.
    pub fn window_light() -> Self {
        Self {
            map: u32::MAX - 14,
            palette: 0,
            uvs: [[0.0; 2]; 3],
            colour: true,
            field: [0.0; 3],
            terrain_z: [0.0; 3],
        }
    }

    /// Attach two contiguous colour/normal-roughness pairs to a colour atlas.
    /// Its green areas identify planting, while the paths use the paving pair.
    pub fn with_landscaping(mut self, grass: u16, paving: u16) -> Self {
        self.palette = 0x8000_0000 | u32::from(grass) | (u32::from(paving) << 16);
        self
    }

    /// Attach a colour layer and a linear data layer (normal XY, roughness B)
    /// to a procedural surface, retaining its coordinates and material type.
    pub fn with_surface_maps(mut self, colour: u16, data: u16) -> Self {
        self.palette = (u32::from(colour) | (u32::from(data) << 16)) + 1;
        self
    }

    /// Attach packed normal XY, roughness and metallic, plus emissive RGB and height.
    pub fn with_ship_material(mut self, surface: usize, glow: usize) -> Self {
        if surface < 1 << 14 && glow < 1 << 14 {
            self.palette = Self::SHIP_MATERIAL | surface as u32 | ((glow as u32) << 14);
        }
        self
    }

    /// Procedural pavement in station-local coordinates, in metres.
    pub fn pavement(uvs: [[f32; 2]; 3]) -> Self {
        Self {
            map: u32::MAX,
            palette: 0,
            uvs,
            colour: true,
            field: [0.0; 3],
            terrain_z: [0.0; 3],
        }
    }

    /// Concrete with a finish and weathering of its own (see [`Concrete`]);
    /// `uvs` are metres across and along the face.
    pub fn concrete(style: Concrete, uvs: [[f32; 2]; 3]) -> Self {
        Self {
            map: u32::MAX - CONCRETE_FIRST - style as u32,
            palette: 0,
            uvs,
            colour: true,
            field: [0.0; 3],
            terrain_z: [0.0; 3],
        }
    }

    /// Let pad paint and markers win depth against the port's authored floor.
    /// The offset only affects depth. The pad is still projected at its game position.
    pub fn with_pad_depth(mut self, offset: f32) -> Self {
        self.field = [offset; 3];
        self
    }

    /// High-altitude surface material, in planet-local coordinates.
    pub fn orbital_ground(uvs: [[f32; 2]; 3]) -> Self {
        Self {
            map: u32::MAX - 1,
            palette: 0,
            uvs,
            colour: true,
            field: [0.0; 3],
            terrain_z: [0.0; 3],
        }
    }

    /// Sea and ice use the coastline polygons emitted by the terrain generator.
    pub fn ocean(uvs: [[f32; 2]; 3]) -> Self {
        Self {
            map: u32::MAX - 2,
            palette: 0,
            uvs,
            colour: true,
            field: [0.0; 3],
            terrain_z: [0.0; 3],
        }
    }

    /// Grass and scrub cover in planet-local coordinates.
    pub fn ground_cover(uvs: [[f32; 2]; 3]) -> Self {
        Self {
            map: u32::MAX - 3,
            palette: 0,
            uvs,
            colour: true,
            field: [0.0; 3],
            terrain_z: [0.0; 3],
        }
    }

    pub fn glass() -> Self {
        Self {
            map: u32::MAX - 4,
            palette: 0,
            uvs: [[0.0; 2]; 3],
            colour: true,
            field: [0.0; 3],
            terrain_z: [0.0; 3],
        }
    }

    /// One triangular pane of a glass dome, drawn with its struts, reflections and
    /// sun glint. `uvs` are two barycentric coordinates and `seed` tilts the pane a
    /// little. The face's normals are the dome's upward axis, its colours' RGB the
    /// light from inside and their alpha the daylight (0..1).
    pub fn dome_glass(uvs: [[f32; 2]; 3], seed: u16) -> Self {
        Self {
            map: u32::MAX - 18,
            palette: 0,
            uvs,
            colour: true,
            field: [f32::from(seed); 3],
            terrain_z: [0.0; 3],
        }
    }

    pub fn lift_metal(uvs: [[f32; 2]; 3]) -> Self {
        Self {
            map: u32::MAX - 5,
            palette: 0,
            uvs,
            colour: true,
            field: [0.0; 3],
            terrain_z: [0.0; 3],
        }
    }

    /// A station interior's own surface, lit by its lamps. `material` chooses how it
    /// takes the light; give its colour and relief maps with
    /// [`FaceTexture::with_surface_maps`]. The corners' colours tint it.
    pub fn interior(uvs: [[f32; 2]; 3], material: u8) -> Self {
        Self {
            map: u32::MAX - 19,
            palette: 0,
            uvs,
            colour: true,
            field: [f32::from(material); 3],
            terrain_z: [0.0; 3],
        }
    }

    /// A face showing the live picture of [`Renderer::render_screen`], lit from within;
    /// the corners' colours dim it.
    pub fn screen(uvs: [[f32; 2]; 3]) -> Self {
        Self {
            map: u32::MAX - 17,
            palette: 0,
            uvs,
            colour: true,
            field: [0.0; 3],
            terrain_z: [0.0; 3],
        }
    }

    pub fn lift_strip() -> Self {
        Self {
            map: u32::MAX - 6,
            palette: 0,
            uvs: [[0.0; 2]; 3],
            colour: true,
            field: [0.0; 3],
            terrain_z: [0.0; 3],
        }
    }

    pub fn cliff(uvs: [[f32; 2]; 3]) -> Self {
        Self {
            map: u32::MAX - 7,
            palette: 0,
            uvs,
            colour: true,
            field: [0.0; 3],
            terrain_z: [0.0; 3],
        }
    }

    /// An exposed rock slope. All three coordinates are local metres so the
    /// layers can follow elevation continuously across the mesh.
    pub fn regolith(points: [[f32; 3]; 3]) -> Self {
        Self {
            field: [1.0; 3],
            terrain_z: points.map(|p| p[1]),
            ..Self::cliff(points.map(|p| [p[0], p[2]]))
        }
    }

    /// The sea-level b    field: [0.0; 3],
    /// The sea-level backing under a planet's drawn ground: shown through cracks and past the
    /// ground's reach, taking the haze colour of the air along the ray at the horizon.
    pub fn backing() -> Self {
        Self {
            map: u32::MAX - 9,
            palette: 0,
            uvs: [[0.0; 2]; 3],
            colour: true,
            field: [0.0; 3],
            terrain_z: [0.0; 3],
        }
    }

    /// A shore face: ground (`sea` false) or sea (`sea` true) that shows the other side of the
    /// coast where the per-corner landness `field` (above 0 land) crosses 0.
    pub fn coast(uvs: [[f32; 2]; 3], field: [f32; 3], sea: bool) -> Self {
        Self {
            map: u32::MAX - if sea { 11 } else { 10 },
            palette: 0,
            uvs,
            colour: true,
            field,
            terrain_z: [0.0; 3],
        }
    }

    pub fn lake(uvs: [[f32; 2]; 3], depth: [f32; 3]) -> Self {
        Self {
            map: u32::MAX - 12,
            field: depth,
            ..Self::ocean(uvs)
        }
    }

    /// Grass that bends in the wind: `heights` are the corners' heights above the
    /// root in view units and `phase` sets the tuft's place in the gust pattern.
    pub fn grass(heights: [f32; 3], phase: f32) -> Self {
        Self {
            map: u32::MAX - 20,
            palette: 0,
            uvs: [[0.0; 2]; 3],
            colour: true,
            field: heights,
            terrain_z: [phase; 3],
        }
    }

    pub fn foliage(points: [[f32; 3]; 3]) -> Self {
        Self {
            map: u32::MAX - 13,
            palette: 0,
            uvs: points.map(|[x, y, _]| [x, y]),
            colour: true,
            field: [0.0; 3],
            terrain_z: points.map(|[_, _, z]| z),
        }
    }

    pub fn river(uvs: [[f32; 2]; 3], speed: f32) -> Self {
        Self {
            map: u32::MAX - 8,
            palette: 0,
            uvs,
            colour: true,
            field: [speed; 3],
            terrain_z: [0.0; 3],
        }
    }
}

/// A palette: [`PALETTE_SIZE`] colours (RGBA, 0..1; an alpha below a half is a hole).
pub type Palette = [[f32; 4]; PALETTE_SIZE];

/// A line in view space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Line {
    pub positions: [[f32; 3]; 2],
    pub colour: [f32; 4],
    /// Its width in pixels (anti-aliased; at least one).
    pub width: f32,
}

/// A line as the GPU reads it: both ends, the colour, the width and the place in its batch.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct WideLine {
    a: [f32; 3],
    width: f32,
    b: [f32; 3],
    layer: f32,
    colour: [f32; 4],
    depth_scale: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FacilityLighting {
    /// Diffuse sky light on exterior surfaces.
    pub sky: [f32; 3],
    /// Optional authored emission map, in the same UVs as the skin.
    pub emission_map: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RingShadow {
    pub normal: [f32; 3],
    pub profile: u32,
}

/// A burst of sparks whose ways, speeds and lives are worked out per particle on
/// the GPU from the burst's seed and the particle's index: the CPU hands over a
/// record, the card animates every particle.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sparks {
    /// The burst's centre, view space.
    pub centre: [f32; 3],
    /// How far the fastest spark flies, view units.
    pub reach: f32,
    /// The hottest colour; a spark cools to deep red as it dies.
    pub colour: [f32; 3],
    /// How many sparks.
    pub count: u32,
    /// Chooses this burst's ways, speeds and lives.
    pub seed: u32,
    /// Brightness multiplier; 0 draws none.
    pub strength: f32,
    /// How long the longest-lived spark lasts, seconds.
    pub life: f32,
    /// A pull in view space, view units a second squared (a world's gravity).
    pub gravity: [f32; 3],
}

/// One object's geometry, depth-tested within itself. Batches are drawn in order, each over the
/// last (the caller's painter order between objects, which may use different view-space scales),
/// so only the faces of one batch hide each other by depth. Within a batch a later triangle wins
/// over an earlier one at the same depth (decals lying on a hull).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Batch {
    pub triangles: Vec<Triangle>,
    pub meshes: Vec<MeshInstance>,
    /// Offscreen faces kept for the sunlight shadow map.
    pub shadow_geometry: Vec<[[f32; 3]; 3]>,
    pub lines: Vec<Line>,
    /// Atmospheres drawn over the batch's faces (a planet's).
    pub atmospheres: Vec<Atmosphere>,
    /// Lights and stars: round glows facing the eye, hidden by the batch's nearer faces.
    pub sprites: Vec<Sprite>,
    /// Transparent surfaces composited after the opaque geometry and retained meshes.
    pub translucent_faces: Vec<Triangle>,
    /// Flames: engine plumes and fireballs, animated, adding their light.
    pub flames: Vec<Flame>,
    /// Ray-built fire, smoke, rifts and lightning, drawn in this order over the flames.
    pub volumes: Vec<Volume>,
    /// GPU-evaluated spark bursts, drawn over the flames.
    pub sparks: Vec<Sparks>,
    /// The light the batch's faces with normals are lit by.
    pub light: Option<Light>,
    /// The sky and ground light added to the batch's lit faces (with a `light`).
    pub environment: Option<Environment>,
    /// Local air in the same view units as the triangles.
    pub fog: Option<Atmosphere>,
    /// View-unit conversion for shadows. A negative value marks terrain, which
    /// receives shadows without determining the bounds of the map.
    pub shadow_scale: f32,
    /// Depth units shared with adjacent batches. Zero starts a painter layer.
    pub depth_scale: f32,
    /// Daylight exposure for legacy materials whose illumination is baked.
    pub daylight: Option<f32>,
    pub facility: Option<FacilityLighting>,
    /// Ring plane and opacity profile used to shade an indexed orbital globe.
    pub ring_shadow: Option<RingShadow>,
}

/// Static vertex data for an opaque authored model. Positions and normals are
/// local to the model, including its authored scale and offset.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct MeshVertex {
    pub position: [f32; 3],
    /// Positive for landscaping, negative for scenery with matte lighting.
    pub landscape: f32,
    pub normal: [f32; 3],
    pub uv: [f32; 2],
    pub colour: [f32; 4],
    /// Moisture for procedural woodland, or tree coverage for a mesh without it.
    pub canopy: f32,
    /// Wrapped body-space Y in metres for retained terrain materials.
    pub terrain_y: f32,
    /// Bounded visual offset in tile space, in metres.
    pub relief: [f32; 3],
}

/// What lights a settlement face carries after dark.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum SettlementFace {
    /// A wall with rooms behind it.
    Wall = 0,
    /// A road, lit by a line of lamps.
    Street = 1,
    /// Open paving, lit by a grid of lamps.
    Paving = 2,
    /// A roof or field: no lamps of its own.
    Dark = 3,
    /// A window band, lit along its length.
    Band = 4,
}

/// The retained city's repeated façade material.
pub const CITY_FACADE: f32 = -0.25;
/// Settlement ground: textured like a façade, lit by lamps after dark. Its
/// texture's alpha, from a half to one, is how strongly street lamps pool their
/// light on it.
pub const CITY_FLOOR: f32 = -0.125;
/// Settlement furniture and machines, coloured from a palette: where the
/// texture's alpha is below 0.8 the colour gives light after dark.
pub const CITY_PROP: f32 = -0.1875;
/// The pool of light under a lamp, added over the ground after dark: a mesh
/// whose first vertex carries this is drawn that way. Its uv runs -1 to 1 across
/// the pool and its colour is the light's.
pub const CITY_POOL: f32 = -0.15625;
/// A worn track in the ground: a mesh whose first vertex carries this multiplies
/// what is under it. Its uv runs -1 to 1 across and in metres along, and its
/// colour is what the wear does to the ground's.
pub const CITY_TRACK: f32 = -0.171875;

#[derive(Debug, PartialEq)]
pub struct StaticMesh {
    pub vertices: Vec<MeshVertex>,
    pub bounds: [[f32; 3]; 2],
}

#[derive(Clone, Debug, PartialEq)]
pub struct MeshInstance {
    pub mesh: std::sync::Arc<StaticMesh>,
    pub rows: [[f32; 3]; 3],
    pub origin: [f32; 3],
    pub map: u32,
    pub landscaping: Option<[u16; 2]>,
    pub woodland: Option<TerrainWoodland>,
    pub geology: Option<TerrainGeology>,
    pub relief_weight: f32,
    /// For a city façade mesh, the seed of its pattern of lit windows (else 0).
    pub windows: u16,
    /// Coverage of an authored scenery mesh during its distance fade.
    pub opacity: f32,
    /// Off-camera terrain retained for the sunlight depth pass.
    pub shadow_only: bool,
    /// Shared immutable index pattern for a terrain tile.
    pub indices: Option<&'static [u16]>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TerrainWoodland {
    /// Body-space offset removed when wrapping the tile's material coordinates.
    pub origin: [f32; 3],
    pub seed: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum GeologyKind {
    Airless = 1,
    Dust = 2,
    Ice = 3,
    Layered = 4,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TerrainGeology {
    pub kind: GeologyKind,
    pub seed: u16,
    /// Body-space offset removed when wrapping terrain material coordinates.
    pub origin: Option<[f32; 3]>,
}

impl MeshInstance {
    pub fn vertex_position(&self, vertex: &MeshVertex) -> [f32; 3] {
        if self.relief_weight <= 0.0 {
            return vertex.position;
        }
        let length = |v: [f32; 3]| v.into_iter().map(|p| p * p).sum::<f32>().sqrt();
        let distance = length(self.point(vertex.position)) / length(self.rows[0]).max(1.0e-6);
        let airless = self.geology.is_some_and(|g| g.kind == GeologyKind::Airless);
        let (near, far) = if airless {
            (1800.0, 6500.0)
        } else {
            (420.0, 1800.0)
        };
        let t = ((distance - near) / (far - near)).clamp(0.0, 1.0);
        let weight = self.relief_weight * (1.0 - t * t * (3.0 - 2.0 * t));
        std::array::from_fn(|k| vertex.position[k] + vertex.relief[k] * weight)
    }

    /// Transform a mesh-local point into camera space.
    pub fn point(&self, p: [f32; 3]) -> [f32; 3] {
        std::array::from_fn(|k| {
            self.origin[k]
                + self.rows[0][k] * p[0]
                + self.rows[1][k] * p[1]
                + self.rows[2][k] * p[2]
        })
    }

    pub fn view_bounds(&self) -> [[f32; 3]; 2] {
        let [low, high] = self.mesh.bounds;
        let middle = self.point(std::array::from_fn(|k| (low[k] + high[k]) * 0.5));
        let half: [f32; 3] = std::array::from_fn(|k| (high[k] - low[k]) * 0.5);
        let reach: [f32; 3] =
            std::array::from_fn(|k| (0..3).map(|j| self.rows[j][k].abs() * half[j]).sum());
        [-1.0, 1.0].map(|side| std::array::from_fn(|k| middle[k] + side * reach[k]))
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct MeshDraw {
    transform: [[f32; 4]; 3],
    material: [f32; 4],
    settings: [f32; 4],
    facility: [f32; 4],
    opacity: f32,
    relief_weight: f32,
}

struct CachedMesh {
    source: std::sync::Weak<StaticMesh>,
    vertices: wgpu::Buffer,
}

/// A run of retained-mesh instances that share one mesh buffer, index pattern
/// and pipeline, drawn as one instanced call: `instances` draws from `first`.
struct RetainedDraw {
    vertices: wgpu::Buffer,
    indices: Option<wgpu::Buffer>,
    count: u32,
    first: u32,
    instances: u32,
    casts_shadow: bool,
    shadow_only: bool,
    /// What lies over the solid ground: 0 nothing (solid), 1 a track, 2 a lamp's pool.
    over: u8,
}

impl RetainedDraw {
    /// Whether `self` and `next` can be one draw (consecutive instances of the same mesh).
    fn continues(&self, next: &Self) -> bool {
        self.vertices == next.vertices
            && self.indices == next.indices
            && self.count == next.count
            && self.casts_shadow == next.casts_shadow
            && self.shadow_only == next.shadow_only
            && self.over == next.over
            && self.first + self.instances == next.first
    }
}

/// What an engine plume is doing for Modern exhaust shading. Non-engine
/// effects use `Generic`. An engine in the `Off` state emits no light.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum EngineState {
    #[default]
    Generic,
    Off,
    /// Engines lit but hardly thrusting: a faint glow inside the nozzle.
    Idle,
    /// A short, concentrated plume.
    Low,
    /// The long, bright plume of full thrust.
    Full,
    /// The boosters: rapid expansion and more light.
    Boost,
    /// Misfiring: irregular output, flicker and sparks.
    Damaged,
    /// A short burst from a directional thruster.
    Manoeuvring,
}

impl EngineState {
    /// The code the exhaust shader reads.
    pub fn code(self) -> f32 {
        match self {
            Self::Generic | Self::Off => 0.0,
            Self::Idle => 1.0,
            Self::Low => 2.0,
            Self::Full => 3.0,
            Self::Boost => 4.0,
            Self::Damaged => 5.0,
            Self::Manoeuvring => 6.0,
        }
    }
}

/// An engine plume's state, carried with a [`Flame`]: what it is doing, the air it is in,
/// its thrust and its damage. Levels are kept as bytes so the whole thing stays `Eq` and
/// copies cheaply into the vertex buffer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Engine {
    pub state: EngineState,
    /// Atmospheric density at the engine: 0 is vacuum, 255 thick air.
    pub pressure: u8,
    /// Thrust level, 0 to 255.
    pub throttle: u8,
    /// Damage level, 0 to 255.
    pub damage: u8,
}

impl Engine {
    pub fn new(state: EngineState) -> Self {
        Self {
            state,
            ..Self::default()
        }
    }

    fn quantize(value: f32) -> u8 {
        (value.clamp(0.0, 1.0) * 255.0).round() as u8
    }

    pub fn with_state(mut self, state: EngineState) -> Self {
        self.state = state;
        self
    }

    pub fn with_pressure(mut self, pressure: f32) -> Self {
        self.pressure = Self::quantize(pressure);
        self
    }

    pub fn with_throttle(mut self, throttle: f32) -> Self {
        self.throttle = Self::quantize(throttle);
        self
    }

    pub fn with_damage(mut self, damage: f32) -> Self {
        self.damage = Self::quantize(damage);
        self
    }

    /// A level 0..255 back as 0..1.
    pub fn fraction(level: u8) -> f32 {
        f32::from(level) / 255.0
    }
}

/// A flame from `a` to `b` (view space), `width` across at `a` and `end` across at `b` (view
/// units), hottest at `a` in `core` and cooling to `edge`, flickering with time; with `a` and
/// `b` the same, a round fireball `width` across. `seed` keeps neighbouring flames apart. A glow
/// (an engine's) adds its light to what lies behind it; a flame with `body` (an explosion's fire)
/// is drawn over it by how thick it is, so lit debris and overlapping fireballs stay fire-coloured
/// instead of adding up past white. `engine` tells the exhaust what an engine plume is doing;
/// the default (`Generic`) draws the original glow look.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Flame {
    pub a: [f32; 3],
    pub b: [f32; 3],
    pub width: f32,
    pub end: f32,
    pub core: [f32; 3],
    pub edge: [f32; 3],
    pub seed: f32,
    pub body: bool,
    pub engine: Engine,
}

/// One spark burst as the GPU reads it: the same for every particle it draws.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct SparkVertex {
    centre: [f32; 3],
    reach: f32,
    colour: [f32; 3],
    strength: f32,
    seed: u32,
    count: u32,
    life: f32,
    pad: f32,
    gravity: [f32; 3],
    pad2: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct FlameVertex {
    a: [f32; 3],
    width: f32,
    b: [f32; 3],
    end: f32,
    core: [f32; 3],
    seed: f32,
    edge: [f32; 3],
    body: f32,
    depth_scale: f32,
    state: f32,
    pressure: f32,
    throttle: f32,
    damage: f32,
}

/// A point of light at `position` (view space): a soft round core `size` pixels across in
/// `colour`, and optionally a fainter halo `halo_size` pixels across round it. Its light is added
/// to what lies behind it, and may be brighter than white (1).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sprite {
    pub position: [f32; 3],
    /// Diameter in pixels. A negative diameter selects a coreless optical halo.
    pub size: f32,
    pub colour: [f32; 3],
    pub halo_size: f32,
    pub halo: [f32; 3],
    pub photosphere: bool,
    /// Strength of the horizontal optical streak, relative to the halo.
    pub streak: f32,
    /// Test against geometry at the source, without the legacy hull-glow pull forward.
    pub depth_test_at_source: bool,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct SpriteVertex {
    position: [f32; 3],
    size: f32,
    colour: [f32; 3],
    halo_size: f32,
    halo: [f32; 3],
    photosphere: f32,
    streak: f32,
    depth_factor: f32,
}

/// Planet-fixed visual weather. The rows turn a view ray into the planet's
/// rotating frame so the same cloud patterns appear in flight and from orbit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Clouds {
    pub vegetation: bool,
    /// Absolute latitude (sine) at which the surface starts to freeze.
    pub snowline: f32,
    pub rows: [[f32; 3]; 3],
    pub seed: f32,
    pub phase: f32,
    pub coverage: f32,
    /// Base and thickness as fractions of the modelled atmosphere.
    pub base_fraction: f32,
    pub thickness_fraction: f32,
    pub storm: f32,
    /// Liquid precipitation intensity below cloud base.
    pub rain: f32,
    pub snow: f32,
    pub mist: f32,
    pub flash: f32,
    pub colour: [f32; 3],
}

/// The air close to the ground, seen from inside it: haze that thickens with
/// distance and low down, and the lamp light of settlements it throws back.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GroundAir {
    /// Metres in the atmosphere's outer radius.
    pub outer_metres: f32,
    /// The haze's extinction per metre at the planet's radius.
    pub haze: f32,
    /// The height in metres over which the haze thins by e.
    pub height: f32,
    /// The density of the sky the haze takes its colour from.
    pub sky_density: f32,
    /// How much a cloud cover greys the haze, 0..1.
    pub overcast: f32,
    /// Lamp light thrown back by the air (rgb); zero by day.
    pub glow: [f32; 3],
}

/// A planet's atmosphere: a shell from the surface to `outer` round `centre` (view space),
/// traced per pixel. Its haze is thicker the longer and lower a view ray runs through it, and
/// lit by the star on the side facing it.
#[derive(Clone, Debug, PartialEq)]
pub struct Atmosphere {
    pub centre: [f32; 3],
    pub radius: f32,
    pub outer: f32,
    /// The haze colour (0..1).
    pub colour: [f32; 3],
    /// The unit direction towards the star, in view space.
    pub sun: [f32; 3],
    /// How dense the haze is (1 the usual).
    pub density: f32,
    /// Wavelength-dependent extinction that absorbs light without scattering it.
    pub absorption: [f32; 3],
    /// The colour of the forward glow round the star seen through the haze (white `[1.0; 3]`
    /// in the clear; a low star's is dimmer and redder).
    pub glow: [f32; 3],
    /// Use the analytic atmosphere and cloud shader in place of the legacy shell material.
    pub scattering: bool,
    /// Clear-air daylight with stronger Rayleigh scattering and diffuse sky fill.
    pub blue_daylight: bool,
    /// This shell is drawn behind the local terrain, including uncovered ground rays.
    pub ground_backdrop: bool,
    pub clouds: Option<Clouds>,
    pub ground_air: Option<GroundAir>,
    pub skin: Option<AtmosphereSkin>,
}

/// The inputs of FFED3D's `atmosphere.fx` for one planet (its `textures.cfg` section and
/// `atmosphereN.png` gradient). The shell's `outer` must be the planet's radius times
/// FFED3D's `atmosphereRatio`.
#[derive(Clone, Debug, PartialEq)]
pub struct AtmosphereSkin {
    /// `AtmosphereOpacity`.
    pub opacity: f32,
    /// `StretchAmt`: where the horizon falls on the sphere.
    pub stretch: f32,
    /// `Atmosphere_G`: the Mie scattering anisotropy (-1..-0.5).
    pub g: f32,
    /// `SurfaceTweak`: scales the surface radius the shading starts from.
    pub surface_tweak: f32,
    /// `SunGlow`: the bright area round the sun is the light's colour (else the sky's).
    pub sun_glow: bool,
    /// `ShadeAtmosphere`: shade by the light's position (else a constant gradient).
    pub shade: bool,
    /// The light's colour (`lightcol`).
    pub light: [f32; 3],
    /// The gradient `gTex`: its size and RGBA texels, row by row from the top.
    pub gradient_size: [u32; 2],
    pub gradient: Vec<[f32; 4]>,
}

/// [`Atmosphere`] as the GPU reads it: everything in units of the outer radius.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Shell {
    centre: [f32; 3],
    radius: f32,
    colour: [f32; 3],
    density: f32,
    sun: [f32; 3],
    glow: [f32; 3],
    /// The skin's header in the skins buffer (in vec4s), or -1.
    skin: f32,
    flags: u32,
    absorption: [f32; 3],
}

/// A generated sky: the galaxy's band with its dust lanes and red clouds of hydrogen, and stars,
/// in front of [`DEEP_SPACE`]. `rows` turn view space into the sky's space (row `k` is the sky's
/// axis `k` in view space), whose plane `y = 0` is the galaxy's. `key` is the background image's
/// sky colour (`0x00RRGGBB`), let through as transparent; its colour is never seen. The same
/// `seed` gives the same sky.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sky {
    pub rows: [[f32; 3]; 3],
    pub key: u32,
    pub stars: bool,
    pub seed: f32,
    pub strength: f32,
    /// Radial scale of the star heads and fractional length of their inward trails.
    pub star_motion: Option<[f32; 2]>,
    /// Places that bend the starlight behind them: a direction in view space and, in `w`,
    /// the angle (radians) of the ring they draw it into. An angle of 0 is none.
    pub lenses: [[f32; 4]; 4],
}

/// A small coloured light in the common object view space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LocalLight {
    pub position: [f32; 3],
    pub radius: f32,
    pub colour: [f32; 3],
    /// Facing of a broad emitter, in common view space. None is omnidirectional.
    pub direction: Option<[f32; 3]>,
}

pub const MAX_LOCAL_LIGHTS: usize = 16;

/// The most buildings that shade the ground round them at once.
pub const MAX_OCCLUDERS: usize = 32;

/// The city pieces of a scene as vertical bars in the scaled view space the lights use: each is
/// `[[foot x, y, z, half-width], [top x, y, z, 0]]`. The nearest [`MAX_OCCLUDERS`] to the eye.
fn site_occluders(scene: &Scene) -> Vec<[[f32; 4]; 2]> {
    let mut found: Vec<(f32, [[f32; 4]; 2])> = Vec::new();
    for batch in &scene.batches {
        let scale = batch.shadow_scale.abs();
        if scale <= 0.0 {
            continue;
        }
        for mesh in &batch.meshes {
            if mesh.shadow_only
                || mesh.opacity <= 0.0
                || mesh
                    .mesh
                    .vertices
                    .first()
                    .is_none_or(|v| v.landscape != CITY_FACADE)
            {
                continue;
            }
            let [low, high] = mesh.mesh.bounds;
            let middle = [(low[0] + high[0]) * 0.5, 0.0, (low[2] + high[2]) * 0.5];
            let at = |y: f32| mesh.point([middle[0], y, middle[2]]).map(|p| p * scale);
            let (foot, top) = (at(low[1]), at(high[1]));
            let size = mesh.rows[0].iter().map(|v| v * v).sum::<f32>().sqrt();
            let half = 0.5 * ((high[0] - low[0]) * (high[2] - low[2])).abs().sqrt() * size * scale;
            let near = foot.iter().map(|v| v * v).sum::<f32>();
            if half.is_finite() && half > 0.0 && near.is_finite() {
                found.push((
                    near,
                    [
                        [foot[0], foot[1], foot[2], half],
                        [top[0], top[1], top[2], 0.0],
                    ],
                ));
            }
        }
    }
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    found.truncate(MAX_OCCLUDERS);
    found.into_iter().map(|(_, bar)| bar).collect()
}

/// Local water lighting, sea level and the weather lying on the ground. All
/// quantities are presentation-only.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Water {
    pub sky: [f32; 3],
    pub cloud: f32,
    pub wind: f32,
    pub sun: [f32; 4],
    pub moon: [f32; 4],
    pub tide: f32,
    pub centre: [f32; 3],
    pub metres_per_unit: f32,
    pub liquid: f32,
    /// Surface gravity in m/s².
    pub gravity: f32,
    /// Liquid absorption coefficients in inverse metres, by RGB channel.
    pub absorption: [f32; 3],
    /// Colour multiplier for light scattered by the liquid.
    pub liquid_tint: [f32; 3],
    /// Surface ripple damping relative to ordinary water.
    pub viscosity: f32,
    pub rows: [[f32; 3]; 3],
    /// Snow settled on up-facing surfaces, 0..1.
    pub snow: f32,
    /// Wetness of the ground, 0..1: rain raises it, it dries slowly.
    pub wet: f32,
    /// The rain falling now at the eye, 0..1: its drops splash where they hit.
    pub rain: f32,
    /// The local up (towards the sky) in view space.
    pub up: [f32; 3],
}

impl Default for Water {
    fn default() -> Self {
        Self {
            sky: [0.12, 0.21, 0.28],
            cloud: 0.0,
            wind: 0.24,
            sun: [0.0; 4],
            moon: [0.0; 4],
            tide: 0.0,
            centre: [0.0; 3],
            metres_per_unit: 0.0,
            liquid: 1.0,
            gravity: 9.81,
            absorption: [0.78, 0.28, 0.13],
            liquid_tint: [1.0; 3],
            viscosity: 1.0,
            rows: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            snow: 0.0,
            wet: 0.0,
            rain: 0.0,
            up: [0.0, 1.0, 0.0],
        }
    }
}

/// What to draw.
#[derive(Clone, Debug, PartialEq)]
pub struct Scene {
    /// The picture's size in pixels.
    pub width: u32,
    pub height: u32,
    /// Shown behind everything, stretched over the whole picture (smoothly filtered).
    pub background: Option<Image>,
    pub projection: Projection,
    pub batches: Vec<Batch>,
    pub water: Water,
    pub shadow_sun: Option<[f32; 3]>,
    pub surface_shadow: Option<SurfaceShadow>,
    pub local_lights: Vec<LocalLight>,
    pub secondary_stars: Vec<StellarLight>,
    /// How strongly bright parts glow (0 none): they are blurred at half size and added back.
    pub bloom: f32,
    /// Seconds of presentation time, for animated fire (any running clock; not game time).
    pub time: f32,
    /// A generated sky behind everything; the background image then lets it through wherever
    /// it shows the sky's key colour.
    pub sky: Option<Sky>,
    /// How many times the picture's size the 3-D view is drawn at before it is filtered down
    /// (0.5 to 2; below 1 it is drawn smaller and enlarged, the cheap way to hold a frame rate;
    /// on top of the multisampling). Sizes given in pixels are the picture's.
    pub supersample: f32,
    pub maps: Vec<IndexMap>,
    pub palettes: Vec<Palette>,
    /// Full-colour textures, for [`FaceTexture::colour`] faces.
    pub colour_maps: Vec<ColourMap>,
}

/// Incident light from a companion star. Visibility includes local horizons
/// and eclipses, while high atmosphere samples evaluate their own horizon.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StellarLight {
    pub direction: [f32; 3],
    pub colour: [f32; 3],
    pub angular_radius: f32,
    pub visibility: f32,
}

/// A planet-fixed origin and axes in camera space, in millimetres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SurfaceShadow {
    pub origin: [f64; 3],
    pub north: [f32; 3],
    pub east: [f32; 3],
    pub angular_radius: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Vertex {
    position: [f32; 3],
    colour: [f32; 4],
    /// The primitive's place in its batch, which pulls it very slightly nearer.
    layer: f32,
    uv: [f32; 2],
    /// The map's layer, or -1 for the colour.
    texture: f32,
    /// The palette's first colour in the palette buffer, or -1 for a full-colour map.
    palette: f32,
    /// The unit normal in view space (unused when `light` is negative).
    normal: [f32; 3],
    /// The batch's entry in the lights buffer, or -1 when the face is not lit.
    light: f32,
    fog: f32,
    shadow_scale: f32,
    daylight: f32,
    facility: [f32; 4],
    field: f32,
    terrain_z: f32,
    depth_scale: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Uniforms {
    scale: [f32; 4],
    /// The picture's width and height in pixels.
    viewport: [f32; 4],
    /// The sky's three rows, then empty space's colour (rgb) and stars on (w).
    sky: [[f32; 4]; 4],
    /// The sky's seed (x).
    sky_seed: [f32; 4],
    shadow: [[f32; 4]; 3],
    shadow_tuning: [f32; 4],
    material_sun: [f32; 4],
    water: [[f32; 4]; 10],
    /// Snow settled (x), ground wetness (y).
    weather: [f32; 4],
    /// The local up (towards the sky) in view space.
    surface_up: [f32; 4],
    /// The projection's sub-pixel shift this frame (NDC units): x and y.
    jitter: [f32; 4],
    terrain_detail: [u32; 4],
}

/// What the picture costs the graphics card, for the player to trade against looks. Presentation
/// only: nothing here reaches the simulation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Quality {
    /// Samples per pixel of the multisampled picture: 1 (off), 2 or 4. A count the graphics card
    /// cannot do is lowered to the nearest it can.
    pub samples: u32,
    /// The side of the sun's shadow map in texels (512 to 4096), or 0 for no shadows.
    pub shadow_size: u32,
    /// Whether the buildings of a town shade the ground and props round their feet.
    pub occlusion: bool,
    /// Whether the flight view's frames are accumulated in a reprojected history, so motion
    /// and edges stop shimmering. Needs a multisampled picture and a caller-supplied
    /// [`Reprojection`]; nothing happens without them.
    pub taa: bool,
}

impl Default for Quality {
    fn default() -> Self {
        Self {
            samples: 4,
            shadow_size: 2048,
            occlusion: true,
            taa: false,
        }
    }
}

impl Quality {
    fn clamped(self) -> Self {
        Self {
            samples: match self.samples {
                0 | 1 => 1,
                2 | 3 => 2,
                _ => 4,
            },
            shadow_size: if self.shadow_size == 0 {
                0
            } else {
                self.shadow_size.clamp(512, 4096).next_power_of_two()
            },
            occlusion: self.occlusion,
            taa: self.taa,
        }
    }
}

/// The most primitives of a batch that are told apart by their order.
pub const LAYERS: usize = 4095;
/// BGRA, so a texel's bytes are the little-endian `0xAARRGGBB` word callers use.
const COLOUR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8Unorm;
/// The 3-D view and the bloom are drawn in floating point, so the star and lights can be
/// brighter than white; the last pass brings them back to [`COLOUR_FORMAT`].
const SCENE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// The bloom's passes: bright parts at quarter size, a separable blur, and the sum.
const POST: &str = r#"
struct Post { params: vec4<f32>, texel: vec4<f32> };
@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var extra: texture_2d<f32>;
@group(0) @binding(2) var filtered: sampler;
@group(0) @binding(3) var<uniform> post: Post;

struct FullOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_full(@builtin(vertex_index) index: u32) -> FullOut {
    let x = f32((index << 1u) & 2u);
    let y = f32(index & 2u);
    var out: FullOut;
    out.position = vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
    out.uv = vec2<f32>(x, y);
    return out;
}

// Threshold before downsampling so even a one-pixel light contributes to the glow.
@fragment
fn fs_bright(i: FullOut) -> @location(0) vec4<f32> {
    var sum = vec3<f32>(0.0);
    for (var k = 0; k < 16; k = k + 1) {
        let offset = vec2<f32>(f32(k & 3) - 1.5, f32(k >> 2u) - 1.5) * post.texel.xy;
        let c = textureSample(source, filtered, i.uv + offset).rgb;
        let peak = max(c.r, max(c.g, c.b));
        sum = sum + c * smoothstep(post.params.z, 1.18, peak);
    }
    return vec4<f32>(sum * (1.0 / 16.0), 1.0);
}

// Nine adjacent Gaussian weights, paired into five bilinear reads. Quarter-size
// texels give the halo its reach without gaps between samples.
@fragment
fn fs_blur(i: FullOut) -> @location(0) vec4<f32> {
    let step = post.params.xy * post.texel.xy;
    let near = step * 1.3846154;
    let far = step * 3.2307692;
    let sum = textureSample(source, filtered, i.uv).rgb * 0.2270270 +
        (textureSample(source, filtered, i.uv + near).rgb +
         textureSample(source, filtered, i.uv - near).rgb) * 0.3162162 +
        (textureSample(source, filtered, i.uv + far).rgb +
         textureSample(source, filtered, i.uv - far).rgb) * 0.0702703;
    return vec4<f32>(sum, 1.0);
}

// The picture plus the blurred glow times params.w, brought back to the screen's range: colours
// within the output range stay as they are. Bright highlights retain their hue before
// gradually whitening. A pass with bloom disabled uses the original display curve.
@fragment
fn fs_combine(i: FullOut) -> @location(0) vec4<f32> {
    // Four points of the output pixel (texel.zw) in the supersampled picture: a box filter.
    let quarter = post.texel.zw * 0.25;
    var sample = vec4<f32>(0.0);
    for (var k = 0; k < 4; k = k + 1) {
        let offset = vec2<f32>(f32(k & 1) * 2.0 - 1.0, f32(k >> 1u) * 2.0 - 1.0) * quarter;
        sample = sample + textureSample(source, filtered, i.uv + offset) * 0.25;
    }
    let glow = textureSample(extra, filtered, i.uv).rgb;
    // params.x is the exposure (1 leaves the picture as drawn).
    let alpha = select(1.0, sample.a, post.params.z > 0.0);
    let c = (sample.rgb / max(alpha, 0.00001) + glow * post.params.w) * post.params.x;
    let peak = max(c.r, max(c.g, c.b));
    let over = max(peak - 1.0, 0.0);
    if (post.params.y > 0.0) {
        // The ACES filmic curve (Narkowicz's fit), on the light itself rather than the
        // gamma picture: deeper shadows, and highlights that roll into white. The 0.72
        // keeps a mid grey where it was.
        let light = pow(max(c, vec3<f32>(0.0)), vec3<f32>(2.2)) * 0.72;
        let mapped = (light * (light * 2.51 + 0.03)) / (light * (light * 2.43 + 0.59) + 0.14);
        return vec4<f32>(pow(clamp(mapped, vec3<f32>(0.0), vec3<f32>(1.0)), vec3<f32>(1.0 / 2.2)), alpha);
    }
    if (post.params.w <= 0.0) {
        return vec4<f32>(min(c + vec3<f32>(over * 0.6), vec3<f32>(1.0)), alpha);
    }
    let display = mix(c / max(1.0, peak), vec3<f32>(1.0), 1.0 - exp(-over * 0.28));
    return vec4<f32>(display, alpha);
}
"#;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct PostUniforms {
    params: [f32; 4],
    texel: [f32; 4],
}

/// The temporal filter: last frame's picture is reprojected by the eye's movement and
/// blended under this frame's, clamped to the current neighbourhood so a moving object
/// cannot smear.
const TEMPORAL: &str = r#"
struct Taa {
    current: vec4<f32>,
    previous: vec4<f32>,
    row0: vec4<f32>,
    row1: vec4<f32>,
    row2: vec4<f32>,
    translation: vec4<f32>,
    viewport: vec4<f32>,
    jitter: vec4<f32>,
};
@group(0) @binding(0) var current: texture_2d<f32>;
@group(0) @binding(1) var history: texture_2d<f32>;
@group(0) @binding(2) var scene_depth: texture_depth_multisampled_2d;
@group(0) @binding(3) var filtered: sampler;
@group(0) @binding(4) var<uniform> taa: Taa;

struct FullOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_full(@builtin(vertex_index) index: u32) -> FullOut {
    let x = f32((index << 1u) & 2u);
    let y = f32(index & 2u);
    var out: FullOut;
    out.position = vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
    out.uv = vec2<f32>(x, y);
    return out;
}

@fragment
fn fs_temporal(i: FullOut) -> @location(0) vec4<f32> {
    let size = vec2<i32>(taa.viewport.xy);
    let pixel = vec2<i32>(i.position.xy);
    let here = textureLoad(current, pixel, 0);
    if (taa.viewport.w <= 0.0) {
        return here;
    }
    let d = textureLoad(scene_depth, pixel, 0);
    let ndc = vec2<f32>(i.uv.x * 2.0 - 1.0, 1.0 - i.uv.y * 2.0) - taa.jitter.xy;
    // Reversed-Z: the depth word is near / z, zero for the sky. Ground can write a
    // priority-scaled depth, which cannot be undone here; an implausible distance is
    // treated as the sky instead of reprojecting wildly.
    var p: vec3<f32>;
    var at_infinity = true;
    if (d > 0.0) {
        let z = taa.current.w / d;
        if (z > 0.0 && z < 1.0e13) {
            at_infinity = false;
            p = vec3<f32>(ndc.x * z / taa.current.x, (ndc.y - taa.current.z) * z / taa.current.y, z);
        }
    }
    if (at_infinity) {
        p = vec3<f32>(ndc.x / taa.current.x, (ndc.y - taa.current.z) / taa.current.y, 1.0);
    }
    let rotation = transpose(mat3x3<f32>(taa.row0.xyz, taa.row1.xyz, taa.row2.xyz));
    var previous = rotation * p;
    if (!at_infinity) {
        previous = previous + taa.translation.xyz;
    }
    if (previous.z <= 0.0001) {
        return here;
    }
    let previous_ndc = vec2<f32>(
        previous.x * taa.previous.x / previous.z,
        previous.y * taa.previous.y / previous.z + taa.previous.z) + taa.jitter.zw;
    let uv = vec2<f32>(previous_ndc.x * 0.5 + 0.5, 0.5 - previous_ndc.y * 0.5);
    if (any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0))) {
        return here;
    }
    var old = textureSampleLevel(history, filtered, uv, 0.0).rgb;
    var low = here.rgb;
    var high = here.rgb;
    for (var y = -1; y <= 1; y = y + 1) {
        for (var x = -1; x <= 1; x = x + 1) {
            let c = textureLoad(current, clamp(pixel + vec2<i32>(x, y), vec2<i32>(0), size - 1), 0).rgb;
            low = min(low, c);
            high = max(high, c);
        }
    }
    old = clamp(old, low, high);
    // Less history where the reprojection moved far (fast motion or a poor match).
    let moved = length((uv - i.uv) * vec2<f32>(size));
    let weight = clamp(taa.viewport.z + moved * 0.01, taa.viewport.z, 0.6);
    return vec4<f32>(mix(old, here.rgb, weight), here.a);
}
"#;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct TemporalUniforms {
    current: [f32; 4],
    previous: [f32; 4],
    rotation: [[f32; 4]; 3],
    translation: [f32; 4],
    viewport: [f32; 4],
    /// This frame's sub-pixel projection shift (NDC), then the last frame's.
    jitter: [f32; 4],
}

/// The brightness (largest channel) above which a pixel starts to glow.
const BLOOM_THRESHOLD: f32 = 0.8;

/// How the finished picture is brought to the screen's range: an exposure and the ACES
/// filmic curve. The default leaves the picture exactly as drawn (the original display curve), so
/// only a caller that asks for a grade gets one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grade {
    /// A fixed multiplier on the picture's light (1 leaves it alone).
    pub exposure: f32,
    /// Above 0, the ACES filmic curve; 0 leaves the picture's own display curve.
    pub knee: f32,
    /// Let the eye adapt: the exposure follows how bright the lit parts of the last picture were.
    pub adapt: bool,
}

impl Default for Grade {
    fn default() -> Self {
        Self {
            exposure: 1.0,
            knee: 0.0,
            adapt: false,
        }
    }
}

impl Grade {
    /// The Modern look: the ACES curve and an adapting eye.
    pub fn filmic() -> Self {
        Self {
            exposure: 1.0,
            knee: 0.85,
            adapt: true,
        }
    }
}

/// The darkest and brightest the eye's exposure goes.
const ADAPT_RANGE: (f32, f32) = (0.7, 1.7);
/// The mean brightness (in the picture's own gamma space) the eye aims for.
const ADAPT_TARGET: f32 = 0.30;
/// Pixels darker than this are space or shadow and say nothing about how bright the scene is.
const ADAPT_FLOOR: f32 = 0.03;
/// How much of the picture must be lit for the eye to adapt to it at all.
const ADAPT_COVERAGE: f32 = 0.08;

/// The geometric mean brightness of a picture's lit pixels (`0x00RRGGBB` words), and the share
/// of the picture they cover. Samples a grid, so it costs almost nothing.
pub fn measure_picture(pixels: &[u32], width: usize) -> Option<(f32, f32)> {
    if pixels.is_empty() || width == 0 {
        return None;
    }
    let step = 7;
    let (mut seen, mut lit, mut logs) = (0u32, 0u32, 0.0f32);
    for (k, &word) in pixels.iter().enumerate().step_by(step) {
        // A column offset per row stops a width divisible by the step from sampling one column.
        if (k / width + k % width) % 3 != 0 {
            continue;
        }
        seen += 1;
        let (r, g, b) = (
            (word >> 16 & 255) as f32,
            (word >> 8 & 255) as f32,
            (word & 255) as f32,
        );
        let luma = (0.2126 * r + 0.7152 * g + 0.0722 * b) / 255.0;
        if luma > ADAPT_FLOOR {
            lit += 1;
            logs += luma.ln();
        }
    }
    if seen == 0 || lit == 0 {
        return None;
    }
    Some(((logs / lit as f32).exp(), lit as f32 / seen as f32))
}

/// The exposure after `seconds` more of looking at a picture that measured `mean` over
/// `coverage` of its area while exposed at `exposure`. Brightening is slower than darkening, as
/// in an eye; a picture that is mostly dark drifts back to 1 instead of being boosted.
pub fn adapt_exposure(exposure: f32, measured: Option<(f32, f32)>, seconds: f32) -> f32 {
    let (low, high) = ADAPT_RANGE;
    let goal = match measured {
        Some((mean, coverage)) if coverage >= ADAPT_COVERAGE && mean > 0.0 => {
            // Half-way in the exponent: the tone curve is not linear, so a full correction
            // would overshoot and flicker.
            (exposure * (ADAPT_TARGET / mean).sqrt()).clamp(low, high)
        }
        _ => 1.0,
    };
    let time = if goal < exposure { 0.6 } else { 1.6 };
    let blend = 1.0 - (-seconds.clamp(0.0, 0.25) / time).exp();
    (exposure + (goal - exposure) * blend).clamp(low, high)
}

const SHADER: &str = r#"
struct Uniforms {
    scale: vec4<f32>,
    viewport: vec4<f32>,
    sky_x: vec4<f32>,
    sky_y: vec4<f32>,
    sky_z: vec4<f32>,
    sky_base: vec4<f32>,
    sky_seed: vec4<f32>,
    shadow_x: vec4<f32>,
    shadow_y: vec4<f32>,
    shadow_z: vec4<f32>,
    shadow_tuning: vec4<f32>,
    material_sun: vec4<f32>,
    water_sky: vec4<f32>,
    water_level: vec4<f32>,
    water_sun: vec4<f32>,
    water_moon: vec4<f32>,
    water_centre: vec4<f32>,
    water_x: vec4<f32>,
    water_y: vec4<f32>,
    water_z: vec4<f32>,
    water_optics: vec4<f32>,
    water_composition: vec4<f32>,
    weather: vec4<f32>,
    surface_up: vec4<f32>,
    jitter: vec4<f32>,
    terrain_detail: vec4<u32>,
};
@group(0) @binding(0) var<uniform> u: Uniforms;

struct Out {
    @builtin(position) position: vec4<f32>,
    @location(0) colour: vec4<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) @interpolate(flat) texture: i32,
    @location(3) @interpolate(flat) palette: i32,
    @location(4) normal: vec3<f32>,
    @location(5) @interpolate(flat) light: i32,
    @location(7) @interpolate(flat) fog: i32,
    @location(8) @interpolate(flat) shadow_scale: f32,
    @location(9) @interpolate(flat) daylight: f32,
    @location(10) @interpolate(flat) facility: vec4<f32>,
    @location(11) field: f32,
    @location(12) terrain_z: f32,
    @location(13) canopy: f32,
    @location(14) terrain_y: f32,
    @location(15) @interpolate(flat) terrain_sun: vec3<f32>,
    @location(6) view: vec3<f32>,
};

// Value noise and three octaves of it, for fire.
fn hash2(p: vec2<f32>) -> f32 {
    return fract(sin(dot(p, vec2<f32>(127.1, 311.7))) * 43758.5453);
}
fn noise2(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let w = f * f * (3.0 - 2.0 * f);
    let a = hash2(i);
    let b = hash2(i + vec2<f32>(1.0, 0.0));
    let c = hash2(i + vec2<f32>(0.0, 1.0));
    let d = hash2(i + vec2<f32>(1.0, 1.0));
    return mix(mix(a, b, w.x), mix(c, d, w.x), w.y);
}
fn turbulence(p: vec2<f32>) -> f32 {
    return noise2(p) * 0.55 + noise2(p * 2.1 + vec2<f32>(3.1, 1.7)) * 0.3
        + noise2(p * 4.3 + vec2<f32>(7.9, 4.2)) * 0.15;
}
// The curl of a noise field in the plane: a swirl that neither gathers nor
// spreads, so flame licks and smoke roll instead of smearing one way.
fn curl2(p: vec2<f32>) -> vec2<f32> {
    let e = 0.25;
    let n = noise2(p);
    let dx = (noise2(p + vec2<f32>(e, 0.0)) - n) / e;
    let dy = (noise2(p + vec2<f32>(0.0, e)) - n) / e;
    return vec2<f32>(dy, -dx);
}
// Heat (0..1) to fire colour: dark red, orange, yellow, white, brighter than white at the top.
fn fire_colour(heat: f32) -> vec3<f32> {
    let red = vec3<f32>(0.6, 0.05, 0.0);
    let orange = vec3<f32>(1.0, 0.45, 0.05);
    let yellow = vec3<f32>(1.0, 0.85, 0.3);
    let white = vec3<f32>(1.6, 1.5, 1.2);
    if (heat < 0.4) {
        return mix(red * 0.3, red, heat / 0.4);
    }
    if (heat < 0.65) {
        return mix(red, orange, (heat - 0.4) / 0.25);
    }
    if (heat < 0.85) {
        return mix(orange, yellow, (heat - 0.65) / 0.2);
    }
    return mix(yellow, white, (heat - 0.85) / 0.15) * 1.6;
}

@group(0) @binding(3) var face_maps: texture_2d_array<f32>;
@group(0) @binding(4) var<storage, read> palettes: array<vec4<f32>>;
@group(0) @binding(5) var colour_maps: texture_2d_array<f32>;
@group(0) @binding(10) var surface_sampler: sampler;
@group(0) @binding(11) var large_maps: texture_2d_array<f32>;
@group(0) @binding(12) var large_sampler: sampler;
@group(0) @binding(13) var screen_picture: texture_2d<f32>;
@group(0) @binding(14) var fine_maps: texture_2d_array<f32>;
// The batches' lights, two vec4s each: direction (xyz) and ambient (w), then colour (xyz) and
// 1 for ships.fx's lighting, 0 for models.fx's.
@group(0) @binding(6) var<storage, read> lights: array<vec4<f32>>;

@group(0) @binding(8) var solar_depth: texture_depth_2d;
@group(0) @binding(9) var solar_filter: sampler_comparison;

fn sunlight(i: Out, face: vec3<f32>) -> f32 {
    if (i.shadow_scale <= 0.0 || all(u.shadow_z.xyz == vec3<f32>(0.0))) { return 1.0; }
    let p = vec4<f32>(i.view * i.shadow_scale, 1.0);
    let xy = vec2<f32>(dot(u.shadow_x, p), -dot(u.shadow_y, p)) * 0.5 + 0.5;
    let z = dot(u.shadow_z, p);
    if (any(xy < vec2<f32>(0.0)) || any(xy >= vec2<f32>(1.0)) || z < 0.0 || z >= 1.0) {
        return 1.0;
    }
    let texel = 1.0 / vec2<f32>(textureDimensions(solar_depth));
    let light_axis = normalize(u.shadow_z.xyz);
    let slope = 1.0 - abs(dot(i.normal, light_axis));
    let depth_scale = length(u.shadow_z.xyz);
    let bias = select(0.00032, depth_scale * (200.0 + 550.0 * clamp(slope, 0.0, 1.0)),
        u.shadow_tuning.y > 0.0);
    // Compare each filter tap at the receiver plane's depth there. A single
    // depth for all taps makes an oblique wall shadow itself in moving bands.
    let n = face / max(length(face), 1.0e-12);
    let incidence = dot(n, light_axis);
    let divisor = select(-1.0, 1.0, incidence >= 0.0) * max(abs(incidence), 0.015);
    let across = u.shadow_x.xyz * 0.5;
    let down = u.shadow_y.xyz * -0.5;
    let gradient = -depth_scale / divisor * vec2<f32>(
        dot(n, across) / dot(across, across), dot(n, down) / dot(down, down));
    var seen = textureSampleCompareLevel(solar_depth, solar_filter, xy, z - bias) * 2.0;
    let offsets = array<vec2<f32>, 4>(
        vec2<f32>(-1.4, -0.65), vec2<f32>(0.65, -1.4),
        vec2<f32>(1.4, 0.65), vec2<f32>(-0.65, 1.4));
    for (var j = 0; j < 4; j += 1) {
        let offset = offsets[j] * texel * u.shadow_tuning.x;
        seen += textureSampleCompareLevel(solar_depth, solar_filter,
            xy + offset, z + dot(gradient, offset) - bias);
    }
    let border = min(min(xy.x, xy.y), min(1.0 - xy.x, 1.0 - xy.y));
    return mix(1.0, seen / 6.0, smoothstep(0.0, 0.02, border));
}

// The sky a station's hull mirrors, along `r`: near-black space with a faint wash that is
// brighter away from the planet, and the planet itself, lit on the side the sun reaches.
// A rougher surface sees the planet's edge more softly.
fn hull_sky(r: vec3<f32>, l: vec3<f32>, planet: vec4<f32>, tint: vec3<f32>, rough: f32) -> vec3<f32> {
    let towards = dot(r, planet.xyz);
    var sky = mix(vec3<f32>(0.10, 0.12, 0.17), vec3<f32>(0.025, 0.03, 0.048),
        clamp(towards * 0.5 + 0.5, 0.0, 1.0));
    // The galaxy's band, fixed to the star so it does not turn with the view.
    let band = 1.0 - abs(dot(r, normalize(cross(l, planet.xyz + vec3<f32>(0.13, 0.31, 0.57)))));
    sky += vec3<f32>(0.055, 0.060, 0.085) * pow(clamp(band, 0.0, 1.0), 6.0);
    if (planet.w > 0.0) {
        let edge = sqrt(max(1.0 - planet.w * planet.w, 0.0));
        let blur = 0.02 + rough * 0.35;
        let disc = smoothstep(edge - blur, edge + blur, towards);
        let day = clamp(0.55 - 0.6 * dot(l, planet.xyz), 0.04, 1.0);
        let limb = 1.0 - smoothstep(0.0, 0.10 + blur, abs(towards - edge));
        sky = mix(sky, tint * day * (0.80 + 0.20 * smoothstep(edge, 1.0, towards)), disc)
            + (tint * 0.35 + vec3<f32>(0.08, 0.13, 0.22)) * limb * day;
    }
    return sky;
}

// A station's hull: painted metal under the star, mirroring its surroundings.
fn hull_lit(base: vec3<f32>, light: i32, l: vec3<f32>, star: vec3<f32>, n: vec3<f32>,
    e: vec3<f32>, sun: f32) -> vec3<f32> {
    let planet = lights[u32(light) * 2u + 2u];
    let tint = lights[u32(light) * 2u + 3u].rgb;
    let peak = max(1.0, max(star.x, max(star.y, star.z)));
    let direct = star / peak * sun;
    // Darker paint is glossier, so a hull's panels catch the light differently.
    let value = clamp(dot(base, vec3<f32>(0.30, 0.59, 0.11)), 0.0, 1.0);
    let rough = mix(0.27, 0.46, value);
    let metal = 0.55;
    let f0 = mix(vec3<f32>(0.04), base, metal);
    let nl = max(dot(n, l), 0.0);
    let nv = max(dot(n, e), 0.001);
    let h = normalize(l + e);
    let nh = max(dot(n, h), 0.0);
    let a2 = rough * rough * rough * rough;
    let spread = nh * nh * (a2 - 1.0) + 1.0;
    let d = a2 / (3.14159265 * spread * spread);
    let k = (rough + 1.0) * (rough + 1.0) / 8.0;
    let visibility = 0.25 / ((nl * (1.0 - k) + k) * (nv * (1.0 - k) + k));
    let fresnel = f0 + (vec3<f32>(1.0) - f0) * pow(1.0 - max(dot(h, e), 0.0), 5.0);
    let glint = min(fresnel * d * visibility * nl * 2.4, vec3<f32>(1.1)) * direct;
    let diffuse = base * direct * nl * (1.0 - 0.35 * metal) * 1.5;
    // The dark side: a little starlight all round, and the planet's own light where the
    // hull faces it.
    let day = clamp(0.55 - 0.6 * dot(l, planet.xyz), 0.0, 1.0);
    let facing = clamp(dot(n, planet.xyz) * 0.5 + 0.5, 0.0, 1.0);
    let shine = tint * day * facing * facing * planet.w * 0.85;
    let fill = base * (vec3<f32>(0.075, 0.085, 0.115) + shine);
    let edge = pow(1.0 - nv, 5.0);
    let mirrored = f0 + (max(vec3<f32>(1.0 - rough), f0) - f0) * edge;
    let reflection = hull_sky(reflect(-e, n), l, planet, tint, rough) * mirrored * 1.35;
    return diffuse + glint + fill + reflection;
}

// The air's and the ground's light on a surface facing `n`: the sky overhead, the ground and a
// city's lamps below, blended by how far the surface looks up. Zero without an environment.
// (A station hull, which keeps its own pair first, does not take one.)
fn environment_light(light: i32, n: vec3<f32>) -> vec3<f32> {
    let at = u32(light) * 2u + 2u;
    let head = lights[at];
    if (head.w <= 0.0) { return vec3<f32>(0.0); }
    let look = clamp(dot(n, head.xyz) * 0.5 + 0.5, 0.0, 1.0);
    let blend = look * look * (3.0 - 2.0 * look);
    return mix(lights[at + 2u].rgb, lights[at + 1u].rgb, blend);
}

// How open to the sky a point of ground is round a town's buildings (1 open, less where the
// nearest ones stand over it): each building is a vertical bar, and the share of the view it fills
// falls with the square of its distance. `position` is in the scaled view space of the lights.
fn site_openness(position: vec3<f32>, n: vec3<f32>) -> f32 {
    let end = arrayLength(&lights) - 1u;
    let count = u32(lights[end].z);
    if (count == 0u) { return 1.0; }
    let first = end - 3u * u32(lights[end].x) - 2u * u32(lights[end].y) - 2u * count;
    var open = 1.0;
    for (var k = 0u; k < count; k += 1u) {
        let foot = lights[first + 2u * k];
        let axis = lights[first + 2u * k + 1u].xyz - foot.xyz;
        let along = clamp(dot(position - foot.xyz, axis) / max(dot(axis, axis), 1.0e-6), 0.0, 1.0);
        let to = foot.xyz + axis * along - position;
        let distance = max(length(to), 1.0e-3);
        // Nothing past a few widths away counts.
        if (distance > foot.w * 6.0) { continue; }
        // Neutral inside the bar's width, where the way to its axis means nothing.
        let facing = mix(0.5, dot(n, to / distance) * 0.5 + 0.5, smoothstep(0.0, foot.w, distance));
        let share = min(foot.w / distance, 1.0);
        open *= 1.0 - 0.8 * facing * share * share;
    }
    return open;
}

// The ambient light of a city piece, ground or prop: `old`, the flat level it has always had,
// shaped by which way the surface looks and tinted by the air above and the ground and lamps
// below. Unchanged where there is no environment.
fn city_ambient(light: i32, n: vec3<f32>, old: vec3<f32>) -> vec3<f32> {
    if (light < 0) { return old; }
    let at = u32(light) * 2u + 2u;
    let head = lights[at];
    if (head.w <= 0.0) { return old; }
    let look = clamp(dot(n, head.xyz) * 0.5 + 0.5, 0.0, 1.0);
    let blend = look * look * (3.0 - 2.0 * look);
    let around = mix(lights[at + 2u].rgb, lights[at + 1u].rgb, blend);
    let tint = around / max(dot(around, vec3<f32>(0.30, 0.59, 0.11)), 1.0e-3);
    return old * mix(0.66, 1.18, blend) * mix(vec3<f32>(1.0), tint, 0.55);
}

// What the sky alone gives a surface of a town: dim after dark, and by day
// cool and low enough that sunlit and shaded faces read apart.
fn sky_fill(daylight: f32) -> vec3<f32> {
    return (0.09 + 0.22 * daylight) * mix(vec3<f32>(1.0), vec3<f32>(0.88, 0.97, 1.15), daylight);
}

// Direct sunlight leans warm against the cool sky fill.
const SUN_WARMTH: vec3<f32> = vec3<f32>(1.09, 1.0, 0.88);

// The sun's own share on a surface at `incidence`, a little wrapped so ground
// under a low star still takes light.
fn direct_sun(incidence: f32) -> f32 {
    return 1.15 * pow(max(incidence, 0.0), 0.8);
}

// FFED3D's model lighting (`ships.fx`, `models.fx`) on a surface of colour `base`, in the same
// gamma space with no tone mapping, so a lit model matches FFED3D's.
fn lit(base: vec3<f32>, light: i32, normal: vec3<f32>, view: vec3<f32>, sun: f32) -> vec3<f32> {
    let direction = lights[u32(light) * 2u];
    let colour = lights[u32(light) * 2u + 1u];
    let building = colour.w > 1.5;
    let l = normalize(direction.xyz);
    let e = -normalize(view);
    let authored_normal = normalize(normal);
    let n = select(authored_normal, -authored_normal, building && dot(authored_normal, e) < 0.0);
    let d = dot(l, n);
    let r = normalize(reflect(-l, n));
    let v = clamp(dot(r, e), 0.0, 1.0);
    let direct = colour.xyz * sun;
    if (colour.w > 2.5) {
        return hull_lit(base, light, l, colour.xyz, n, e, sun);
    }
    if (building) {
        // Architectural materials are mostly diffuse. The visible side only
        // gets direct light when it faces the star and is out of shadow.
        let peak = max(1.0, max(colour.x, max(colour.y, colour.z)));
        let irradiance = direct / peak * max(d, 0.0);
        return base * (0.024 + environment_light(light, n)) +
            irradiance * (base + 0.045 * pow(v, 12.0));
    }
    if (colour.w > 0.5) {
        // ships.fx: saturate(max(0.05, N.L) * skin * lightcol * 2) plus a tight highlight.
        // A little starlight fills the unlit side: FFED3D leaves it nearly black in space,
        // where there is no air to bounce light back.
        let tight = v / (128.0 - v * 128.0 + v);
        let body = clamp(max(0.05, d) * base * direct * 2.0, vec3<f32>(0.0), vec3<f32>(1.0));
        return body + direct * tight + base * ((1.0 - sun) * 0.05 + 0.10) +
            base * environment_light(light, n);
    }
    // models.fx: (1 + ambient) * 2 * N.L * 1.2 * lightcol, floored at 0.04, times the skin,
    // plus pow(R.E, 16).
    let diffuse = (1.0 + direction.w) * 2.0 * clamp(d, 0.0, 1.0) * 1.2 * direct;
    return max(diffuse, vec3<f32>(0.04)) * base + direct * pow(v, 16.0);
}

// One texel of a map at a mip level, through the face's palette, its brightness detail applied,
// premultiplied by its alpha (so holes blend away cleanly).
fn texel(layer: i32, level: i32, at: vec2<i32>, size: vec2<i32>, palette: u32) -> vec4<f32> {
    let t = textureLoad(face_maps, clamp(at, vec2<i32>(0), size - vec2<i32>(1)), layer, level);
    let index = min(u32(t.r * 255.0 + 0.5), 63u);
    let colour = palettes[palette + index];
    return vec4<f32>(colour.rgb * (t.g * 2.0) * colour.a, colour.a);
}

// The four nearest texels at a level, blended.
fn bilinear(uv: vec2<f32>, layer: i32, level: i32, palette: u32) -> vec4<f32> {
    let size = vec2<i32>(textureDimensions(face_maps, level));
    let p = uv * vec2<f32>(size) - 0.5;
    let base = vec2<i32>(floor(p));
    let f = fract(p);
    let a = texel(layer, level, base, size, palette);
    let b = texel(layer, level, base + vec2<i32>(1, 0), size, palette);
    let c = texel(layer, level, base + vec2<i32>(0, 1), size, palette);
    let d = texel(layer, level, base + vec2<i32>(1, 1), size, palette);
    return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
}

// Reversed-Z: the clip z is the near distance and w the view depth, so the stored depth is
// near / z: 1 at the near plane, falling towards 0 far away.
fn water_phase(p: vec3<f32>, wave: vec3<f32>, speed: f32) -> f32 {
    // Integer harmonics wrap at the terrain's spatial period and the water clock's period.
    return dot(p, wave) * (6.2831853 / 32768.0) - u.water_centre.w * speed * (6.2831853 / 1024.0);
}

struct Swell {
    displacement: vec3<f32>,
    slope: vec3<f32>,
    jacobian: f32,
};

fn ocean_swell(p: vec3<f32>, up: vec3<f32>, strength: f32) -> Swell {
    let k0 = vec3<f32>(241.0, 139.0, -95.0);
    let k1 = vec3<f32>(-137.0, 389.0, 233.0);
    let radians = 6.2831853 / 32768.0;
    let rate = 1024.0 / 6.2831853;
    let phase0 = water_phase(p, k0, round(sqrt(u.water_optics.w * length(k0) * radians) * rate));
    let phase1 = water_phase(p, k1, round(sqrt(u.water_optics.w * length(k1) * radians) * rate));
    let world0 = u.water_x.xyz * k0.x + u.water_y.xyz * k0.y + u.water_z.xyz * k0.z;
    let world1 = u.water_x.xyz * k1.x + u.water_y.xyz * k1.y + u.water_z.xyz * k1.z;
    let tangent0 = world0 - up * dot(world0, up);
    let tangent1 = world1 - up * dot(world1, up);
    let dir0 = tangent0 / max(length(tangent0), 1.0);
    let dir1 = tangent1 / max(length(tangent1), 1.0);
    let amplitude = strength * (0.11 + 0.94 * u.water_level.y) / sqrt(u.water_composition.w);
    let height = amplitude * (sin(phase0) + 0.50 * sin(phase1));
    let horizontal = 1.7 * amplitude * (dir0 * cos(phase0) + 0.50 * dir1 * cos(phase1));
    let slope = amplitude * radians * (tangent0 * cos(phase0) + 0.50 * tangent1 * cos(phase1));
    let gradient0 = -1.7 * amplitude * radians * length(tangent0) * sin(phase0);
    let gradient1 = -0.85 * amplitude * radians * length(tangent1) * sin(phase1);
    let alignment = dot(dir0, dir1);
    let jacobian = 1.0 + gradient0 + gradient1 +
        gradient0 * gradient1 * (1.0 - alignment * alignment);
    return Swell(up * height + horizontal, slope, jacobian);
}

fn water_position(p: vec3<f32>, uv: vec3<f32>, material: i32, field: f32) -> vec3<f32> {
    if (u.water_level.z <= 0.0 || u.water_level.w <= 0.0 ||
        (material != -5 && material != -13 && material != -14)) { return p; }
    let offshore = select(smoothstep(0.0, 0.85, -field), 1.0, material == -5);
    if offshore <= 0.0 { return p; }
    let near = 1.0 - smoothstep(140.0, 500.0, length(p) * u.water_level.z);
    let radial = p - u.water_centre.xyz;
    let up = radial / max(length(radial), 1.0);
    let swell = ocean_swell(uv, up, near);
    return p + (up * u.water_level.x + swell.displacement) *
        offshore * u.water_level.w / u.water_level.z;
}

// A later primitive of a batch is moved nearer by a tiny factor (about 8 depth steps each), so
// a decal drawn after the face it lies on stays visible.
@vertex
fn vs_scene(
    @location(0) p: vec3<f32>,
    @location(1) c: vec4<f32>,
    @location(2) layer: f32,
    @location(3) uv: vec2<f32>,
    @location(4) texture: f32,
    @location(5) palette: f32,
    @location(6) normal: vec3<f32>,
    @location(7) light: f32,
    @location(8) fog: f32,
    @location(9) shadow_scale: f32,
    @location(10) daylight: f32,
    @location(11) facility: vec4<f32>,
    @location(12) field: f32,
    @location(13) terrain_z: f32,
    @location(14) depth_scale: f32,
) -> Out {
    var out: Out;
    var position = water_position(p, vec3<f32>(uv, terrain_z), i32(texture), field);
    // Grass bends in the wind: the tips move most, the roots hold.
    if (texture == -23.0) {
        let clock = u.water_centre.w;
        let phase = terrain_z * 6.2831853 + clock * 1.9;
        let sway = sin(phase) * 0.62 + 0.38 * sin(phase * 2.7 + 1.3);
        let gust = 0.55 + 0.45 * sin(clock * 0.37 + terrain_z * 4.1);
        let across = normalize(cross(u.surface_up.xyz, vec3<f32>(0.31, 1.0, 0.17))
            + vec3<f32>(1.0e-4));
        position = position + across * (max(field, 0.0) * sway * gust * 0.30);
    }
    let near = u.scale.z / depth_scale;
    var depth = near * (1.0 + layer * 4.8e-7);
    if (texture == -3.0 || texture == -9.0 || texture <= -24.0) && field > 0.0 {
        let above_pad = -dot(normal, position);
        if above_pad > 0.0 {
            let offset = min(field, 0.85 * above_pad);
            // Keep the same clip-space depth across the plane, including vertices
            // behind the eye. The rasterizer clips those edges at the near plane.
            depth /= 1.0 - offset / above_pad;
        }
    }
    out.position = vec4<f32>(position.x * u.scale.x + u.jitter.x * position.z,
        position.y * u.scale.y + u.scale.w * position.z + u.jitter.y * position.z,
        depth, position.z);
    out.colour = c;
    out.uv = uv;
    out.texture = i32(texture);
    out.palette = i32(palette);
    out.normal = normal;
    out.light = i32(light);
    out.fog = i32(fog);
    out.shadow_scale = shadow_scale;
    out.daylight = daylight;
    out.facility = facility;
    out.field = field;
    out.terrain_z = terrain_z;
    out.canopy = 0.0;
    out.terrain_y = 0.0;
    out.terrain_sun = vec3<f32>(0.0);
    out.view = position;
    return out;
}

struct MeshIn {
    @location(0) position: vec3<f32>,
    @location(1) landscape: f32,
    @location(2) normal: vec3<f32>,
    @location(3) uv: vec2<f32>,
    @location(4) colour: vec4<f32>,
    @location(5) tx: vec4<f32>,
    @location(6) ty: vec4<f32>,
    @location(7) tz: vec4<f32>,
    @location(8) material: vec4<f32>,
    @location(9) settings: vec4<f32>,
    @location(10) facility: vec4<f32>,
    @location(11) canopy: f32,
    @location(12) opacity: f32,
    @location(13) terrain_y: f32,
    @location(14) relief: vec3<f32>,
    @location(15) relief_weight: f32,
};

fn mesh_point(i: MeshIn) -> vec3<f32> {
    var p = vec4<f32>(i.position, 1.0);
    if i.relief_weight > 0.0 {
        // Match MeshInstance::vertex_position for scenery and terrain probes.
        let base = vec3<f32>(dot(i.tx, p), dot(i.ty, p), dot(i.tz, p));
        let scale = max(length(vec3<f32>(i.tx.x, i.ty.x, i.tz.x)), 1.0e-6);
        let airless = i.material.y >= 0.0 && (u32(i.material.y) & 7u) == 1u;
        let near = select(420.0, 1800.0, airless);
        let far = select(1800.0, 6500.0, airless);
        let fade = 1.0 - smoothstep(near, far, length(base) / scale);
        p = vec4<f32>(i.position + i.relief * (i.relief_weight * fade), 1.0);
    }
    return vec3<f32>(dot(i.tx, p), dot(i.ty, p), dot(i.tz, p));
}

@vertex
fn vs_retained(i: MeshIn, @builtin(vertex_index) vertex: u32) -> Out {
    let layer = select(min(i.settings.w + f32(vertex / 3u), 4095.0), 0.0, i.settings.w < 0.0);
    let landscaped = i.landscape > 0.5 && i.material.y >= 0.0;
    let city = i.landscape == -0.25;
    let paved = i.landscape == -0.125;
    let prop = i.landscape == -0.1875;
    let scenery = i.landscape < -0.5;
    let terrain = i.landscape < -1.5;
    let orbital = i.landscape < -2.5;
    var p = mesh_point(i);
    if terrain && !orbital && i.settings.x < 0.0 {
        p = water_position(p, vec3<f32>(i.uv.x, i.terrain_y, i.uv.y), -14, i.colour.a);
    }
    var out: Out;
    out.position = vec4<f32>(p.x * u.scale.x + u.jitter.x * p.z,
        p.y * u.scale.y + u.scale.w * p.z + u.jitter.y * p.z,
        u.scale.z * (1.0 + layer * 4.8e-7) / i.settings.y, p.z);
    out.colour = vec4<f32>(i.colour.rgb, select(i.colour.a, 1.0, terrain && !orbital));
    if scenery && !terrain {
        out.colour.a *= i.opacity;
    }
    out.uv = select(i.uv, i.normal.xy, orbital);
    out.texture = i32(i.material.x) + select(select(select(select(0, 256, landscaped), 512, scenery), 768, terrain), 1024, orbital);
    // A mesh whose art is in the large array is marked -5.
    let plain = select(-1, -5, i.material.y == -5.0);
    let prop_palette = select(-4, -6, i.material.y == -5.0);
    out.palette = select(select(select(select(plain, i32(i.material.y), landscaped || terrain), -2, city), -3, paved), prop_palette, prop);
    let normal = vec3<f32>(dot(i.tx.xyz, i.normal), dot(i.ty.xyz, i.normal), dot(i.tz.xyz, i.normal));
    let normal_length = length(normal);
    out.normal = select(vec3<f32>(0.0, 0.0, -1.0), normal / max(normal_length, 1.0e-9), normal_length > 1.0e-9);
    out.light = i32(i.material.z);
    out.fog = i32(i.material.w);
    out.shadow_scale = abs(i.settings.x);
    out.daylight = i.settings.z;
    out.facility = i.facility;
    out.field = select(select(0.0, i.colour.a, terrain && !orbital), i.material.y, city);
    var slope = 0.0;
    if terrain && !orbital && i.material.y >= 0.0 {
        let body = i.facility.xyz + vec3<f32>(i.uv.x, i.terrain_y, i.uv.y);
        slope = clamp(1.0 - dot(normalize(body), i.normal), 0.0, 1.0);
    }
    out.terrain_z = select(select(slope, -1.0 - slope, terrain && i.settings.x < 0.0), i.normal.z, orbital);
    // Paving carries its half sizes and what its world blows over its edges,
    // and where it lies in its square of ground, which overlapping slabs share.
    if paved {
        out.field = i.position.x;
        out.terrain_z = i.position.z;
    }
    out.canopy = i.canopy;
    out.terrain_y = i.terrain_y;
    // A prop's windows are lit room by room, by where they stand in their square.
    if prop {
        out.field = i.position.x;
        out.terrain_z = i.position.z;
        out.terrain_y = i.position.y;
    }
    out.terrain_sun = vec3<f32>(0.0);
    if terrain && i.material.y >= 0.0 && out.light >= 0 {
        let sun = lights[u32(out.light) * 2u].xyz;
        let scale = max(length(vec3<f32>(i.tx.x, i.ty.x, i.tz.x)), 1.0e-6);
        out.terrain_sun = (sun.x * i.tx.xyz + sun.y * i.ty.xyz + sun.z * i.tz.xyz) / scale;
    }
    if paved {
        out.terrain_sun = i.relief;
    }
    out.view = p;
    return out;
}

@vertex
fn vs_retained_shadow(i: MeshIn) -> @builtin(position) vec4<f32> {
    let p = vec4<f32>(mesh_point(i) * abs(i.settings.x), 1.0);
    return vec4<f32>(dot(u.shadow_x, p), dot(u.shadow_y, p), dot(u.shadow_z, p), 1.0);
}

struct LocalIllumination {
    diffuse: vec3<f32>,
    reflection: vec3<f32>,
}

fn local_irradiance(i: Out, face: vec3<f32>) -> LocalIllumination {
    let count = u32(lights[arrayLength(&lights) - 1u].x);
    var result = LocalIllumination(vec3<f32>(0.0), vec3<f32>(0.0));
    if (count == 0u || i.shadow_scale <= 0.0) { return result; }
    let first = arrayLength(&lights) - 1u - count * 3u;
    let position = i.view * i.shadow_scale;
    let terrain = i.texture >= 768 && i.texture < 1024;
    let n = normalize(select(select(-face, face, dot(face, i.view) < 0.0), i.normal, terrain));
    var reflective = false;
    if (i.light >= 0) {
        reflective = lights[u32(i.light) * 2u + 1u].w > 2.5;
    }
    let view = -normalize(i.view);
    for (var k = 0u; k < count; k += 1u) {
        let lamp = lights[first + k * 3u];
        let delta = lamp.xyz - position;
        let relative = length(delta) / lamp.w;
        if relative >= 1.0 { continue; }
        let toward = delta / max(length(delta), 1.0);
        let emitter = lights[first + k * 3u + 2u];
        let beam = select(1.0, max(dot(emitter.xyz, -toward), 0.0), emitter.w > 0.0);
        let incidence = dot(n, toward);
        let facing = select(max(incidence, 0.0), abs(incidence) * 0.45, i.texture == -7 || i.texture == -21);
        // Finite emitter core, inverse-square falloff and a smooth range cutoff.
        let fade = 1.0 - smoothstep(0.55, 1.0, relative);
        let falloff = fade / (1.0 + 24.0 * relative * relative);
        let energy = lights[first + k * 3u + 1u].rgb * falloff * facing * beam;
        result.diffuse += energy;
        if (reflective && incidence > 0.0 && beam > 0.0) {
            // A broad, view-dependent lobe for painted metal under a
            // nearby area emitter. Keep the falloff shared with the pool.
            let halfway = normalize(toward + view);
            let highlight = pow(max(dot(n, halfway), 0.0), 26.0);
            result.reflection += energy * (0.22 * highlight);
        }
    }
    return result;
}

fn companion_range() -> vec2<u32> {
    let end = arrayLength(&lights) - 1u;
    let count = u32(lights[end].y);
    return vec2<u32>(end - 3u * u32(lights[end].x) - 2u * count, count);
}

fn companion_diffuse(normal: vec3<f32>, local_horizon: bool) -> vec3<f32> {
    let range = companion_range();
    var light = vec3<f32>(0.0);
    for (var k = 0u; k < range.y; k += 1u) {
        let source = lights[range.x + 2u * k];
        let colour = lights[range.x + 2u * k + 1u];
        let incidence = dot(normal, source.xyz);
        let width = max(sin(source.w), 0.00001);
        let facing = select(max(incidence, 0.0), (incidence + width) * (incidence + width) / (4.0 * width),
            abs(incidence) < width);
        light += colour.rgb * facing * select(1.0, colour.a, local_horizon);
    }
    return light;
}

// One of an interior's maps: its fine surfaces, or from LARGE_BASE_LAYER up the large art.
fn interior_map(uv: vec2<f32>, layer: i32, du: vec2<f32>, dv: vec2<f32>) -> vec4<f32> {
    if (layer >= LARGE_BASE_LAYER) { return textureSampleGrad(large_maps, surface_sampler, uv, layer - LARGE_BASE_LAYER, du, dv); }
    return textureSampleGrad(fine_maps, surface_sampler, uv, layer, du, dv);
}

// A station interior's surface under baked occlusion and the room's existing lamps.
fn interior_colour(i: Out, dx: vec3<f32>, dy: vec3<f32>, du: vec2<f32>, dv: vec2<f32>) -> vec3<f32> {
    let code = i.palette >> 16;
    let kind = code & 15;
    // How worn the station is, from 0 to 1.
    let wear = f32(code >> 4) / 7.0;
    let layers = (i.palette & 0xffff) - 1;
    // Kinds 5 and up are a model's own colours, not grey shading for the theme to tint.
    var tone = vec3<f32>(1.0);
    var lean = vec2<f32>(0.0);
    var rough = 0.68;
    // Above a half: an edge that rubs bare. Below: a hollow that holds dirt.
    var mask = 0.5;
    if (layers >= 0) {
        let full = interior_map(i.uv, layers & 255, du, dv);
        // A cut-out (leaves, sprayed paint): clear where its picture is, and its colours
        // were stored with their alpha multiplied in.
        if (kind == 8 && full.a < 0.4) { discard; }
        var sample = full.rgb;
        if (kind == 8) { sample = full.rgb / max(full.a, 0.01); }
        if (kind >= 5) { tone = sample; } else { tone = vec3<f32>(sample.r / 0.549); }
        // A lamp's lens: its own light, hottest where its picture is whitest.
        if (kind == 7) {
            return i.colour.rgb * tone + vec3<f32>(smoothstep(0.82, 1.0, tone.g) * 0.45);
        }
        let data = interior_map(i.uv, layers >> 8, du, dv);
        lean = (data.rg * 255.0 - 128.0) / 127.0;
        rough = data.b;
        if (data.a < 0.99) { mask = data.a; }
    }
    var chip = 0.0;
    var base = i.colour.rgb * tone;
    var worn = 0.0;
    if (wear > 0.0) {
        // Keep deposits fixed to the surface. The maps already supply the fine grain,
        // so only the broad patches and streaks need to be evaluated here.
        let at = i.uv * 2.3 + vec2<f32>(f32(kind) * 3.7);
        let turned = vec2<f32>(at.x * 0.80 - at.y * 0.60, at.x * 0.60 + at.y * 0.80);
        let broad = noise2(at) * 0.65 + noise2(turned * 3.1) * 0.35;
        let run = noise2(at * vec2<f32>(9.0, 0.86));
        base *= 1.0 - wear * (0.38 * smoothstep(0.34, 0.72, broad) +
            0.16 * smoothstep(0.50, 0.85, run));
        let deposits = smoothstep(0.65 - wear * 0.12, 0.90 - wear * 0.12, broad);
        worn = deposits * wear;
        base = mix(base, vec3<f32>(0.17, 0.076, 0.033) * tone, worn * 0.65);
        rough = mix(rough, 0.92, max(worn, wear * 0.35));
        // Dirt packs into the hollows, and the paint is knocked off the edges.
        let grime = clamp((0.5 - mask) * 2.0, 0.0, 1.0) * wear * (0.35 + 0.65 * broad);
        base *= 1.0 - 0.6 * grime;
        rough = mix(rough, 0.9, grime);
        let speckle = noise2(i.uv * 41.0) * 0.6 + noise2(turned * 97.0) * 0.4;
        chip = clamp((mask - 0.5) * 2.0, 0.0, 1.0) * smoothstep(0.62 - wear * 0.30, 0.78, speckle);
        base = mix(base, vec3<f32>(0.46, 0.47, 0.49), chip);
        rough = mix(rough, 0.34, chip);
    }
    let v = -normalize(i.view);
    var flat_normal = normalize(cross(dx, dy));
    if (dot(flat_normal, v) < 0.0) { flat_normal = -flat_normal; }
    var n = flat_normal;
    let d = du.x * dv.y - du.y * dv.x;
    if (abs(d) > 1e-14) {
        let t = normalize((dx * dv.y - dy * du.y) * sign(d));
        let b = normalize((dy * du.x - dx * dv.x) * sign(d));
        n = normalize(flat_normal + t * lean.x + b * lean.y);
    }
    // How metallic: plate, deck, steel, cast, paint, a model's paint and its metal.
    var metal = 0.0;
    if (kind == 0) { metal = 0.12; }
    if (kind == 1) { metal = 0.52; }
    if (kind == 2) { metal = 0.92; }
    if (kind == 3) { metal = 0.48; }
    if (kind == 6) { metal = 0.76; }
    metal = max(metal * (1.0 - worn), chip * 0.9);
    let f0 = mix(vec3<f32>(0.035), min(base * 1.45, vec3<f32>(0.88)), metal);
    let a = max(rough * rough, 0.04);
    let a2 = a * a;
    let nv = max(dot(n, v), 0.05);
    // The room's fill stays fixed as the camera moves. Recesses keep the occlusion
    // baked into their tint, while the practical lamps pick out the relief.
    let ambient = i.facility.xyz * 0.79 + vec3<f32>(0.065);
    var diffuse = ambient;
    var specular = ambient * f0 * (0.12 + 0.32 * metal) * (1.0 - rough);
    // Metal gives back the hall it stands in: bright from the lit ceiling, dark from
    // the deck, sharper where it is polished. This is what makes it read as metal.
    let mirrored = reflect(-v, n);
    let ceiling = smoothstep(-0.25 - rough, 0.55 + rough * 0.5, mirrored.y);
    let strip = smoothstep(0.62, 0.95, abs(mirrored.x) * 0.55 + mirrored.y * 0.75) * (1.0 - rough);
    specular += f0 * metal * (ambient * (0.10 + 0.95 * ceiling) + vec3<f32>(strip * 0.55)) *
        (1.0 - 0.6 * rough);
    let count = u32(lights[arrayLength(&lights) - 1u].x);
    if (count > 0u && i.shadow_scale > 0.0) {
        let first = arrayLength(&lights) - 1u - count * 3u;
        let position = i.view * i.shadow_scale;
        for (var k = 0u; k < count; k += 1u) {
            let lamp = lights[first + k * 3u];
            let delta = lamp.xyz - position;
            let distance_sq = dot(delta, delta);
            let relative_sq = distance_sq / (lamp.w * lamp.w);
            if (relative_sq >= 1.0) { continue; }
            let toward = delta * inverseSqrt(max(distance_sq, 1.0));
            let nl = dot(n, toward);
            // Nothing behind the face itself, whatever the relief says.
            let above = smoothstep(-0.05, 0.12, dot(flat_normal, toward));
            if (above <= 0.0) { continue; }
            let fade = 1.0 - smoothstep(0.30, 1.0, relative_sq);
            let energy = lights[first + k * 3u + 1u].rgb * (fade / (1.0 + 14.0 * relative_sq)) * above;
            diffuse += energy * max(nl, 0.0) * 2.9;
            if (nl <= 0.0) { continue; }
            let h = normalize(toward + v);
            let nh = clamp(dot(n, h), 0.0, 1.0);
            let denom = nh * nh * (a2 - 1.0) + 1.0;
            let spread = a2 / (3.14159265 * denom * denom);
            let grazing = 1.0 - clamp(dot(v, h), 0.0, 1.0);
            let grazing_sq = grazing * grazing;
            let fresnel = f0 + (vec3<f32>(1.0) - f0) * grazing_sq * grazing_sq * grazing;
            let visibility = 0.5 / max(mix(2.0 * nv * nl, nv + nl, a), 0.16);
            specular += energy * fresnel * min(spread * visibility, 4.0) * nl * 2.6;
        }
    }
    return base * diffuse * (1.0 - 0.58 * metal) + specular;
}

fn facility_colour(i: Out, base: vec3<f32>, reflected: vec3<f32>, sun: f32, du: vec2<f32>, dv: vec2<f32>, local: vec3<f32>) -> vec3<f32> {
    if (i.facility.w < -1.5) { return reflected + base * local; }
    let fill = base * i.facility.xyz * (0.35 + 0.65 * (1.0 - sun));
    var emission = vec3<f32>(0.0);
    if (i.texture >= 0) {
        if (i.facility.w >= 0.0) {
            // Colour maps are uploaded premultiplied. Filtering already softens
            // the mask edges in proportion to their coverage.
            let mask = textureSampleGrad(colour_maps, large_sampler, i.uv, i32(i.facility.w), du, dv);
            emission = mask.rgb * 1.45;
        } else {
            // Legacy art bakes warm windows into the diffuse image. Keep the
            // fallback narrow so pale walls and roof highlights stay reflective.
            let warm = min(base.r, base.g) - base.b;
            let window = smoothstep(0.055, 0.23, warm) *
                smoothstep(0.51, 0.88, min(base.r, base.g));
            emission = base * window * (0.32 + 0.65 * (1.0 - i.daylight));
        }
    }
    var finish = 1.0;
    let footprint = max(length(du), length(dv));
    if (i.texture >= 0 && i.texture < 256 && footprint < 0.008) {
        finish = facility_finish(i.uv, footprint);
    }
    return (reflected + fill + base * local) * finish + emission;
}

// The large-scale colour still comes from the model. Add a fine finish only
// where those features are resolved, leaving distant surfaces stable.
fn facility_finish(uv: vec2<f32>, footprint: f32) -> f32 {
    let wear = (noise2(uv * 82.0) - 0.5) * (1.0 - smoothstep(0.002, 0.008, footprint));
    let grain = (noise2(uv * 390.0) - 0.5) * (1.0 - smoothstep(0.0004, 0.0018, footprint));
    return 1.0 + wear * 0.16 + grain * 0.20;
}

fn prop_texel(i: Out, du: vec2<f32>, dv: vec2<f32>) -> vec4<f32> {
    if (i.palette == -6) {
        return textureSampleGrad(large_maps, large_sampler, i.uv, i.texture, du, dv);
    }
    return textureSampleGrad(colour_maps, surface_sampler, i.uv, i.texture, du, dv);
}

fn prop_colour(i: Out, sun: f32, local: vec3<f32>, du: vec2<f32>, dv: vec2<f32>) -> vec4<f32> {
    let texel = prop_texel(i, du, dv);
    let base = texel.rgb / max(texel.a, 0.25) * i.colour.rgb;
    let normal = normalize(i.normal);
    let ambient = city_ambient(i.light, normal, sky_fill(i.daylight));
    var energy = ambient + local;
    if (i.shadow_scale > 0.0) {
        let open = site_openness(i.view * i.shadow_scale, normal);
        energy = ambient * mix(0.57, 1.0, open) + local;
    }
    if (i.light >= 0) {
        let direction = lights[u32(i.light) * 2u].xyz;
        let irradiance = lights[u32(i.light) * 2u + 1u].rgb;
        energy += irradiance * SUN_WARMTH * direct_sun(dot(normal, direction)) * sun;
    }
    let footprint = max(length(du), length(dv));
    let finish = select(1.0, facility_finish(i.uv, footprint), footprint > 0.000001);
    return vec4<f32>(base * energy * finish, 1.0);
}

// A tiled material sampled so the tiling does not show: each tile corner shifts the image by
// its own hash, and the four shifted copies round a point are blended by nearness to their
// corner (continuous across tile edges). Blending averages the contrast away, so the
// deviations from the image's mean (its smallest mip) are put back to full strength.
fn tile_shift(corner: vec2<f32>) -> vec2<f32> {
    let i = vec2<u32>(vec2<i32>(corner));
    let h = pcg(i.x ^ pcg(i.y ^ 0x5bd1e995u));
    return vec2<f32>(f32(h & 0xffffu), f32(h >> 16u)) / 65536.0;
}
fn surface_sample(layer: i32, uv: vec2<f32>, ddx: vec2<f32>, ddy: vec2<f32>) -> vec4<f32> {
    if (layer >= LARGE_BASE_LAYER) {
        return textureSampleGrad(large_maps, surface_sampler, uv, layer - LARGE_BASE_LAYER, ddx, ddy);
    }
    return textureSampleGrad(colour_maps, surface_sampler, uv, layer, ddx, ddy);
}

fn ship_material_colour(i: Out, face: vec3<f32>, dx: vec3<f32>, dy: vec3<f32>,
    du: vec2<f32>, dv: vec2<f32>, sun: f32) -> vec4<f32> {
    let layers = u32(i.palette);
    let surface_layer = i32((layers >> 8u) & 255u);
    let glow_layer = i32((layers >> 16u) & 255u);
    let eye = -normalize(i.view);
    var n = normalize(select(face, i.normal, dot(i.normal, i.normal) > 1.0e-8));
    n = select(-n, n, dot(n, eye) >= 0.0);
    let determinant = du.x * dv.y - du.y * dv.x;
    let u_dir = (dx * dv.y - dy * du.y) * sign(determinant);
    let v_dir = (dy * du.x - dx * dv.x) * sign(determinant);
    let tangent = u_dir - n * dot(u_dir, n);
    var uv = i.uv;
    if (dot(tangent, tangent) > 1.0e-16 && dot(v_dir, v_dir) > 1.0e-16) {
        let t = normalize(tangent);
        let side = cross(n, t);
        let b = select(-side, side, dot(side, v_dir) >= 0.0);
        let height = surface_sample(glow_layer, uv, du, dv).a - 128.0 / 255.0;
        uv += vec2<f32>(dot(eye, t), dot(eye, b)) * height * 0.008 / max(dot(eye, n), 0.25);
        let normal_xy = surface_sample(surface_layer, uv, du, dv).rg * 2.0 - 256.0 / 255.0;
        n = normalize(t * normal_xy.x + b * normal_xy.y
            + n * sqrt(max(1.0 - dot(normal_xy, normal_xy), 0.001)));
    }
    let base_map = surface_sample(i32(layers & 255u), uv, du, dv);
    if (base_map.a < 0.5) { discard; }
    let base = base_map.rgb / base_map.a * i.colour.rgb;
    let properties = surface_sample(surface_layer, uv, du, dv);
    let glow = surface_sample(glow_layer, uv, du, dv).rgb;
    var colour = base;
    if (i.light >= 0) {
        let light = u32(i.light) * 2u;
        let l = normalize(lights[light].xyz);
        let h = (l + eye) / max(length(l + eye), 0.001);
        let nl = max(dot(n, l), 0.0);
        let nh = max(dot(n, h), 0.0);
        let rough = clamp(properties.b, 0.10, 1.0);
        let metal = properties.a;
        let exponent = 2.0 / (rough * rough) - 2.0;
        let f0 = mix(vec3<f32>(0.04), base, metal);
        let fresnel = f0 + (1.0 - f0) * pow(1.0 - clamp(dot(eye, h), 0.0, 1.0), 5.0);
        let specular = fresnel * pow(max(nh, 0.001), exponent) * min((exponent + 2.0) / 8.0, 8.0);
        let irradiance = lights[light + 1u].rgb * sun * nl;
        colour = base * (0.10 + environment_light(i.light, n))
            + (base * (1.0 - 0.75 * metal) * 1.5 + specular) * irradiance;
    }
    return vec4<f32>(colour + glow, base_map.a * i.colour.a);
}

fn surface_tap(layer: i32, uv: vec2<f32>, ddx: vec2<f32>, ddy: vec2<f32>) -> vec4<f32> {
    let cell = floor(uv);
    let at = uv - cell;
    var mean: vec4<f32>;
    if (layer >= LARGE_BASE_LAYER) {
        mean = textureSampleLevel(large_maps, surface_sampler, vec2<f32>(0.5), layer - LARGE_BASE_LAYER, 11.0);
    } else {
        mean = textureSampleLevel(colour_maps, surface_sampler, vec2<f32>(0.5), layer, 9.0);
    }
    var sum = vec4<f32>(0.0);
    var squares = 0.0;
    for (var k = 0; k < 4; k = k + 1) {
        let corner = vec2<f32>(f32(k & 1), f32(k >> 1u));
        let offset = tile_shift(cell + corner);
        let w = smoothstep(1.0, 0.0, length(at - corner)) + 0.0001;
        sum = sum + (surface_sample(layer, uv + offset, ddx, ddy) - mean) * w;
        squares = squares + w * w;
    }
    return clamp(mean + sum / sqrt(squares), vec4<f32>(0.0), vec4<f32>(1.5));
}

fn material_detail(i: Out, base: vec3<f32>, dx: vec3<f32>, dy: vec3<f32>,
    du: vec2<f32>, dv: vec2<f32>, sun: f32, layers: i32, tiling: f32, finish: f32) -> vec3<f32> {
    if (layers <= 0) { return base; }
    let pair = layers - 1;
    let metal = i.texture == -8;
    let footprint = max(length(du), length(dv)) * tiling;
    let weight = 1.0 - smoothstep(0.10, 0.50, footprint);
    if (weight <= 0.0) { return base; }
    var uv = i.uv * tiling;
    let grad_x = du * tiling;
    let grad_y = dv * tiling;
    let concrete = i.texture == -3 || i.texture <= -24;
    let d = du.x * dv.y - du.y * dv.x;
    let facing = -normalize(i.view);
    var n = normalize(cross(dx, dy));
    if (dot(n, facing) < 0.0) { n = -n; }
    var t = vec3<f32>(0.0);
    var b = vec3<f32>(0.0);
    if (abs(d) > 1e-12) {
        t = normalize((dx * dv.y - dy * du.y) * sign(d));
        b = normalize((dy * du.x - dx * dv.x) * sign(d));
    }
    if (concrete) {
        let height = clamp(surface_tap(pair >> 8, uv, grad_x, grad_y).a, 0.0, 1.0);
        let grazing = max(dot(n, facing), 0.25);
        uv -= vec2<f32>(dot(t, facing), dot(b, facing)) * (1.0 - height) * 0.018 * weight / grazing;
    }
    let colour = surface_tap(pair & 255, uv, grad_x, grad_y);
    let albedo = colour.rgb;
    let data = surface_tap(pair >> 8, uv, grad_x, grad_y);
    let texel = (data.rg * 2.0 - 1.0) * vec2<f32>(1.0, -1.0);
    let bump = texel * select(0.48, 0.68, metal) * weight;
    let normal = normalize(n + t * bump.x + b * bump.y);
    let l = normalize(select(u.material_sun.xyz, vec3<f32>(-0.35, 0.82, -0.45), metal));
    let light = select(u.material_sun.w, 1.0, metal) * sun;
    let diffuse = (max(dot(normal, l), 0.0) - max(dot(n, l), 0.0)) * light;
    let half_vector = l + facing;
    let h = half_vector / max(length(half_vector), 0.000001);
    let nh = clamp(dot(normal, h), 0.0, 1.0);
    let nl = max(dot(normal, l), 0.0);
    // A polished finish is smoother: its roughness map is read lower and its
    // highlight stronger; a rough one the other way.
    let roughness = clamp(data.b / max(finish, 0.35), 0.06, 1.0);
    let a = max(roughness * roughness, 0.02);
    let a2 = a * a;
    let denom = nh * nh * (a2 - 1.0) + 1.0;
    let distribution = a2 / (3.14159265 * denom * denom);
    let fresnel = 0.04 + 0.12 * pow(1.0 - clamp(dot(facing, h), 0.0, 1.0), 5.0);
    let specular = min(distribution * fresnel * finish, 0.32) * nl * light * weight;
    let reference = select(0.55, 0.30, concrete);
    let strength = select(select(0.44, 0.72, metal || i.texture >= 256), 0.92, concrete);
    let detail = mix(vec3<f32>(1.0), albedo / reference, weight * strength);
    let cavity = select(1.0, mix(1.0, min(colour.a, 1.0), 0.45 * weight), concrete);
    return base * detail * cavity * (1.0 + 0.55 * diffuse)
        + specular * select(vec3<f32>(0.75), albedo, metal);
}

// Planet-space metres, rebased on the CPU by multiples of this period. Every
// octave wraps its integer lattice at the same distance so rebasing has no seam.
fn terrain_hash(cell: vec3<i32>, mask: u32) -> f32 {
    let p = bitcast<vec3<u32>>(cell) & vec3<u32>(mask);
    var h = p.x * 0x9e3779b9u ^ p.y * 0x85ebca6bu ^ p.z * 0xc2b2ae35u;
    h = (h ^ (h >> 16u)) * 0x7feb352du;
    h = (h ^ (h >> 15u)) * 0x846ca68bu;
    return f32((h ^ (h >> 16u)) >> 8u) / 16777216.0;
}

fn terrain_noise(p: vec3<f32>, step: f32, footprint: f32) -> f32 {
    let weight = 1.0 - smoothstep(0.35 * step, step, footprint);
    if (weight <= 0.0) { return 0.0; }
    let q = p / step;
    let cell = vec3<i32>(floor(q));
    let f = fract(q);
    let w = f * f * (3.0 - 2.0 * f);
    let mask = u32(32768.0 / step) - 1u;
    let a = mix(terrain_hash(cell, mask), terrain_hash(cell + vec3<i32>(1, 0, 0), mask), w.x);
    let b = mix(terrain_hash(cell + vec3<i32>(0, 1, 0), mask), terrain_hash(cell + vec3<i32>(1, 1, 0), mask), w.x);
    let c = mix(terrain_hash(cell + vec3<i32>(0, 0, 1), mask), terrain_hash(cell + vec3<i32>(1, 0, 1), mask), w.x);
    let d = mix(terrain_hash(cell + vec3<i32>(0, 1, 1), mask), terrain_hash(cell + vec3<i32>(1, 1, 1), mask), w.x);
    return (mix(mix(a, b, w.y), mix(c, d, w.y), w.z) - 0.5) * weight;
}

fn impact_hash(cell: vec3<i32>, seed: u32) -> f32 {
    let p = bitcast<vec3<u32>>(cell);
    var h = seed ^ (p.x * 0x9e3779b9u) ^ (p.y * 0x85ebca6bu) ^ (p.z * 0xc2b2ae35u);
    h = (h ^ (h >> 16u)) * 0x7feb352du;
    h = (h ^ (h >> 15u)) * 0x846ca68bu;
    return f32((h ^ (h >> 16u)) >> 8u) / 16777216.0;
}

// A sparse field on a jittered 3-D lattice. Radius plus jitter is less
// than one cell, so the eight surrounding corners cover the support.
// Both sides of a tile edge evaluate the same centres and crater profile.
fn impact_layer(p: vec3<f32>, radial: vec3<f32>, sun: vec3<f32>, footprint: f32,
    seed: u32, density: f32) -> vec2<f32> {
    let visible = 1.0 - smoothstep(0.055, 0.22, footprint);
    if visible <= 0.0 { return vec2<f32>(0.0); }
    let cell = vec3<i32>(floor(p));
    var result = vec2<f32>(0.0);
    for (var k = 0u; k < 8u; k += 1u) {
        let node = cell + vec3<i32>(i32(k & 1u), i32((k >> 1u) & 1u), i32(k >> 2u));
        let chance = impact_hash(node, seed);
        if chance >= density { continue; }
        let jitter = vec3<f32>(impact_hash(node, seed ^ 0x78dde6e5u),
            impact_hash(node, seed ^ 0x36ef3720u), impact_hash(node, seed ^ 0xdaa66d2bu)) - 0.5;
        let delta = p - (vec3<f32>(node) + jitter * 0.36);
        let size = mix(0.20, 0.40, impact_hash(node, seed ^ 0x1715609du));
        let distance = length(delta);
        if distance >= size * 1.65 { continue; }
        let direction = delta / max(distance, 0.01);
        let wear = impact_hash(node, seed ^ 0x243f6a88u);
        let wave = sin(dot(direction, vec3<f32>(7.8, -4.9, 5.6)) + wear * 19.0);
        let stretch = dot(direction, jitter) * 0.12 + wave * mix(0.03, 0.10, wear);
        let radius = distance / size * (1.0 + stretch);
        let feather = min(footprint / size, 0.23);
        let bowl = 1.0 - smoothstep(mix(0.36, 0.57, wear), 0.92 + feather, radius);
        let rim = smoothstep(0.71 - feather, 0.93, radius)
            * (1.0 - smoothstep(0.96, 1.16 + feather, radius));
        let fresh = 1.0 - wear;
        let ejecta = (1.0 - smoothstep(1.01, 1.36, radius)) * smoothstep(0.9, 1.12, radius)
            * (0.62 + 0.38 * wave);
        let radial_slope = smoothstep(0.14, 0.65, radius) * (1.0 - smoothstep(0.82, 1.0, radius))
            - 0.83 * smoothstep(0.88, 1.02, radius) * (1.0 - smoothstep(1.09, 1.33, radius));
        let tangent_sun = sun - radial * dot(sun, radial);
        let facing = dot(direction, tangent_sun);
        result += vec2<f32>(-mix(0.12, 0.24, wear) * bowl
            + mix(0.035, 0.24, fresh) * rim + 0.16 * fresh * ejecta,
            -mix(0.06, 0.29, fresh) * radial_slope * facing);
    }
    return result * visible;
}

fn impact_geology(radial: vec3<f32>, sun: vec3<f32>, angular: f32, seed: u32, density: f32) -> vec2<f32> {
    return impact_layer(radial * 6.0, radial, sun, angular * 6.0, seed, density * 0.72)
        + impact_layer(radial * 38.0, radial, sun, angular * 38.0, seed ^ 0x6a09e667u, density)
        + impact_layer(radial * 280.0, radial, sun, angular * 280.0, seed ^ 0xbb67ae85u, density) * 0.75;
}

// Visual geology only. The low-frequency impact field is shared with the
// orbital globe. Finer impacts and wind/rock details resolve on the surface.
fn surface_geology(i: Out, p: vec3<f32>, footprint: f32) -> vec2<f32> {
    if i.palette < 0 { return vec2<f32>(0.0); }
    let kind = u32(i.palette) & 7u;
    let seed = u32(i.palette) >> 3u;
    let absolute = i.facility.xyz + p;
    let radius = max(length(absolute), 1.0);
    let radial = absolute / radius;
    let slope = select(i.terrain_z, -1.0 - i.terrain_z, i.terrain_z < 0.0);
    if kind <= 2u {
        let density = select(0.30, 0.07, kind == 2u);
        if kind == 1u {
            let impact = impact_layer(absolute / 740.0, radial, i.terrain_sun, footprint / 740.0,
                seed ^ 0x1f83d9abu, 0.21)
                + impact_layer(absolute / 260.0, radial, i.terrain_sun, footprint / 260.0,
                    seed ^ 0x9b05688cu, 0.30) * 0.63
                + impact_layer(absolute / 85.0, radial, i.terrain_sun, footprint / 85.0,
                    seed ^ 0x510e527fu, 0.30) * 0.44;
            return impact * clamp((i.field - 16.0) / 16.0, 0.0, 1.0);
        }
        var impact = impact_geology(radial, i.terrain_sun, footprint / radius, seed, density);
        impact += impact_layer(absolute / 2800.0, radial, i.terrain_sun, footprint / 2800.0,
            seed ^ 0xa54ff53au, density) * 0.63;
        impact += impact_layer(absolute / 85.0, radial, i.terrain_sun, footprint / 85.0,
            seed ^ 0x510e527fu, density) * 0.44;
        impact += impact_layer(absolute / 12.0, radial, i.terrain_sun, footprint / 12.0,
            seed ^ 0x9b05688cu, density) * 0.25;
        let bank = terrain_noise(p, 1024.0, footprint);
        let sand = (1.0 - smoothstep(0.03, 0.19, slope)) * smoothstep(-0.14, 0.14, bank);
        let wind = vec3<f32>(2.0, 0.0, select(1.0, -1.0, (seed & 1u) == 0u));
        let phase = dot(p, wind) * (6.2831853 / 256.0) + 3.0 * bank + f32(seed & 31u);
        let dune = sin(phase + 0.38 * sin(phase)) * (1.0 - smoothstep(10.0, 85.0, footprint));
        let ripple = sin(phase * 16.0) * (1.0 - smoothstep(0.8, 4.0, footprint));
        let wind_sun = dot(i.terrain_sun, normalize(wind - radial * dot(radial, wind) + 0.00001));
        return impact + sand * vec2<f32>(0.13 * dune + 0.07 * ripple, 0.13 * dune * wind_sun);
    }
    let formation = terrain_noise(p, 256.0, footprint);
    let exposed = smoothstep(0.035, 0.27, slope);
    if kind == 3u {
        // Wandering cracks along the zero lines of a noise, in broken
        // stretches: evenly spaced ones read as paving joints.
        let wander = terrain_noise(p, 64.0, footprint) + 0.25 * terrain_noise(p, 16.0, footprint);
        let cracks = (1.0 - smoothstep(0.004, 0.022, abs(wander)))
            * (1.0 - smoothstep(0.4, 2.5, footprint)) * smoothstep(0.02, 0.22, formation);
        return vec2<f32>(-0.20 * cracks + 0.13 * formation, 0.0);
    }
    let strata = sin(radius * (6.2831853 / 34.0) + 3.0 * formation);
    let bed = sin(radius * (6.2831853 / 112.0) + formation);
    let bands = (0.19 * strata + 0.15 * bed) * (1.0 - smoothstep(3.0, 30.0, footprint));
    return vec2<f32>(exposed * bands, 0.0);
}

// on grassland dry swathes, worn earth and tufts; elsewhere drifts of pale dust,
// darker rocky patches and loose stones. Each scale fades as it goes subpixel.
fn ground_patches(colour: vec3<f32>, ground: vec3<f32>, footprint: f32) -> vec3<f32> {
    let field = terrain_noise(ground, 128.0, footprint);
    let patchy = terrain_noise(ground, 32.0, footprint);
    let mottle = terrain_noise(ground, 8.0, footprint);
    let grain = terrain_noise(ground, 1.0, footprint);
    if (colour.b > colour.r * 1.05) {
        // Snow: wind drifts and blue hollows, a little bare ice, hardly any grit.
        var snow = mix(colour, vec3<f32>(0.99, 1.0, 1.0),
            smoothstep(-0.05, 0.30, field + 0.5 * patchy));
        snow = mix(snow, colour * vec3<f32>(0.82, 0.89, 0.97),
            smoothstep(0.02, 0.34, 0.6 * patchy - field + 0.4 * mottle));
        return snow * (1.0 + 0.10 * mottle + 0.08 * grain);
    }
    if (colour.g > colour.r * 1.03) {
        var tone = mix(colour, colour * vec3<f32>(1.45, 1.16, 0.62),
            smoothstep(-0.02, 0.30, field + 0.45 * patchy));
        tone *= 1.0 + 0.22 * patchy + 0.30 * mottle + 0.34 * grain;
        let earth = vec3<f32>(0.34, 0.25, 0.15) * (1.0 + 0.5 * grain);
        let worn = smoothstep(0.13, 0.34, 0.7 * patchy + 0.55 * mottle - 0.25 * field);
        return mix(tone, earth, 0.72 * worn);
    }
    // Airless rock is neutral grey. Crater tones come from surface geology.
    if (abs(colour.r - colour.b) < 0.02) {
        let speckle = 1.0 + 0.12 * mottle + 0.20 * grain;
        return colour * speckle * (1.0 + 0.14 * smoothstep(0.0, 0.3, field));
    }
    // Red dust takes strong patches; grey regolith only faint ones, or it
    // reads as stains.
    let k = clamp((colour.r / max(colour.g, 0.001) - 1.0) * 2.0, 0.35, 1.0);
    var tone = mix(colour, colour * vec3<f32>(1.24, 1.19, 1.12),
        k * smoothstep(0.0, 0.34, field + 0.5 * patchy));
    tone = mix(tone, colour * vec3<f32>(0.66, 0.62, 0.62),
        k * smoothstep(0.08, 0.34, 0.6 * mottle - patchy));
    let stones = smoothstep(0.24, 0.40, terrain_noise(ground, 2.0, footprint) + 0.3 * mottle);
    return tone * (1.0 + k * (0.16 * mottle + 0.26 * grain)) * (1.0 - 0.24 * k * stones);
}

fn woodland_density(p: vec3<f32>, wet: f32, footprint: f32) -> f32 {
    let basin = terrain_noise(p, 1024.0, footprint);
    let deposit = terrain_noise(p + basin * vec3<f32>(140.0, 220.0, 190.0), 256.0, footprint);
    let clearing = terrain_noise(p + deposit * vec3<f32>(72.0, 58.0, 97.0), 64.0, footprint);
    let cover = smoothstep(0.40, 0.60, 0.5 + 0.59 * basin + 0.43 * deposit + 0.19 * clearing)
        * smoothstep(0.40, 0.69, wet);
    return (0.035 + 0.95 * pow(cover, 0.82)) * clamp(wet * 1.36 - 0.32, 0.0, 1.0);
}

fn terrain_woodland(i: Out, p: vec3<f32>, footprint: f32) -> f32 {
    if i.facility.w < 0.0 { return i.canopy; }
    let direction = abs(i.facility.xyz + p);
    let major = max(max(direction.x, direction.y), max(direction.z, 1.0));
    // The placement grid follows the dominant body axis. Blend adjacent
    // projections where their domains meet to keep cube edges invisible.
    let weights = smoothstep(vec3<f32>(0.98), vec3<f32>(1.0), direction / major);
    var density = 0.0;
    for (var axis = 0u; axis < 3u; axis += 1u) {
        if weights[axis] > 0.0 {
            let sample_point = vec3<f32>(p[(axis + 1u) % 3u], p[(axis + 2u) % 3u], i.facility.w);
            density += weights[axis] * woodland_density(sample_point, i.canopy, footprint);
        }
    }
    return density / max(weights.x + weights.y + weights.z, 1.0);
}

fn water_glint(n: vec3<f32>, v: vec3<f32>, light: vec4<f32>, roughness: f32) -> f32 {
    if light.w <= 0.0 { return 0.0; }
    let nl = max(dot(n, light.xyz), 0.0);
    let nv = max(dot(n, v), 0.0);
    let h = normalize(v + light.xyz + vec3<f32>(0.00001));
    let nh = max(dot(n, h), 0.0);
    let a2 = roughness * roughness;
    let d = nh * nh * (a2 - 1.0) + 1.0;
    let g = 0.5 / max(nl * (1.0 - roughness) + roughness, 0.01);
    let f = 0.02 + 0.98 * pow(1.0 - max(dot(v, h), 0.0), 5.0);
    return min(light.w * (a2 / max(3.14159 * d * d, 0.00001)) * g * f * nl,
        2.5) * smoothstep(0.0, 0.08, nv);
}

// A pane of a glass dome. Seen straight on it is nearly clear; at a slant it mirrors the
// sky above the dome's horizon and the ground below it, and each pane, tilted a little
// from its neighbours, catches the sun for itself. The struts run along the triangle's
// edges. Blended with straight alpha: `light` is what the pane adds and `cover` how much
// of what is behind it hides.
fn dome_glass(i: Out, face: vec3<f32>, du: vec2<f32>, dv: vec2<f32>) -> vec4<f32> {
    let v = -normalize(i.view);
    var n = face / max(length(face), 1.0e-12);
    if (dot(n, v) < 0.0) { n = -n; }
    // The pane's number, whole again: interpolation leaves it a hair out from pixel to pixel.
    let pane = floor(i.field + 0.5);
    let seed = vec2<f32>(pane, pane * 1.73 + 4.1);
    let tilt = vec3<f32>(hash2(seed), hash2(seed.yx + 7.3), hash2(seed + 19.1)) - 0.5;
    n = normalize(n + tilt * 0.13);
    let up = i.normal / max(length(i.normal), 1.0e-6);
    let r = reflect(-v, n);
    let height = dot(r, up);
    let day = i.colour.a;
    let sky = u.water_sky.rgb;
    let above = mix(sky * 2.5 + 0.22 * day, sky * 0.9 + 0.04 * day, sqrt(clamp(height, 0.0, 1.0)));
    let below = sky * 0.22 + vec3<f32>(0.115, 0.088, 0.062) * day;
    // Broad soft patches stand in for what is round about.
    let about = (0.70 + 0.44 * noise2(vec2<f32>(r.x - r.z, r.y + r.z) * 3.2))
        * (0.72 + 0.56 * hash2(seed + 11.3));
    let env = mix(above, below, smoothstep(-0.04, 0.22, -height)) * about;
    let slant = 1.0 - clamp(dot(n, v), 0.0, 1.0);
    let fresnel = 0.05 + 0.62 * pow(slant, 3.0);
    let toward = u.water_sun.xyz;
    let seen = max(u.water_sun.w, 0.0);
    let mirrored = max(dot(r, toward), 0.0);
    let warm = vec3<f32>(1.0, 0.91, 0.76);
    let glint = warm * seen
        * (pow(mirrored, 420.0) * 4.5 + pow(mirrored, 26.0) * 0.70 + pow(mirrored, 5.0) * 0.12);
    // Dust on the outside takes the sun, so the lit side looks faintly milky.
    let dust = warm * seen * max(dot(n, toward), 0.0) * (0.035 + 0.035 * hash2(seed + 2.7));
    let inside = i.colour.rgb;
    let body = vec3<f32>(0.10, 0.17, 0.17) * (0.25 + 0.75 * day) + inside * 0.34;
    let tinted = 0.07 + 0.17 * dot(inside, vec3<f32>(0.333));
    let cover = 1.0 - (1.0 - fresnel) * (1.0 - tinted);
    // The rooms' own lamps show warm through the pane even by day.
    let hearth = vec3<f32>(0.060, 0.038, 0.012) * day;
    let light = env * fresnel + body * tinted * (1.0 - fresnel) + glint + dust + hearth;

    // Each edge against its own pixel footprint (a barycentric coordinate's change over
    // one pixel), so a pane seen at a slant keeps the struts that still have room.
    let bary = max(vec3<f32>(i.uv, 1.0 - i.uv.x - i.uv.y), vec3<f32>(0.0));
    let third = vec2<f32>(du.x + du.y, dv.x + dv.y);
    let step = max(vec3<f32>(length(vec2<f32>(du.x, dv.x)), length(vec2<f32>(du.y, dv.y)),
        length(third)), vec3<f32>(1.0e-5));
    // Half a strut each side of the edge; thinner than a pixel, it fades instead.
    let half_strut = vec3<f32>(0.032) / step;
    let line = clamp(max(half_strut, vec3<f32>(0.45)) + 0.5 - bary / step,
            vec3<f32>(0.0), vec3<f32>(1.0))
        * clamp(half_strut * 2.2, vec3<f32>(0.30), vec3<f32>(1.0));
    let strut = max(line.x, max(line.y, line.z));
    let metal = vec3<f32>(0.27, 0.27, 0.27) * (0.14 + 0.86 * day)
        + warm * seen * (pow(mirrored, 9.0) * 0.55 + max(dot(n, toward), 0.0) * 0.13)
        + inside * 0.10;
    let alpha = mix(cover, 1.0, strut);
    return vec4<f32>(mix(light, metal, strut) / max(mix(cover, 1.0, strut), 0.02), alpha);
}

fn ocean_surface(i: Out, p: vec3<f32>, footprint: f32, face_normal: vec3<f32>,
    c: vec4<f32>, depth: f32, shoreline: f32) -> vec3<f32> {
    if c.a <= 0.0 {
        return c.rgb * (1.0 + terrain_noise(p, 8.0, footprint) * 0.25);
    }
    let wind = u.water_level.y;
    let k0 = vec3<f32>(2007.0, 3491.0, -691.0);
    let k1 = vec3<f32>(6157.0, -2039.0, 2491.0);
    let k2 = vec3<f32>(-11347.0, 5717.0, 2153.0);
    // Crests that bend and gather in patches: pure sine trains read as a
    // printed pattern from the air.
    let bend = terrain_noise(p, 64.0, footprint);
    let ripple = terrain_noise(p, 16.0, footprint);
    let phase0 = water_phase(p, k0, 173.0) + bend * 5.0 + ripple * 2.2;
    let phase1 = water_phase(p, k1, 257.0) - bend * 3.5 + ripple * 3.1;
    let phase2 = water_phase(p, k2, 419.0) + ripple * 4.0;
    let patches = clamp(0.55 + 1.1 * terrain_noise(p, 128.0, footprint), 0.0, 1.0);
    let a0 = 1.0 - smoothstep(0.7, 2.6, footprint);
    let a1 = 1.0 - smoothstep(0.40, 1.6, footprint);
    let a2 = 1.0 - smoothstep(0.18, 0.72, footprint);
    let slopes = (cos(phase0) * k0 * a0 + 0.31 * cos(phase1) * k1 * a1
        + 0.13 * cos(phase2) * k2 * a2) * (6.2831853 / 32768.0) * (0.055 + 0.16 * wind);
    let local = u.water_x.xyz * slopes.x + u.water_y.xyz * slopes.y + u.water_z.xyz * slopes.z;
    let terrain_water = i.texture >= 768 && i.texture < 1024;
    let surface_normal = select(face_normal, i.normal, dot(i.normal, i.normal) > 0.01);
    // Retained tiles interpolate relief normals for the land. Water over
    // those same triangles follows the planet's curvature, with its own waves.
    let up = normalize(select(surface_normal, i.view - u.water_centre.xyz, terrain_water));
    let v = -normalize(i.view);
    let swell_strength = (1.0 - shoreline) * (1.0 - smoothstep(2.0, 15.0, footprint));
    let swell = ocean_swell(p, up, swell_strength);
    let n = normalize(up - swell.slope - local + up * dot(up, local));
    let reflected = reflect(-v, n);
    let altitude = clamp(dot(reflected, up), 0.0, 1.0);
    let fresnel = 0.02 + 0.98 * pow(1.0 - max(dot(v, n), 0.0), 5.0);
    let haze = mix(u.water_sky.rgb * 1.28, u.water_sky.rgb, sqrt(altitude));
    let clouds = noise2(vec2<f32>(dot(reflected, u.water_x.xyz), dot(reflected, u.water_z.xyz)) * 13.0);
    let sky = mix(haze, haze * vec3<f32>(0.86, 0.87, 0.88) + 0.025,
        u.water_sky.w * smoothstep(0.30, 0.71, clouds));
    let roughness = 0.038 + wind * 0.10 + smoothstep(0.25, 5.0, footprint) * 0.085;
    let glint = water_glint(n, v, u.water_sun, roughness);
    let moon = water_glint(n, v, u.water_moon, roughness * 1.3);
    let optical_path = max(depth, 0.0) / max(dot(v, up), 0.25);
    let absorb = exp(-optical_path * max(u.water_optics.rgb, vec3<f32>(0.0)));
    let caustic = pow(max(0.0, 0.5 + 0.5 * sin(phase1 + sin(phase2))), 8.0) * a2 * (1.0 - wind);
    let bottom = vec3<f32>(0.24, 0.35, 0.24) * (0.79 + caustic * 0.60);
    let body = mix(c.rgb * u.water_composition.rgb, bottom, absorb) * (0.34 + 0.66 * i.daylight);
    let crest = sin(phase0) * a0 * 0.76 + sin(phase1) * a1 * 0.24;
    // The lit crests are only picked out close to; farther off their rows
    // would crawl.
    let scattering = smoothstep(0.48, 0.91, crest) * (0.14 + wind * 0.2) * patches
        * (1.0 - smoothstep(0.18, 0.75, footprint));
    let foam = (1.0 - smoothstep(0.79, 0.92, swell.jacobian)) * patches * wind;
    let water = mix(body, sky, fresnel) + vec3<f32>(1.0, 0.78, 0.48) * glint
        + vec3<f32>(0.39, 0.61, 1.0) * moon * 0.23
        + vec3<f32>(0.04, 0.20, 0.17) * scattering;
    let surface = mix(water, vec3<f32>(0.68, 0.77, 0.74), foam * 0.64);
    if c.a >= 1.0 { return surface; }
    let frozen = c.rgb * (1.0 + terrain_noise(p, 8.0, footprint) * 0.25);
    return mix(frozen, surface, c.a);
}

fn ground_surface(p: vec3<f32>, footprint: f32, c: vec4<f32>) -> vec3<f32> {
    let region = terrain_noise(p, 8192.0, footprint);
    let basin = terrain_noise(p, 1024.0, footprint);
    let deposit = terrain_noise(p + basin * vec3<f32>(140.0, 220.0, 190.0), 256.0, footprint);
    let outcrop = terrain_noise(p + deposit * vec3<f32>(72.0, 58.0, 97.0), 64.0, footprint);
    let rubble = terrain_noise(p, 16.0, footprint);
    let grain = terrain_noise(p, 4.0, footprint);
    let fines = terrain_noise(p, 2.0, footprint);
    let soil = 0.32 * region + 0.37 * basin + 0.37 * deposit + 0.31 * outcrop
        + 0.24 * rubble + 0.21 * grain + 0.09 * fines;
    let strata = max(vec3<f32>(0.67), 1.0 + soil + deposit * vec3<f32>(0.19, 0.07, -0.13));
    let scrub = mix(vec3<f32>(1.27, 1.13, 0.85), vec3<f32>(0.75, 0.85, 0.64),
        smoothstep(-0.18, 0.24, 0.55 * deposit + 0.65 * outcrop + 0.45 * rubble));
    // The same groves and openings that place the 3-D canopy also mark the distant ground.
    let stand = smoothstep(0.40, 0.60, 0.5 + 0.59 * basin + 0.43 * deposit + 0.19 * outcrop)
        * smoothstep(0.40, 0.69, c.a);
    let canopy = mix(vec3<f32>(1.0), vec3<f32>(0.58, 0.81, 0.61),
        stand * (0.34 + 0.49 * smoothstep(0.12, 2.4, footprint)));
    return c.rgb * strata * mix(vec3<f32>(1.0), scrub, clamp(c.a, 0.0, 1.0)) * canopy;
}

// Convert the interpolated landness into a signed distance in terrain metres.
fn coast_distance(field: f32, gradient: vec2<f32>, du: vec3<f32>, dv: vec3<f32>) -> f32 {
    let normal = cross(du, dv);
    let metric = dot(normal, normal);
    let inverse = cross(dv, normal) * gradient.x + cross(normal, du) * gradient.y;
    return clamp(field * max(metric, 1.0e-12) / max(length(inverse), 1.0e-12), -250.0, 250.0);
}

fn beach_grade(normal: vec3<f32>, view: vec3<f32>) -> f32 {
    let radial = view - u.water_centre.xyz;
    let up = radial / max(length(radial), 1.0e-5);
    return smoothstep(0.88, 0.98, abs(dot(normal, up)));
}

fn shore_phase(distance: f32, wind: f32, chop: f32) -> f32 {
    let speed = round(166.0 * sqrt(u.water_optics.w / 9.81));
    return -sqrt(max(-distance, 0.0) + 2.0) * (2.4 - 0.42 * wind)
        - u.water_centre.w * (6.2831853 / 1024.0) * speed + chop * 0.65;
}

fn coast_surface(i: Out, p: vec3<f32>, du: vec3<f32>, dv: vec3<f32>,
    footprint: f32, face_normal: vec3<f32>, gradient: vec2<f32>) -> vec3<f32> {
    let coast = coast_distance(i.field, gradient, du, dv);
    let on_land_face = i.texture == -13;
    let sand = vec4<f32>(0.55, 0.45, 0.28, 0.0);
    let shallow = vec4<f32>(mix(vec3<f32>(0.52, 0.66, 0.73),
        vec3<f32>(0.05, 0.21, 0.31), u.water_level.w), u.water_level.w);
    let land_colour = select(sand, i.colour, on_land_face);
    let water_colour = select(i.colour, shallow, on_land_face);
    let liquid = water_colour.a;
    let tide = u.water_level.x / 0.14 * liquid;
    let distance = coast - tide;
    let wind = u.water_level.y;
    let chop = terrain_noise(p, 16.0, footprint);
    // Increasing phase speed into the shallows bunches the crests together as they break.
    let offshore = max(-distance, 0.0);
    let phase = shore_phase(distance, wind, chop);
    let crest = 0.5 + 0.5 * cos(phase);
    let depth = max(0.18, offshore * 0.14);
    let swell = 0.16 + wind * 0.9;
    let shoal = 1.0 - smoothstep(0.0, 26.0 + wind * 19.0, offshore);
    let resolved = 1.0 - smoothstep(0.7, 6.0, footprint);
    let breaking = smoothstep(0.53, 0.90, swell / depth) * shoal
        * smoothstep(0.67, 0.98, crest) * resolved;
    let swash = pow(0.5 + 0.5 * cos(phase - 0.6), 3.0) * (0.55 + wind * 2.9) * resolved * liquid;
    let edge = distance - swash;
    let feather = clamp(footprint * 0.65, 0.12, 5.0);
    let cover = smoothstep(-feather, feather, edge);
    var land = vec3<f32>(0.0);
    if cover > 0.0 {
        land = ground_surface(p, footprint, land_colour);
        let luma = dot(land, vec3<f32>(0.30, 0.59, 0.11));
        let width = 6.0 + min(footprint, 9.0) * 2.0;
        let beach = 1.0 - smoothstep(0.25 * width, width, distance);
        let dry_sand = vec3<f32>(0.64, 0.54, 0.36) * clamp(luma / 0.32, 0.6, 1.4);
        land = mix(land, dry_sand, beach * 0.85 * liquid);
        let wet = 1.0 - smoothstep(0.0, 2.2 + wind * 3.0, edge);
        land *= 1.0 - 0.29 * wet * liquid;
        if cover >= 1.0 { return land; }
    }
    var water = ocean_surface(i, p, footprint, face_normal, water_colour, depth, shoal);
    if liquid > 0.0 && resolved > 0.0 {
        let lace = clamp(0.76 + 0.52 * terrain_noise(p, 2.0, footprint), 0.0, 1.0);
        let lip = 1.0 - smoothstep(0.18, 0.7 + 0.6 * wind, abs(edge));
        let foam = max(breaking, lip * (0.35 + 0.42 * crest) * resolved) * lace * liquid;
        water = mix(water, vec3<f32>(0.78, 0.86, 0.82), foam * (0.48 + wind * 0.36));
    }
    return mix(water, land, cover);
}

fn ring_profile(layer: i32, radius: f32, footprint: f32) -> vec4<f32> {
    let width = f32(textureDimensions(colour_maps, 0).x);
    let lod = clamp(log2(max(footprint * width * 0.5, 1.0)),
        0.0, f32(textureNumLevels(colour_maps) - 1u));
    let uv = vec2<f32>((radius - 1.0) * 0.5, 0.5);
    return mix(textureSampleLevel(colour_maps, back_sampler, uv, layer, floor(lod)),
        textureSampleLevel(colour_maps, back_sampler, uv, layer, ceil(lod)), fract(lod));
}

fn surface_colour(i: Out, sun: f32, local: vec3<f32>, du: vec2<f32>, dv: vec2<f32>) -> vec4<f32> {
    // Work in the local Cartesian direction so the derivative stays small
    // across the longitude seam of an orbital texture.
    let local_direction = vec3<f32>(i.uv, i.terrain_z);
    let local_dx = dpdx(local_direction);
    let local_dy = dpdy(local_direction);
    if (i.texture == -18) {
        let radius = length(i.uv);
        let radial = i.uv / max(radius, 0.001);
        let footprint = max(abs(dot(radial, local_dx.xy)), abs(dot(radial, local_dy.xy)));
        let profile = ring_profile(i.palette, radius, footprint);
        if (profile.a <= 0.001 || radius < 1.0 || radius >= 3.0) { discard; }
        let viewing = max(abs(dot(normalize(i.view), i.normal)), 0.16);
        let opacity = 1.0 - pow(1.0 - profile.a, 1.0 / viewing);
        let shadow_distance = sqrt(max(radius * radius - i.field * i.field, 0.0));
        let shadow = select(1.0, mix(0.055, 1.0, smoothstep(0.98, 1.02, shadow_distance)), i.field < 0.0);
        return vec4<f32>(profile.rgb / profile.a * i.colour.rgb * shadow, opacity);
    }
    if i.texture >= 1024 {
        let radial = normalize(local_direction);
        let uv = vec2<f32>(0.5 + atan2(radial.x, radial.z) / 6.2831853,
            0.5 - asin(clamp(radial.y, -1.0, 1.0)) / 3.14159265);
        let angular = max(length(local_dx), length(local_dy));
        let longitude = max(length(radial.xz), 0.03);
        let map_width = f32(textureDimensions(colour_maps, 0).x);
        let lod = clamp(log2(max(angular * map_width / (6.2831853 * longitude), 1.0)),
            0.0, f32(textureNumLevels(colour_maps) - 1u));
        let albedo = textureSampleLevel(colour_maps, back_sampler, uv, i.texture & 255, lod).rgb;
        var geology = vec2<f32>(0.0);
        if i.palette >= 0 && (u32(i.palette) & 7u) <= 2u {
            let density = select(0.30, 0.07, (u32(i.palette) & 7u) == 2u);
            geology = impact_geology(radial, i.terrain_sun, angular, u32(i.palette) >> 3u, density);
        }
        var shade = 1.0;
        if i.light >= 0 {
            let direction = lights[u32(i.light) * 2u].xyz;
            let normal = normalize(i.normal);
            var direct = sqrt(clamp(dot(normal, direction) + geology.y, 0.0, 1.0));
            if (i.facility.w >= 0.0 && direct > 0.0) {
                let incidence = dot(i.facility.xyz, direction);
                if (abs(incidence) > 0.001) {
                    let distance = -dot(i.facility.xyz, normal) / incidence;
                    let radius = length(normal + direction * distance);
                    if (distance > 0.0 && radius > 1.0 && radius < 3.0) {
                        let footprint = angular / max(abs(incidence), 0.10);
                        let opacity = ring_profile(i32(i.facility.w), radius, footprint).a;
                        direct *= pow(1.0 - opacity, 1.0 / max(abs(incidence), 0.10));
                    }
                }
            }
            shade = 0.24 + 0.76 * direct;
        }
        let companion = companion_diffuse(normalize(i.normal), false);
        // Seen from the ground after dark, a moon or planet shines.
        let shine = 1.0 + 1.5 * (1.0 - smoothstep(0.05, 0.35, i.daylight));
        return vec4<f32>(albedo * i.colour.rgb * max(1.0 + geology.x, 0.45)
            * (vec3<f32>(shade) + companion) * shine, 1.0);
    }
    // The mip level from the texture's footprint (worked out before any branch).
    let dims = vec2<f32>(textureDimensions(face_maps, 0));
    let spread = max(length(du * dims), length(dv * dims));
    // Fire (texture -2): turbulence rising through the shape, hottest at its middle, ragged at
    // its edges, tinted a little by the face's own colour.
    if (i.texture == -2) {
        let t = u.viewport.z;
        let rise = i.uv * 5.0 + vec2<f32>(0.0, t * 1.6);
        let swirl = turbulence(rise + vec2<f32>(turbulence(rise * 0.7 - t * 0.4) * 2.0, 0.0));
        let middle = 1.0 - clamp(length(i.uv - vec2<f32>(0.5)) * 1.7, 0.0, 1.0);
        let heat = clamp(middle * 1.15 + (swirl - 0.5) * 0.9, 0.0, 1.0);
        if (heat < 0.06) {
            discard;
        }
        let tint = i.colour.rgb / max(max(i.colour.r, max(i.colour.g, i.colour.b)), 0.001);
        return vec4<f32>(fire_colour(heat) * mix(vec3<f32>(1.0), tint, 0.25), 1.0);
    }
    if ((i.palette == -4 || i.palette == -6) && i.texture >= 0 && i.texture < 256) {
        return prop_colour(i, sun, local, du, dv);
    }
    // A bank of snow or dust, shaded just as the ground it lies on.
    if (i.palette == -3 && i.terrain_sun.z > 10.5) {
        return vec4<f32>(heaped_ground(i, max(length(du), length(dv)), sun), 1.0);
    }
    if (i.palette >= -3 && i.palette <= -2) && i.texture >= 0 && i.texture < 256 {
        var texel = textureSampleGrad(colour_maps, surface_sampler, i.uv, i.texture, du, dv);
        if (i.palette == -3) {
            // A ground texture repeats every few metres. From far off, fade it
            // to its mean, and vary it over a wider span, so no grid shows.
            let mean = textureSampleLevel(colour_maps, surface_sampler, i.uv, i.texture, 9.0);
            let far = smoothstep(0.006, 0.06, max(length(du), length(dv)));
            texel = mix(texel, mean, far * 0.92) * (0.90 + 0.20 * noise2(i.uv * 0.19));
        }
        if (i.palette != -2) {
            // The upload multiplied the colour by the alpha that marks lamps.
            texel = vec4<f32>(texel.rgb / max(texel.a, 0.25), texel.a);
        }
        if (i.palette == -3) {
            let blown = brim_cover(i);
            texel = vec4<f32>(mix(texel.rgb, blown.rgb / max(i.colour.rgb, vec3<f32>(0.2)), blown.a),
                texel.a);
        }
        if (i.palette == -2) {
            // How weathered the building is, 0 to 3, rides above its lamp seed:
            // dust and soot, heaviest low down and in streaks.
            let wear = f32((u32(max(i.field, 0.0)) >> 12u) & 3u) / 3.0;
            if (wear > 0.0) {
                let blotch = noise2(i.uv * vec2<f32>(37.0, 21.0));
                let streak = noise2(i.uv * vec2<f32>(190.0, 3.0));
                let dirt = clamp(wear * (0.35 + 0.75 * blotch + 0.45 * smoothstep(0.55, 0.9, streak)), 0.0, 0.85);
                let soiled = texel.rgb * vec3<f32>(0.60, 0.52, 0.43) + vec3<f32>(0.035, 0.026, 0.018);
                texel = vec4<f32>(mix(texel.rgb, soiled, dirt), texel.a);
            }
        }
        let up = normalize(i.normal);
        var light = city_ambient(i.light, up, sky_fill(i.daylight));
        // Ground and props are shaded by the buildings standing over them.
        if (i.palette != -2 && i.shadow_scale > 0.0) {
            light *= mix(0.45, 1.0, site_openness(i.view * i.shadow_scale, up));
        }
        if i.light >= 0 {
            let direction = lights[u32(i.light) * 2u].xyz;
            let irradiance = lights[u32(i.light) * 2u + 1u].rgb;
            light += irradiance * SUN_WARMTH * direct_sun(dot(normalize(i.normal), direction)) * sun;
        }
        return vec4<f32>(texel.rgb * i.colour.rgb * light, 1.0);
    }
    let dx = dpdx(i.view);
    let dy = dpdy(i.view);
    let coast_gradient = vec2<f32>(dpdx(i.field), dpdy(i.field));
    let retained_terrain = i.texture >= 768 && i.texture < 1024;
    let ground = select(vec3<f32>(i.uv, i.terrain_z),
        vec3<f32>(i.uv.x, i.terrain_y, i.uv.y), retained_terrain);
    let ground_dx = dpdx(ground);
    let ground_dy = dpdy(ground);
    let ground_footprint = max(length(ground_dx), length(ground_dy));
    let uv_pixel = max(length(du), length(dv));
    let face_normal = cross(dx, dy);
    let building = i.light >= 0 && lights[u32(i.light) * 2u + 1u].w > 1.5;
    let model_normal = select(i.normal, face_normal, building);
    let length_normal = max(length(model_normal), 0.00001);
    let normal = select(model_normal, -model_normal, building && dot(model_normal, i.view) > 0.0)
        / length_normal;
    let companion = companion_diffuse(normal, true);
    if (i.texture == -7) {
        let angle = abs(dot(face_normal, normalize(i.view))) / max(length(face_normal), 0.000001);
        let rim = pow(1.0 - clamp(angle, 0.0, 1.0), 3.0);
        let tint = i.colour.rgb * (0.73 + 0.52 * rim);
        return vec4<f32>(tint, i.colour.a + 0.20 * rim);
    }
    if (i.texture == -23) {
        // Light through a blade: when the star is behind it, the tips glow.
        let through = pow(max(dot(normalize(i.view), normalize(u.material_sun.xyz)), 0.0), 3.0);
        let glow = i.colour.rgb * vec3<f32>(1.45, 1.25, 0.65) * through * 0.55;
        return vec4<f32>(i.colour.rgb + glow, i.colour.a);
    }
    if (i.texture == -21) {
        return dome_glass(i, face_normal, du, dv);
    }
    if (i.texture == -8) {
        let grid = abs(fract(i.uv + 0.5) - 0.5);
        let joint = 1.0 - smoothstep(0.009, 0.034 + uv_pixel, min(grid.x, grid.y));
        let grain = (noise2(i.uv * vec2<f32>(4.0, 88.0)) - 0.5) *
            (1.0 - smoothstep(0.007, 0.055, uv_pixel));
        let metal = i.colour.rgb * (0.91 - 0.27 * joint + 0.13 * grain);
        return vec4<f32>(material_detail(i, metal, dx, dy, du, dv, sun, i.palette, 2.0, 1.0), 1.0);
    }
    if (i.texture == -9) {
        if i.terrain_z >= 0.0 { return i.colour; }
        // Paint wears in scales: broad faded patches, scuffs and chips, and a
        // fine grain. Under it the concrete keeps its own normal and texture.
        let broad = noise2(i.uv * 0.21 + vec2<f32>(3.0, 11.0));
        let grain = noise2(i.uv * 17.0);
        let wear = smoothstep(0.38, 0.73, noise2(i.uv * 0.82) + (grain - 0.5) * 0.27);
        let chip = smoothstep(0.50, 0.84,
            noise2(i.uv * 3.7) * 0.55 + noise2(i.uv * 13.0) * 0.45);
        // The paint goes chalky before it goes, and the sun bleaches it.
        let chalky = mix(i.colour.rgb, vec3<f32>(0.30, 0.29, 0.27), wear * 0.55);
        let paint = mix(chalky, chalky * vec3<f32>(1.08, 1.04, 0.94), broad * 0.35);
        let daylight = smoothstep(0.05, 0.60, i.daylight);
        let light = 0.08 + daylight * (0.34 + 0.58 * sun) + local;
        return vec4<f32>(paint * light,
            i.colour.a * mix(1.0, 0.45, chip * 0.7 + wear * 0.3));
    }
    if (i.texture == -22) { return vec4<f32>(interior_colour(i, dx, dy, du, dv), 1.0); }
    if (i.texture == -20) {
        let picture = textureSampleGrad(screen_picture, large_sampler, i.uv, du, dv).rgb;
        return vec4<f32>(picture * i.colour.rgb, 1.0);
    }
    if (i.texture == -12) {
        if (i.field <= 0.0) { return i.colour; }
        let radial = normalize(i.view - u.water_centre.xyz);
        let view = -normalize(i.view);
        let fresnel = 0.02 + 0.98 * pow(1.0 - max(dot(view, radial), 0.0), 5.0);
        let deep = vec3<f32>(0.025, 0.09, 0.16) * (0.34 + 0.66 * i.daylight);
        let sea = mix(deep, u.water_sky.rgb * 1.28, fresnel);
        let frozen = vec3<f32>(0.48, 0.61, 0.68);
        return vec4<f32>(mix(i.colour.rgb, mix(frozen, sea, u.water_level.w), clamp(i.field, 0.0, 1.0)), 1.0);
    }
    if (i.texture == -10) {
        if (i.field > 0.5) {
            let footprint = max(length(local_dx), length(local_dy));
            let bed = terrain_noise(ground, 64.0, footprint);
            let gravel = terrain_noise(ground, 2.0, footprint);
            let sediment = terrain_noise(ground, 14.0, footprint);
            let height = i.terrain_z + bed * 6.0 + sediment * 2.0;
            let seams = sin(height * 0.51 + 0.65 * sin(height * 0.19)) *
                (1.0 - smoothstep(0.6, 4.0, footprint));
            let stone = i.colour.rgb * (0.91 + 0.25 * bed + 0.20 * sediment + 0.12 * gravel + 0.11 * seams);
            let incidence = max(dot(normalize(i.normal), u.material_sun.xyz), 0.0);
            let light = 0.48 + 0.23 * i.daylight + 0.57 * incidence * sun * u.material_sun.w;
            return vec4<f32>(material_detail(i, stone * light, dx, dy, du, dv, sun, i.palette, 0.21, 1.0), 1.0);
        }
        let p = i.uv;
        let warped = p.y * 0.052 + noise2(p * 0.008) * 1.4;
        let strata = (sin(warped) * 0.10 + sin(warped * 3.1) * 0.047)
            * (1.0 - smoothstep(1.0, 16.0, uv_pixel));
        let stone = i.colour.rgb * (1.0 + strata);
        return vec4<f32>(material_detail(i, stone, dx, dy, du, dv, sun, i.palette, 0.21, 1.0), 1.0);
    }
    if (i.texture == -11) {
        let p = i.uv;
        let liquid = u.water_level.w;
        let gravity = sqrt(u.water_optics.w / 9.81);
        let speed = max(i.field, 0.0) * gravity / sqrt(u.water_composition.w);
        let travel = u.viewport.z * speed * liquid;
        let along = (p.x - travel) * 0.40;
        let detail = 1.0 - smoothstep(1.0, 6.0, uv_pixel);
        let ripple = cos(along + sin(p.y * 4.0) * 0.84)
            + cos(along * 1.87 - p.y * 12.0) * 0.42;
        let bank = smoothstep(0.73, 1.0, abs(p.y));
        let rapids = smoothstep(2.4, 7.0, speed);
        let turbulence = noise2(vec2<f32>(along * 0.68, p.y * 5.0));
        let foam = smoothstep(0.68 - 0.21 * rapids, 0.92, turbulence)
            * max(bank, rapids) * detail * liquid;
        let up = normalize(select(face_normal, i.normal, dot(i.normal, i.normal) > 0.01));
        let det = du.x * dv.y - du.y * dv.x;
        let down = (dx * dv.y - dy * du.y) * sign(det);
        let across = (dy * du.x - dx * dv.x) * sign(det);
        let downstream = down / max(length(down), 1.0e-8);
        let bankward = across / max(length(across), 1.0e-8);
        let n = normalize(up + (downstream * ripple * 0.08
            + bankward * sin(along * 1.87 - p.y * 12.0) * 0.05) * detail * liquid);
        let v = -normalize(i.view);
        let fresnel = 0.025 + 0.60 * pow(1.0 - max(dot(n, v), 0.0), 5.0);
        let water = mix(i.colour.rgb * u.water_composition.rgb * (1.0 + ripple * detail * 0.06),
            u.water_sky.rgb, fresnel);
        let ice = vec3<f32>(0.41, 0.53, 0.61) * (0.35 + 0.65 * i.daylight);
        return vec4<f32>(mix(ice, water, liquid) + vec3<f32>(0.33, 0.39, 0.37) * foam,
            mix(i.colour.a, 0.64, bank));
    }
    if (i.texture == -16) {
        let sprays = terrain_noise(ground, 0.50, ground_footprint);
        let leaves = terrain_noise(ground, 0.125, ground_footprint);
        let nearby = 1.0 - smoothstep(0.021, 0.14, ground_footprint);
        // Small openings separate leaf sprays. Filter them away before they reach a pixel.
        if (nearby > 0.0 && sprays + leaves * 0.49 < mix(-0.74, -0.33, nearby)) {
            discard;
        }
        let shade = 1.0 + 0.66 * sprays + 0.28 * leaves;
        let translucency = max(sprays * 0.065 + leaves * 0.038, 0.0);
        return vec4<f32>(i.colour.rgb * shade + vec3<f32>(0.23, 0.42, 0.13) * translucency * i.daylight, 1.0);
    }
    if (i.texture == -5 || i.texture == -15) {
        // The sea carries the depth of the water over its bed; a lake its own.
        let depth = max(i.field, select(0.0, 0.05, i.texture == -15));
        let shore = select(0.0, 1.0, i.texture == -15);
        return vec4<f32>(ocean_surface(i, ground, ground_footprint, face_normal, i.colour, depth, shore), 1.0);
    }
    if (i.texture == -6) {
        return vec4<f32>(ground_surface(ground, ground_footprint, i.colour), 1.0);
    }
    if (i.texture == -13 || i.texture == -14) {
        return vec4<f32>(coast_surface(i, ground, ground_dx, ground_dy, ground_footprint, face_normal, coast_gradient), 1.0);
    }
    if (i.texture == -4) {
        let detail = (noise2(i.uv * 55.0) - 0.5) * 0.14 +
            (noise2(i.uv * 9.0) - 0.5) * 0.32;
        return vec4<f32>(i.colour.rgb * (1.0 + detail), i.colour.a);
    }
    if (i.texture == -3) {
        return concrete_face(i, -1, uv_pixel, dx, dy, du, dv, sun);
    }
    if (i.texture <= -24) {
        // A concrete finish: -24 is the first, -30 the last.
        let style = clamp(-i.texture - 24, 0, 6);
        return concrete_face(i, style, uv_pixel, dx, dy, du, dv, sun);
    }
    if (i.texture < 0) {
        if (i.light >= 0) {
            return vec4<f32>(lit(i.colour.rgb, i.light, model_normal, i.view, sun)
                + i.colour.rgb * companion, i.colour.a);
        }
        return i.colour;
    }
    let top = f32(textureNumLevels(face_maps) - 1u);
    let detail_spread = select(spread, spread / 64.0, i.texture >= 768);
    let lod = clamp(log2(max(detail_spread, 1.0e-6)), 0.0, top);
    let level = i32(floor(lod));
    // A full-colour map (FFED3D's art): filtered along the surface,
    // shaded by the corners' colours, its transparent parts showing what lies behind.
    if (i.palette < 0 || i.texture >= 256) {
        let layer = i.texture & 255;
        let uv = select(i.uv, fract(i.uv / 64.0), i.texture >= 768);
        var c: vec4<f32>;
        if (i.palette == -5) {
            // Art kept at its own size, filtered along the surface's slope.
            c = textureSampleGrad(large_maps, large_sampler, uv, layer, du, dv);
        } else if (i.texture < 512) {
            c = textureSampleGrad(colour_maps, large_sampler, uv, layer, du, dv);
        } else {
            let a = textureSampleLevel(colour_maps, back_sampler, uv, layer, f32(level));
            let b = textureSampleLevel(colour_maps, back_sampler, uv, layer,
                f32(min(level + 1, i32(top))));
            c = mix(a, b, fract(lod));
        }
        if (c.a < 0.5) {
            discard;
        }
        var base = c.rgb / c.a;
        if (i.texture >= 512) {
            // Leaves and stone need soft diffuse light. The glossy FFED3D
            // model response makes leaf cards flash white at low sun.
            let normal = normalize(i.normal);
            var light = 0.0;
            if (i.light >= 0) {
                let direction = normalize(lights[u32(i.light) * 2u].xyz);
                let irradiance = lights[u32(i.light) * 2u + 1u].rgb;
                let strength = clamp(max(irradiance.x, max(irradiance.y, irradiance.z)), 0.0, 1.0);
                light = max(dot(normal, direction), 0.0) * strength * sun;
            }
            if (i.texture >= 768) {
                // At a distance this map is grain, not albedo. Keep the
                // body-fixed biome colour when individual texels disappear.
                let detail = mix(clamp(dot(base, vec3<f32>(0.30, 0.59, 0.11)) / 0.55, 0.65, 1.35),
                    1.0, smoothstep(0.8, 6.0, uv_pixel));
                let distance = length(i.view) * i.shadow_scale * 0.001;
                let canopy_blend = select(1.0, smoothstep(950.0, 2200.0, distance), i.shadow_scale > 0.0);
                let canopy = mix(vec3<f32>(1.0), vec3<f32>(0.48, 0.77, 0.53),
                    clamp(terrain_woodland(i, ground, ground_footprint) * 1.5, 0.0, 1.0) * canopy_blend);
                // Colour variation stays continuous across tile and cube edges,
                // and the small deposits disappear as their footprint grows.
                let region = terrain_noise(ground, 4096.0, ground_footprint);
                let deposit = terrain_noise(ground, 256.0, ground_footprint);
                let gravel = terrain_noise(ground, 8.0, ground_footprint);
                // Snow lies over the minerals, so they hardly show through it.
                let buried = select(1.0, 0.2, i.colour.b > i.colour.r * 1.05);
                let minerals = vec3<f32>(1.0) + buried * (vec3<f32>(0.31 * region + 0.17 * gravel) +
                    deposit * vec3<f32>(0.27, 0.18, 0.10));
                let liquid = select(0.0, u.water_level.w,
                    u.water_level.z > 0.0 && i.terrain_z < 0.0);
                let coast = coast_distance(i.field, coast_gradient, ground_dx, ground_dy);
                let wind = u.water_level.y;
                let grade = beach_grade(normal, i.view);
                var phase = 0.0;
                if liquid > 0.0 && abs(coast) < 90.0 {
                    phase = shore_phase(coast, wind, terrain_noise(ground, 16.0, ground_footprint));
                }
                let resolved = 1.0 - smoothstep(2.0, 14.0, ground_footprint);
                let swash = pow(0.5 + 0.5 * cos(phase - 0.6), 3.0)
                    * (0.55 + wind * 2.9) * resolved * grade * liquid;
                let edge = coast - swash;
                let feather = clamp(0.7 * ground_footprint, 0.15, 6.0);
                // Flat saturated shore fields may have zero derivatives.
                let field_feather = clamp(length(coast_gradient) * 0.7, 0.03, 1.5);
                let cover = select(smoothstep(-field_feather, field_feather, i.field),
                    smoothstep(-feather, feather, edge), liquid > 0.0 && abs(i.field) < 1.0);
                var land = vec3<f32>(0.0);
                if cover > 0.0 {
                    let geology = surface_geology(i, ground, ground_footprint);
                    let direct = max(light + geology.y * sun * smoothstep(0.0, 0.11, light), 0.0);
                    // Snow throws back nearly all that falls on it, and its
                    // grain barely shows.
                    let snowy = i.colour.b > i.colour.r * 1.05;
                    let grain = select(detail, mix(1.0, detail, 0.3) * 1.45, snowy);
                    var terrain = ground_patches(i.colour.rgb, ground, ground_footprint);
                    let grass = i.colour.g > max(i.colour.r, i.colour.b) * 1.12;
                    let maps = select(u.terrain_detail.xy, u.terrain_detail.zw, grass);
                    if !snowy && all(maps > vec2<u32>(0u)) && ground_footprint < 1.0 {
                        let radial = abs(i.facility.xyz + ground);
                        var axes = vec2<u32>(0u, 2u);
                        if radial.x > max(radial.y, radial.z) {
                            axes = vec2<u32>(1u, 2u);
                        } else if radial.z > radial.y {
                            axes = vec2<u32>(0u, 1u);
                        }
                        var surface = i;
                        surface.uv = vec2<f32>(ground[axes.x], ground[axes.y]);
                        let pair = i32(maps.x + ((maps.y - 1u) << 8u));
                        terrain = material_detail(surface, terrain, dx, dy,
                            vec2<f32>(ground_dx[axes.x], ground_dx[axes.y]),
                            vec2<f32>(ground_dy[axes.x], ground_dy[axes.y]),
                            sun, pair, select(0.125, 0.5, grass), 0.55);
                    }
                    land = terrain *
                        canopy * grain * minerals * max(1.0 + geology.x, 0.45) *
                        (sky_fill(i.daylight) + SUN_WARMTH * direct_sun(direct) + companion * 0.82 + local);
                }
                // Sand settles on low grades and the swash darkens the sand it reaches.
                if cover > 0.0 && liquid > 0.0 && coast < 90.0 {
                    let ragged = terrain_noise(ground, 32.0, ground_footprint);
                    let width = (22.0 + 18.0 * ragged) + min(ground_footprint, 20.0);
                    let beach = 1.0 - smoothstep(0.55 * width, width, coast);
                    let grain = 0.94 + 0.12 * terrain_noise(ground, 4.0, ground_footprint);
                    let sand = vec3<f32>(0.66, 0.57, 0.40) * grain *
                        (vec3<f32>(0.17 + 0.28 * i.daylight + 0.82 * max(light, 0.0)) +
                            companion * 0.82 + local);
                    land = mix(land, sand, beach * 0.88 * grade * liquid);
                    let wet = 1.0 - smoothstep(1.5, 6.0 + wind * 4.0, edge);
                    land *= 1.0 - 0.30 * wet * beach * grade * liquid;
                }
                if cover >= 1.0 { return vec4<f32>(land, 1.0); }
                let depth = max(-i.field * 0.5, 0.10);
                let tint = mix(vec3<f32>(0.07, 0.25, 0.28), vec3<f32>(0.025, 0.09, 0.16),
                    smoothstep(0.0, 8.0, depth));
                var water = tint * (0.28 + light);
                if u.water_level.z > 0.0 && i.terrain_z < 0.0 {
                    let frozen = vec3<f32>(0.48, 0.61, 0.68);
                    let liquid = u.water_level.w;
                    water = ocean_surface(i, ground, ground_footprint, face_normal,
                        vec4<f32>(mix(frozen, tint, liquid), liquid), depth,
                        1.0 - smoothstep(0.0, 3.0, depth));
                }
                if liquid > 0.0 && coast > -70.0 {
                    let offshore = max(-coast, 0.0);
                    let crest = 0.5 + 0.5 * cos(phase);
                    let shoal = 1.0 - smoothstep(4.0, 34.0 + wind * 30.0, offshore);
                    let lace = clamp(0.76 + 0.52 * terrain_noise(ground, 2.0, ground_footprint),
                        0.0, 1.0);
                    let breaking = smoothstep(0.72, 0.98, crest) * shoal * resolved;
                    let lip = 1.0 - smoothstep(0.8, 3.0 + min(ground_footprint, 24.0), abs(edge));
                    let foam = max(breaking, lip * (0.55 + 0.45 * crest)) * lace * liquid;
                    let lather = vec3<f32>(0.80, 0.87, 0.84) *
                        (0.22 + 0.30 * i.daylight + 0.65 * max(light, 0.0));
                    water = mix(water, lather, foam * (0.50 + wind * 0.30));
                    // The shallows over sand are pale.
                    let shallows = 1.0 - smoothstep(0.0, 38.0, offshore);
                    water = mix(water, vec3<f32>(0.12, 0.38, 0.37) * (0.28 + light),
                        shallows * 0.45 * liquid);
                }
                return vec4<f32>(mix(water, land, cover), 1.0);
            }
            if i.colour.a < 1.0 {
                // Screen-door coverage lets the terrain show through without
                // sorting overlapping leaf cards or writing depth for holes.
                let pixel = floor(i.position.xy);
                let threshold = fract(52.9829189 * fract(dot(pixel, vec2<f32>(0.06711056, 0.00583715))));
                if threshold >= i.colour.a { discard; }
            }
            return vec4<f32>(base * (vec3<f32>(0.10 + 0.36 * i.daylight + 0.25 * light)
                + companion * 0.25 + local), 1.0);
        }
        if (i.texture >= 256) {
            let grass = smoothstep(0.009, 0.071, base.g - max(base.r, base.b));
            let value = dot(base, vec3<f32>(0.30, 0.59, 0.11));
            let stone = vec3<f32>(0.43, 0.40, 0.35) * (0.76 + value * 0.66);
            let meadow = mix(base, vec3<f32>(0.23, 0.34, 0.17), 0.60);
            let foliage = i.palette & 4095;
            let path = i.palette >> 12;
            let pair = select(path, foliage, grass >= 0.5);
            let packed = 1 + (pair & 63) + ((pair >> 6) << 8);
            base = material_detail(i, mix(stone, meadow, grass), dx, dy, du, dv, sun, packed, 54.0, 1.0);
        }
        if (i.light >= 0) {
            let reflected = lit(base, i.light, model_normal, i.view, sun) + base * companion;
            return vec4<f32>(facility_colour(i, base, reflected, sun, du, dv, local), 1.0);
        }
        let reflected = min(base * i.colour.rgb, vec3<f32>(1.0)) * mix(0.43, 1.0, sun) * i.daylight;
        return vec4<f32>(facility_colour(i, base, reflected, sun, du, dv, local), 1.0);
    }
    let palette = u32(i.palette);
    let near = bilinear(i.uv, i.texture, level, palette);
    let far = bilinear(i.uv, i.texture, min(level + 1, i32(top)), palette);
    let texel = mix(near, far, fract(lod));
    // A hole in a masked texture shows what lies behind. The corners' colours shade the
    // texture (white leaves it as it is).
    if (texel.a < 0.5) {
        discard;
    }
    let base = texel.rgb / texel.a;
    if (building) {
        let reflected = lit(base, i.light, model_normal, i.view, sun) + base * companion;
        return vec4<f32>(facility_colour(i, base, reflected, sun, du, dv, local), 1.0);
    }
    let reflected = min(base * i.colour.rgb, vec3<f32>(1.0)) * mix(0.43, 1.0, sun) * i.daylight;
    return vec4<f32>(facility_colour(i, base, reflected, sun, du, dv, local), 1.0);
}

// Haze lying near the ground, thinning with height: how much of a point `position`
// from the eye (units of the outer radius) it hides.
// Loose cover heaped on a town's ground, coloured and lit as the terrain's own
// level ground is. Its coordinates are the terrain's: metres in the planet's frame.
fn heaped_ground(i: Out, footprint: f32, sun: f32) -> vec3<f32> {
    let ground = vec3<f32>(i.uv.x, i.terrain_y, i.uv.y);
    let normal = normalize(i.normal);
    var light = 0.0;
    if (i.light >= 0) {
        let direction = normalize(lights[u32(i.light) * 2u].xyz);
        let irradiance = lights[u32(i.light) * 2u + 1u].rgb;
        let strength = clamp(max(irradiance.x, max(irradiance.y, irradiance.z)), 0.0, 1.0);
        light = max(dot(normal, direction), 0.0) * strength * sun;
    }
    let region = terrain_noise(ground, 4096.0, footprint);
    let deposit = terrain_noise(ground, 256.0, footprint);
    let gravel = terrain_noise(ground, 8.0, footprint);
    let snowy = i.colour.b > i.colour.r * 1.05;
    let buried = select(1.0, 0.2, snowy);
    let minerals = vec3<f32>(1.0) + buried * (vec3<f32>(0.31 * region + 0.17 * gravel) +
        deposit * vec3<f32>(0.27, 0.18, 0.10));
    let grain = select(1.0, 1.45, snowy);
    return ground_patches(i.colour.rgb, ground, footprint) * grain * minerals *
        (sky_fill(i.daylight) + SUN_WARMTH * direct_sun(light)
            + companion_diffuse(normal, true) * 0.82);
}

// The snow, dust or soil blown over the edges of a piece of paving: its colour,
// and how much of it covers this point. `canopy` and `terrain_y` are where the
// point lies about the paving's middle, `field` and `terrain_z` its half sizes
// (a negative second half for a disc), `field` also carrying the kind of cover.
fn brim_cover(i: Out) -> vec4<f32> {
    let kind = i32(i.terrain_sun.z + 0.5);
    if (kind <= 0) { return vec4<f32>(0.0); }
    return brim(kind, i.terrain_sun.xy, vec2<f32>(i.canopy, i.terrain_y),
        vec2<f32>(i.field, i.terrain_z));
}

// The cover banked along the edge of a slab `half` its size, at `local` from its
// middle. A negative second half size is a disc. `at` places the patches.
fn brim(kind: i32, half: vec2<f32>, local: vec2<f32>, at: vec2<f32>) -> vec4<f32> {
    var inside = half.x - length(local);
    if (half.y > 0.0) {
        let edge = half - abs(local);
        inside = min(edge.x, edge.y);
    }
    let tongue = patches(at, 0.33, 0.0) * 0.7 + patches(at, 1.3, 0.0) * 0.3;
    // Mostly a narrow edge, with long tongues blown well onto the slab.
    let reach = 0.5 + 10.0 * tongue * tongue * tongue;
    let bank = (1.0 - smoothstep(0.0, reach, inside)) *
        (0.65 + 0.35 * smoothstep(0.25, 0.75, patches(at, 2.1, 0.0)));
    var dusting = 0.45 * smoothstep(0.56, 0.86, patches(at, 0.21, 19.0) * 0.8 + patches(at, 2.3, 0.0) * 0.2);
    // Snow also lies in broad patches over a wide slab.
    if (kind == 1) {
        dusting = 0.85 * smoothstep(0.48, 0.78,
            patches(at, 0.055, 3.0) * 0.6 + patches(at, 0.19, 11.0) * 0.28 + patches(at, 1.9, 0.0) * 0.12);
    }
    var colour = vec3<f32>(0.86, 0.89, 0.94);
    var strength = 1.0;
    if (kind == 2) { colour = vec3<f32>(0.38, 0.22, 0.15); strength = 0.95; }
    if (kind == 3) { colour = vec3<f32>(0.24, 0.21, 0.12); strength = 0.7; }
    if (kind == 4) { colour = vec3<f32>(0.40, 0.39, 0.38); strength = 0.7; }
    if (kind == 5) { colour = vec3<f32>(0.58, 0.45, 0.27); strength = 0.9; }
    if (kind == 6) { colour = vec3<f32>(0.55, 0.47, 0.24); strength = 0.8; }
    if (kind == 7) { colour = vec3<f32>(0.16, 0.14, 0.11); strength = 0.75; }
    colour *= 0.92 + 0.16 * patches(at, 3.1, 0.0);
    return vec4<f32>(colour, strength * max(bank, dusting));
}

// noise2 that repeats every 400 m, the width of a square of town ground, so
// the patches carry on unbroken from one square to the next.
fn patches(at: vec2<f32>, frequency: f32, shift: f32) -> f32 {
    let p = at * frequency;
    let period = vec2<f32>(round(400.0 * frequency));
    let cell = floor(p);
    let f = p - cell;
    let w = f * f * (3.0 - 2.0 * f);
    let a = hash2((cell - period * floor(cell / period)) + shift);
    let next = cell + 1.0;
    let b = hash2(vec2<f32>(next.x, cell.y)
        - period * floor(vec2<f32>(next.x, cell.y) / period) + shift);
    let c = hash2(vec2<f32>(cell.x, next.y)
        - period * floor(vec2<f32>(cell.x, next.y) / period) + shift);
    let d = hash2(next - period * floor(next / period) + shift);
    return mix(mix(a, b, w.x), mix(c, d, w.x), w.y);
}

fn ground_haze(base: u32, position: vec3<f32>) -> f32 {
    let air = lights[base + 5u];
    if (air.x <= 0.0) { return 0.0; }
    let centre = lights[base].xyz;
    let radius = lights[base + 1u].w;
    let low = max(length(centre) - radius, 0.0) / air.y;
    let high = max(length(position - centre) - radius, 0.0) / air.y;
    // The mean density along a path whose height changes evenly.
    var density = exp(-low);
    if (abs(high - low) > 0.02) { density = (exp(-low) - exp(-high)) / (high - low); }
    return 1.0 - exp(-air.x * density * length(position));
}

// The haze takes the colour of the sky on the horizon in the same direction, so the
// far land and city fade into it, plus the light of the lamps under it.
fn haze_colour(base: u32, ray: vec3<f32>) -> vec3<f32> {
    let centre = lights[base].xyz;
    let colour = lights[base + 1u];
    let sun = lights[base + 2u].xyz;
    let spectrum = lights[base + 3u];
    let absorption = lights[base + 4u].xyz;
    let air = lights[base + 5u];
    let up = -normalize(centre);
    let level = normalize(ray - up * dot(ray, up) + up * 0.02);
    let along = dot(level, centre);
    let side = cross(level, centre);
    let exit = along + sqrt(max(1.0 - dot(side, side), 0.0));
    let sky = atmosphere_light(centre, colour.w, colour.xyz, sun, air.w, absorption,
        spectrum.xyz, spectrum.w > 0.0, level, 0.0, max(exit, 0.0), 8u);
    var result = mix(u.sky_base.rgb, sky.rgb, sky.a);
    let grey = dot(result, vec3<f32>(0.2126, 0.7152, 0.0722));
    result = mix(result, vec3<f32>(grey * 0.78), air.z);
    return result + lights[base + 6u].rgb;
}

// What a settlement gives off after dark: `fill` lights the face itself, `glow` shines
// on through the haze.
struct Lamps { fill: vec3<f32>, glow: vec3<f32> };

// Lamp colours from warm sodium to cool white.
fn lamp_tint(t: f32) -> vec3<f32> {
    return mix(vec3<f32>(1.45, 0.86, 0.40), vec3<f32>(0.80, 0.98, 1.30), t * t * t);
}

// Lit rooms in a grid of `pane` coordinates (one room each), `pixel` rooms to a pixel.
// `within` is the place in the window, 0 to 1 across and up.
// Fade to the facade's filtered glass coverage before individual rooms alias.
fn lit_rooms(pane: vec2<f32>, within: vec2<f32>, glass: f32, pixel: f32, salt: u32,
    night: f32) -> vec3<f32> {
    let busy = (0.06 + 0.36 * hash_cell(vec3<f32>(0.0), salt + 1u)) * night;
    let room = vec3<f32>(floor(pane), 0.0);
    let storey = hash_cell(vec3<f32>(0.0, room.y, 0.0), salt + 2u);
    let on = step(hash_cell(room, salt + 3u), busy * (0.5 + 1.0 * storey));
    let level = hash_cell(room, salt + 5u);
    let inside = room_light(within, hash_cell(room, salt + 6u), hash_cell(room, salt + 9u));
    // Close up, each window shows its room; farther off, only its light.
    let shape = mix(inside, 0.72, smoothstep(0.07, 0.22, pixel));
    let sharp = lamp_tint(hash_cell(room, salt + 4u))
        * (on * glass * (0.22 + 1.05 * level * level) * shape * 1.2);
    let mean = lamp_tint(0.4) * busy * 0.50 * glass;
    return mix(sharp, mean, smoothstep(0.18, 0.75, pixel));
}

// What a lit window shows: light falling from the ceiling, a blind drawn part
// way, sometimes curtains, and the bar down the middle of the frame.
fn room_light(within: vec2<f32>, blind: f32, curtain: f32) -> f32 {
    var light = 0.45 + 0.75 * smoothstep(0.0, 1.0, within.y);
    if (within.y > 1.0 - max(blind - 0.35, 0.0) * 1.2) { light *= 0.38; }
    if (curtain > 0.7 && abs(within.x - 0.5) > 0.30) { light *= 0.45; }
    if (abs(within.x - 0.5) < 0.035) { light *= 0.25; }
    return light;
}

// A worn track, as a multiplier on the ground beneath: ragged at its edges and
// patchy along its length. Narrower than a pixel it fades, but stays as a faint
// line from the air.
@fragment
fn fs_track(i: Out) -> @location(0) vec4<f32> {
    let ragged = noise2(vec2<f32>(i.uv.y * 0.9, i.uv.x * 2.3)) - 0.5;
    let width = fwidth(i.uv.x);
    var cover = (1.0 - smoothstep(0.40, 1.0, abs(i.uv.x) + 0.45 * ragged))
        * (0.60 + 0.40 * noise2(vec2<f32>(i.uv.y * 0.17, 3.0)))
        * clamp(2.4 / max(width, 0.001), 0.0, 1.0) * (1.0 - smoothstep(5.0, 14.0, width));
    if (i.fog >= 0) {
        let base = u32(i.fog);
        cover *= 1.0 - ground_haze(base, i.view * lights[base].w);
    }
    return vec4<f32>(mix(vec3<f32>(1.0), i.colour.rgb, cover), 1.0);
}

// The light a lamp throws on the ground, added over it. `uv` runs -1 to 1 across
// the pool and the colour is the lamp's own.
@fragment
fn fs_pool(i: Out) -> @location(0) vec4<f32> {
    let night = 1.0 - smoothstep(0.2, 0.72, i.daylight);
    let r2 = dot(i.uv, i.uv);
    if (night <= 0.0 || r2 >= 1.0) { discard; }
    // A lamp a third of the radius up: inverse square with the slant of its
    // light, brought to nothing at the rim.
    // Where the lamps themselves light the ground the flat pool steps back.
    let fall = pow(1.0 + r2 * 4.5, -1.5) * (1.0 - r2)
        * (1.0 - streetlight_reach(i.view * i.shadow_scale));
    var hidden = 0.0;
    if (i.fog >= 0) {
        let base = u32(i.fog);
        hidden = ground_haze(base, i.view * lights[base].w);
    }
    return vec4<f32>(i.colour.rgb * (fall * night * (1.0 - hidden * 0.72)), 0.0);
}

// `span` is how many metres of a prop one pixel covers.
fn lamp_light(i: Out, albedo: vec3<f32>, pixel: f32, du: vec2<f32>, dv: vec2<f32>,
    span: f32) -> Lamps {
    var out = Lamps(vec3<f32>(0.0), vec3<f32>(0.0));
    let night = 1.0 - smoothstep(0.2, 0.72, i.daylight);
    if (night <= 0.0) { return out; }
    // A lit sign: its own picture shines after dark.
    if (i.palette == -23) {
        let sign = textureSampleGrad(colour_maps, surface_sampler, i.uv, i.texture, du, dv);
        out.glow = sign.rgb / max(sign.a, 0.25) * (0.85 * night);
        return out;
    }
    let city = i.palette == -2 && i.texture >= 0 && i.texture < 256;
    var street = vec3<f32>(0.0);
    let terrain = i.texture >= 768 && i.texture < 1024;
    if (i.shadow_scale > 0.0 && (city || terrain || i.palette == -3 || i.palette == -4 || i.palette == -6)) {
        let facing = normalize(i.normal);
        let toward = select(facing, -facing, !terrain && dot(facing, i.view) > 0.0);
        street = streetlights(i.view * i.shadow_scale, toward) * night;
    }
    if (terrain || (i.palette == -3 && i.terrain_sun.z > 10.5)) {
        out.fill = i.colour.rgb * street * 0.55;
        return out;
    }
    let paved = i.palette == -3 && i.texture >= 0 && i.texture < 256;
    let prop = (i.palette == -4 || i.palette == -6) && i.texture >= 0 && i.texture < 256;
    if (i.texture != -19 && !city && !paved && !prop) { return out; }
    // Skylight from the stars and moons, so shapes still read.
    let moon = vec3<f32>(0.030, 0.044, 0.080) * night;
    if (prop) {
        let texel = prop_texel(i, du, dv);
        let colour = texel.rgb / max(texel.a, 0.25);
        // Glass that rooms stand behind is marked apart from lamps.
        let pane = smoothstep(0.735, 0.765, texel.a) * (1.0 - smoothstep(0.80, 0.83, texel.a));
        let lit = (1.0 - smoothstep(0.65, 0.86, texel.a)) * (1.0 - pane);
        out.fill = colour * (moon * 1.6 + vec3<f32>(0.07, 0.05, 0.03) * night + street);
        out.glow = colour * (lit * 1.9 * night);
        if (pane > 0.0) {
            // A room is a stretch of wall and a storey of the house.
            let at = vec3<f32>(i.field, i.terrain_y, i.terrain_z) / vec3<f32>(2.1, 3.0, 2.1);
            let room = floor(at);
            let on = step(hash_cell(room, 31u), 0.42);
            let level = hash_cell(room, 37u);
            let warm = lamp_tint(hash_cell(room, 41u)) * (on * (0.25 + 0.9 * level * level));
            let shape = 0.5 + 0.7 * fract(at.y);
            let far = smoothstep(0.45, 1.3, span);
            out.glow += mix(warm * shape, lamp_tint(0.4) * 0.22, far) * (pane * night);
        }
        return out;
    }
    if (paved) {
        let sampled = textureSampleGrad(colour_maps, surface_sampler, i.uv, i.texture, du, dv);
        let texel = vec4<f32>(sampled.rgb / max(sampled.a, 0.25), clamp(sampled.a * 2.0 - 1.0, 0.0, 1.0));
        // A little of the town's light off everything; the pools themselves are
        // drawn under the lamps that stand there (fs_pool). The lamps painted
        // into pads light up too.
        let blown = brim_cover(i);
        out.fill = mix(texel.rgb, blown.rgb, blown.a)
            * (moon * 1.6 + vec3<f32>(0.07, 0.05, 0.028) * night * texel.a + street * 1.7);
        // Painted lamps: amber, or the cool guide lights of high technology.
        let painted = smoothstep(0.82, 0.92, texel.r) * smoothstep(0.62, 0.7, texel.g)
            * (1.0 - smoothstep(0.35, 0.45, texel.b));
        let guide = smoothstep(0.82, 0.92, texel.b) * smoothstep(0.62, 0.7, texel.g)
            * (1.0 - smoothstep(0.35, 0.45, texel.r));
        out.glow = texel.rgb * (painted + guide * 1.4) * night;
        return out;
    }
    if (city) {
        let texel = textureSampleGrad(colour_maps, surface_sampler, i.uv, i.texture, du, dv);
        // Keep partial coverage as the blue glass blends into the frame in the mips.
        let glass = smoothstep(0.08, 0.26, texel.b - texel.r);
        out.fill = texel.rgb * i.colour.rgb * (moon * 1.6 + street);
        // The atlas is four sides of a building: about 12 rooms across each
        // side and 84 floors up it.
        let rooms = vec2<f32>(48.0, 85.0);
        let footprint = max(length(du * rooms), length(dv * rooms));
        let cell = fract(i.uv * rooms);
        out.glow = lit_rooms(i.uv * rooms, vec2<f32>(cell.x, 1.0 - cell.y), glass, footprint,
            u32(max(i.field, 0.0)), night);
        // Industrial plate has glowing seams where it has no glass.
        let ember = smoothstep(0.20, 0.32, texel.r - texel.b) * smoothstep(0.34, 0.48, texel.r);
        out.glow += texel.rgb * (ember * night * 0.9);
        return out;
    }
    let salt = u32(max(i.field, 0.0));
    out.fill = albedo * moon;
    if (i.palette == 0) {
        let pane = i.uv / vec2<f32>(3.4, 3.6);
        let f = fract(pane);
        let footprint = pixel / 3.5;
        let edge = max(0.001, footprint * 0.5);
        let inset = min(f - vec2<f32>(0.14, 0.20), vec2<f32>(0.86, 0.82) - f);
        let window = smoothstep(-edge, edge, inset.x) * smoothstep(-edge, edge, inset.y);
        let glass = mix(window, 0.72 * 0.62, smoothstep(0.18, 0.75, footprint));
        let within = clamp((f - vec2<f32>(0.14, 0.20)) / vec2<f32>(0.72, 0.62),
            vec2<f32>(0.0), vec2<f32>(1.0));
        out.glow = lit_rooms(pane, within, glass, footprint, salt, night);
        // Street light on the lower storeys.
        out.fill += albedo * vec3<f32>(0.55, 0.33, 0.15) * night * exp(-max(i.uv.y, 0.0) / 16.0);
    } else if (i.palette == 1) {
        // No lamps stand on these flat faces, so no pools: only the town's glow.
        out.fill += albedo * vec3<f32>(0.20, 0.13, 0.07) * night;
    } else if (i.palette == 2) {
        out.fill += albedo * vec3<f32>(0.16, 0.10, 0.055) * night;
    } else if (i.palette == 4) {
        let run = vec3<f32>(floor(i.uv.x / 6.0), floor(i.uv.y / 3.0), 0.0);
        let on = step(hash_cell(run, salt + 7u), 0.68);
        out.glow = lamp_tint(hash_cell(vec3<f32>(0.0), salt + 8u))
            * mix(on, 0.68, smoothstep(2.0, 7.0, pixel)) * 0.85 * night;
    }
    return out;
}

fn hash12(p: vec2<f32>) -> f32 {
    return fract(sin(dot(p, vec2<f32>(127.1, 311.7))) * 43758.5453);
}

// Value noise repeating every `period` cells, so a pattern laid on the
// ground's 64-metre texture tile has no seam.
fn wrap_cell(c: vec2<f32>, period: f32) -> vec2<f32> {
    return c - period * floor(c / period);
}

fn tiled_noise(p: vec2<f32>, period: f32) -> f32 {
    let cell = floor(p);
    let f = fract(p);
    let w = f * f * (3.0 - 2.0 * f);
    let a = hash12(wrap_cell(cell, period));
    let b = hash12(wrap_cell(cell + vec2<f32>(1.0, 0.0), period));
    let c = hash12(wrap_cell(cell + vec2<f32>(0.0, 1.0), period));
    let d = hash12(wrap_cell(cell + vec2<f32>(1.0, 1.0), period));
    return mix(mix(a, b, w.x), mix(c, d, w.x), w.y);
}

// Raindrops striking a surface: a ring spreading from each hit and a short
// central flash, on the ground's repeating 64-metre tile. Two sizes of drop.
fn splashes(p: vec2<f32>, time: f32) -> f32 {
    var sum = 0.0;
    for (var layer = 0; layer < 2; layer = layer + 1) {
        let scale = select(0.8, 1.6, layer == 0);
        let period = 64.0 / scale;
        let cell = wrap_cell(floor(p / scale), period);
        let local = fract(p / scale);
        let seed = hash12(cell + vec2<f32>(f32(layer) * 31.0));
        let phase = fract(time * select(1.1, 1.9, layer == 0) + seed);
        let at = vec2<f32>(
            hash12(cell + vec2<f32>(13.0, 7.0)),
            hash12(cell + vec2<f32>(3.0, 19.0)));
        let d = length(local - at);
        // The ring grows and fades over the drop's life.
        let ring = smoothstep(0.10, 0.0, abs(d - phase * 0.65)) * (1.0 - phase) * (1.0 - phase);
        let flash = smoothstep(0.12, 0.0, d) * max(0.0, 1.0 - phase * 6.0);
        sum = sum + ring * 0.8 + flash * 0.6;
    }
    return clamp(sum, 0.0, 1.0);
}

// Snow settles on what faces the sky, and rain wets and pools on the ground:
// presentation only, from the weather the caller has accumulated.
fn weather_look(i: Out, colour: vec3<f32>) -> vec3<f32> {
    let snow = u.weather.x;
    let wet = u.weather.y;
    let rain = u.weather.z;
    if ((snow <= 0.0 && wet <= 0.0 && rain <= 0.0) || i.light < 0) {
        return colour;
    }
    let normal = normalize(i.normal);
    let up = normalize(u.surface_up.xyz);
    let facing = max(dot(normal, up), 0.0);
    // The ground's texture coordinates are metres from the planet's centre;
    // the 64-metre tile keeps the noise's own arithmetic small and exact.
    let tile = fract(i.uv / 64.0) * 64.0;
    var out = colour;
    if (snow > 0.0) {
        // A broken edge: thinner drift where the face turns away from the sky.
        let grain = 0.65 + 0.35 * tiled_noise(tile * 0.5, 32.0);
        let settled = snow * smoothstep(0.25, 0.85, facing) * grain;
        // Snow is white in the day and only as lit as its surroundings at night.
        let lit = 0.2 + 0.8 * clamp(i.daylight, 0.0, 1.0);
        out = mix(out, vec3<f32>(0.93, 0.96, 1.0) * lit, settled);
    }
    if (wet > 0.0) {
        let soaked = wet * (0.35 + 0.65 * facing);
        out = out * (1.0 - 0.30 * soaked);
        // Puddles gather on level ground: slow noise holds them, and their
        // surface mirrors the sky.
        let ground = i.texture == -6 || i.texture == -14 || (i.texture >= 768 && i.texture < 1024);
        if (ground && facing > 0.45) {
            let pool = smoothstep(0.48, 0.62, tiled_noise(tile * 0.25 + vec2<f32>(17.0, 41.0), 16.0));
            let mirror = pool * wet * wet * smoothstep(0.45, 0.9, facing);
            out = mix(out, u.water_sky.rgb * 0.9, mirror * 0.55);
            out = out + u.water_sky.rgb * pow(facing, 12.0) * mirror * 0.25;
        }
    }
    // Drops striking the floor and other surfaces: rings and a short flash.
    if (rain > 0.0 && facing > 0.3) {
        let hit = splashes(tile, u.water_level.w) * rain * smoothstep(0.3, 0.8, facing);
        out = out + (u.water_sky.rgb * 0.7 + vec3<f32>(0.18)) * hit * 0.6;
    }
    return out;
}

@fragment
fn fs_scene(i: Out) -> @location(0) vec4<f32> {
    // Derivatives first, while every fragment still runs the same path.
    let du = dpdx(i.uv);
    let dv = dpdy(i.uv);
    let dx = dpdx(i.view);
    let dy = dpdy(i.view);
    if (i.texture == -32) {
        let clock = u.water_centre.w + 0.5 * f32(i.palette);
        let flash = 1.0 - smoothstep(0.23, 0.34, fract(clock));
        let colour = select(vec3<f32>(0.10, 0.45, 1.0), vec3<f32>(0.10, 1.0, 0.35),
            (u32(floor(clock)) + u32(i.palette)) % 2u != 0u);
        return vec4<f32>(i.colour.rgb * 0.13 + colour * flash * 1.6, i.colour.a);
    }
    if (i.texture == -31) {
        let distance = surface_sample(max(i.palette, 0), i.uv, du, dv).a;
        let width = max(0.5 * fwidth(distance), 0.002);
        let coverage = smoothstep(0.5 - width, 0.5 + width, distance);
        if (i.palette < 0 || coverage <= 0.01) { discard; }
        return vec4<f32>(i.colour.rgb * port_light(i, cross(dx, dy)), i.colour.a * coverage);
    }
    // Port pavement uses its authored material and the same sun and fixtures as the port.
    if (i.field > 0.0) {
        if (i.texture == -3 || (i.texture <= -24 && i.texture >= -30)) {
            let energy = port_light(i, cross(dx, dy));
            var base = vec3<f32>(0.30);
            let packed = u32(max(0.0, -i.terrain_z));
            if (packed >= 1024u) {
                let layer = i32((packed >> 10u) - 1u);
                let variant = (packed >> 8u) & 3u;
                let origin = vec2<f32>(f32(variant & 1u), f32(variant >> 1u)) * 0.5;
                let uv = fract(i.uv / 30.0);
                let dirt = surface_sample(layer, origin + clamp(uv, vec2<f32>(0.004),
                    vec2<f32>(0.996)) * 0.5, du / 60.0, dv / 60.0);
                let strength = f32(packed & 255u) / 255.0;
                base = mix(base, max(dirt.rgb * 0.72, vec3<f32>(0.05)), dirt.a * strength);
            }
            if (i.palette > 0) {
                let concrete = material_detail(i, base * energy, dx, dy,
                    du, dv, sunlight(i, cross(dx, dy)) * smoothstep(0.02, 0.45, i.daylight),
                    i.palette, 1.0 / 30.0, 1.0);
                return vec4<f32>(concrete, i.colour.a);
            }
            return vec4<f32>(i.colour.rgb * energy, i.colour.a);
        }
        if (i.texture == -9) {
            return vec4<f32>(i.colour.rgb * port_light(i, cross(dx, dy)), i.colour.a);
        }
    }
    let pixel = max(length(du), length(dv));
    let span = length(fwidth(vec3<f32>(i.field, i.terrain_y, i.terrain_z)));
    var result = scene_colour(i, du, dv);
    if (i.texture == -18) { return result; }
    result = vec4<f32>(weather_look(i, result.rgb), result.a);
    let lamps = lamp_light(i, i.colour.rgb, pixel, du, dv, span);
    result = vec4<f32>(result.rgb + lamps.fill, result.a);
    var hidden = 0.0;
    if (i.fog >= 0) {
        let base = u32(i.fog);
        let position = i.view * lights[base].w;
        hidden = ground_haze(base, position);
        if (hidden > 0.001) {
            result = vec4<f32>(mix(result.rgb, haze_colour(base, normalize(position)), hidden), result.a);
        }
    }
    // Lamps carry farther through haze than the surfaces round them.
    return vec4<f32>(result.rgb + lamps.glow * (1.0 - hidden * 0.72), result.a);
}

fn port_light(i: Out, face: vec3<f32>) -> vec3<f32> {
    let normal = normalize(select(-face, face, dot(face, i.view) < 0.0));
    let day = clamp(i.daylight, 0.0, 1.0);
    let direct = direct_sun(dot(normal, u.material_sun.xyz))
        * u.material_sun.w * sunlight(i, face) * smoothstep(0.02, 0.45, day);
    return sky_fill(day) + SUN_WARMTH * direct + local_irradiance(i, face).diffuse;
}

// A concrete face. `style` is its finish: 0 polished, 1 industrial, 2 slabs,
// 3 cracked, 4 dirty, 5 frosted, 6 dusty; any other value is plain pavement.
fn concrete_face(i: Out, style: i32, pixel: f32, dx: vec3<f32>, dy: vec3<f32>,
    du: vec2<f32>, dv: vec2<f32>, sun: f32) -> vec4<f32> {
    let p = i.uv;
    let detail = 1.0 - smoothstep(0.05, 0.40, pixel);
    let near = 1.0 - smoothstep(0.02, 0.16, pixel);
    // The finish's colour, wear, joints, cracks, gloss and cover.
    var tint = vec3<f32>(1.0);
    var stains = 0.12;
    var cracks = 0.18;
    var pore_amount = 0.20;
    var joints = 0.15;
    var finish = 1.0;
    var cover = 0.0;
    var cover_tint = vec3<f32>(1.0);
    if (style == 0) {
        tint = vec3<f32>(1.03, 1.04, 1.06); stains = 0.05; cracks = 0.0;
        pore_amount = 0.05; joints = 0.10; finish = 1.8;
    } else if (style == 1) {
        tint = vec3<f32>(1.05, 0.98, 0.88); stains = 0.26; cracks = 0.08;
        pore_amount = 0.32; joints = 0.18; finish = 0.7;
    } else if (style == 2) {
        stains = 0.12; cracks = 0.05; pore_amount = 0.22; joints = 0.22; finish = 0.9;
    } else if (style == 3) {
        tint = vec3<f32>(0.96, 0.93, 0.88); stains = 0.20; cracks = 0.55;
        pore_amount = 0.24; joints = 0.20; finish = 0.8;
    } else if (style == 4) {
        tint = vec3<f32>(0.86, 0.84, 0.80); stains = 0.36; cracks = 0.10;
        pore_amount = 0.30; joints = 0.16; finish = 0.7;
    } else if (style == 5) {
        tint = vec3<f32>(1.04, 1.07, 1.12); stains = 0.06; cracks = 0.06;
        pore_amount = 0.10; joints = 0.10; finish = 0.6;
        cover = 0.55; cover_tint = vec3<f32>(0.86, 0.91, 0.98);
    } else if (style == 6) {
        tint = vec3<f32>(1.08, 1.02, 0.92); stains = 0.10; cracks = 0.06;
        pore_amount = 0.10; joints = 0.12; finish = 0.6;
        cover = 0.50; cover_tint = vec3<f32>(0.78, 0.68, 0.52);
    }
    // Air pockets in the pour: a sparse dot in each cell, soft edged.
    let cell = floor(p * 7.0);
    let spot = vec2<f32>(hash2(cell), hash2(cell + vec2<f32>(19.0, 7.0)));
    let hole = 1.0 - smoothstep(0.04, 0.17, length(fract(p * 7.0) - spot));
    let pores = hole * step(0.82, hash2(cell + vec2<f32>(3.0))) * near;
    // Aggregate grit, gone before it can alias.
    let grit = ((noise2(p * 84.0) - 0.5) * 0.12
        + (noise2(p * 31.0) - 0.5) * 0.09) * near;
    let stain = smoothstep(0.44, 0.83, noise2(p * 0.11) + 0.26 * noise2(p * 0.57));
    let wear = (noise2(p * 0.18) - 0.5) * 0.17 - stains * stain;
    // Large-scale variation: pours, patches and weathering over the whole face.
    let broad_tone = (0.90 + 0.16 * noise2(p * 0.023 + vec2<f32>(7.0, 3.0)))
        * (0.94 + 0.10 * noise2(p * 0.071));
    // Poured slabs with a saw-cut joint between them.
    let seam_at = abs(fract(p / 11.0 + 0.5) - 0.5) * 11.0;
    let seam = 1.0 - smoothstep(0.006, 0.018 + pixel, min(seam_at.x, seam_at.y));
    // A hairline crack where the paving noise folds.
    let fold = abs(noise2(p * 0.42 + vec2<f32>(13.0, 0.0)) - 0.5);
    let crack = (1.0 - smoothstep(0.0, 0.012 + pixel, fold))
        * smoothstep(0.55, 0.75, noise2(p * 0.05)) * near;
    let stone = mix(i.colour.rgb, vec3<f32>(0.36, 0.35, 0.32), 0.73) * tint;
    var concrete = stone * broad_tone * (0.91 + wear + grit
        - seam * joints * detail - pores * pore_amount - crack * cracks);
    // Use and damage: oil, soot, rubber, rust and the mineral lines of old
    // water, gathered from the same metre coordinates the pour is laid in.
    let oil = smoothstep(0.64, 0.88, noise2(p * 0.33 + vec2<f32>(21.0, 5.0)))
        * smoothstep(0.45, 0.80, noise2(p * 1.7 + vec2<f32>(4.0, 9.0)));
    let soot = smoothstep(0.60, 0.90, noise2(p * 0.21 + vec2<f32>(9.0, 17.0)))
        * smoothstep(0.40, 0.70, noise2(p * 2.3 + vec2<f32>(2.0, 27.0)));
    let radius = length(p - vec2<f32>(12.0, 30.0));
    let rubber = (1.0 - smoothstep(0.4, 1.2 + pixel, abs(radius - 18.0)))
        * smoothstep(0.50, 0.75, noise2(p * 0.11 + vec2<f32>(31.0, 3.0)));
    let rust = smoothstep(0.66, 0.88, noise2(p * 0.24 + vec2<f32>(13.0, 23.0)))
        * smoothstep(0.50, 0.85, noise2(p * 1.1 + vec2<f32>(7.0, 11.0)));
    let tide = (1.0 - smoothstep(0.0, 0.02 + pixel,
        abs(fract(noise2(p * 0.07 + vec2<f32>(5.0)) * 6.0) - 0.5) * 2.0))
        * smoothstep(0.40, 0.70, noise2(p * 0.13 + vec2<f32>(17.0)));
    let marks = stains * 1.6;
    concrete = mix(concrete, vec3<f32>(0.045, 0.042, 0.038), oil * marks * 0.6);
    concrete = mix(concrete, vec3<f32>(0.06, 0.055, 0.05), soot * marks * 0.5);
    concrete = mix(concrete, vec3<f32>(0.08, 0.075, 0.07), rubber * 0.55);
    concrete = mix(concrete, vec3<f32>(0.30, 0.16, 0.07), rust * 0.35);
    concrete = mix(concrete, concrete * 0.72 + vec3<f32>(0.04), tide * 0.3);
    // Hollows hold shade: pores, cracks and joints sit in their own shadow.
    let cavity = clamp(pores * 2.0 + crack * 0.8 + seam * 0.35, 0.0, 1.0);
    concrete *= 1.0 - cavity * 0.22;
    if (i.palette > 0) {
        // Let the authored concrete supply the mottling and surface detail.
        concrete = stone * mix(1.0, broad_tone, 0.35) * 0.91;
    }
    // Frost or dust lying over the finish, in drifts that follow the wind.
    if (cover > 0.0) {
        let drift = smoothstep(0.30, 0.75,
            noise2(p * 0.31 + vec2<f32>(5.0)) * 0.6 + noise2(p * 1.9) * 0.4);
        concrete = mix(concrete, cover_tint * (0.72 + 0.30 * drift), cover * drift);
    }
    if (i.terrain_z > 0.5) {
        let code = u32(i.terrain_z + 0.5);
        let half = vec2<f32>(f32((code >> 10u) & 1023u), f32(code & 1023u));
        let blown = brim(i32(code >> 20u), half, p - half, p);
        concrete = mix(concrete, blown.rgb * 0.8, blown.a);
    }
    // After dusk only the town's lamps reach it.
    concrete *= mix(vec3<f32>(0.12, 0.13, 0.15), vec3<f32>(1.0),
        smoothstep(0.12, 0.55, i.daylight));
    return vec4<f32>(
        material_detail(i, concrete, dx, dy, du, dv, sun, i.palette, 0.5, finish),
        i.colour.a);
}

fn scene_colour(i: Out, du: vec2<f32>, dv: vec2<f32>) -> vec4<f32> {
    let dx = dpdx(i.view);
    let dy = dpdy(i.view);
    let face = cross(dx, dy);
    let visibility = sunlight(i, face);
    let illumination = local_irradiance(i, face);
    let local = illumination.diffuse;
    var surface: vec4<f32>;
    if (i.texture == -33) {
        surface = ship_material_colour(i, face, dx, dy, du, dv, visibility);
    } else {
        surface = surface_colour(i, visibility, local, du, dv);
    }
    if (i.texture == -18) { return surface; }
    if (i.texture == -22 || i.texture == -33) {
        // Lit in full where it was surfaced.
    } else if (i.texture == -17) {
        surface = i.colour;
    } else if (i.texture == -7) {
        // Light from the interior reaches the same pane as the exterior
        // view. Keep the rim and transmission while adding the lit glass.
        surface = vec4<f32>(surface.rgb * mix(0.22, 1.0, i.daylight) + local * 0.42, surface.a);
    } else if (i.texture == -21) {
        surface = vec4<f32>(surface.rgb + local * 0.16, surface.a);
    } else if (i.texture < 0 && i.texture != -2 && i.texture != -9) {
        let reflected = surface.rgb * select(mix(0.43, 1.0, visibility) * i.daylight, 1.0, i.light >= 0);
        surface = vec4<f32>(facility_colour(i, surface.rgb, reflected, visibility, du, dv, local), surface.a);
    }
    surface = vec4<f32>(surface.rgb + illumination.reflection, surface.a);
    if (i.fog < 0) { return surface; }
    let base = u32(i.fog);
    let geometry = lights[base];
    let colour = lights[base + 1u];
    let sun = lights[base + 2u];
    let position = i.view * geometry.w;
    let distance = length(position);
    if (distance < 0.000001) { return surface; }
    let ray = position / distance;
    let along = dot(ray, geometry.xyz);
    let side = cross(ray, geometry.xyz);
    let exit = along + sqrt(max(1.0 - dot(side, side), 0.0));
    let spectrum = lights[base + 3u];
    let absorption = lights[base + 4u].xyz;
    var haze = atmosphere_light(geometry.xyz, colour.w, colour.xyz, sun.xyz, sun.w, absorption,
        spectrum.xyz, spectrum.w > 0.0, ray, 0.0, min(distance, exit), 6u);
    var amount = haze.a;
    let ocean = i.texture == -5 || (i.texture == -14 && i.field < 0.0);
    let backing = i.texture == -12;
    let terrain = i.texture == -6 || i.texture == -14 || (i.texture >= 768 && i.texture < 1024);
    if (backing || ocean || terrain) {
        // Use the same grazing path as the sky across distant terrain edges.
        let eye_height = length(geometry.xyz);
        let horizon = sqrt(max(eye_height * eye_height - colour.w * colour.w, 1.0e-6));
        let down = geometry.xyz / max(eye_height, 1.0e-6);
        let depression = dot(ray, down);
        let grazing = grazing_ray(geometry.xyz, colour.w, ray);
        let dip = dot(grazing, down);
        let through = horizon + sqrt(max(1.0 - colour.w * colour.w, 0.0));
        let sea_fade = 1.0 - smoothstep(0.18, 0.32, depression);
        let land_fade = (1.0 - smoothstep(0.005, 0.07, abs(depression - dip)))
            * smoothstep(0.015, 0.14, distance / max(1.0 - colour.w, 0.00005));
        let edge_fade = select(land_fade, sea_fade, backing || ocean);
        if (backing || edge_fade > 0.0) {
            // Undo modern3d::GROUND_HAZE for the horizon of the regular terrain.
            let density = sun.w / select(0.07, 1.0, backing);
            let far_haze = atmosphere_light(geometry.xyz, colour.w, colour.xyz, sun.xyz, density, absorption,
                spectrum.xyz, spectrum.w > 0.0, grazing, 0.0, through, 12u);
            if (backing) {
                let near_horizon = distance / horizon;
                let blend = smoothstep(0.12, 0.5, near_horizon);
                haze = mix(haze, far_haze, blend);
                amount = max(mix(haze.a, 1.0, smoothstep(0.3, 0.6, near_horizon)),
                    amount * (1.0 - blend));
            }
            let horizon_sky = mix(u.sky_base.rgb, far_haze.rgb, far_haze.a);
            let behind = mix(surface.rgb, haze.rgb, amount);
            return vec4<f32>(mix(behind, horizon_sky, edge_fade), surface.a);
        }
    }
    return vec4<f32>(mix(surface.rgb, haze.rgb, amount), surface.a);
}

struct WideOut {
    @builtin(position) position: vec4<f32>,
    @location(0) across: f32,
    @location(1) @interpolate(flat) half: f32,
    @location(2) @interpolate(flat) colour: vec4<f32>,
};

// A line as a quad: both ends projected, then moved apart across the line by half its width
// (plus a pixel for the anti-aliased edge) in pixels. The ends must be in front of the eye.
@vertex
fn vs_wide(
    @builtin(vertex_index) index: u32,
    @location(0) a: vec3<f32>,
    @location(1) width: f32,
    @location(2) b: vec3<f32>,
    @location(3) layer: f32,
    @location(4) colour: vec4<f32>,
    @location(5) depth_scale: f32,
) -> WideOut {
    let z = u.scale.z * (1.0 + layer * 4.8e-7) / depth_scale;
    let ca = vec4<f32>(a.x * u.scale.x, a.y * u.scale.y + u.scale.w * a.z, z, a.z);
    let cb = vec4<f32>(b.x * u.scale.x, b.y * u.scale.y + u.scale.w * b.z, z, b.z);
    let half_view = u.viewport.xy * 0.5;
    let sa = ca.xy / ca.w * half_view;
    let sb = cb.xy / cb.w * half_view;
    var along = sb - sa;
    if (dot(along, along) < 1.0e-6) {
        along = vec2<f32>(1.0, 0.0);
    }
    along = normalize(along);
    let half = max(width, 1.0) * 0.5;
    let reach = half + 1.0;
    let normal = vec2<f32>(-along.y, along.x) * reach;
    var ends = array<u32, 6>(0u, 1u, 1u, 0u, 1u, 0u);
    var sides = array<f32, 6>(-1.0, -1.0, 1.0, -1.0, 1.0, 1.0);
    let side = sides[index];
    var clip = ca;
    var past = -along;
    if (ends[index] == 1u) {
        clip = cb;
        past = along;
    }
    // Half a pixel past each end, so the joins of a curve's steps close.
    let offset = normal * side + past * 0.5;
    clip.x = clip.x + offset.x / half_view.x * clip.w;
    clip.y = clip.y + offset.y / half_view.y * clip.w;
    clip.x = clip.x + u.jitter.x * clip.w;
    clip.y = clip.y + u.jitter.y * clip.w;
    var out: WideOut;
    out.position = clip;
    out.across = side * reach;
    out.half = half;
    out.colour = colour;
    return out;
}

@fragment
fn fs_wide(i: WideOut) -> @location(0) vec4<f32> {
    let coverage = clamp(i.half + 0.5 - abs(i.across), 0.0, 1.0);
    if (coverage <= 0.0) {
        discard;
    }
    return vec4<f32>(i.colour.rgb, i.colour.a * coverage);
}

struct FlameOut {
    @builtin(position) position: vec4<f32>,
    // Along the flame (0 at `a`, 1 at `b`) and across it (-1..1 of its radius there), and its
    // length and radius at `a` in pixels.
    @location(0) @interpolate(linear) along: f32,
    @location(1) @interpolate(linear) across: f32,
    @location(2) @interpolate(flat) shape: vec2<f32>,
    @location(3) @interpolate(flat) core: vec3<f32>,
    @location(4) @interpolate(flat) edge: vec3<f32>,
    @location(5) @interpolate(flat) seed: f32,
    @location(6) @interpolate(flat) taper: f32,
    @location(7) @interpolate(flat) body: f32,
    // The engine plume's state, the air it is in, its thrust and its damage (0 for a flame
    // that is not an engine's).
    @location(8) @interpolate(flat) state: f32,
    @location(9) @interpolate(flat) pressure: f32,
    @location(10) @interpolate(flat) throttle: f32,
    @location(11) @interpolate(flat) damage: f32,
};

fn exhaust_side_weight(length_px: f32, radius_px: f32) -> f32 {
    return smoothstep(0.25, 1.5, length_px / radius_px);
}

fn exhaust_air(pressure: f32) -> f32 {
    return smoothstep(0.0, 0.55, clamp(pressure, 0.0, 1.0));
}

fn exhaust_reach(state: f32, air: f32) -> f32 {
    var reach = 1.0;
    if (state < 1.5) { reach = 0.32; }
    else if (state < 2.5) { reach = 0.7; }
    else if (state >= 3.5 && state < 4.5) { reach = 1.5; }
    else if (state >= 4.5 && state < 5.5) { reach = 0.85; }
    else if (state >= 5.5) { reach = 0.45; }
    return reach * mix(1.25, 0.82, air);
}

// A quad round the flame on the screen: from half a radius behind `a` to `b`, as wide as its
// widest end. A round fireball when the ends meet.
@vertex
fn vs_flame(
    @builtin(vertex_index) index: u32,
    @location(0) a: vec3<f32>,
    @location(1) width: f32,
    @location(2) b: vec3<f32>,
    @location(3) end: f32,
    @location(4) core: vec3<f32>,
    @location(5) seed: f32,
    @location(6) edge: vec3<f32>,
    @location(7) body: f32,
    @location(8) depth_scale: f32,
    @location(9) state: f32,
    @location(10) pressure: f32,
    @location(11) throttle: f32,
    @location(12) damage: f32,
) -> FlameOut {
    let half_view = u.viewport.xy * 0.5;
    let ca = vec4<f32>(a.x * u.scale.x, a.y * u.scale.y + u.scale.w * a.z, u.scale.z * 1.02, a.z);
    let cb = vec4<f32>(b.x * u.scale.x, b.y * u.scale.y + u.scale.w * b.z, u.scale.z * 1.02, b.z);
    let sa = ca.xy / ca.w * half_view;
    let sb = cb.xy / cb.w * half_view;
    // Radii in pixels: half the width over the depth, through the projection.
    let ra = max(width * 0.5 * u.scale.x / ca.w * half_view.x, 1.0);
    let rb = max(end * 0.5 * u.scale.x / cb.w * half_view.x, 0.5);
    var along = sb - sa;
    let length_px = length(along);
    if (length_px < 1.0e-3) {
        along = vec2<f32>(1.0, 0.0);
    } else {
        along = along / length_px;
    }
    let across = vec2<f32>(-along.y, along.x);
    // An engine's glow spills further than its flame is wide; the boosters swell widest, so
    // their quad reaches further still or their widest part would end on a straight cut.
    let boosting = state >= 3.5 && state < 4.5;
    let spread = select(2.4, select(1.3, 2.2, boosting), body > 0.5);
    let reach = max(ra, rb) * spread + 1.0;
    var ends = array<f32, 6>(0.0, 1.0, 1.0, 0.0, 1.0, 0.0);
    var sides = array<f32, 6>(-1.0, -1.0, 1.0, -1.0, 1.0, 1.0);
    let t = ends[index];
    let side = sides[index];
    // Stretch the quad past each end as far as it reaches across, so the rounded ends and a
    // fireball's boiling edge fit inside it (a radius alone cut a fireball's sides off straight).
    let behind = ra * spread + 1.0;
    let extended = select(0.0, max(exhaust_reach(state, exhaust_air(pressure)) - 1.0, 0.0), state > 0.5 && body < 0.5);
    let beyond = rb * spread + 1.0 + extended * length_px;
    let start = sa - along * behind;
    let finish = sb + along * beyond;
    let point = mix(start, finish, t) + across * side * reach;
    var out: FlameOut;
    // A foreshortened exhaust projects to a soft disc. Using the depth of its
    // nearest end keeps the hull from slicing that disc along an arbitrary axis.
    let end_on = select(1.0 - exhaust_side_weight(length_px, ra), 0.0, body > 0.5);
    let level = u.scale.z * 1.02 / depth_scale;
    let shaft = select(t, clamp(mix(-behind, length_px + beyond, t) / max(length_px, 0.001), 0.0, 1.0), state > 0.5 && body < 0.5);
    let depth = level * mix(mix(1.0 / ca.w, 1.0 / cb.w, shaft), 1.0 / min(ca.w, cb.w), end_on);
    out.position = vec4<f32>(point / half_view + u.jitter.xy, min(depth, 1.0), 1.0);
    out.along = mix(-behind, length_px + beyond, t);
    out.across = side * reach;
    out.shape = vec2<f32>(length_px, ra);
    out.core = core;
    out.edge = edge;
    out.seed = seed;
    out.taper = rb / ra;
    out.body = body;
    out.state = state;
    out.pressure = pressure;
    out.throttle = throttle;
    out.damage = damage;
    return out;
}

// A blackbody colour for a temperature (0..1.4): deep red, ember, orange, yellow, white,
// then blue-white. Past 1 it is hotter than white, so it blooms.
fn blackbody(temperature: f32) -> vec3<f32> {
    let t = clamp(temperature, 0.0, 1.4);
    let ember = vec3<f32>(0.32, 0.02, 0.0);
    let red = vec3<f32>(0.85, 0.12, 0.01);
    let orange = vec3<f32>(1.0, 0.42, 0.05);
    let yellow = vec3<f32>(1.0, 0.78, 0.28);
    let white = vec3<f32>(1.6, 1.5, 1.25);
    let blue = vec3<f32>(1.0, 1.2, 1.9);
    if (t < 0.16) { return mix(ember, red, t / 0.16); }
    if (t < 0.42) { return mix(red, orange, (t - 0.16) / 0.26); }
    if (t < 0.68) { return mix(orange, yellow, (t - 0.42) / 0.26); }
    if (t < 1.0) { return mix(yellow, white, (t - 0.68) / 0.32); }
    return mix(white, blue, (t - 1.0) / 0.4);
}

// Three octaves of 3-D value noise: churning plasma.
fn turbulence3(p: vec3<f32>) -> f32 {
    return noise3(p) * 0.55
        + noise3(p * 2.13 + vec3<f32>(3.1, 1.7, 5.3)) * 0.3
        + noise3(p * 4.31 + vec3<f32>(7.9, 4.2, 2.4)) * 0.15;
}

// An engine plume: a tapered, transparent cone shaded as a volume. Its state sets how far,
// how bright and how hot it burns; the air it is in reshapes it (short and broad with shock
// diamonds on a planet, long and tight in vacuum, and never a smoke trail there); flowing
// 3-D noise churns the plasma; a Fresnel rim and blackbody colours give it depth and
// luminosity; and specks of escaping plasma and debris ride the flow.
fn engine_colour(temperature: f32, boost: bool) -> vec3<f32> {
    if (boost) {
        // Take the warm section of the thermal curve. The hottest core is gold.
        return blackbody(0.33 + clamp(temperature, 0.0, 1.4) * 0.25);
    }
    let heat = clamp(temperature / 1.4, 0.0, 1.0);
    return mix(vec3<f32>(0.035, 0.22, 0.9), vec3<f32>(0.7, 1.35, 2.2), heat);
}

fn engine_exhaust(i: FlameOut, t: f32, length_px: f32, ra: f32) -> vec3<f32> {
    let state = i.state;
    let air = exhaust_air(i.pressure);
    let throttle = clamp(i.throttle, 0.0, 1.0);
    let damage = clamp(i.damage, 0.0, 1.0);
    let boost = state >= 3.5 && state < 4.5;

    // The profile each engine state asks for.
    let reach = exhaust_reach(state, air);
    var glow = 1.0;
    var spread = 1.0;
    var heat = 0.6 + throttle * 0.28;
    var sparks = 0.0;
    var irregularity = 0.0;
    if (state < 1.5) {
        // Idle: a faint glow inside the nozzle.
        glow = 0.32; heat = 0.42;
    } else if (state < 2.5) {
        // Low thrust: short and concentrated.
        glow = 0.8;
    } else if (state < 3.5) {
        // Full thrust: long and bright.
        glow = 1.15;
    } else if (state < 4.5) {
        // Boost: rapid expansion and more light.
        glow = 1.8; spread = 1.3; heat = 1.05; sparks = 0.35;
    } else if (state < 5.5) {
        // Damaged: irregular, flickering, sparking.
        glow = 0.85; irregularity = 1.0; sparks = 0.8;
    } else {
        // Manoeuvring: a short burst.
        glow = 0.9; spread = 0.8;
    }
    // In air the plume is shorter and broader; in vacuum it stays long and tight.
    spread *= mix(0.85, 1.25, air);

    // A damaged engine stutters.
    let stutter = hash2(vec2<f32>(floor(t * 24.0), i.seed));
    irregularity = max(irregularity, damage * 0.72);
    sparks = max(sparks, damage * 0.55);
    glow *= 1.0 - irregularity * (0.35 + 0.65 * stutter) * (0.5 + 0.5 * damage);

    let s = i.along / max(length_px, 1.0);
    let s_len = clamp(s / reach, 0.0, 1.0);
    let start = smoothstep(-0.02, 0.03, s);
    let fade = pow(1.0 - s_len, 1.35) * start;
    // Swelling a little past the nozzle, then narrowing to the tail.
    let swell = 1.0 + 0.28 * smoothstep(0.0, 0.08, s_len) * (1.0 - smoothstep(0.08, 0.4, s_len));
    let radius = max(ra * spread * mix(1.0, clamp(i.taper * 0.7, 0.1, 0.85), s_len) * swell, 0.5);

    // Heat shimmer off the air warps the plume; in vacuum there is none.
    let shimmer = turbulence3(vec3<f32>(s * 2.2, i.across / ra * 1.3, t * 1.7 + i.seed)) - 0.5;
    let x = clamp(i.across / radius + shimmer * air * 0.5, -1.2, 1.2);
    let chord = sqrt(max(1.0 - x * x, 0.0));

    // Plasma: a few steps down the ray through the cone, each in flowing 3-D noise.
    let flow = t * 4.0;
    var plasma = 0.0;
    for (var k = 0; k < 4; k = k + 1) {
        let z = (f32(k) + 0.5) * 0.5 - 1.0;
        let depth = z * chord;
        let n = turbulence3(vec3<f32>(s * 3.4 - flow, x * 2.0, depth * 2.0 + i.seed));
        plasma += n * exp(-(x * x + depth * depth) * 2.2);
    }
    plasma = plasma * 0.25 * chord;

    let temperature = clamp((0.35 + plasma * 1.6) * heat * glow, 0.0, 1.4);
    let colour = engine_colour(temperature, boost);

    // Fresnel: the rim of the cone, where the ray grazes it, for depth and a luminous edge.
    // The boosters are the widest and brightest, so their glow fades over more of the radius
    // and the rim is held back: a soft halo rather than a hard outline.
    let soft_edge = 1.0 - smoothstep(select(0.82, 0.6, boost), 1.0, abs(x));
    let fresnel = pow(1.0 - chord, 2.5) * soft_edge;
    let edge = engine_colour(0.22 + 0.45 * throttle, boost) * fresnel * fade * glow
        * select(1.0, 0.6, boost);

    // Shock diamonds, only in air: a vacuum has no standing shock pattern.
    var diamond = 0.0;
    if (air > 0.05) {
        let spacing = 2.6 * mix(1.35, 0.9, air);
        let down = s * length_px / max(ra, 1.0);
        let beat = 0.5 + 0.5 * cos((down - 1.4) * 6.2831853 / spacing);
        diamond = pow(beat, 6.0) * exp(-x * x * 4.0) * exp(-s_len * 3.0) * air * fade * soft_edge;
    }

    // The nozzle mouth: a hot disc just inside the engine.
    let nozzle_distance = i.along / max(ra, 1.0);
    let mouth = exp(-nozzle_distance * nozzle_distance * 2.0) * exp(-x * x * 3.0) * soft_edge;

    // Escaping plasma and debris: bright specks carried out with the flow.
    var spark = 0.0;
    let rate = 2.5 + glow * 2.0;
    for (var k = 0; k < 6; k = k + 1) {
        let h = hash2(vec2<f32>(f32(k) * 7.13 + i.seed, floor(t * rate)));
        let h2 = hash2(vec2<f32>(f32(k) * 3.71 + i.seed * 1.7, floor(t * rate) + 4.0));
        let life = fract(t * rate * (0.35 + h * 0.5) + h2);
        let travel = life * reach;
        let drift = (h2 - 0.5) * (0.4 + life * 2.0);
        let d = length(vec2<f32>((s - travel) * length_px / max(ra, 1.0), x - drift));
        spark += exp(-d * d * 26.0) * (1.0 - life) * step(h, 0.72);
    }
    spark *= sparks * (0.5 + damage * 0.8) * fade * soft_edge;

    // A soft haze round the plume in air, never a smoke trail in vacuum.
    let haze = air * exp(-x * x * 0.5) * fade * soft_edge * (0.5 + 0.5 * shimmer) * 0.08;

    // A foreshortened exhaust is a round glow in the nozzle rather than a jet.
    let round = 1.0 - exhaust_side_weight(length_px, ra);
    let jet = 1.0 - round;
    let rr = length(vec2<f32>(i.along, i.across)) / max(ra, 1.0);

    var out = colour * plasma * 1.3 * fade * jet;
    out += edge * 0.45 * jet;
    out += engine_colour(0.85, boost) * diamond * 0.8 * glow * jet;
    out += engine_colour(0.95 + throttle * 0.25, boost) * mouth * 0.7 * glow * jet;
    out += engine_colour(1.0, boost) * spark * jet;
    out += engine_colour(0.35, boost) * haze;
    out += engine_colour(0.6 + throttle * 0.3, boost) * round * exp(-rr * rr * 2.5) * glow;
    return out;
}

// An engine's exhaust, in layers: a white-hot core, a coloured jet with streaks running
// down it, shock diamonds, a bright mouth at the nozzle and a soft glow round it all. With
// the ends together, the round glow in the nozzle itself. An engine plume (`state` above 0)
// takes the richer, volumetric path.
fn exhaust(i: FlameOut) -> vec4<f32> {
    let t = u.viewport.z;
    let length_px = i.shape.x;
    let ra = i.shape.y;
    // The jet's colour at full strength, whatever the original's slot brightness.
    let top = max(max(i.edge.r, i.edge.g), max(i.edge.b, 0.001));
    let hue = i.edge / top;
    let side = exhaust_side_weight(length_px, ra);
    var light = vec3<f32>(0.0);
    if (i.state > 0.5) {
        light = engine_exhaust(i, t, length_px, ra);
    } else {
        let hot = mix(i.core, vec3<f32>(1.0), 0.75) * 1.5;
        let offset = vec2<f32>(i.along, i.across) / ra;
        if (side < 1.0) {
            let r = length(offset);
            let pulse = 0.92 + 0.08 * noise2(vec2<f32>(t * 23.0, i.seed));
            light = (hot * exp(-r * r * 6.0) + hue * 0.65 * exp(-r * r * 1.5) + hue * 0.12 * exp(-r * r * 0.5)) * pulse * (1.0 - side);
        }
        if (side > 0.0) {
            let along = i.along / max(length_px, 1.0);
            let s = clamp(along, 0.0, 1.0);
            // Swelling a little past the nozzle, then narrowing to the tail.
            let swell = 1.0 + 0.25 * smoothstep(0.0, 0.12, s) * (1.0 - smoothstep(0.12, 0.45, s));
            let radius = max(ra * mix(1.0, i.taper * 0.6, s) * swell, 0.5);
            let r = abs(i.across) / radius;
            // Distance down the jet in nozzle radii, for detail that keeps its shape.
            let down = offset.x;
            let streak = turbulence(vec2<f32>(down * 0.35 - fract(t / 16.0) * 130.0, i.across / ra * 2.2 + i.seed));
            let start = smoothstep(-0.04, 0.02, along);
            let fade = pow(clamp(1.0 - along, 0.0, 1.0), 1.3) * start;
            let jet = exp(-r * r * 2.2) * fade * (0.55 + streak * 0.9);
            let inner = exp(-r * r * 11.0) * (1.0 - smoothstep(0.04, 0.5 + (streak - 0.5) * 0.25, along)) * start;
            // Shock diamonds, only where the jet is long enough to show them.
            let beat = 0.5 + 0.5 * cos((down - 1.4) * 6.2831853 / 2.6);
            let diamond = pow(beat, 5.0) * exp(-r * r * 6.0) * exp(-s * 5.0) * start
                * smoothstep(3.0, 8.0, length_px / ra) * smoothstep(0.5, 1.2, down);
            let from_nozzle = length(offset);
            let mouth = exp(-from_nozzle * from_nozzle * 1.8);
            let flare = 0.93 + 0.07 * noise2(vec2<f32>(t * 31.0, i.seed * 7.0));
            let halo = exp(-r * r * 0.55) * fade * 0.16 + exp(-from_nozzle * from_nozzle * 0.45) * 0.2;
            light += (hue * (jet * 0.95 + halo + mouth * 0.5) + hot * (inner * 0.85 + diamond * 0.7 + mouth * mouth * 0.7)) * flare * side;
        }
    }
    let strength = max(light.r, max(light.g, light.b));
    if (strength < 0.006) {
        discard;
    }
    let alpha = min(strength, 1.0);
    return vec4<f32>(light / alpha, alpha);
}

@fragment
fn fs_flame(i: FlameOut) -> @location(0) vec4<f32> {
    if (i.body < 0.5) {
        return exhaust(i);
    }
    let t = u.viewport.z;
    let length_px = i.shape.x;
    let ra = i.shape.y;
    var heat: f32;
    if (length_px < 1.0) {
        // A fireball: round, boiling (`along` is in pixels when the ends meet).
        let offset = vec2<f32>(i.along, i.across);
        let r = length(offset) / ra;
        // Noise across the face of the cloud (not round it, which draws spokes), drifting up
        // and churning, so its edge billows like smoke and fire rather than rays.
        let place = offset / ra;
        // (Kept near the origin: the hash loses its precision far out.)
        let swirl = curl2(place * 2.4 + vec2<f32>(fract(i.seed * 0.0731) * 40.0, fract(t / 32.0) * -29.0)) * 0.18;
        let boil = turbulence(place * 3.2 + swirl + vec2<f32>(fract(i.seed * 0.0731) * 40.0, fract(t / 32.0) * -29.0));
        heat = pow(clamp(1.0 - r + (boil - 0.5) * 0.6, 0.0, 1.0), 1.4);
    } else {
        // A plume: narrowing from the nozzle, flickering along its length.
        let along = clamp(i.along / length_px, -0.5, 1.2);
        let radius = ra * mix(1.0, i.taper, clamp(along, 0.0, 1.0));
        let r = abs(i.across) / max(radius, 0.5);
        let swirl = curl2(vec2<f32>(along * 5.0 - t * 14.0, i.across / ra + i.seed * 13.0)) * 0.15;
        let flicker = turbulence(vec2<f32>(along * 6.0 - t * 14.0, i.seed * 13.0 + i.across / ra) + swirl);
        // Bright for most of its length, fading over the last part, flickering.
        let fade = 1.0 - smoothstep(0.6, 1.1 + (flicker - 0.5) * 0.3, along);
        let nozzle = smoothstep(-0.5, 0.0, along);
        heat = clamp((1.0 - r * r) * fade * nozzle * (0.85 + flicker * 0.3), 0.0, 1.0);
    }
    if (heat <= 0.01) {
        discard;
    }
    // Only the hottest part runs past white (and blooms); the rest is the plume's own colours.
    let colour = mix(i.edge, i.core, smoothstep(0.5, 1.0, heat)) * (0.35 + heat * 1.15);
    // The glow thins out steeply towards its edges, so neighbouring plumes stay apart.
    return vec4<f32>(colour, pow(heat, 1.35));
}

fn spark_hash(n: u32) -> u32 {
    var x = n;
    x = x ^ (x >> 16u);
    x = x * 0x7feb352du;
    x = x ^ (x >> 15u);
    x = x * 0x846ca68bu;
    x = x ^ (x >> 16u);
    return x;
}
fn spark_rand(seed: u32, i: u32) -> f32 {
    return f32(spark_hash(seed ^ spark_hash(i)) & 0xffffffu) / 16777215.0;
}

struct SparkOut {
    @builtin(position) position: vec4<f32>,
    @location(0) colour: vec3<f32>,
    @location(1) offset: vec2<f32>,
};

// One burst draws many sparks; each works out its own way, speed and age from
// the burst's seed and its index, so thousands cost the CPU nothing.
@vertex
fn vs_sparks(
    @builtin(vertex_index) vertex: u32,
    @builtin(instance_index) instance: u32,
    @location(0) centre: vec3<f32>,
    @location(1) reach: f32,
    @location(2) colour: vec3<f32>,
    @location(3) strength: f32,
    @location(4) seed: u32,
    @location(5) count: u32,
    @location(6) life: f32,
    @location(7) pad: f32,
    @location(8) gravity: vec3<f32>,
    @location(9) pad2: f32,
) -> SparkOut {
    let i = instance;
    let t = u.viewport.z;
    let a = spark_rand(seed, i * 7u + 1u);
    let b = spark_rand(seed, i * 7u + 2u);
    let c = spark_rand(seed, i * 7u + 3u);
    let z = a * 2.0 - 1.0;
    let angle = b * 6.2831853;
    let flat = sqrt(max(1.0 - z * z, 0.0));
    let way = vec3<f32>(flat * cos(angle), flat * sin(angle), z);
    let span = life * (0.35 + 0.65 * c);
    // Born at its own moment, so the burst is always full.
    let age = fract(t * 0.55 + spark_rand(seed, i * 7u + 5u)) * span;
    let k = clamp(age / max(span, 0.001), 0.0, 1.0);
    let speed = reach * (0.25 + 0.75 * spark_rand(seed, i * 7u + 4u));
    let drag = 1.6;
    let travel = speed * (1.0 - exp(-drag * age)) / drag;
    let at = centre + way * travel + gravity * (0.5 * age * age);
    let level = u.scale.z * 1.02 / max(at.z, u.scale.z);
    let clip = vec4<f32>(at.x * u.scale.x, at.y * u.scale.y + u.scale.w * at.z, level, at.z);
    // A pixel or two across, whatever the distance.
    let wide = max(1.0, reach * 0.01 * u.scale.x / max(at.z, 1.0) * u.viewport.x * 0.5);
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(-1.0, 1.0),
    );
    let corner = corners[vertex];
    var out: SparkOut;
    out.position = vec4<f32>(
        clip.xy + corner * wide * 2.0 / u.viewport.xy * clip.w,
        clip.z,
        clip.w,
    );
    // Hot and bright when young, red and faint as it dies.
    let fade = (1.0 - k) * (1.0 - k) * strength;
    out.colour = mix(colour, vec3<f32>(0.7, 0.08, 0.01), k) * fade;
    out.offset = corner * wide;
    return out;
}

@fragment
fn fs_sparks(i: SparkOut) -> @location(0) vec4<f32> {
    let r = length(i.offset);
    let core = exp(-r * r * 4.0);
    return vec4<f32>(i.colour * core, 1.0);
}

struct SpriteOut {
    @builtin(position) position: vec4<f32>,
    @location(0) offset: vec2<f32>,
    @location(1) @interpolate(flat) size: f32,
    @location(2) @interpolate(flat) colour: vec3<f32>,
    @location(3) @interpolate(flat) halo_size: f32,
    @location(4) @interpolate(flat) halo: vec3<f32>,
    @location(5) @interpolate(flat) photosphere: f32,
    @location(6) @interpolate(flat) streak: f32,
};

// A quad round the projected point, `offset` in pixels from its centre. Pulled 2% nearer, so
// a light on a hull is not hidden by the face it sits on.
@vertex
fn vs_sprite(
    @builtin(vertex_index) index: u32,
    @location(0) p: vec3<f32>,
    @location(1) size: f32,
    @location(2) colour: vec3<f32>,
    @location(3) halo_size: f32,
    @location(4) halo: vec3<f32>,
    @location(5) photosphere: f32,
    @location(6) streak: f32,
    @location(7) depth_factor: f32,
) -> SpriteOut {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(-1.0, 1.0),
    );
    let corner = corners[index];
    // Wide enough for the halo's tail to fade out (it is 1/2000 at 1.8 halo radii).
    let extent = max(size * 0.5, halo_size * 0.9) + 1.5;
    var clip = vec4<f32>(p.x * u.scale.x, p.y * u.scale.y + u.scale.w * p.z, u.scale.z * depth_factor, p.z);
    clip.x = clip.x + corner.x * extent * 2.0 / u.viewport.x * clip.w;
    clip.y = clip.y + corner.y * extent * 2.0 / u.viewport.y * clip.w;
    clip.x = clip.x + u.jitter.x * clip.w;
    clip.y = clip.y + u.jitter.y * clip.w;
    var out: SpriteOut;
    out.position = clip;
    out.offset = corner * extent;
    out.size = size;
    out.colour = colour;
    out.halo_size = halo_size;
    out.halo = halo;
    out.photosphere = photosphere;
    out.streak = streak;
    return out;
}

@fragment
fn fs_sprite(i: SpriteOut) -> @location(0) vec4<f32> {
    let r = length(i.offset);
    let core = 1.0 - smoothstep(i.size * 0.5 - 0.7, i.size * 0.5 + 0.7, r);
    if (i.photosphere > 0.5) {
        if (core < 0.001) { discard; }
        let p = i.offset / max(i.size * 0.5, 0.01);
        let mu = sqrt(max(0.0, 1.0 - dot(p, p)));
        // Solar-style limb darkening and two filtered scales of granulation.
        let sphere = vec3<f32>(p, mu);
        let detail = smoothstep(8.0, 96.0, i.size);
        let cells = noise3(sphere * 37.0 + vec3<f32>(12.0)) - 0.5;
        let mottling = noise3(sphere * 9.0 + vec3<f32>(71.0)) - 0.5;
        let intensity = (0.28 + 0.72 * pow(mu, 1.65)) *
            (1.0 + detail * (0.26 * cells + 0.19 * mottling));
        let limb = mix(vec3<f32>(1.0, 0.79, 0.55), vec3<f32>(1.0), mu);
        let light = i.colour * limb * intensity;
        let peak = max(light.r, max(light.g, light.b));
        // Roll off the photosphere highlights but leave the hottest areas in HDR for bloom.
        return vec4<f32>(light / (1.0 + peak * 0.46), core);
    }
    if (i.size > 0.0 && i.streak > 0.0) {
        // A lamp: a small hard bulb, a tight halo that dies away fast, and (on the brightest
        // lights only) a faint horizontal streak, as a lens gives a real one.
        let radius = max(i.halo_size * 0.5, 1.0);
        let p = i.offset / radius;
        let q = length(p);
        let bulb = 1.0 - smoothstep(i.size * 0.5 - 0.5, i.size * 0.5 + 0.6, r);
        let edge = 1.0 - smoothstep(1.3, 1.75, q);
        let streak = exp(-abs(p.y) * 60.0) * exp(-abs(p.x) * 2.2) * i.streak;
        let wash = (exp(-q * q * 38.0) * 0.55 + exp(-q * q * 6.0) * 0.1 + streak) * edge;
        let top = max(max(i.colour.r, i.colour.g), max(i.colour.b, 0.001));
        let hue = i.colour / top;
        let light = mix(hue, vec3<f32>(1.0), 0.8) * bulb * max(top, 1.0) * 1.6
            + mix(i.halo, hue, 0.6) * wash * 0.8;
        let strength = max(light.r, max(light.g, light.b));
        if (strength < 0.004) {
            discard;
        }
        let alpha = min(strength, 1.0);
        return vec4<f32>(light / alpha, alpha);
    }
    var glow = 0.0;
    if (i.halo_size > 0.0) {
        let q = r / (i.halo_size * 0.5);
        glow = exp(-2.5 * q * q);
        if (i.size < 0.0) {
            let fade = 1.0 - smoothstep(1.25, 1.78, q);
            glow = (0.76 * exp(-18.0 * q * q) + 0.19 * glow) * fade;
            if (i.streak > 0.0) {
                let p = i.offset / (i.halo_size * 0.5);
                let horizontal = exp(-4.0 * p.x * p.x);
                let vertical = exp(-abs(p.y) * 48.0);
                glow += horizontal * vertical * fade * i.streak;
            }
        }
    }
    let alpha = max(core, min(glow * 0.85, 1.0));
    if (alpha < 0.004) {
        discard;
    }
    let colour = mix(i.halo, i.colour, core / max(alpha, 0.0001));
    return vec4<f32>(colour, alpha);
}


@group(0) @binding(7) var<storage, read> skins: array<vec4<f32>>;

// A texel of a skin's gradient, clamped to its edges.
fn gradient_texel(base: u32, size: vec2<u32>, x: u32, y: u32) -> vec4<f32> {
    return skins[base + 3u + min(y, size.y - 1u) * size.x + min(x, size.x - 1u)];
}

// The gradient (gTex) at (u, v): bilinear, clamped, v = 0 the top row.
fn gradient(base: u32, size: vec2<u32>, uv: vec2<f32>) -> vec4<f32> {
    let p = clamp(uv, vec2<f32>(0.0), vec2<f32>(1.0)) * vec2<f32>(size) - vec2<f32>(0.5);
    let f = floor(p);
    let t = p - f;
    let x0 = u32(max(f.x, 0.0));
    let y0 = u32(max(f.y, 0.0));
    let a = gradient_texel(base, size, x0, y0);
    let b = gradient_texel(base, size, x0 + 1u, y0);
    let c = gradient_texel(base, size, x0, y0 + 1u);
    let e = gradient_texel(base, size, x0 + 1u, y0 + 1u);
    return mix(mix(a, b, t.x), mix(c, e, t.x), t.y);
}

// FFED3D's atmosphere.fx (Alex Peterson's scattering shader): its vertex shader's sky height,
// brightness and alpha, and its pixel shader's gradient lookup and Mie sun glow, evaluated at
// the far side of the atmosphere sphere (radius 1) along the view ray d, where its mesh shows
// (the planet hides the rest). c is the planet's centre, sun the unit vector to the star.
fn peterson(base: u32, d: vec3<f32>, c: vec3<f32>, far: f32, radius: f32, sun: vec3<f32>) -> vec4<f32> {
    let params = skins[base];
    let flags = skins[base + 1u];
    let light = skins[base + 2u];
    let opacity = params.x;
    let stretch = params.y;
    let g = params.z;
    let tweak = params.w;
    let size = vec2<u32>(u32(flags.z), u32(flags.w));
    let inside = dot(c, c) < 1.0;

    let cam = -c;
    let cam_height = max(length(cam), 1.0e-6);
    let position = d * far - c;
    let normal = normalize(position);
    let surface = tweak * radius;
    let cam_to_pos = d * far;

    // The nearest crossing of the ray with the atmosphere sphere (behind the eye inside it).
    let b = 2.0 * dot(cam, d);
    let cc = cam_height * cam_height - 1.0;
    let det = max(0.0, b * b - 4.0 * cc);
    let near_dist = 0.5 * (-b - sqrt(det));
    let near_normal = normalize(cam + d * near_dist);

    let lc = dot(sun, cam / cam_height);
    var ln = dot(sun, normal);
    var lnn = dot(sun, near_normal);

    // The horizon of the surface, and of the atmosphere (the eye may be inside it).
    var altitude = max(0.0, cam_height - surface);
    var horizon = sqrt(altitude * altitude + 2.0 * surface * altitude);
    let max_dot = horizon / cam_height;
    altitude = max(0.0, cam_height - 1.0);
    horizon = sqrt(altitude * altitude + 2.0 * altitude);
    var min_dot = max(0.1, horizon / cam_height);
    let min_dot2 = (cam_height - surface) * (1.0 / (1.0 - surface)) - 0.9;
    min_dot = min(min_dot, min_dot2);

    let pos_dot = dot(cam_to_pos / far, -cam / cam_height) - min_dot;
    var height = pos_dot / (max_dot - min_dot);

    ln = max(0.0, ln + stretch);
    lnn = max(0.0, lnn + stretch);
    let brightness = clamp(ln + lnn * lc, 0.0, 1.0);
    var uv = vec2<f32>(1.0, 0.1 + height * 0.9);
    if (flags.y > 0.5) {
        uv.x = brightness * clamp(lc + 1.0 + stretch, 0.0, 1.0);
    }
    height = height - min(0.0, min_dot + ln * min_dot);
    height = clamp(height, 0.0, 1.0);
    var alpha = height;
    if (!inside) {
        alpha = min(1.0, height * brightness);
    }

    // The pixel shader.
    let exposure = 1.5;
    let g2 = g * g;
    let diffuse = gradient(base, size, uv);
    var glow_colour = diffuse;
    if (flags.x > 0.5) {
        glow_colour = light;
    }
    // The vector to the camera is -d.
    let f_cos = dot(sun, -d);
    let phase = 1.5 * ((1.0 - g2) / (2.0 + g2)) * (1.0 + f_cos * f_cos) / (1.0 + g2 - 2.0 * g * f_cos);
    var colour = diffuse;
    if (!inside && flags.y > 0.5) {
        colour = colour * alpha;
    }
    let mie = glow_colour * phase * alpha;
    if (inside) {
        let sky = vec4<f32>(1.0) - exp(((colour * (1.0 + uv.y) + mie) * -exposure) * 0.25);
        let lit = dot(normal, sun);
        return vec4<f32>(sky.rgb, 1.0 - min(0.95, lit + 0.75) * alpha * opacity);
    }
    let result = vec4<f32>(1.0) - exp((colour * (1.0 + uv.y) + mie) * -exposure);
    return vec4<f32>(result.rgb, result.a * opacity);
}

struct ShellOut {
    @builtin(position) position: vec4<f32>,
    @location(0) ndc: vec2<f32>,
    @location(1) @interpolate(flat) centre: vec3<f32>,
    @location(2) @interpolate(flat) radius: f32,
    @location(3) @interpolate(flat) colour: vec3<f32>,
    @location(4) @interpolate(flat) density: f32,
    @location(5) @interpolate(flat) sun: vec3<f32>,
    @location(6) @interpolate(flat) glow: vec3<f32>,
    @location(7) @interpolate(flat) skin: f32,
    @location(8) @interpolate(flat) flags: u32,
    @location(9) @interpolate(flat) absorption: vec3<f32>,
};

@vertex
fn vs_shell(
    @builtin(vertex_index) index: u32,
    @location(0) centre: vec3<f32>,
    @location(1) radius: f32,
    @location(2) colour: vec3<f32>,
    @location(3) density: f32,
    @location(4) sun: vec3<f32>,
    @location(5) glow: vec3<f32>,
    @location(6) skin: f32,
    @location(7) flags: u32,
    @location(8) absorption: vec3<f32>,
) -> ShellOut {
    let corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 0.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 1.0), vec2<f32>(0.0, 1.0));
    var low = vec2<f32>(-1.0);
    var high = vec2<f32>(1.0);
    // Tangents of the unit sphere in each plane through the eye. A sphere
    // that intersects the eye plane may cover the full view.
    if (centre.z > 1.001) {
        let z2 = centre.z * centre.z - 1.0;
        let r = sqrt(centre.xy * centre.xy + vec2<f32>(z2));
        let offset = vec2<f32>(0.0, u.scale.w);
        let padding = 2.0 / u.viewport.xy;
        low = max(low, (centre.xy * centre.z - r) / z2 * u.scale.xy + offset - padding);
        high = min(high, (centre.xy * centre.z + r) / z2 * u.scale.xy + offset + padding);
    }
    let ndc = mix(low, max(high, low), corners[index]);
    var out: ShellOut;
    out.position = vec4<f32>(ndc + u.jitter.xy, 0.0, 1.0);
    out.ndc = ndc;
    out.centre = centre;
    out.radius = radius;
    out.colour = colour;
    out.density = density;
    out.sun = sun;
    out.glow = glow;
    out.skin = skin;
    out.flags = flags;
    out.absorption = absorption;
    return out;
}

fn grazing_ray(centre: vec3<f32>, radius: f32, ray: vec3<f32>) -> vec3<f32> {
    let eye_height = length(centre);
    let down = centre / max(eye_height, 1.0e-6);
    let across = ray - down * dot(ray, down);
    let cosine = clamp(radius / max(eye_height, 1.0e-6), 0.0, 1.0);
    let dip = sqrt(1.0 - cosine * cosine);
    return normalize(across + vec3<f32>(1.0e-8)) * cosine + down * dip;
}

// Single scattering along the visible ray segment. Lengths are in outer-radius
// units, so the same calculation works at the surface and from orbit.
fn scattering(centre: vec3<f32>, radius: f32, colour: vec3<f32>, sun: vec3<f32>,
    density: f32, absorption: vec3<f32>, glow: vec3<f32>, blue_daylight: bool,
    d: vec3<f32>, near: f32, end: f32, steps: u32) -> vec4<f32> {
    let thickness = max(1.0 - radius, 0.00005);
    let scale_height = thickness * 0.16;
    let aerosols = scale_height * 0.29;
    let gas = select(vec3<f32>(0.075, 0.155, 0.35), vec3<f32>(0.064, 0.146, 0.39), blue_daylight) * density;
    let dust = mix(vec3<f32>(0.022), 0.018 + colour * 0.035, 0.30) * density;
    let absorber = absorption * density;
    let cosine = dot(d, sun);
    let rayleigh = 0.75 * (1.0 + cosine * cosine);
    let g = 0.69;
    let mie_phase = (1.0 - g * g) / pow(max(1.0 + g * g - 2.0 * g * cosine, 0.001), 1.5);
    let mie = mie_phase / (1.0 + 0.16 * mie_phase);
    var accumulated = vec3<f32>(0.0);
    var optical = vec3<f32>(0.0);
    let step = max(end - near, 0.0) / f32(steps);
    for (var k = 0u; k < steps; k += 1u) {
        let p = d * (near + (f32(k) + 0.5) * step) - centre;
        let altitude = max(length(p) - radius, 0.0);
        let gas_density = exp(-altitude / scale_height);
        let dust_density = exp(-altitude / aerosols);
        let extinction = (gas + absorber) * (gas_density * step / scale_height) +
            dust * (dust_density * step / aerosols);
        let elevation = dot(normalize(p), sun);
        // Earth-curvature term keeps the optical path finite at grazing angles.
        let grazing = sqrt(2.0 * scale_height / max(radius, 0.05));
        let sun_path = 1.0 / (max(elevation, 0.0) + grazing);
        let horizon = -sqrt(max(0.0, 1.0 - radius * radius / max(dot(p,p), 0.00001)));
        let illuminated = smoothstep(horizon - 0.004, horizon + 0.004, elevation);
        let sun_optical = ((gas + absorber) * gas_density + dust * dust_density) * sun_path;
        let incoming = exp(-sun_optical) * illuminated;
        let scattered = gas * (gas_density * step / scale_height * rayleigh) +
            dust * (dust_density * step / aerosols * mie);
        accumulated += exp(-optical - extinction * 0.5) * scattered * incoming;
        optical += extinction;
    }
    let optical_depth = dot(optical, vec3<f32>(0.2126, 0.7152, 0.0722));
    let transmittance = exp(-optical_depth);
    let alpha = 1.0 - transmittance;
    var radiance = accumulated * glow * 0.9;
    if blue_daylight {
        // Long, sunlit paths also receive diffuse light scattered more than
        // once. Keep that contribution broad and pale near the daylight limb.
        let normal = normalize(d * mix(near, end, 0.35) - centre);
        let day = smoothstep(0.10, 0.53, dot(normal, sun));
        let diffuse = vec3<f32>(0.41, 0.54, 0.69) * max(glow.r, max(glow.g, glow.b)) * alpha;
        radiance = mix(radiance, diffuse, day * smoothstep(0.30, 1.55, optical_depth) * 0.94);
    }
    let peak = max(radiance.r, max(radiance.g, radiance.b));
    let exposed = radiance / (1.0 + peak * 1.15);
    return vec4<f32>(exposed / max(alpha, 0.0001), alpha);
}

fn atmosphere_light(centre: vec3<f32>, radius: f32, colour: vec3<f32>, sun: vec3<f32>,
    density: f32, absorption: vec3<f32>, glow: vec3<f32>, blue: bool,
    ray: vec3<f32>, start: f32, end: f32, steps: u32) -> vec4<f32> {
    var haze = scattering(centre, radius, colour, sun, density, absorption, glow, blue, ray, start, end, steps);
    // Inside this atmosphere the observer and the illuminated ground share
    // the same stellar frame. Each ray evaluates the source's own horizon.
    if dot(centre, centre) < 1.0 {
        let companions = companion_range();
        for (var k = 0u; k < companions.y; k += 1u) {
            let light = companions.x + k * 2u;
            let contribution = scattering(centre, radius, colour, lights[light].xyz,
                density, absorption, lights[light + 1u].rgb, blue, ray, start, end, steps);
            haze = vec4<f32>(haze.rgb + contribution.rgb, haze.a);
        }
    }
    return haze;
}

// The rotating planet's weather field. Broad fronts control coverage and
// advected smaller scales break up their edges.
fn cloud_amount_filtered(base: u32, n: vec3<f32>, smoothing: f32) -> f32 {
    let a = skins[base];
    let b = skins[base + 1u];
    let c = skins[base + 2u];
    let p = vec3<f32>(dot(a.xyz,n), dot(b.xyz,n), dot(c.xyz,n));
    let drift = vec3<f32>(cos(b.w), 0.28 * sin(b.w), sin(b.w));
    let wind = p.y * 1.3 + 0.36 * sin(p.y * 12.0 + b.w);
    let flow = vec3<f32>(p.x * cos(wind) - p.z * sin(wind), p.y,
                         p.z * cos(wind) + p.x * sin(wind));
    let q = flow * 15.0 + vec3<f32>(a.w) + drift;
    let broad = noise3(q * 0.43) * 0.52 + noise3(q * 2.0 - drift) * 0.27;
    var cover = broad + 0.105;
    if smoothing < 1.0 {
        let detail = noise3(q * 6.3) * 0.14 + noise3(q * 18.0 + drift) * 0.07;
        cover = broad + mix(detail, 0.105, smoothing);
    }
    if (c.w <= 0.0) { return 0.0; }
    let threshold = 0.80 - c.w * 0.58;
    let overcast = smoothstep(0.81, 0.93, c.w) * 0.88;
    return max(overcast, smoothstep(threshold, threshold + 0.17 + smoothing * 0.08, cover));
}

fn cloud_amount(base: u32, n: vec3<f32>) -> f32 {
    return cloud_amount_filtered(base, n, 0.0);
}

fn cloud_source(sun: vec3<f32>, spectrum: vec3<f32>, climate: vec4<f32>,
    n: vec3<f32>, d: vec3<f32>, interior: f32, warm_limit: f32) -> vec3<f32> {
    let elev = dot(n, sun);
    let day = smoothstep(-0.11, 0.28, elev);
    let forward = pow(max(dot(d, sun), 0.0), 9.0);
    let warm = mix(vec3<f32>(1.0, 0.46, 0.24), vec3<f32>(1.0), smoothstep(0.0, warm_limit, elev));
    return climate.xyz * warm * spectrum * day * (0.32 + 0.63 * interior + 0.28 * forward)
        * mix(1.0, 0.48, climate.w);
}

fn cloud_light(i: ShellOut, climate: vec4<f32>, n: vec3<f32>, d: vec3<f32>,
    altitude: f32, field: f32, flash: f32) -> vec3<f32> {
    let interior = exp(-field * (1.0 - altitude) * (1.0 + climate.w));
    let warm_limit = select(0.32, 0.21, (i.flags & 1u) != 0u);
    var light = cloud_source(i.sun, i.glow, climate, n, d, interior, warm_limit);
    if dot(i.centre, i.centre) < 1.0 {
        let companions = companion_range();
        for (var k = 0u; k < companions.y; k += 1u) {
            let source = companions.x + k * 2u;
            light += cloud_source(lights[source].xyz, lights[source + 1u].rgb,
                climate, n, d, interior, warm_limit);
        }
    }
    return light + vec3<f32>(0.69, 0.79, 1.0) * flash;
}

// Planet-fixed coordinates, so cloud shapes stay put over the ground.
fn cloud_frame(base: u32, p: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(dot(skins[base].xyz, p), dot(skins[base + 1u].xyz, p),
        dot(skins[base + 2u].xyz, p));
}

// Rounded billows at three sizes; `fine` adds the smallest where it can be seen.
fn cloud_billow(q: vec3<f32>, fine: bool) -> f32 {
    var shape = noise3(q) * 0.58 + noise3(q * 2.31 + vec3<f32>(11.0, 3.0, 7.0)) * 0.28;
    if (fine) {
        shape += noise3(q * 5.77 + vec3<f32>(5.0, 17.0, 2.0)) * 0.14;
    } else {
        shape += 0.07;
    }
    return shape;
}

// What the billows leave of the layer: flat bases, and heads that rise higher where
// the weather map's cover is thick.
fn cloud_density(shape: f32, altitude: f32, cover: f32, storm: f32) -> f32 {
    let top = mix(0.40, 1.0, clamp(cover * 0.7 + storm * 0.5 + (shape - 0.5) * 1.6, 0.0, 1.0));
    let profile = smoothstep(0.0, 0.10, altitude) * (1.0 - smoothstep(top * 0.55, top, altitude));
    let threshold = mix(0.70, 0.34, cover);
    return smoothstep(threshold, threshold + 0.15, shape + (profile - 1.0) * 0.32)
        * smoothstep(0.0, 0.08, cover);
}

// March the layer between `start` and `stop`: the light gathered (rgb) and how much of
// what lies behind still shows (a).
fn volume_clouds(i: ShellOut, base: u32, d: vec3<f32>, start: f32, stop: f32,
    bottom: f32, top: f32) -> vec4<f32> {
    let climate = skins[base + 3u];
    let flash = skins[base + 4u].x;
    let lamps = skins[base + 5u].rgb;
    let thickness = max(top - bottom, 0.00001);
    let cell = thickness * 0.55;
    let phase = skins[base + 1u].w;
    let drift = vec3<f32>(cos(phase), sin(phase * 2.0) * 0.1, sin(phase)) * 6.0
        + vec3<f32>(skins[base].w);
    let sunward = cloud_frame(base, i.sun);
    let steps = clamp(u32((stop - start) / thickness * 7.0), 16u, 44u);
    let ds = (stop - start) / f32(steps);
    // Offset each pixel's samples, so the steps do not show as shells.
    let jitter = fract(52.9829189 * fract(dot(floor(i.position.xy),
        vec2<f32>(0.06711056, 0.00583715))));
    // The weather map is broad: three samples along the ray serve every step.
    let first = cloud_amount(base, normalize(d * start - i.centre));
    let middle = cloud_amount(base, normalize(d * mix(start, stop, 0.5) - i.centre));
    let last = cloud_amount(base, normalize(d * stop - i.centre));
    let coverage = skins[base + 2u].w;
    let overcast = smoothstep(0.6, 0.93, coverage);
    let dim = mix(1.0, 0.56, smoothstep(0.55, 0.95, coverage)) * (1.0 - climate.w * 0.38);
    let warm_limit = select(0.32, 0.21, (i.flags & 1u) != 0u);
    var transmittance = 1.0;
    var radiance = vec3<f32>(0.0);
    for (var k = 0u; k < steps; k += 1u) {
        let share = (f32(k) + jitter) / f32(steps);
        let t = start + share * (stop - start);
        let point = d * t - i.centre;
        let radial = length(point);
        let altitude = (radial - bottom) / thickness;
        if (altitude < 0.0 || altitude > 1.0) { continue; }
        let cover = select(mix(middle, last, share * 2.0 - 1.0), mix(first, middle, share * 2.0),
            share < 0.5);
        if (cover < 0.01) { continue; }
        let q = cloud_frame(base, point) / cell + drift;
        let density = cloud_density(cloud_billow(q, t < cell * 24.0), altitude, cover, climate.w);
        if (density < 0.01) { continue; }
        // Two probes towards the star shade the billows against each other.
        let n = point / radial;
        let rise = dot(n, i.sun) * cell / thickness;
        var depth = 0.0;
        for (var j = 0u; j < 2u; j += 1u) {
            let reach = select(0.22, 0.75, j == 1u);
            depth += cloud_density(cloud_billow(q + sunward * reach, false),
                altitude + rise * reach, cover, climate.w) * select(0.30, 0.62, j == 1u);
        }
        let shade = exp(-depth * 3.6);
        var light = cloud_source(i.sun, i.glow, climate, n, d, shade, warm_limit);
        if (dot(i.centre, i.centre) < 1.0) {
            let companions = companion_range();
            for (var c = 0u; c < companions.y; c += 1u) {
                let source = companions.x + c * 2u;
                light += cloud_source(lights[source].xyz, lights[source + 1u].rgb,
                    climate, n, d, shade, warm_limit);
            }
        }
        // A solid cover still shows broad darker and thinner patches.
        let patches = smoothstep(0.30, 0.70, noise3(q * 0.21 + vec3<f32>(3.0, 9.0, 1.0)));
        light *= dim * (0.72 + 0.38 * altitude) * mix(1.0, 0.55 + 0.80 * patches, overcast);
        // Lightning inside, and settlement lamps on the undersides nearby.
        light += vec3<f32>(0.69, 0.79, 1.0) * flash * (0.35 + density)
            + lamps * (1.0 - altitude) * 2.2 * exp(-t / (thickness * 7.0))
            + vec3<f32>(0.010, 0.014, 0.024);
        let alpha = 1.0 - exp(-density * ds / cell * 3.4);
        radiance += transmittance * alpha * light;
        transmittance *= 1.0 - alpha;
        if (transmittance < 0.02) { break; }
    }
    return vec4<f32>(radiance, transmittance);
}

fn cloud_layer(i: ShellOut, d: vec3<f32>, near: f32, end: f32, ground: bool, sky: vec4<f32>) -> vec4<f32> {
    let base = u32(-i.skin - 3.0);
    let climate = skins[base + 3u];
    let layer = skins[base + 4u];
    let flash = layer.x;
    let bottom = mix(i.radius, 1.0, layer.y);
    let top = mix(i.radius, 1.0, min(layer.y + layer.z + climate.w * 0.07, 0.9));
    let height = mix(bottom, top, 0.4);
    var haze = sky;
    if (ground) {
        let surface = d * end - i.centre;
        let elevation = dot(normalize(surface), i.sun);
        if (elevation > 0.0) {
            let along_sun = dot(surface, i.sun);
            let height_delta = height * height - dot(surface, surface);
            let sun_t = sqrt(max(0.0, along_sun * along_sun + height_delta)) - along_sun;
            let cloud = cloud_amount(base, normalize(surface + i.sun * sun_t));
            let shadow = cloud * 0.42 * smoothstep(0.0, 0.17, elevation);
            let alpha = haze.a + (1.0 - haze.a) * shadow;
            haze = vec4<f32>(haze.rgb * haze.a / max(alpha, 0.0001), alpha);
        }
    }
    let along = dot(i.centre, d);
    let cross_ray = cross(i.centre, d);
    let impact = dot(cross_ray, cross_ray);
    let outer = top * top - impact;
    if (outer <= 0.0) { return haze; }
    let outer_half = sqrt(outer);
    var start = max(near, along - outer_half);
    var stop = min(end, along + outer_half);
    let inner = bottom * bottom - impact;
    if (inner > 0.0) {
        let inner_half = sqrt(inner);
        let entry = along - inner_half;
        let exit = along + inner_half;
        if (start < entry) {
            stop = min(stop, entry);
        } else {
            start = max(start, exit);
        }
    }
    if (stop <= start || skins[base + 2u].w <= 0.0) { return haze; }
    let thickness = max(top - bottom, 0.00001);
    let steps = select(6u, 12u, (i.flags & 2u) != 0u);
    let step = (stop - start) / f32(steps);
    let slant = (stop - start) / thickness;
    // From inside the air the layer is marched as volumes; from outside, and along
    // very long paths to the horizon, a broad estimate does.
    let inside = dot(i.centre, i.centre) < 1.0;
    let grazing = select(select(0.0, smoothstep(1.25, 3.5, slant), (i.flags & 2u) != 0u),
        smoothstep(8.0, 17.0, slant), inside);
    let extinction = 2.9 + climate.w * 3.0;
    var transmittance = 1.0;
    var radiance = vec3<f32>(0.0);
    if (inside && grazing < 1.0) {
        let volume = volume_clouds(i, base, d, start, min(stop, start + thickness * 17.0),
            bottom, top);
        radiance = volume.rgb;
        transmittance = volume.a;
    }
    for (var k = 0u; k < steps && grazing < 1.0 && !inside; k += 1u) {
        let t = start + (f32(k) + 0.5) * step;
        let point = d * t - i.centre;
        let radial = length(point);
        let n = point / radial;
        let altitude = clamp((radial - bottom) / thickness, 0.0, 1.0);
        let profile = smoothstep(0.0, 0.24, altitude) * (1.0 - smoothstep(0.45, 1.0, altitude));
        let field = cloud_amount(base, n);
        let density = profile * field;
        if (density < 0.004) { continue; }
        let alpha = 1.0 - exp(-density * extinction * step / thickness);
        radiance += transmittance * alpha * cloud_light(i, climate, n, d, altitude, field, flash);
        transmittance *= 1.0 - alpha;
        if (transmittance < 0.015) { break; }
    }
    if grazing > 0.0 {
        // Use the broad weather field and integrate over the path. Two
        // high-frequency point samples turn into thin bands near the horizon.
        var field = 0.0;
        for (var k = 0u; k < 4u; k += 1u) {
            let t = (f32(k) + 0.5) * 0.25;
            let n = normalize(d * mix(start, stop, t) - i.centre);
            field += cloud_amount_filtered(base, n, grazing) * 0.25;
        }
        let cover = exp(-field * extinction * slant * 0.43);
        let middle = normalize(d * mix(start, stop, 0.5) - i.centre);
        let light = cloud_light(i, climate, middle, d, 0.42, field, flash);
        radiance = mix(radiance, light * (1.0 - cover), grazing);
        transmittance = mix(transmittance, cover, grazing);
    }
    let alpha = 1.0 - transmittance;
    if (alpha < 0.004) { return haze; }
    let cloud = radiance / alpha;
    let peak = max(cloud.r, max(cloud.g, cloud.b));
    let exposed = cloud / (1.0 + peak * select(0.24, 0.55, inside));
    let front = atmosphere_light(i.centre, i.radius, i.colour, i.sun, i.density, i.absorption, i.glow,
        (i.flags & 1u) != 0u, d, near, start, 6u);
    let cloud_rgb = mix(exposed, front.rgb, front.a * mix(1.0, 0.68, climate.w));
    let total = alpha + haze.a * transmittance;
    return vec4<f32>((cloud_rgb * alpha + haze.rgb * haze.a * transmittance) / max(total, 0.0001), total);
}

// The view ray through the pixel meets the shell (radius 1) and maybe the planet (`radius`).
// The cross product gives the ray's closest approach without the cancellation of the usual
// quadratic, which matters when the planet is far away.
@fragment
fn fs_shell(i: ShellOut) -> @location(0) vec4<f32> {
    let d = normalize(vec3<f32>(i.ndc.x / u.scale.x, (i.ndc.y - u.scale.w) / u.scale.y, 1.0));
    let backdrop = (i.flags & 2u) != 0u;
    let blue_daylight = (i.flags & 1u) != 0u;
    // Terrain can sit below its reference sphere. Trace the local sky from
    // above that sphere while the actual terrain keeps its original depth.
    var air = i;
    let eye = length(i.centre);
    if backdrop && eye < i.radius + 0.000002 && eye > 0.0 {
        air.centre *= (i.radius + 0.000002) / eye;
    }
    let c = air.centre;
    let along = dot(c, d);
    let side = cross(c, d);
    let low2 = dot(side, side);
    if (low2 >= 1.0) {
        discard;
    }
    let half = sqrt(1.0 - low2);
    let far = along + half;
    if (far <= 0.0) {
        discard;
    }
    let near = max(along - half, 0.0);
    var end = far;
    let r2 = i.radius * i.radius;
    let inside = dot(c, c) < 1.0;
    var ground = false;
    if (low2 < r2) {
        let hit = along - sqrt(r2 - low2);
        if (hit > 0.0) {
            end = min(end, hit);
            ground = true;
        }
    }
    if (i.skin < -1.5) {
        var ray = d;
        var ground_weight = 1.0;
        if (ground && inside) {
            let height = (length(c) - i.radius) / max(1.0 - i.radius, 0.00005);
            if backdrop {
                // Streamed terrain overwrites this layer. Where a grazing ray
                // has no tile, continue the sky's tangent haze below the limb.
                ray = grazing_ray(c, i.radius, d);
                end = dot(c, ray) + sqrt(max(1.0 - r2, 0.0));
                ground = false;
                ground_weight = 1.0 - smoothstep(0.27, 0.4, height);
            } else {
                ground_weight = smoothstep(0.4, 1.0, height);
            }
            if (ground_weight <= 0.0) { discard; }
        }
        let haze = atmosphere_light(c, i.radius, i.colour, i.sun, i.density, i.absorption, i.glow,
            blue_daylight, ray, near, end, 12u);
        if (i.skin <= -3.0) {
            let weather = cloud_layer(air, ray, near, end, ground, haze);
            let lamps = skins[u32(-i.skin - 3.0) + 5u].rgb;
            if (inside && any(lamps > vec3<f32>(0.0))) {
                // The settlements' glow, brightest low over the horizon.
                let elevation = dot(ray, -normalize(c));
                let dome = lamps * exp(-max(elevation, 0.0) * 13.0);
                // Only as much cover as the glow is bright, so it adds to the sky
                // and leaves the stars behind it.
                let cover = max(weather.a, min(max(dome.r, max(dome.g, dome.b)), 1.0));
                return vec4<f32>((weather.rgb * weather.a + dome) / max(cover, 0.0001),
                    cover * ground_weight);
            }
            return vec4<f32>(weather.rgb, weather.a * ground_weight);
        }
        return vec4<f32>(haze.rgb, haze.a * ground_weight);
    }
    // Near the limb a ray that meets the ground blends towards one that misses it, so the
    // terrain's own outline (which is not quite this sphere) shows no seam.
    let edge = select(0.0, smoothstep(i.radius * 0.94, i.radius, sqrt(low2)), ground);
    if (i.skin >= 0.0) {
        // FFED3D's shading, where its sphere shows: the far side, not over the planet's disc.
        // From inside the atmosphere the whole far ground lies within the limb zone; the terrain
        // (hazed by distance) and its backing show there, not this ring.
        if (ground && (edge <= 0.0 || inside)) {
            discard;
        }
        let shaded = peterson(u32(i.skin), d, c, far, i.radius, i.sun);
        return vec4<f32>(shaded.rgb, shaded.a * select(1.0, edge, ground));
    }
    let path = mix(max(end - near, 0.0), max(far - near, 0.0), edge);
    // The longest path that misses the planet: a ray grazing the surface.
    let longest = 2.0 * sqrt(max(1.0 - r2, 1.0e-6));
    // 0 at the shell's edge, 1 at the surface: the haze is densest low down.
    let depth = clamp((1.0 - sqrt(low2)) / max(1.0 - i.radius, 1.0e-4), 0.0, 1.0);
    var thickness = path / longest * (0.35 + 0.65 * depth);
    // The original already mixes the haze into the ground's colours by distance (F1840), so
    // over the surface the shell only deepens it towards the limb.
    thickness = mix(thickness, thickness * thickness * 1.5, select(0.0, 1.0 - edge, ground));
    let alpha = 1.0 - exp(-4.0 * i.density * thickness);
    // The original's ring is the haze colour all the way round, with the star's light added on
    // the side facing it (F1879); here the light brightens the haze where the ray runs through
    // it, with a little forward glow round the star.
    let middle = normalize(d * (0.5 * (near + end)) - c);
    let lit = clamp(dot(middle, i.sun) * 1.4 + 0.3, 0.0, 1.0);
    let glow = pow(max(dot(d, i.sun), 0.0), 16.0) * 0.5;
    let colour = i.colour * (0.7 + 0.5 * lit) + i.glow * glow;
    return vec4<f32>(min(colour, vec3<f32>(1.0)), alpha);
}

struct BackOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@group(0) @binding(1) var back_texture: texture_2d<f32>;
@group(0) @binding(2) var back_sampler: sampler;

@vertex
fn vs_back(@builtin(vertex_index) index: u32) -> BackOut {
    // One triangle covering the picture.
    let x = f32((index << 1u) & 2u);
    let y = f32(index & 2u);
    var out: BackOut;
    out.position = vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
    out.uv = vec2<f32>(x, y);
    return out;
}

@fragment
fn fs_back(i: BackOut) -> @location(0) vec4<f32> {
    return textureSample(back_texture, back_sampler, i.uv);
}

// Three-dimensional value noise. The hash is an integer one (PCG) of the lattice point, which
// stays exact at any distance from the origin.
fn pcg(x: u32) -> u32 {
    let v = x * 747796405u + 2891336453u;
    let w = ((v >> ((v >> 28u) + 4u)) ^ v) * 277803737u;
    return (w >> 22u) ^ w;
}
fn hash_cell(p: vec3<f32>, salt: u32) -> f32 {
    let i = vec3<i32>(floor(p));
    let h = pcg(bitcast<u32>(i.x) ^ pcg(bitcast<u32>(i.y) ^ pcg(bitcast<u32>(i.z) ^ salt)));
    return f32(h) / 4294967295.0;
}
fn hash3(p: vec3<f32>) -> f32 {
    return hash_cell(p, 0u);
}
fn noise3(p: vec3<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let w = f * f * (3.0 - 2.0 * f);
    let a = mix(hash3(i), hash3(i + vec3<f32>(1.0, 0.0, 0.0)), w.x);
    let b = mix(hash3(i + vec3<f32>(0.0, 1.0, 0.0)), hash3(i + vec3<f32>(1.0, 1.0, 0.0)), w.x);
    let c = mix(hash3(i + vec3<f32>(0.0, 0.0, 1.0)), hash3(i + vec3<f32>(1.0, 0.0, 1.0)), w.x);
    let d = mix(hash3(i + vec3<f32>(0.0, 1.0, 1.0)), hash3(i + vec3<f32>(1.0, 1.0, 1.0)), w.x);
    return mix(mix(a, b, w.y), mix(c, d, w.y), w.z);
}
"#;

struct Targets {
    width: u32,
    height: u32,
    /// The size the 3-D view is drawn at (the picture's, supersampled).
    inner: (u32, u32),
    colour: wgpu::Texture,
    resolved: wgpu::Texture,
    /// The bloom's two quarter-size buffers and the picture with the glow added.
    glow: [wgpu::Texture; 2],
    bloomed: wgpu::Texture,
    /// The temporal filter's two pictures (last frame's and this one's), when it runs.
    history: Option<[wgpu::Texture; 2]>,
    depth: wgpu::Texture,
    readback: wgpu::Buffer,
    padded_row: u32,
}

/// The GPU, its pipelines and the picture's buffers (kept between frames).
struct BackgroundTexture {
    image: Image,
    key: Option<u32>,
    view: wgpu::TextureView,
}

/// A GPU buffer kept from frame to frame and refilled in place. A steady scene
/// stops allocating a fresh buffer for every draw list every frame; it only grows
/// when the frame's data outgrows it.
pub(crate) struct FrameBuffer {
    label: &'static str,
    usage: wgpu::BufferUsages,
    buffer: Option<wgpu::Buffer>,
    capacity: u64,
    /// How many bytes of the buffer the last upload wrote.
    written: u64,
}

impl FrameBuffer {
    pub(crate) fn new(label: &'static str, usage: wgpu::BufferUsages) -> Self {
        Self {
            label,
            usage,
            buffer: None,
            capacity: 0,
            written: 0,
        }
    }

    /// The capacity to hold `needed` bytes: the data rounded to a copy
    /// alignment, or half again the old room when that is more.
    fn grown(capacity: u64, needed: u64) -> u64 {
        let rounded = needed.next_multiple_of(4096).max(4096);
        rounded.max(capacity + capacity / 2)
    }

    /// The last upload as a binding of exactly its own size. Shaders that read
    /// `arrayLength` of a buffer must be bound this way, not to the whole kept
    /// buffer, whose spare room would be counted as elements.
    pub(crate) fn binding(&self) -> Option<wgpu::BindingResource<'_>> {
        let buffer = self.buffer.as_ref()?;
        Some(wgpu::BindingResource::Buffer(wgpu::BufferBinding {
            buffer,
            offset: 0,
            size: wgpu::BufferSize::new(self.written),
        }))
    }

    /// Write `data` into the kept buffer (growing it if needed) and return it.
    /// Empty data uploads nothing. Writes are ordered on the queue, so a buffer
    /// still read by an earlier frame is not overwritten before it is done.
    pub(crate) fn upload(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        data: &[u8],
    ) -> Option<&wgpu::Buffer> {
        if data.is_empty() {
            return None;
        }
        let needed = data.len() as u64;
        if needed > self.capacity {
            let capacity = Self::grown(self.capacity, needed);
            self.buffer = Some(device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(self.label),
                size: capacity,
                usage: self.usage | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
            self.capacity = capacity;
        }
        let buffer = self.buffer.as_ref()?;
        queue.write_buffer(buffer, 0, data);
        self.written = needed;
        Some(buffer)
    }
}

/// The per-frame buffers [`Renderer::encode_scene`] refills: one for each kind
/// of draw list, kept between frames.
struct FrameBuffers {
    uniforms: FrameBuffer,
    palettes: FrameBuffer,
    lights: FrameBuffer,
    skins: FrameBuffer,
    vertices: FrameBuffer,
    lines: FrameBuffer,
    sprites: FrameBuffer,
    flames: FrameBuffer,
    volumes: FrameBuffer,
    sparks: FrameBuffer,
    shells: FrameBuffer,
    meshes: FrameBuffer,
    shadows: FrameBuffer,
    taa: FrameBuffer,
    /// The vertices packed for the frame, kept so that a busy frame's tens of megabytes are
    /// not allocated, and every page of them touched afresh, each time.
    vertex_scratch: Vec<Vertex>,
}

impl FrameBuffers {
    fn new() -> Self {
        use wgpu::BufferUsages as Usage;
        Self {
            uniforms: FrameBuffer::new("uniforms", Usage::UNIFORM),
            palettes: FrameBuffer::new("palettes", Usage::STORAGE),
            lights: FrameBuffer::new("lights", Usage::STORAGE),
            skins: FrameBuffer::new("atmosphere skins", Usage::STORAGE),
            vertices: FrameBuffer::new("vertices", Usage::VERTEX),
            lines: FrameBuffer::new("lines", Usage::VERTEX),
            sprites: FrameBuffer::new("sprites", Usage::VERTEX),
            flames: FrameBuffer::new("flames", Usage::VERTEX),
            volumes: FrameBuffer::new("volumes", Usage::VERTEX),
            sparks: FrameBuffer::new("sparks", Usage::VERTEX),
            shells: FrameBuffer::new("atmospheres", Usage::VERTEX),
            meshes: FrameBuffer::new("mesh instances", Usage::VERTEX),
            shadows: FrameBuffer::new("solar shadow casters", Usage::VERTEX),
            taa: FrameBuffer::new("temporal uniforms", Usage::UNIFORM),
            vertex_scratch: Vec::new(),
        }
    }
}

impl Default for FrameBuffers {
    fn default() -> Self {
        Self::new()
    }
}

pub struct Renderer {
    lost: std::sync::Arc<std::sync::atomic::AtomicBool>,
    instance: wgpu::Instance,
    adapter_handle: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
    layout: wgpu::BindGroupLayout,
    triangles: wgpu::RenderPipeline,
    retained: wgpu::RenderPipeline,
    pools: wgpu::RenderPipeline,
    tracks: wgpu::RenderPipeline,
    retained_shadow: wgpu::RenderPipeline,
    city_streaming: bool,
    /// Big maps resampled on worker threads while streaming.
    preparer: prepare::Preparer,
    /// What the pipelines and targets were built for (the samples the card allows).
    quality: Quality,
    shadow_uniforms: wgpu::BindGroupLayout,
    meshes: std::collections::HashMap<usize, CachedMesh>,
    mesh_indices: std::collections::HashMap<(usize, usize), wgpu::Buffer>,
    lines: wgpu::RenderPipeline,
    background: wgpu::RenderPipeline,
    space: space::Space,
    sprites: wgpu::RenderPipeline,
    flames: wgpu::RenderPipeline,
    /// Flames with body: the flames' shaders, blended over what lies behind.
    bodies: wgpu::RenderPipeline,
    volumes: wgpu::RenderPipeline,
    sparks: wgpu::RenderPipeline,
    /// The fire flipbook's frames for the volume shader.
    fire_frames: wgpu::BindGroup,
    shells: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
    surface_sampler: wgpu::Sampler,

    shadow_pipeline: wgpu::RenderPipeline,
    shadow_depth: wgpu::TextureView,
    shadow_filter: wgpu::Sampler,
    post_layout: wgpu::BindGroupLayout,
    bright: wgpu::RenderPipeline,
    blur: wgpu::RenderPipeline,
    combine: wgpu::RenderPipeline,
    /// The temporal filter's bindings and pipeline, and its history state.
    taa_layout: wgpu::BindGroupLayout,
    taa: wgpu::RenderPipeline,
    taa_index: usize,
    taa_valid: bool,
    reprojection: Option<Reprojection>,
    /// The temporal filter's sub-pixel projection shift this frame (NDC units), the
    /// last frame's, and how far into the sample sequence it is.
    jitter: [f32; 2],
    previous_jitter: [f32; 2],
    jitter_index: u32,
    /// The GPU array the scenes' maps are kept in between frames.
    face_maps: Option<FaceMaps>,
    background_texture: Option<BackgroundTexture>,
    /// The full-colour textures' GPU array (FFED3D's art), like `face_maps`.
    colour_maps: Option<FaceMaps>,
    large_maps: large_maps::LargeMaps,
    fine_maps: large_maps::FineMaps,
    screens: screens::Screens,
    targets: Option<Targets>,
    /// The draw lists' buffers, refilled each frame instead of reallocated.
    frame: FrameBuffers,
    /// GPU time by stage, only under `FFE_PROFILE_MODERN` on an adapter that can.
    gpu_timer: Option<gpu_timer::GpuTimer>,
    /// How the picture is brought to the screen's range (off unless asked for).
    grade: Grade,
    /// The eye's adaptation, a multiplier on the grade's exposure, and when it last moved.
    eye: f32,
    eye_time: Option<std::time::Instant>,
    exposure_meter: Option<exposure::Meter>,
    /// The adapter's name, for the options page and the logs.
    pub adapter: String,
}

type ShadowMap = ([[f32; 4]; 3], Vec<[f32; 3]>);

/// The `index`th point of the Halton sequence in `base`, in 0..1 (index from 1): the
/// low-discrepancy sub-pixel offsets the temporal filter samples with.
fn halton(mut index: u32, base: u32) -> f32 {
    let (mut fraction, mut result) = (1.0_f32, 0.0_f32);
    while index > 0 {
        fraction /= base as f32;
        result += fraction * (index % base) as f32;
        index /= base;
    }
    result
}

/// Fit one sun-facing map around nearby geometry. Terrain can cast across
/// that footprint, while the rest of the planet keeps its existing lighting.
/// Whether a mesh of a planet's own batch shades its surface: the terrain
/// tiles (indexed) and the standing things of a town, not the paving and lamp
/// pools that lie flat on it.
fn casts_on_ground(mesh: &MeshInstance) -> bool {
    mesh.indices.is_some()
        || mesh
            .mesh
            .vertices
            .first()
            .is_some_and(|v| v.landscape == CITY_FACADE || v.landscape == CITY_PROP)
}

fn solar_shadow(scene: &Scene, shadow_size: u32) -> Option<ShadowMap> {
    let dot = |a: [f32; 3], b: [f32; 3]| a.into_iter().zip(b).map(|(a, b)| a * b).sum::<f32>();
    let cross = |a: [f32; 3], b: [f32; 3]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let unit = |v: [f32; 3]| {
        let length = dot(v, v).sqrt();
        (length.is_finite() && length > 1.0e-6).then(|| v.map(|p| p / length))
    };
    let z = unit(scene.shadow_sun?.map(|p| -p))?;
    let (north, east) = scene
        .surface_shadow
        .map_or(([0.0, 1.0, 0.0], [1.0, 0.0, 0.0]), |view| {
            (view.north, view.east)
        });
    let up = if dot(z, north).abs() < 0.97 {
        north
    } else {
        east
    };
    let x = unit(cross(up, z))?;
    let basis = [x, cross(z, x), z];
    let mut near = [f32::INFINITY; 3];
    let mut far = [f32::NEG_INFINITY; 3];
    let mut casters = Vec::new();
    let mut retained_casters = false;
    for batch in &scene.batches {
        // Terrain joins the depth pass only with a body-fixed surface map.
        if batch.shadow_scale <= 0.0 {
            retained_casters |= scene.surface_shadow.is_some()
                && batch.shadow_scale < 0.0
                && batch.meshes.iter().any(casts_on_ground);
            continue;
        }
        for mesh in &batch.meshes {
            retained_casters = true;
            let corners = std::array::from_fn::<_, 8, _>(|i| {
                let p = std::array::from_fn(|k| mesh.mesh.bounds[(i >> k) & 1][k]);
                mesh.point(p).map(|p| p * batch.shadow_scale)
            });
            if corners.iter().flatten().all(|p| p.abs() < 8.0e6) {
                for point in corners {
                    for k in 0..3 {
                        let p = dot(basis[k], point);
                        near[k] = near[k].min(p);
                        far[k] = far[k].max(p);
                    }
                }
            }
        }
        // A port's flat paving (slabs, banks, paint, numbers: the faces lifted by a pad
        // depth) lies on the ground it would shade, and its edges are smaller than a
        // texel of the map: it receives shadow but does not cast it.
        let visible = batch.triangles.iter().filter_map(|face| {
            (face.fire.is_none()
                && face.colours.iter().all(|c| c[3] >= 0.98)
                && face.texture.is_none_or(|texture| texture.field[0] <= 0.0))
            .then_some(face.positions)
        });
        for face in visible.chain(batch.shadow_geometry.iter().copied()) {
            let points = face.map(|v| v.map(|p| p * batch.shadow_scale));
            if points.iter().flatten().any(|v| !v.is_finite()) {
                continue;
            }
            let view = points.map(|v| basis.map(|axis| dot(axis, v)));
            if batch.shadow_scale > 0.0 && points.iter().flatten().all(|p| p.abs() < 8.0e6) {
                for p in view {
                    for k in 0..3 {
                        near[k] = near[k].min(p[k]);
                        far[k] = far[k].max(p[k]);
                    }
                }
            }
            casters.push(view);
        }
    }
    if scene.surface_shadow.is_none() && !near[0].is_finite() {
        return None;
    }
    let half = if scene.surface_shadow.is_some() {
        near[2] = 0.0;
        far[2] = 0.0;
        1_200_000.0
    } else {
        ((far[0] - near[0]).max(far[1] - near[1]) * 0.66).max(1000.0)
    };
    let texel = 2.0 * half / shadow_size as f32;
    for k in 0..2 {
        let middle = if let Some(view) = scene.surface_shadow {
            let phase: f64 = view
                .origin
                .into_iter()
                .zip(basis[k])
                .map(|(p, axis)| p * f64::from(axis))
                .sum();
            (phase - (phase / f64::from(texel)).round() * f64::from(texel)) as f32
        } else {
            (((near[k] + far[k]) * 0.5) / texel).round() * texel
        };
        near[k] = middle - half;
        far[k] = middle + half;
    }
    // Leave room for terrain above the receivers and a long shadow beyond them.
    near[2] -= half * 6.0;
    far[2] += half * 10.0;
    let scale = [1.0 / half, 1.0 / half, 1.0 / (far[2] - near[2])];
    let offset = [
        -1.0 - near[0] * scale[0],
        -1.0 - near[1] * scale[1],
        -near[2] * scale[2],
    ];
    let rows = std::array::from_fn(|k| {
        let [x, y, z] = basis[k].map(|p| p * scale[k]);
        [x, y, z, offset[k]]
    });
    let points: Vec<_> = casters
        .into_iter()
        .filter(|face| {
            (0..3).all(|k| {
                !face.iter().all(|p| p[k] < near[k]) && !face.iter().all(|p| p[k] > far[k])
            })
        })
        .flatten()
        .map(|p| std::array::from_fn(|k| p[k] * scale[k] + offset[k]))
        .collect();
    (retained_casters || !points.is_empty()).then_some((rows, points))
}

/// A flag the graphics driver raises when the device is gone (a driver reset or
/// update, a GPU unplugged or switched away). Nothing drawn with it will appear.
pub fn watch_for_loss(device: &wgpu::Device) -> std::sync::Arc<std::sync::atomic::AtomicBool> {
    use std::sync::atomic::{AtomicBool, Ordering};
    let lost = std::sync::Arc::new(AtomicBool::new(false));
    let raised = lost.clone();
    device.set_device_lost_callback(move |_, _| raised.store(true, Ordering::Relaxed));
    lost
}

/// The graphics interfaces to try, in order: Vulkan, which the renderer is
/// developed on, then the platform's own. `FFE_BACKEND=vulkan` or `dx12` tries
/// only that one.
fn backend_order(forced: Option<&str>) -> &'static [wgpu::Backends] {
    match forced {
        Some("vulkan") => &[wgpu::Backends::VULKAN],
        Some("dx12") => &[wgpu::Backends::DX12],
        _ => &[
            wgpu::Backends::VULKAN,
            wgpu::Backends::DX12,
            wgpu::Backends::METAL,
        ],
    }
}

fn open_adapter() -> Result<(wgpu::Instance, wgpu::Adapter), String> {
    let forced = std::env::var("FFE_BACKEND").ok();
    let order = backend_order(forced.as_deref());
    let mut problems = Vec::new();
    for &backends in order {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let found = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }));
        match found {
            // A software stand-in for DirectX draws far too slowly to play on.
            Ok(adapter)
                if backends == wgpu::Backends::DX12
                    && forced.is_none()
                    && adapter.get_info().device_type == wgpu::DeviceType::Cpu =>
            {
                problems.push("DirectX 12 has only a software adapter".to_owned());
            }
            Ok(adapter) => return Ok((instance, adapter)),
            Err(error) => problems.push(format!("{backends:?}: {error}")),
        }
    }
    Err(format!("No usable GPU adapter ({})", problems.join("; ")))
}

impl Renderer {
    /// Open the GPU. An error (no adapter, no device) leaves the caller to show its classic
    /// picture instead.
    pub fn new() -> Result<Self, String> {
        Self::with_quality(Quality::default())
    }

    /// As [`Renderer::new`], at the given cost. The quality is fixed for the renderer's life: a
    /// change needs a new renderer.
    pub fn with_quality(quality: Quality) -> Result<Self, String> {
        let (instance, adapter) = open_adapter()?;
        let mut quality = quality.clamped();
        // Only 1 and 4 samples are always allowed; others need the adapter's own format
        // features, which a device must ask for. Multisampling the card cannot do on the
        // picture's formats is stepped down.
        let specific = wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES;
        let can_ask = adapter.features().contains(specific);
        while quality.samples > 1
            && (quality.samples != 4 && !can_ask
                || [SCENE_FORMAT, DEPTH_FORMAT].into_iter().any(|format| {
                    !adapter
                        .get_texture_format_features(format)
                        .flags
                        .sample_count_supported(quality.samples)
                }))
        {
            quality.samples /= 2;
        }
        let info = adapter.get_info();
        let name = format!("{} ({:?})", info.name, info.backend);
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("ffe-render"),
            required_features: gpu_timer::GpuTimer::features(&adapter)
                | if quality.samples == 2 {
                    specific
                } else {
                    wgpu::Features::empty()
                },
            ..Default::default()
        }))
        .map_err(|error| format!("No GPU device: {error}"))?;
        let gpu_timer = gpu_timer::GpuTimer::new(&device);
        let lost = watch_for_loss(&device);
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("ffe-render shaders"),
            source: wgpu::ShaderSource::Wgsl(
                [SHADER, streetlights::WGSL]
                    .concat()
                    .replace("LARGE_BASE_LAYER", &LARGE_BASE.to_string())
                    .into(),
            ),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ffe-render bindings"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 7,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 6,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 8,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 9,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 10,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 11,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 12,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 13,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 14,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("ffe-render layout"),
            bind_group_layouts: &[Some(&layout)],
            ..Default::default()
        });
        // The fire flipbook's frames, beside the scene's own bindings.
        let fire_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("fire frames layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let volume_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("volume layout"),
                bind_group_layouts: &[Some(&layout), Some(&fire_layout)],
                ..Default::default()
            });
        let vertex_layout = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<Vertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &wgpu::vertex_attr_array![
                0 => Float32x3,
                1 => Float32x4,
                2 => Float32,
                3 => Float32x2,
                4 => Float32,
                5 => Float32,
                6 => Float32x3,
                7 => Float32,
                8 => Float32,
                9 => Float32,
                10 => Float32,
                11 => Float32x4,
                12 => Float32,
                13 => Float32,
                14 => Float32
            ],
        };
        let depth = |write: bool, compare: wgpu::CompareFunction| wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(write),
            depth_compare: Some(compare),
            stencil: Default::default(),
            bias: Default::default(),
        };
        let multisample = wgpu::MultisampleState {
            count: quality.samples,
            ..Default::default()
        };
        let target = [Some(wgpu::ColorTargetState {
            format: SCENE_FORMAT,
            blend: Some(wgpu::BlendState::ALPHA_BLENDING),
            write_mask: wgpu::ColorWrites::ALL,
        })];
        let mesh_layout = [
            Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<MeshVertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &wgpu::vertex_attr_array![
                    0 => Float32x3, 1 => Float32, 2 => Float32x3, 3 => Float32x2, 4 => Float32x4,
                    11 => Float32, 13 => Float32, 14 => Float32x3
                ],
            }),
            Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<MeshDraw>() as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &wgpu::vertex_attr_array![
                    5 => Float32x4, 6 => Float32x4, 7 => Float32x4,
                    8 => Float32x4, 9 => Float32x4, 10 => Float32x4, 12 => Float32, 15 => Float32
                ],
            }),
        ];
        let scene_pipeline = |entry, label, buffers: &[Option<wgpu::VertexBufferLayout<'_>>]| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    buffers,
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    // The original culls hidden faces by their normals before they reach us.
                    cull_mode: None,
                    ..Default::default()
                },
                // Nearer is larger with reversed-Z.
                depth_stencil: Some(depth(true, wgpu::CompareFunction::GreaterEqual)),
                multisample,
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs_scene"),
                    compilation_options: Default::default(),
                    targets: &target,
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let triangles = scene_pipeline("vs_scene", "triangles", &[Some(vertex_layout)]);
        let retained = scene_pipeline("vs_retained", "retained meshes", &mesh_layout);
        // Tracks multiply the ground they are worn into.
        let tracks = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("ground tracks"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_retained"),
                compilation_options: Default::default(),
                buffers: &mesh_layout,
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(depth(false, wgpu::CompareFunction::GreaterEqual)),
            multisample,
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_track"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: SCENE_FORMAT,
                    blend: Some(wgpu::BlendState {
                        color: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::Dst,
                            dst_factor: wgpu::BlendFactor::Zero,
                            operation: wgpu::BlendOperation::Add,
                        },
                        alpha: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::Zero,
                            dst_factor: wgpu::BlendFactor::One,
                            operation: wgpu::BlendOperation::Add,
                        },
                    }),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        // Lamp pools add their light to what is already drawn.
        let pools = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("lamp pools"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_retained"),
                compilation_options: Default::default(),
                buffers: &mesh_layout,
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(depth(false, wgpu::CompareFunction::GreaterEqual)),
            multisample,
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_pool"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: SCENE_FORMAT,
                    blend: Some(wgpu::BlendState {
                        color: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::One,
                            dst_factor: wgpu::BlendFactor::One,
                            operation: wgpu::BlendOperation::Add,
                        },
                        alpha: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::Zero,
                            dst_factor: wgpu::BlendFactor::One,
                            operation: wgpu::BlendOperation::Add,
                        },
                    }),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let wide_layout = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<WideLine>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &wgpu::vertex_attr_array![
                0 => Float32x3,
                1 => Float32,
                2 => Float32x3,
                3 => Float32,
                4 => Float32x4,
                5 => Float32
            ],
        };
        let lines = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("lines"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_wide"),
                compilation_options: Default::default(),
                buffers: &[Some(wide_layout)],
            },
            primitive: Default::default(),
            // Tested against the batch's faces; lines do not hide each other.
            depth_stencil: Some(depth(false, wgpu::CompareFunction::GreaterEqual)),
            multisample,
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_wide"),
                compilation_options: Default::default(),
                targets: &target,
            }),
            multiview_mask: None,
            cache: None,
        });
        let background = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("background"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_back"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: Some(depth(false, wgpu::CompareFunction::Always)),
            multisample,
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_back"),
                compilation_options: Default::default(),
                targets: &target,
            }),
            multiview_mask: None,
            cache: None,
        });
        let space = space::Space::new(
            &device,
            &target,
            depth(false, wgpu::CompareFunction::Always),
            multisample,
        );
        let shell_layout = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<Shell>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &wgpu::vertex_attr_array![
                0 => Float32x3,
                1 => Float32,
                2 => Float32x3,
                3 => Float32,
                4 => Float32x3,
                5 => Float32x3,
                6 => Float32,
                7 => Uint32,
                8 => Float32x3
            ],
        };
        let sprite_layout = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<SpriteVertex>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &wgpu::vertex_attr_array![
                0 => Float32x3,
                1 => Float32,
                2 => Float32x3,
                3 => Float32,
                4 => Float32x3,
                5 => Float32,
                6 => Float32,
                7 => Float32
            ],
        };
        // Glows add their light to what lies behind them.
        let additive = [Some(wgpu::ColorTargetState {
            format: SCENE_FORMAT,
            blend: Some(wgpu::BlendState {
                color: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::SrcAlpha,
                    dst_factor: wgpu::BlendFactor::One,
                    operation: wgpu::BlendOperation::Add,
                },
                alpha: wgpu::BlendComponent::OVER,
            }),
            write_mask: wgpu::ColorWrites::ALL,
        })];
        let sprites = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("sprites"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_sprite"),
                compilation_options: Default::default(),
                buffers: &[Some(sprite_layout)],
            },
            primitive: Default::default(),
            // Tested against the batch's faces, without hiding each other.
            depth_stencil: Some(depth(false, wgpu::CompareFunction::GreaterEqual)),
            multisample,
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_sprite"),
                compilation_options: Default::default(),
                targets: &additive,
            }),
            multiview_mask: None,
            cache: None,
        });
        let flame_layout = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<FlameVertex>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &wgpu::vertex_attr_array![
                0 => Float32x3,
                1 => Float32,
                2 => Float32x3,
                3 => Float32,
                4 => Float32x3,
                5 => Float32,
                6 => Float32x3,
                7 => Float32,
                8 => Float32,
                9 => Float32,
                10 => Float32,
                11 => Float32,
                12 => Float32
            ],
        };
        let flame_pipeline = |label: &str, targets: &[Option<wgpu::ColorTargetState>]| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs_flame"),
                    compilation_options: Default::default(),
                    buffers: &[Some(flame_layout.clone())],
                },
                primitive: Default::default(),
                depth_stencil: Some(depth(false, wgpu::CompareFunction::GreaterEqual)),
                multisample,
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs_flame"),
                    compilation_options: Default::default(),
                    targets,
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let flames = flame_pipeline("flames", &additive);
        let bodies = flame_pipeline("flames with body", &target);
        let volumes = volumes::pipeline(
            &device,
            &volume_pipeline_layout,
            SCENE_FORMAT,
            depth(false, wgpu::CompareFunction::GreaterEqual),
            multisample,
        );
        let spark_layout = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<SparkVertex>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &wgpu::vertex_attr_array![
                0 => Float32x3, 1 => Float32, 2 => Float32x3, 3 => Float32,
                4 => Uint32, 5 => Uint32, 6 => Float32, 7 => Float32,
                8 => Float32x3, 9 => Float32
            ],
        };
        let sparks = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("sparks"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_sparks"),
                compilation_options: Default::default(),
                buffers: &[Some(spark_layout)],
            },
            primitive: Default::default(),
            depth_stencil: Some(depth(false, wgpu::CompareFunction::GreaterEqual)),
            multisample,
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_sparks"),
                compilation_options: Default::default(),
                targets: &additive,
            }),
            multiview_mask: None,
            cache: None,
        });
        let shells = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("atmospheres"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_shell"),
                compilation_options: Default::default(),
                buffers: &[Some(shell_layout)],
            },
            primitive: Default::default(),
            depth_stencil: Some(depth(false, wgpu::CompareFunction::Always)),
            multisample,
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_shell"),
                compilation_options: Default::default(),
                targets: &target,
            }),
            multiview_mask: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("background sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let surface_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("tiled surface sampler"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let post_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("ffe-render bloom"),
            source: wgpu::ShaderSource::Wgsl(POST.into()),
        });
        let picture = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let post_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("bloom bindings"),
            entries: &[
                picture(0),
                picture(1),
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let post_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("bloom layout"),
            bind_group_layouts: &[Some(&post_layout)],
            ..Default::default()
        });
        let post_pipeline = |entry: &str, format: wgpu::TextureFormat| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(entry),
                layout: Some(&post_pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &post_module,
                    entry_point: Some("vs_full"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &post_module,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let (bright, blur, combine) = (
            post_pipeline("fs_bright", SCENE_FORMAT),
            post_pipeline("fs_blur", SCENE_FORMAT),
            post_pipeline("fs_combine", COLOUR_FORMAT),
        );
        // The temporal filter: the resolved picture, last frame's result, the depth the
        // eye's movement is read from, and its own uniforms.
        let taa_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("temporal layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: true,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let taa_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("temporal pipeline layout"),
            bind_group_layouts: &[Some(&taa_layout)],
            ..Default::default()
        });
        let taa_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("temporal shader"),
            source: wgpu::ShaderSource::Wgsl(TEMPORAL.into()),
        });
        let taa = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("temporal filter"),
            layout: Some(&taa_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &taa_module,
                entry_point: Some("vs_full"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &taa_module,
                entry_point: Some("fs_temporal"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: SCENE_FORMAT,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let shadow_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("solar shadow shader"),
            source: wgpu::ShaderSource::Wgsl(
                "@vertex fn main(@location(0) p: vec3<f32>) -> @builtin(position) vec4<f32> { return vec4<f32>(p, 1.0); }".into(),
            ),
        });
        let mut shadow_state = depth(true, wgpu::CompareFunction::Less);
        shadow_state.bias = wgpu::DepthBiasState {
            constant: 2,
            slope_scale: 1.4,
            clamp: 0.0,
        };
        let shadow_uniforms = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("retained shadow uniforms"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let shadow_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("retained shadow layout"),
            bind_group_layouts: &[Some(&shadow_uniforms)],
            immediate_size: 0,
        });
        let retained_shadow = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("retained shadow map"),
            layout: Some(&shadow_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_retained_shadow"),
                compilation_options: Default::default(),
                buffers: &mesh_layout,
            },
            primitive: Default::default(),
            depth_stencil: Some(shadow_state.clone()),
            multisample: Default::default(),
            fragment: None,
            multiview_mask: None,
            cache: None,
        });
        let shadow_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("solar shadow map"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &shadow_shader,
                entry_point: Some("main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: 12,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x3],
                })],
            },
            primitive: Default::default(),
            depth_stencil: Some(shadow_state),
            multisample: Default::default(),
            fragment: None,
            multiview_mask: None,
            cache: None,
        });
        let shadow_depth = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("solar shadow depth"),
                size: wgpu::Extent3d {
                    // A token map when shadows are off, which the shader never reads.
                    width: quality.shadow_size.max(16),
                    height: quality.shadow_size.max(16),
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: DEPTH_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
            .create_view(&Default::default());
        let shadow_filter = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("solar shadow filter"),
            compare: Some(wgpu::CompareFunction::LessEqual),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let large_maps = large_maps::LargeMaps::new(&device);
        let fine_maps = large_maps::FineMaps::new(&device);
        let screens = screens::Screens::new(&device);
        // The fire flipbook: generated frames in one array texture.
        let frames = volumes::flipbook();
        let fire_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("fire frames"),
            size: wgpu::Extent3d {
                width: volumes::FLIPBOOK_SIZE,
                height: volumes::FLIPBOOK_SIZE,
                depth_or_array_layers: volumes::FLIPBOOK_FRAMES,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &fire_texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &frames,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(volumes::FLIPBOOK_SIZE * 4),
                rows_per_image: Some(volumes::FLIPBOOK_SIZE),
            },
            wgpu::Extent3d {
                width: volumes::FLIPBOOK_SIZE,
                height: volumes::FLIPBOOK_SIZE,
                depth_or_array_layers: volumes::FLIPBOOK_FRAMES,
            },
        );
        let fire_view = fire_texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        let fire_frames = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("fire frames"),
            layout: &fire_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&fire_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
            ],
        });
        Ok(Self {
            screens,
            lost,
            instance,
            adapter_handle: adapter,
            shadow_pipeline,
            retained,
            pools,
            tracks,
            retained_shadow,
            city_streaming: false,
            preparer: Default::default(),
            quality,
            shadow_uniforms,
            meshes: Default::default(),
            mesh_indices: Default::default(),
            shadow_depth,
            shadow_filter,
            post_layout,
            bright,
            blur,
            combine,
            taa_layout,
            taa,
            taa_index: 0,
            taa_valid: false,
            reprojection: None,
            jitter: [0.0; 2],
            previous_jitter: [0.0; 2],
            jitter_index: 0,
            device,
            queue,
            layout,
            triangles,
            lines,
            background,
            space,
            sprites,
            flames,
            bodies,
            volumes,
            sparks,
            fire_frames,
            shells,
            sampler,
            surface_sampler,
            face_maps: None,
            background_texture: None,
            colour_maps: None,
            large_maps,
            fine_maps,
            targets: None,
            frame: FrameBuffers::new(),
            gpu_timer,
            grade: Grade::default(),
            eye: 1.0,
            eye_time: None,
            exposure_meter: None,
            adapter: name,
        })
    }

    /// Choose how pictures are brought to the screen's range from now on.
    /// Whether city art may arrive over the next few frames, as it should in a window, or must
    /// all be in the next frame, as a still picture needs (the default).
    pub fn stream_city_art(&mut self, streaming: bool) {
        self.city_streaming = streaming;
    }

    /// What this renderer was built for, with any step the card made (fewer samples).
    pub fn quality(&self) -> Quality {
        self.quality
    }

    pub fn set_grade(&mut self, grade: Grade) {
        if grade != self.grade {
            self.grade = grade;
            self.eye = 1.0;
            self.eye_time = None;
            self.exposure_meter = None;
        }
    }

    /// Tell the temporal filter how the eye moved since the last frame (or `None` when there
    /// is no meaningful history: another screen, a cut, the first frame).
    pub fn set_reprojection(&mut self, reprojection: Option<Reprojection>) {
        self.reprojection = reprojection;
    }

    fn targets(&mut self, width: u32, height: u32, inner: (u32, u32)) -> &Targets {
        if self
            .targets
            .as_ref()
            .is_none_or(|t| t.width != width || t.height != height || t.inner != inner)
        {
            self.taa_valid = false;
            self.taa_index = 0;
            let sized = |size: (u32, u32), samples: u32, format, usage, label| {
                self.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width: size.0,
                        height: size.1,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: samples,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage,
                    view_formats: &[],
                })
            };
            let texture =
                |samples: u32, format, usage, label| sized(inner, samples, format, usage, label);
            let padded_row = (width * 4).div_ceil(256) * 256;
            self.targets = Some(Targets {
                width,
                height,
                inner,
                // Without multisampling the picture is drawn straight into `resolved`, and this
                // is a placeholder.
                colour: sized(
                    if self.quality.samples > 1 {
                        inner
                    } else {
                        (1, 1)
                    },
                    self.quality.samples,
                    SCENE_FORMAT,
                    wgpu::TextureUsages::RENDER_ATTACHMENT,
                    "colour",
                ),
                resolved: texture(
                    1,
                    SCENE_FORMAT,
                    wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::COPY_SRC
                        | wgpu::TextureUsages::TEXTURE_BINDING,
                    "resolved",
                ),
                glow: ["glow a", "glow b"].map(|label| {
                    self.device.create_texture(&wgpu::TextureDescriptor {
                        label: Some(label),
                        size: wgpu::Extent3d {
                            width: inner.0.div_ceil(4),
                            height: inner.1.div_ceil(4),
                            depth_or_array_layers: 1,
                        },
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: SCENE_FORMAT,
                        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                            | wgpu::TextureUsages::TEXTURE_BINDING,
                        view_formats: &[],
                    })
                }),
                bloomed: sized(
                    (width, height),
                    1,
                    COLOUR_FORMAT,
                    wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::COPY_SRC
                        | wgpu::TextureUsages::TEXTURE_BINDING,
                    "bloomed",
                ),
                // The temporal filter works at the 3-D view's own size, so it is off when
                // the view is supersampled (its history would be a second full picture).
                history: (self.quality.taa && inner == (width, height)).then(|| {
                    ["history a", "history b"].map(|label| {
                        sized(
                            inner,
                            1,
                            SCENE_FORMAT,
                            wgpu::TextureUsages::RENDER_ATTACHMENT
                                | wgpu::TextureUsages::TEXTURE_BINDING
                                | wgpu::TextureUsages::COPY_SRC
                                | wgpu::TextureUsages::COPY_DST,
                            label,
                        )
                    })
                }),
                depth: texture(
                    self.quality.samples,
                    DEPTH_FORMAT,
                    wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                    "depth",
                ),
                readback: self.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("readback"),
                    size: u64::from(padded_row) * u64::from(height),
                    usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                    mapped_at_creation: false,
                }),
                padded_row,
            });
        }
        self.targets.as_ref().unwrap()
    }

    /// Draw the scene and return its picture (`0x00RRGGBB` words, `width * height`).
    pub fn render(&mut self, scene: &Scene) -> Result<Vec<u32>, String> {
        self.render_pixels(scene, false)
    }

    /// Draw an isolated model on transparent black and return straight-alpha pixels.
    pub fn render_overlay(&mut self, scene: &Scene) -> Result<Vec<u32>, String> {
        self.render_pixels(scene, true)
    }

    pub fn instance(&self) -> &wgpu::Instance {
        &self.instance
    }

    pub fn adapter_handle(&self) -> &wgpu::Adapter {
        &self.adapter_handle
    }

    /// The device is gone: drop this renderer and open another.
    pub fn lost(&self) -> bool {
        self.lost.load(std::sync::atomic::Ordering::Relaxed)
    }

    pub fn device(&self) -> &wgpu::Device {
        &self.device
    }

    pub fn queue(&self) -> &wgpu::Queue {
        &self.queue
    }

    /// Submit the scene and keep its output on the GPU for the window compositor.
    pub fn render_texture(&mut self, scene: &Scene) -> wgpu::TextureView {
        self.render_texture_inner(scene, false, true)
    }

    /// Keep a straight-alpha model preview on the GPU without metering the transparent cabin.
    pub fn render_overlay_texture(&mut self, scene: &Scene) -> wgpu::TextureView {
        self.render_texture_inner(scene, true, false)
    }

    /// Render display art into a separate texture that can be cached across scene draws.
    pub fn render_art_texture(&mut self, scene: &Scene) -> wgpu::TextureView {
        let scene_targets = self.targets.take();
        let art = self.render_texture_inner(scene, false, false);
        self.targets = scene_targets;
        art
    }

    fn render_texture_inner(
        &mut self,
        scene: &Scene,
        overlay: bool,
        meter_scene: bool,
    ) -> wgpu::TextureView {
        if meter_scene && self.grade.adapt {
            let meter = self
                .exposure_meter
                .get_or_insert_with(|| exposure::Meter::new(&self.device));
            if let Some(measured) = meter.measure(&self.device) {
                self.update_eye(measured);
            }
        }
        let mut encoder = self.encode_scene(scene, overlay);
        let view = self
            .targets
            .as_ref()
            .unwrap()
            .bloomed
            .create_view(&Default::default());
        let meter = self
            .exposure_meter
            .as_mut()
            .filter(|meter| meter_scene && meter.encode(&self.device, &mut encoder, &view));
        let finishing = std::time::Instant::now();
        let commands = encoder.finish();
        let finished = finishing.elapsed();
        self.queue.submit([commands]);
        if std::env::var_os("FFE_PROFILE_MODERN").is_some() {
            eprintln!(
                "MODERN submit finish {:.2} ms submit {:.2} ms",
                finished.as_secs_f64() * 1000.0,
                (finishing.elapsed() - finished).as_secs_f64() * 1000.0
            );
        }
        if let Some(timer) = &self.gpu_timer {
            timer.report(&self.device, self.queue.get_timestamp_period());
        }
        if let Some(meter) = meter {
            meter.map();
        }
        view
    }

    fn update_eye(&mut self, measured: Option<(f32, f32)>) {
        let now = std::time::Instant::now();
        let seconds = self
            .eye_time
            .map_or(0.0, |before| now.duration_since(before).as_secs_f32());
        self.eye_time = Some(now);
        self.eye = adapt_exposure(self.eye, measured, seconds);
    }

    fn encode_scene(&mut self, scene: &Scene, overlay: bool) -> wgpu::CommandEncoder {
        let encode_started = std::time::Instant::now();
        let (width, height) = (scene.width.max(1), scene.height.max(1));
        let supersample = if scene.supersample.is_finite() {
            scene.supersample.clamp(0.5, 2.0)
        } else {
            1.0
        };
        let inner = (
            (width as f32 * supersample).ceil() as u32,
            (height as f32 * supersample).ceil() as u32,
        );
        self.targets(width, height, inner);
        // The draw lists' buffers live in the renderer; take them for this frame
        // and put them back before returning.
        let mut frame = std::mem::take(&mut self.frame);
        let profiling = std::env::var_os("FFE_PROFILE_MODERN").is_some();
        UPLOAD_PROFILE.with(|p| p.set([0; 6]));
        let upload_started = profiling.then(std::time::Instant::now);
        let stage_start = encode_started;
        let targets_at = stage_start.elapsed().as_secs_f64() * 1000.0;
        let layers = self.upload_maps(&scene.maps);
        let maps_ms = upload_started.map(|t| t.elapsed().as_secs_f64() * 1000.0);
        let mut close_maps = close_colour_maps(scene);
        if self.quality.samples == 1 && self.quality.shadow_size == 0 {
            close_maps.retain(|&index| scene.colour_maps[index].id & SURFACE_DETAIL == 0);
        }
        let close_at = stage_start.elapsed().as_secs_f64() * 1000.0;
        let colour_started = profiling.then(std::time::Instant::now);
        let packed_maps = packed_detail_maps(scene);
        let colour_layers = self.upload_colour_maps(&scene.colour_maps, &close_maps, &packed_maps);
        if let (Some(maps), Some(started)) = (maps_ms, colour_started) {
            let [uploads, pixels, large, fine, faces, hits] = UPLOAD_PROFILE.with(|p| p.get());
            eprintln!(
                "MODERN uploads maps {maps:.2} ms colour {:.2} ms colour_maps {} uploads {uploads} (large {large} fine {fine} faces {faces} resident {hits}) resampled_px {pixels}",
                started.elapsed().as_secs_f64() * 1000.0,
                scene.colour_maps.len(),
            );
        }
        let uploaded_at = stage_start.elapsed().as_secs_f64() * 1000.0;
        let face_view = &self.face_maps.as_ref().unwrap().view;
        let colour_view = &self.colour_maps.as_ref().unwrap().view;
        let device = &self.device;
        let targets = self.targets.as_ref().unwrap();
        let shadow = (self.quality.shadow_size > 0)
            .then(|| solar_shadow(scene, self.quality.shadow_size))
            .flatten();
        let shadow_at = stage_start.elapsed().as_secs_f64() * 1000.0;
        let water = scene.water;
        let [r, g, b] = water.sky;
        let [x, y, z] = water.centre;
        let [rx, ry, rz] = water.rows.map(|[x, y, z]| [x, y, z, 0.0]);
        // The temporal filter supersamples by shifting the projection a fraction of
        // a pixel each frame; a still frame, or one without a history, keeps the
        // exact picture.
        let temporal =
            self.quality.taa && self.quality.samples > 1 && !overlay && targets.history.is_some();
        let moving = self.reprojection.is_some_and(|reprojection| {
            reprojection.translation != [0.0; 3]
                || reprojection.rotation != [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
        });
        self.previous_jitter = self.jitter;
        if temporal && moving {
            let sample = self.jitter_index % 8 + 1;
            self.jitter_index = self.jitter_index.wrapping_add(1);
            let across = halton(sample, 2) - 0.5;
            let down = halton(sample, 3) - 0.5;
            self.jitter = [across * 2.0 / inner.0 as f32, down * 2.0 / inner.1 as f32];
        } else {
            self.jitter = [0.0; 2];
        }
        let jitter = self.jitter;
        let layer_index = |layer: u32| {
            if layer & large_maps::IN_LARGE != 0 {
                LARGE_BASE + (layer & 127)
            } else {
                layer
            }
        };
        let mut terrain_detail = [0; 4];
        for (map, &layer) in scene.colour_maps.iter().zip(&colour_layers) {
            if layer == NOT_YET {
                continue;
            }
            let flag = map.id & (GRASS_DETAIL | ROCK_DETAIL);
            if flag == GRASS_DETAIL || flag == ROCK_DETAIL {
                let offset = if flag == GRASS_DETAIL { 2 } else { 0 };
                terrain_detail[offset + (map.id & 1) as usize] = layer_index(layer) + 1;
            }
        }
        let uniforms = Uniforms {
            scale: [
                scene.projection.x_scale,
                scene.projection.y_scale,
                scene.projection.near,
                scene.projection.y_offset,
            ],
            viewport: [inner.0 as f32, inner.1 as f32, scene.time % 1000.0, 0.0],
            sky: match &scene.sky {
                Some(sky) => {
                    let row = |k: usize| [sky.rows[k][0], sky.rows[k][1], sky.rows[k][2], 0.0];
                    let [br, bg, bb] = DEEP_SPACE;
                    [
                        row(0),
                        row(1),
                        row(2),
                        [br, bg, bb, f32::from(u8::from(sky.stars))],
                    ]
                }
                None => [[0.0; 4]; 4],
            },
            sky_seed: scene.sky.map_or([0.0; 4], |sky| {
                let [zoom, smear] = sky.star_motion.unwrap_or([1.0, 0.0]);
                [sky.seed, sky.strength, zoom, smear]
            }),
            shadow: shadow.as_ref().map_or([[0.0; 4]; 3], |(rows, _)| *rows),
            shadow_tuning: scene.surface_shadow.map_or([1.0, 0.0, 0.0, 0.0], |view| {
                [
                    (0.65 + view.angular_radius / 0.006).clamp(0.7, 3.5),
                    1.0,
                    0.0,
                    0.0,
                ]
            }),
            material_sun: scene
                .shadow_sun
                .map_or([0.0, 1.0, 0.0, 0.0], |[x, y, z]| [x, y, z, 1.0]),
            water: [
                [r, g, b, water.cloud],
                [water.tide, water.wind, water.metres_per_unit, water.liquid],
                water.sun,
                water.moon,
                [x, y, z, scene.time.rem_euclid(1024.0)],
                rx,
                ry,
                rz,
                [
                    water.absorption[0],
                    water.absorption[1],
                    water.absorption[2],
                    water.gravity.clamp(0.1, 60.0),
                ],
                [
                    water.liquid_tint[0],
                    water.liquid_tint[1],
                    water.liquid_tint[2],
                    water.viscosity.clamp(0.25, 16.0),
                ],
            ],
            weather: [water.snow, water.wet, water.rain, 0.0],
            surface_up: [water.up[0], water.up[1], water.up[2], 0.0],
            jitter: [jitter[0], jitter[1], 0.0, 0.0],
            terrain_detail,
        };
        let uniform_buffer = frame
            .uniforms
            .upload(device, &self.queue, bytemuck::bytes_of(&uniforms))
            .expect("uniforms are never empty");
        let sky_group = scene.sky.map(|sky| {
            let [zoom, smear] = sky.star_motion.unwrap_or([1.0, 0.0]);
            let [r, g, b] = DEEP_SPACE;
            let view = space::View {
                lenses: sky.lenses,
                rows: sky.rows.map(|[x, y, z]| [x, y, z, 0.0]),
                scale: [
                    scene.projection.x_scale,
                    scene.projection.y_scale,
                    inner.0 as f32,
                    scene.projection.y_offset,
                ],
                params: [sky.seed, sky.strength, zoom, smear],
                space: [r, g, b, f32::from(u8::from(sky.stars))],
            };
            self.space.prepare(device, &self.queue, view)
        });
        // The background (a black pixel without one).
        let black = Image {
            width: 1,
            height: 1,
            pixels: vec![0],
        };
        let back = scene.background.as_ref().unwrap_or(&black);
        let key = scene.sky.map(|sky| sky.key & 0xff_ffff);
        if !self
            .background_texture
            .as_ref()
            .is_some_and(|cached| cached.key == key && cached.image == *back)
        {
            let back_texture = device.create_texture_with_data(
                &self.queue,
                &wgpu::TextureDescriptor {
                    label: Some("background"),
                    size: wgpu::Extent3d {
                        width: back.width.max(1),
                        height: back.height.max(1),
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: COLOUR_FORMAT,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                },
                wgpu::util::TextureDataOrder::LayerMajor,
                bytemuck::cast_slice(&bgra_words(&back.pixels, key)),
            );
            self.background_texture = Some(BackgroundTexture {
                image: back.clone(),
                key,
                view: back_texture.create_view(&Default::default()),
            });
        }
        let back_view = &self.background_texture.as_ref().unwrap().view;
        let clear_background = back.width == 1
            && back.height == 1
            && key == back.pixels.first().map(|p| p & 0xff_ffff);
        // The palettes one after another (one transparent palette when there are none).
        let mut colours: Vec<[f32; 4]> = scene.palettes.iter().flatten().copied().collect();
        if colours.is_empty() {
            colours.resize(PALETTE_SIZE, [0.0; 4]);
        }
        let palette_buffer = frame
            .palettes
            .upload(device, &self.queue, bytemuck::cast_slice(&colours))
            .expect("palettes are never empty");
        // The batches' lights, two vec4s each (one dummy when none is lit), and each batch's entry.
        let mut light_data: Vec<[f32; 4]> = Vec::new();
        let light_of: Vec<f32> = scene
            .batches
            .iter()
            .map(|batch| match batch.light {
                Some(light) => {
                    let index = (light_data.len() / 2) as f32;
                    light_data.push([
                        light.direction[0],
                        light.direction[1],
                        light.direction[2],
                        light.ambient,
                    ]);
                    light_data.push([
                        light.colour[0],
                        light.colour[1],
                        light.colour[2],
                        if light.hull.is_some() {
                            3.0
                        } else if light.building {
                            2.0
                        } else {
                            f32::from(u8::from(light.ship))
                        },
                    ]);
                    // A hull's surroundings take the next pair, so entries stay in pairs.
                    if let Some(around) = light.hull {
                        let [x, y, z] = around.planet;
                        let [r, g, b] = around.colour;
                        light_data.push([x, y, z, around.size]);
                        light_data.push([r, g, b, 0.0]);
                    }
                    // Then the air and ground light: up (w is 1 when there is one), the sky, the
                    // ground and a spare, after the hull's pair when there is one.
                    let [ux, uy, uz, present] = batch
                        .environment
                        .map_or([0.0; 4], |e| [e.up[0], e.up[1], e.up[2], 1.0]);
                    let [sr, sg, sb] = batch.environment.map_or([0.0; 3], |e| e.sky);
                    let [gr, gg, gb] = batch.environment.map_or([0.0; 3], |e| e.ground);
                    light_data.extend([
                        [ux, uy, uz, present],
                        [sr, sg, sb, 0.0],
                        [gr, gg, gb, 0.0],
                        [0.0; 4],
                    ]);
                    index
                }
                None => -1.0,
            })
            .collect();
        if light_data.is_empty() {
            light_data.resize(2, [0.0; 4]);
        }
        let fog_of: Vec<f32> = scene
            .batches
            .iter()
            .map(|batch| {
                let Some(fog) = batch
                    .fog
                    .as_ref()
                    .filter(|fog| fog.outer > fog.radius && fog.outer > 0.0)
                else {
                    return -1.0;
                };
                let index = light_data.len() as f32;
                let [x, y, z] = fog.centre.map(|c| c / fog.outer);
                let [r, g, b] = fog.colour;
                let [sx, sy, sz] = fog.sun;
                let [lr, lg, lb] = fog.glow;
                let [ar, ag, ab] = fog.absorption;
                // Ground haze, in the shader's units of the outer radius.
                let [near_air, near_glow] = fog.ground_air.map_or([[0.0; 4]; 2], |air| {
                    let [r, g, b] = air.glow;
                    [
                        [
                            air.haze * air.outer_metres,
                            (air.height / air.outer_metres).max(1.0e-7),
                            air.overcast,
                            air.sky_density,
                        ],
                        [r, g, b, 0.0],
                    ]
                });
                light_data.extend([
                    [x, y, z, fog.outer.recip()],
                    [r, g, b, fog.radius / fog.outer],
                    [sx, sy, sz, fog.density],
                    [lr, lg, lb, f32::from(u8::from(fog.blue_daylight))],
                    [ar, ag, ab, 0.0],
                    near_air,
                    near_glow,
                ]);
                index
            })
            .collect();
        // The buildings that shade the ground round their feet: each a vertical bar (its foot, its
        // top and its half-width) in the scaled view space, the nearest few to the eye.
        let streetlights = streetlights::grid(&scene.batches);
        let streetlights_at = if streetlights.is_empty() {
            0
        } else {
            light_data.len() + 1
        };
        light_data.extend(streetlights);
        let occluders = if self.quality.occlusion {
            site_occluders(scene)
        } else {
            Vec::new()
        };
        for [foot, top] in &occluders {
            light_data.extend([*foot, *top]);
        }
        let companions = &scene.secondary_stars[..scene.secondary_stars.len().min(2)];
        for star in companions {
            let [x, y, z] = star.direction;
            let [r, g, b] = star.colour;
            light_data.extend([[x, y, z, star.angular_radius], [r, g, b, star.visibility]]);
        }
        let local = &scene.local_lights[..scene.local_lights.len().min(MAX_LOCAL_LIGHTS)];
        for light in local {
            let [x, y, z] = light.position;
            let [r, g, b] = light.colour;
            let direction = light.direction.map_or([0.0; 4], |[x, y, z]| [x, y, z, 1.0]);
            light_data.extend([[x, y, z, light.radius.max(1.0)], [r, g, b, 0.0], direction]);
        }
        light_data.push([
            local.len() as f32,
            companions.len() as f32,
            occluders.len() as f32,
            streetlights_at as f32,
        ]);
        frame
            .lights
            .upload(device, &self.queue, bytemuck::cast_slice(&light_data))
            .expect("lights are never empty");
        // The atmosphere skins: three header vec4s and the gradient's texels each (one dummy when
        // there are none), and each atmosphere's header index (-1 without a skin).
        let mut skin_data: Vec<[f32; 4]> = Vec::new();
        let skin_of: Vec<Vec<f32>> = scene
            .batches
            .iter()
            .map(|batch| {
                batch
                    .atmospheres
                    .iter()
                    .map(|atmosphere| match &atmosphere.skin {
                        _ if atmosphere.scattering => {
                            let glow = atmosphere.ground_air.map_or([0.0; 3], |air| air.glow);
                            // Lamp glow needs the header even under a clear sky.
                            let clouds = atmosphere.clouds.or_else(|| {
                                (glow != [0.0; 3]).then_some(Clouds {
                                    vegetation: false,
                                    snowline: 1.0,
                                    rows: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
                                    seed: 0.0,
                                    phase: 0.0,
                                    coverage: 0.0,
                                    base_fraction: 0.1,
                                    thickness_fraction: 0.1,
                                    storm: 0.0,
                                    rain: 0.0,
                                    snow: 0.0,
                                    mist: 0.0,
                                    flash: 0.0,
                                    colour: [1.0; 3],
                                })
                            });
                            if let Some(clouds) = clouds {
                                let index = skin_data.len() as f32;
                                let row = |r: usize, w: f32| {
                                    let [x, y, z] = clouds.rows[r];
                                    [x, y, z, w]
                                };
                                let [r, g, b] = clouds.colour;
                                skin_data.extend([
                                    row(0, clouds.seed),
                                    row(1, clouds.phase),
                                    row(2, clouds.coverage),
                                    [r, g, b, clouds.storm],
                                    [
                                        clouds.flash,
                                        clouds.base_fraction,
                                        clouds.thickness_fraction,
                                        0.0,
                                    ],
                                    [glow[0], glow[1], glow[2], 0.0],
                                ]);
                                -3.0 - index
                            } else {
                                -2.0
                            }
                        }
                        Some(skin)
                            if skin.gradient_size[0] > 0
                                && skin.gradient.len()
                                    == (skin.gradient_size[0] * skin.gradient_size[1]) as usize =>
                        {
                            let index = skin_data.len() as f32;
                            skin_data.push([
                                skin.opacity,
                                skin.stretch,
                                skin.g,
                                skin.surface_tweak,
                            ]);
                            skin_data.push([
                                f32::from(u8::from(skin.sun_glow)),
                                f32::from(u8::from(skin.shade)),
                                skin.gradient_size[0] as f32,
                                skin.gradient_size[1] as f32,
                            ]);
                            skin_data.push([skin.light[0], skin.light[1], skin.light[2], 1.0]);
                            skin_data.extend_from_slice(&skin.gradient);
                            index
                        }
                        _ => -1.0,
                    })
                    .collect()
            })
            .collect();
        if skin_data.is_empty() {
            skin_data.resize(3, [0.0; 4]);
        }
        let skin_buffer = frame
            .skins
            .upload(device, &self.queue, bytemuck::cast_slice(&skin_data))
            .expect("atmosphere skins are never empty");
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("bindings"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(back_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(face_view),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: palette_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(colour_view),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    // Exactly the elements written: the shader finds its header with
                    // `arrayLength`, so the kept buffer's spare room must not be bound.
                    resource: frame.lights.binding().expect("lights are never empty"),
                },
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: skin_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 8,
                    resource: wgpu::BindingResource::TextureView(&self.shadow_depth),
                },
                wgpu::BindGroupEntry {
                    binding: 9,
                    resource: wgpu::BindingResource::Sampler(&self.shadow_filter),
                },
                wgpu::BindGroupEntry {
                    binding: 10,
                    resource: wgpu::BindingResource::Sampler(&self.surface_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 11,
                    resource: wgpu::BindingResource::TextureView(self.large_maps.view()),
                },
                wgpu::BindGroupEntry {
                    binding: 12,
                    resource: wgpu::BindingResource::Sampler(&self.large_maps.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 13,
                    resource: wgpu::BindingResource::TextureView(self.screens.view()),
                },
                wgpu::BindGroupEntry {
                    binding: 14,
                    resource: wgpu::BindingResource::TextureView(self.fine_maps.view()),
                },
            ],
        });
        // Every batch's triangles, then its lines, in one buffer.
        // Static buffers are uploaded once per live mesh. Only one small
        // transform/material record per instance is streamed each frame.
        self.meshes.retain(|_, mesh| mesh.source.strong_count() > 0);
        // While streaming, the meshes not yet on the GPU go up a few megabytes a frame,
        // nearest first, and are drawn from the frame after: a new town arrives over a
        // moment instead of stopping one frame for hundreds of megabytes.
        let allowed_meshes: Option<std::collections::HashSet<usize>> =
            self.city_streaming.then(|| {
                let mut seen = std::collections::HashSet::new();
                let mut missing: Vec<(f32, usize, u64)> = Vec::new();
                for instance in scene.batches.iter().flat_map(|batch| &batch.meshes) {
                    let key = std::sync::Arc::as_ptr(&instance.mesh) as usize;
                    if self.meshes.contains_key(&key) || !seen.insert(key) {
                        continue;
                    }
                    let [x, y, z] = instance.origin;
                    let bytes = std::mem::size_of_val(instance.mesh.vertices.as_slice()) as u64;
                    missing.push((x * x + y * y + z * z, key, bytes));
                }
                missing.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
                let mut spent = 0;
                missing
                    .into_iter()
                    .take_while(|&(.., bytes)| {
                        let within = spent == 0 || spent + bytes <= MESH_UPLOAD_BYTES_A_FRAME;
                        spent += bytes;
                        within
                    })
                    .map(|(_, key, _)| key)
                    .collect()
            });
        let mut mesh_draws = Vec::new();
        let retained: Vec<Vec<_>> = scene
            .batches
            .iter()
            .enumerate()
            .map(|(index, batch)| {
                let facility = batch.facility.map_or([0.0, 0.0, 0.0, -2.0], |lighting| {
                    let [r, g, b] = lighting.sky;
                    let layer = lighting
                        .emission_map
                        .and_then(|map| colour_layers.get(map as usize));
                    [r, g, b, layer.map_or(-1.0, |&layer| if layer == NOT_YET { -1.0 } else { layer as f32 })]
                });
                // Orbital meshes have no facility material. The same packed
                // attribute holds their ring-shadow plane and profile layer.
                let facility = batch
                    .ring_shadow
                    .and_then(|shadow| {
                        let [x, y, z] = shadow.normal;
                        let layer = *colour_layers.get(shadow.profile as usize)?;
                        (layer != NOT_YET).then_some([x, y, z, layer as f32])
                    })
                    .unwrap_or(facility);
                let mut layer_base = batch.triangles.len();
                batch
                    .meshes
                    .iter()
                    .filter_map(|instance| {
                        let map = *colour_layers.get(instance.map as usize)?;
                        if map == NOT_YET {
                            return None;
                        }
                        let landscape = instance
                            .landscaping
                            .and_then(|[grass, paving]| {
                                let pair = |first: u16| {
                                    let colour = *colour_layers.get(first as usize)?;
                                    let data = *colour_layers.get(first as usize + 1)?;
                                    (colour < PACKED_DETAIL_LAYERS as u32 && data < PACKED_DETAIL_LAYERS as u32)
                                        .then_some(colour | data << 6)
                                };
                                Some((pair(grass)? | pair(paving)? << 12) as f32)
                            })
                            .unwrap_or(-1.0);
                        let key = std::sync::Arc::as_ptr(&instance.mesh) as usize;
                        let bytes = std::mem::size_of_val(instance.mesh.vertices.as_slice()) as u64;
                        if allowed_meshes.as_ref().is_some_and(|allowed| {
                            !self.meshes.contains_key(&key) && !allowed.contains(&key)
                        }) {
                            return None;
                        }
                        // A mesh larger than the device's biggest buffer cannot be kept.
                        if bytes > device.limits().max_buffer_size {
                            eprintln!(
                                "MODERN skipped a retained mesh: {} vertices ({} MiB), map {}, windows {}",
                                instance.mesh.vertices.len(),
                                bytes >> 20,
                                instance.map,
                                instance.windows
                            );
                            return None;
                        }
                        let mesh = self.meshes.entry(key).or_insert_with(|| {
                            let started = std::time::Instant::now();
                            let cached = CachedMesh {
                                source: std::sync::Arc::downgrade(&instance.mesh),
                                vertices: device.create_buffer_init(
                                    &wgpu::util::BufferInitDescriptor {
                                        label: Some("retained mesh"),
                                        contents: bytemuck::cast_slice(&instance.mesh.vertices),
                                        usage: wgpu::BufferUsages::VERTEX,
                                    },
                                ),
                            };
                            count_mesh_upload(bytes, started.elapsed());
                            cached
                        });
                        let draw = mesh_draws.len() as u32;
                        let palette = if instance.windows > 0 {
                            f32::from(instance.windows)
                        } else {
                            instance.geology.map_or(landscape, |geology| {
                                ((u32::from(geology.seed) << 3) | geology.kind as u32) as f32
                            })
                        };
                        // Terrain has no facility material. Orbital geology retains the
                        // ring data and reconstructs its body direction from the sphere.
                        let terrain_origin = instance
                            .geology
                            .and_then(|geology| geology.origin)
                            .map_or(facility, |[x, y, z]| [x, y, z, -2.0]);
                        let (map, palette) = large_maps::material(map, palette);
                        mesh_draws.push(MeshDraw {
                            transform: std::array::from_fn(|k| {
                                [
                                    instance.rows[0][k],
                                    instance.rows[1][k],
                                    instance.rows[2][k],
                                    instance.origin[k],
                                ]
                            }),
                            material: [map, palette, light_of[index], fog_of[index]],
                            settings: [
                                batch.shadow_scale,
                                if batch.depth_scale > 0.0 {
                                    batch.depth_scale
                                } else {
                                    1.0
                                },
                                batch.daylight.unwrap_or(1.0),
                                if instance.indices.is_some() {
                                    -1.0
                                } else {
                                    layer_base.min(LAYERS) as f32
                                },
                            ],
                            facility: instance.woodland.map_or(terrain_origin, |woodland| {
                                let [x, y, z] = woodland.origin;
                                [x, y, z, f32::from(woodland.seed)]
                            }),
                            opacity: instance.opacity,
                            relief_weight: instance.relief_weight,
                        });
                        let indices = instance.indices.map(|indices| {
                            let key = (indices.as_ptr() as usize, indices.len());
                            self.mesh_indices
                                .entry(key)
                                .or_insert_with(|| {
                                    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                                        label: Some("retained mesh indices"),
                                        contents: bytemuck::cast_slice(indices),
                                        usage: wgpu::BufferUsages::INDEX,
                                    })
                                })
                                .clone()
                        });
                        let count = instance
                            .indices
                            .map_or(instance.mesh.vertices.len(), <[u16]>::len)
                            as u32;
                        layer_base += count as usize / 3;
                        let pool = instance
                            .mesh
                            .vertices
                            .first()
                            .is_some_and(|vertex| vertex.landscape == CITY_POOL);
                        let track = instance
                            .mesh
                            .vertices
                            .first()
                            .is_some_and(|vertex| vertex.landscape == CITY_TRACK);
                        let casts_shadow = batch.shadow_scale > 0.0
                            || (batch.shadow_scale < 0.0
                                && casts_on_ground(instance)
                                && scene.surface_shadow.is_some()
                                && shadow.as_ref().is_some_and(|(rows, _)| {
                                    let [low, high] = instance.mesh.bounds;
                                    let scale = batch.shadow_scale.abs();
                                    let center = instance
                                        .point(std::array::from_fn(|k| (low[k] + high[k]) * 0.5));
                                    rows.iter().enumerate().all(|(axis, row)| {
                                        let projection = |vector: [f32; 3]| {
                                            (0..3).map(|k| vector[k] * row[k] * scale).sum::<f32>()
                                        };
                                        let at = projection(center) + row[3];
                                        let extent: f32 = (0..3)
                                            .map(|k| {
                                                projection(instance.rows[k]).abs()
                                                    * (high[k] - low[k])
                                                    * 0.5
                                            })
                                            .sum();
                                        let min = if axis == 2 { 0.0 } else { -1.0 };
                                        at + extent >= min && at - extent <= 1.0
                                    })
                                }));
                        Some(RetainedDraw {
                            vertices: mesh.vertices.clone(),
                            indices,
                            count,
                            first: draw,
                            instances: 1,
                            casts_shadow: casts_shadow && !pool && !track,
                            shadow_only: instance.shadow_only,
                            over: if pool { 2 } else { u8::from(track) },
                        })
                    })
                    // Neighbouring instances of one mesh become one instanced draw.
                    .fold(Vec::new(), |mut draws: Vec<RetainedDraw>, draw| {
                        match draws.last_mut() {
                            Some(last) if last.continues(&draw) => last.instances += 1,
                            _ => draws.push(draw),
                        }
                        draws
                    })
            })
            .collect();
        let mesh_instances =
            frame
                .meshes
                .upload(device, &self.queue, bytemuck::cast_slice(&mesh_draws));
        // Room for every face at once: growing a list of thousands of faces copies
        // it over and over.
        let corners = scene
            .batches
            .iter()
            .map(|batch| (batch.triangles.len() + batch.translucent_faces.len()) * 3)
            .sum();
        let mut vertices = std::mem::take(&mut frame.vertex_scratch);
        vertices.clear();
        vertices.reserve(corners);
        let mut ranges = Vec::with_capacity(scene.batches.len());
        let mut wide: Vec<WideLine> = Vec::new();
        let mut shells: Vec<Shell> = Vec::new();
        let mut sprites: Vec<SpriteVertex> = Vec::new();
        let mut translucent_ranges = Vec::new();
        let mut sprite_ranges = Vec::with_capacity(scene.batches.len());
        let mut flames: Vec<FlameVertex> = Vec::new();
        let mut volume_instances: Vec<volumes::VolumeVertex> = Vec::new();
        let mut volume_ranges = Vec::with_capacity(scene.batches.len());
        let mut spark_instances: Vec<SparkVertex> = Vec::new();
        let mut spark_ranges = Vec::with_capacity(scene.batches.len());
        let mut flame_ranges = Vec::with_capacity(scene.batches.len());
        let mut body_ranges = Vec::with_capacity(scene.batches.len());
        let mut shell_ranges = Vec::with_capacity(scene.batches.len());
        let batches_started = std::time::Instant::now();
        let before_batches = stage_start.elapsed().as_secs_f64() * 1000.0;
        for (batch_index, batch) in scene.batches.iter().enumerate() {
            let first = vertices.len() as u32;
            let Projection {
                x_scale,
                y_scale,
                y_offset,
                ..
            } = scene.projection;
            let facility = batch.facility.map_or([0.0, 0.0, 0.0, -2.0], |lighting| {
                let [r, g, b] = lighting.sky;
                let layer = lighting
                    .emission_map
                    .and_then(|map| colour_layers.get(map as usize));
                [r, g, b, layer.map_or(-1.0, |layer| *layer as f32)]
            });
            let depth_scale = if batch.depth_scale > 0.0 {
                batch.depth_scale
            } else {
                1.0
            };
            let near = scene.projection.near / depth_scale;
            let mut first_translucent = None;
            for (index, t) in batch
                .triangles
                .iter()
                .chain(&batch.translucent_faces)
                .enumerate()
            {
                let translucent = index >= batch.triangles.len();
                if translucent {
                    first_translucent.get_or_insert(vertices.len() as u32);
                }
                // Offscreen faces can still cast shadows. Cull only the camera upload.
                if batch.triangles.len() > 512 {
                    let mut outside = 31;
                    for [x, y, z] in t.positions {
                        let x = x * x_scale;
                        let y = y * y_scale + y_offset * z;
                        outside &= u8::from(z < near)
                            | (u8::from(x < -z) << 1)
                            | (u8::from(x > z) << 2)
                            | (u8::from(y < -z) << 3)
                            | (u8::from(y > z) << 4);
                        if outside == 0 {
                            break;
                        }
                    }
                    if outside != 0 {
                        continue;
                    }
                }
                let layer = if translucent {
                    LAYERS + 1
                } else {
                    index.min(LAYERS)
                } as f32;
                let surface_layers = |face: FaceTexture| {
                    let Some(pair) = face.palette.checked_sub(1) else {
                        return 0.0;
                    };
                    // From LARGE_BASE up is a layer of the large array.
                    let layer = |index: u32| {
                        let layer = *colour_layers.get(index as usize)?;
                        if layer == NOT_YET {
                            return None;
                        }
                        if layer & large_maps::IN_LARGE != 0 {
                            return Some(LARGE_BASE + (layer & 127));
                        }
                        // Exterior surfaces can fall back to the ordinary array.
                        let id = scene.colour_maps.get(index as usize)?.id;
                        (id & LARGE_MAP == 0 || id & SURFACE_DETAIL != 0).then_some(layer)
                    };
                    layer(pair & 0xffff)
                        .zip(layer(pair >> 16))
                        .map_or(0.0, |(colour, data)| (1 + colour + (data << 8)) as f32)
                };
                // A full-colour face whose map has no layer this frame is left out, not drawn
                // with a stand-in layer number.
                if t.fire.is_none()
                    && t.texture.is_some_and(|face| {
                        face.colour && colour_layers.get(face.map as usize) == Some(&NOT_YET)
                    })
                {
                    continue;
                }
                let (texture, palette, uvs) = match (t.fire, t.texture) {
                    (Some(fire), _) => (-2.0, 0.0, fire),
                    (None, texture) => match texture {
                        Some(face) if face.map == u32::MAX => {
                            (-3.0, surface_layers(face), face.uvs)
                        }
                        Some(face) if FaceTexture::is_concrete(face.map) => {
                            // -24 is the first finish, -30 the last.
                            let style = u32::MAX - CONCRETE_FIRST - face.map;
                            (-24.0 - style as f32, surface_layers(face), face.uvs)
                        }
                        Some(face) if face.map == FaceTexture::PAD_NUMBER => {
                            let layer = face
                                .palette
                                .checked_sub(1)
                                .and_then(|map| colour_layers.get(map as usize))
                                .map_or(-1.0, |&layer| {
                                    if layer == NOT_YET {
                                        -1.0
                                    } else if layer & large_maps::IN_LARGE != 0 {
                                        (LARGE_BASE + (layer & 127)) as f32
                                    } else {
                                        layer as f32
                                    }
                                });
                            (-31.0, layer, face.uvs)
                        }
                        Some(face) if face.map == FaceTexture::PAD_GUIDANCE => {
                            (-32.0, face.palette as f32, face.uvs)
                        }
                        Some(face) if face.map == u32::MAX - 1 => (-4.0, 0.0, face.uvs),
                        Some(face) if face.map == u32::MAX - 2 => (-5.0, 0.0, face.uvs),
                        Some(face) if face.map == u32::MAX - 3 => (-6.0, 0.0, face.uvs),
                        Some(face) if face.map == u32::MAX - 4 => (-7.0, 0.0, face.uvs),
                        Some(face) if face.map == u32::MAX - 5 => {
                            (-8.0, surface_layers(face), face.uvs)
                        }
                        Some(face) if face.map == u32::MAX - 6 => (-9.0, 0.0, face.uvs),
                        Some(face) if face.map == u32::MAX - 7 => {
                            (-10.0, surface_layers(face), face.uvs)
                        }
                        Some(face) if face.map == u32::MAX - 8 => (-11.0, 0.0, face.uvs),
                        Some(face) if face.map == u32::MAX - 9 => (-12.0, 0.0, face.uvs),
                        Some(face) if face.map == u32::MAX - 17 => (-20.0, 0.0, face.uvs),
                        Some(face) if face.map == u32::MAX - 19 => (
                            -22.0,
                            surface_layers(face) + face.field[0] * 65_536.0,
                            face.uvs,
                        ),
                        Some(face) if face.map == u32::MAX - 18 => (-21.0, 0.0, face.uvs),
                        Some(face) if face.map == u32::MAX - 20 => (-23.0, 0.0, face.uvs),
                        Some(face) if face.map == u32::MAX - 10 => (-13.0, 0.0, face.uvs),
                        Some(face) if face.map == u32::MAX - 11 => (-14.0, 0.0, face.uvs),
                        Some(face) if face.map == u32::MAX - 12 => (-15.0, 0.0, face.uvs),
                        Some(face) if face.map == u32::MAX - 13 => (-16.0, 0.0, face.uvs),
                        Some(face) if face.map == u32::MAX - 14 => (-17.0, 0.0, face.uvs),
                        Some(face) if face.map == u32::MAX - 16 => {
                            (-19.0, face.palette as f32, face.uvs)
                        }
                        Some(face)
                            if face.map == u32::MAX - 15
                                && colour_layers
                                    .get(face.palette as usize)
                                    .is_some_and(|&layer| layer != NOT_YET) =>
                        {
                            let layer = colour_layers[face.palette as usize];
                            (-18.0, layer as f32, face.uvs)
                        }
                        Some(face) if face.colour && (face.map as usize) < colour_layers.len() => {
                            let layer = colour_layers[face.map as usize];
                            let pair = |index: usize| {
                                let colour = *colour_layers.get(index)?;
                                let data = *colour_layers.get(index + 1)?;
                                (colour < PACKED_DETAIL_LAYERS as u32
                                    && data < PACKED_DETAIL_LAYERS as u32)
                                    .then_some(colour | data << 6)
                            };
                            if face.palette == FaceTexture::LIT_SIGN {
                                (layer as f32, -23.0, face.uvs)
                            } else if face.palette & 0xf000_0000 == FaceTexture::SHIP_MATERIAL {
                                let encode = |layer: u32| {
                                    if layer & large_maps::IN_LARGE != 0 {
                                        LARGE_BASE + (layer & 127)
                                    } else {
                                        layer
                                    }
                                };
                                let data = colour_layers.get((face.palette & 0x3fff) as usize).zip(
                                    colour_layers.get(((face.palette >> 14) & 0x3fff) as usize),
                                );
                                if let Some((&surface, &glow)) = data.filter(|(surface, glow)| {
                                    **surface != NOT_YET && **glow != NOT_YET
                                }) {
                                    let packed =
                                        encode(layer) | encode(surface) << 8 | encode(glow) << 16;
                                    (-33.0, packed as f32, face.uvs)
                                } else {
                                    let (texture, palette) = large_maps::material(layer, -1.0);
                                    (texture, palette, face.uvs)
                                }
                            } else if face.palette & 0x8000_0000 == 0 {
                                let (texture, palette) = large_maps::material(layer, -1.0);
                                (texture, palette, face.uvs)
                            } else {
                                let grass = pair((face.palette & 0xffff) as usize);
                                let paving = pair(((face.palette >> 16) & 0x7fff) as usize);
                                if let Some((grass, paving)) = grass.zip(paving) {
                                    (
                                        256.0 + layer as f32,
                                        (grass | paving << 12) as f32,
                                        face.uvs,
                                    )
                                } else {
                                    (layer as f32, -1.0, face.uvs)
                                }
                            }
                        }
                        Some(face)
                            if !face.colour
                                && (face.map as usize) < layers.len()
                                && (face.palette as usize) < scene.palettes.len() =>
                        {
                            (
                                layers[face.map as usize] as f32,
                                (face.palette as usize * PALETTE_SIZE) as f32,
                                face.uvs,
                            )
                        }
                        _ => (-1.0, 0.0, [[0.0; 2]; 3]),
                    },
                };
                // Facilities can light legacy faces and authored faces
                // without vertex normals using the actual geometric normal.
                let lit = light_of[batch_index] >= 0.0
                    && t.fire.is_none()
                    && (t.normals.is_some()
                        || texture == -33.0
                        || (batch.light.is_some_and(|light| light.building) && texture >= -1.0));
                vertices.extend((0..3).map(|k| Vertex {
                    position: t.positions[k],
                    colour: t.colours[k],
                    layer,
                    uv: uvs[k],
                    texture,
                    palette,
                    fog: if t.fire.is_none() {
                        fog_of[batch_index]
                    } else {
                        -1.0
                    },
                    shadow_scale: batch.shadow_scale.abs(),
                    daylight: batch.daylight.unwrap_or(1.0),
                    facility,
                    field: t.texture.map_or(0.0, |face| face.field[k]),
                    terrain_z: t.texture.map_or(0.0, |face| {
                        let value = face.terrain_z[k];
                        if !FaceTexture::is_concrete(face.map) || value > -1025.0 {
                            return value;
                        }
                        let packed = (-value - 1.0) as u32;
                        let Some(&layer) = colour_layers
                            .get(((packed >> 10) - 1) as usize)
                            .filter(|&&layer| layer != NOT_YET)
                        else {
                            return 0.0;
                        };
                        let layer = if layer & large_maps::IN_LARGE != 0 {
                            LARGE_BASE + (layer & 127)
                        } else {
                            layer
                        };
                        -((((layer + 1) << 10) | (packed & 1023)) as f32)
                    }),
                    depth_scale,
                    normal: t.normals.map_or([0.0; 3], |normals| normals[k]),
                    light: if lit { light_of[batch_index] } else { -1.0 },
                }));
            }
            let end = vertices.len() as u32;
            let middle = first_translucent.unwrap_or(end);
            translucent_ranges.push(middle..end);
            let layer = batch.triangles.len().min(LAYERS) as f32;
            let first_wide = wide.len() as u32;
            wide.extend(batch.lines.iter().filter_map(|l| {
                let [a, b] = clip_line(l.positions, near)?;
                Some(WideLine {
                    a,
                    width: l.width * supersample,
                    b,
                    layer,
                    colour: l.colour,
                    depth_scale,
                })
            }));
            ranges.push((first..middle, first_wide..wide.len() as u32));
            let first_sprite = sprites.len() as u32;
            sprites.extend(batch.sprites.iter().map(|sprite| SpriteVertex {
                position: sprite.position,
                size: sprite.size * supersample,
                colour: sprite.colour,
                halo_size: sprite.halo_size * supersample,
                halo: sprite.halo,
                photosphere: f32::from(u8::from(sprite.photosphere)),
                streak: sprite.streak,
                depth_factor: if sprite.depth_test_at_source {
                    depth_scale.recip()
                } else {
                    1.02
                },
            }));
            sprite_ranges.push(first_sprite..sprites.len() as u32);
            // The glows, then the flames with body.
            for (body, ranges) in [(false, &mut flame_ranges), (true, &mut body_ranges)] {
                let first_flame = flames.len() as u32;
                flames.extend(batch.flames.iter().filter_map(|flame| {
                    let near = scene.projection.near;
                    (flame.body == body
                        && flame.a[2] >= near
                        && flame.b[2] >= near
                        && flame.engine.state != EngineState::Off)
                        .then_some(FlameVertex {
                            a: flame.a,
                            width: flame.width,
                            b: flame.b,
                            end: flame.end,
                            core: flame.core,
                            seed: flame.seed,
                            edge: flame.edge,
                            body: f32::from(u8::from(flame.body)),
                            depth_scale,
                            state: flame.engine.state.code(),
                            pressure: Engine::fraction(flame.engine.pressure),
                            throttle: Engine::fraction(flame.engine.throttle),
                            damage: Engine::fraction(flame.engine.damage),
                        })
                }));
                ranges.push(first_flame..flames.len() as u32);
            }
            let first_volume = volume_instances.len() as u32;
            volume_instances.extend(batch.volumes.iter().filter_map(|volume| {
                volumes::VolumeVertex::new(volume, scene.projection.near, depth_scale)
            }));
            volume_ranges.push(first_volume..volume_instances.len() as u32);
            let first_spark = spark_instances.len() as u32;
            for burst in &batch.sparks {
                let record = SparkVertex {
                    centre: burst.centre,
                    reach: burst.reach,
                    colour: burst.colour,
                    strength: burst.strength,
                    seed: burst.seed,
                    count: burst.count,
                    life: burst.life,
                    pad: 0.0,
                    gravity: burst.gravity,
                    pad2: 0.0,
                };
                // One instance a particle: its way, speed and life are the
                // shader's work, not the CPU's.
                spark_instances.extend(std::iter::repeat_n(record, burst.count.min(512) as usize));
            }
            spark_ranges.push(first_spark..spark_instances.len() as u32);
            let first_shell = shells.len() as u32;
            shells.extend(
                batch
                    .atmospheres
                    .iter()
                    .zip(&skin_of[batch_index])
                    .filter_map(|(atmosphere, skin)| shell(atmosphere, *skin))
                    .filter(|shell| shell_in_view(shell, &scene.projection)),
            );
            shell_ranges.push(first_shell..shells.len() as u32);
        }
        let wide_buffer = frame
            .lines
            .upload(device, &self.queue, bytemuck::cast_slice(&wide));
        let sprite_buffer =
            frame
                .sprites
                .upload(device, &self.queue, bytemuck::cast_slice(&sprites));
        let flame_buffer = frame
            .flames
            .upload(device, &self.queue, bytemuck::cast_slice(&flames));
        let volume_buffer =
            frame
                .volumes
                .upload(device, &self.queue, bytemuck::cast_slice(&volume_instances));
        let spark_buffer =
            frame
                .sparks
                .upload(device, &self.queue, bytemuck::cast_slice(&spark_instances));
        let shell_buffer = frame
            .shells
            .upload(device, &self.queue, bytemuck::cast_slice(&shells));
        let vertex_buffer =
            frame
                .vertices
                .upload(device, &self.queue, bytemuck::cast_slice(&vertices));
        frame.vertex_scratch = vertices;
        let multisampled = self.quality.samples > 1;
        let resolved_view = targets.resolved.create_view(&Default::default());
        let colour_view = if multisampled {
            targets.colour.create_view(&Default::default())
        } else {
            resolved_view.clone()
        };
        let depth_view = targets.depth.create_view(&Default::default());
        let mut encoder = device.create_command_encoder(&Default::default());
        if let Some(timer) = self.gpu_timer.as_mut() {
            timer.begin(&mut encoder);
        }
        if let Some((_, points)) = shadow {
            let buffer = frame
                .shadows
                .upload(device, &self.queue, bytemuck::cast_slice(&points));
            let retained_uniforms = mesh_instances.as_ref().map(|_| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("retained shadow uniforms"),
                    layout: &self.shadow_uniforms,
                    entries: &[wgpu::BindGroupEntry {
                        binding: 0,
                        resource: uniform_buffer.as_entire_binding(),
                    }],
                })
            });
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("solar shadow depth"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.shadow_depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            if let Some(buffer) = buffer.as_ref() {
                pass.set_pipeline(&self.shadow_pipeline);
                pass.set_vertex_buffer(0, buffer.slice(..));
                pass.draw(0..points.len() as u32, 0..1);
            }
            if let (Some(instances), Some(uniforms)) = (&mesh_instances, &retained_uniforms) {
                pass.set_pipeline(&self.retained_shadow);
                pass.set_bind_group(0, uniforms, &[]);
                pass.set_vertex_buffer(1, instances.slice(..));
                for meshes in &retained {
                    for draw in meshes {
                        if !draw.casts_shadow {
                            continue;
                        }
                        pass.set_vertex_buffer(0, draw.vertices.slice(..));
                        let instances = draw.first..draw.first + draw.instances;
                        if let Some(indices) = &draw.indices {
                            pass.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint16);
                            pass.draw_indexed(0..draw.count, 0, instances);
                        } else {
                            pass.draw(0..draw.count, instances);
                        }
                    }
                }
            }
        }

        // Adjacent world batches already share colour and depth. Keep them
        // in one render pass to avoid storing and reloading MSAA attachments.
        let active: Vec<_> = (0..ranges.len())
            .filter(|&i| {
                !ranges[i].0.is_empty()
                    || !ranges[i].1.is_empty()
                    || !sprite_ranges[i].is_empty()
                    || !flame_ranges[i].is_empty()
                    || !body_ranges[i].is_empty()
                    || !volume_ranges[i].is_empty()
                    || !spark_ranges[i].is_empty()
                    || !shell_ranges[i].is_empty()
                    || !translucent_ranges[i].is_empty()
                    || !retained[i].is_empty()
            })
            .collect();
        let shares_depth = |index: usize| scene.batches[index].depth_scale > 0.0;
        let groups = active.chunk_by(|a, b| shares_depth(*a) && shares_depth(*b));
        let last_pass = groups.clone().count();
        let batches_ms = batches_started.elapsed().as_secs_f64() * 1000.0;
        let passes_started = std::time::Instant::now();
        if let Some(timer) = self.gpu_timer.as_mut() {
            timer.stamp(&mut encoder, "shadow");
        }
        for (pass_index, group) in std::iter::once(&[][..]).chain(groups).enumerate() {
            if let (Some(timer), true) = (self.gpu_timer.as_mut(), pass_index > 0) {
                timer.stamp(&mut encoder, format!("p{}", pass_index - 1));
            }
            let last = pass_index == last_pass;
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("scene"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &colour_view,
                    depth_slice: None,
                    resolve_target: (last && multisampled).then_some(&resolved_view),
                    ops: wgpu::Operations {
                        load: if pass_index == 0 {
                            wgpu::LoadOp::Clear(if overlay {
                                wgpu::Color::TRANSPARENT
                            } else {
                                wgpu::Color::BLACK
                            })
                        } else {
                            wgpu::LoadOp::Load
                        },
                        store: if last && multisampled {
                            wgpu::StoreOp::Discard
                        } else {
                            wgpu::StoreOp::Store
                        },
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, &bind_group, &[]);
            if group.is_empty() {
                // The generated sky first, then the background over it (its sky colour clear).
                if let Some(group) = sky_group.as_ref().filter(|_| !overlay) {
                    self.space.draw(&mut pass, group);
                    pass.set_bind_group(0, &bind_group, &[]);
                }
                if !overlay && !clear_background {
                    pass.set_pipeline(&self.background);
                    pass.draw(0..3, 0..1);
                }
                continue;
            }
            // Volumes write no depth, so they follow every solid face that shares it.
            // Glass writes depth: where the group holds both, the volumes go before the
            // glass and its struts, or a dome would hide whatever burns in or behind it.
            let split = group.iter().any(|&i| !volume_ranges[i].is_empty())
                && group.iter().any(|&i| !translucent_ranges[i].is_empty());
            let phases: &[[bool; 2]] = if split {
                &[[true, false], [false, true]]
            } else {
                &[[true, true]]
            };
            for (phase, &[solid, rest]) in phases.iter().enumerate() {
                for &batch_index in group {
                    let (triangles, lines) = &ranges[batch_index];
                    if solid {
                        if let (Some(buffer), false) = (&vertex_buffer, triangles.is_empty()) {
                            pass.set_vertex_buffer(0, buffer.slice(..));
                            pass.set_pipeline(&self.triangles);
                            pass.draw(triangles.clone(), 0..1);
                        }
                        if let (Some(instances), false) =
                            (&mesh_instances, retained[batch_index].is_empty())
                        {
                            pass.set_vertex_buffer(1, instances.slice(..));
                            // Solid meshes first, then the worn ground, then
                            // the lamp light over both.
                            for (pipeline, over) in
                                [(&self.retained, 0), (&self.tracks, 1), (&self.pools, 2)]
                            {
                                pass.set_pipeline(pipeline);
                                for draw in &retained[batch_index] {
                                    if draw.shadow_only || draw.over != over {
                                        continue;
                                    }
                                    pass.set_vertex_buffer(0, draw.vertices.slice(..));
                                    let instances = draw.first..draw.first + draw.instances;
                                    if let Some(indices) = &draw.indices {
                                        pass.set_index_buffer(
                                            indices.slice(..),
                                            wgpu::IndexFormat::Uint16,
                                        );
                                        pass.draw_indexed(0..draw.count, 0, instances);
                                    } else {
                                        pass.draw(0..draw.count, instances);
                                    }
                                }
                            }
                        }
                    }
                    if rest {
                        let translucent = &translucent_ranges[batch_index];
                        if let (Some(buffer), false) = (&vertex_buffer, translucent.is_empty()) {
                            pass.set_vertex_buffer(0, buffer.slice(..));
                            pass.set_pipeline(&self.triangles);
                            pass.draw(translucent.clone(), 0..1);
                        }
                        if let (Some(buffer), false) = (&wide_buffer, lines.is_empty()) {
                            pass.set_vertex_buffer(0, buffer.slice(..));
                            pass.set_pipeline(&self.lines);
                            pass.draw(0..6, lines.clone());
                        }
                        let lights = &sprite_ranges[batch_index];
                        if let (Some(buffer), false) = (&sprite_buffer, lights.is_empty()) {
                            pass.set_pipeline(&self.sprites);
                            pass.set_vertex_buffer(0, buffer.slice(..));
                            pass.draw(0..6, lights.clone());
                        }
                        for (pipeline, ranges) in
                            [(&self.flames, &flame_ranges), (&self.bodies, &body_ranges)]
                        {
                            let burning = &ranges[batch_index];
                            if let (Some(buffer), false) = (&flame_buffer, burning.is_empty()) {
                                pass.set_pipeline(pipeline);
                                pass.set_vertex_buffer(0, buffer.slice(..));
                                pass.draw(0..6, burning.clone());
                            }
                        }
                        let sparks = &spark_ranges[batch_index];
                        if let (Some(buffer), false) = (&spark_buffer, sparks.is_empty()) {
                            pass.set_pipeline(&self.sparks);
                            pass.set_vertex_buffer(0, buffer.slice(..));
                            pass.draw(0..6, sparks.clone());
                        }
                        let atmospheres = &shell_ranges[batch_index];
                        if let (Some(buffer), false) = (&shell_buffer, atmospheres.is_empty()) {
                            pass.set_pipeline(&self.shells);
                            pass.set_vertex_buffer(0, buffer.slice(..));
                            pass.draw(0..6, atmospheres.clone());
                        }
                    }
                }
                if phase > 0 {
                    continue;
                }
                for &batch_index in group {
                    let clouds = &volume_ranges[batch_index];
                    if let (Some(buffer), false) = (&volume_buffer, clouds.is_empty()) {
                        pass.set_bind_group(1, &self.fire_frames, &[]);
                        pass.set_pipeline(&self.volumes);
                        pass.set_vertex_buffer(0, buffer.slice(..));
                        pass.draw(0..6, clouds.clone());
                    }
                }
            }
        }
        if let Some(timer) = self.gpu_timer.as_mut() {
            timer.stamp(&mut encoder, format!("p{last_pass}"));
        }
        // The temporal filter runs after the world and before the bloom: last frame's picture,
        // reprojected by the eye's movement, is blended under this frame's where it agrees
        // with the neighbourhood. Without a usable history it starts from this frame.
        let mut shown = resolved_view.clone();
        if let (true, Some(history), Some(reprojection)) = (
            self.quality.taa && self.quality.samples > 1 && !overlay,
            targets.history.as_ref(),
            self.reprojection,
        ) {
            let views = history
                .each_ref()
                .map(|texture| texture.create_view(&Default::default()));
            let read = self.taa_index;
            let write = 1 - read;
            if !self.taa_valid {
                fn copy(texture: &wgpu::Texture) -> wgpu::TexelCopyTextureInfo<'_> {
                    wgpu::TexelCopyTextureInfo {
                        texture,
                        mip_level: 0,
                        origin: wgpu::Origin3d::ZERO,
                        aspect: wgpu::TextureAspect::All,
                    }
                }
                encoder.copy_texture_to_texture(
                    copy(&targets.resolved),
                    copy(&history[read]),
                    wgpu::Extent3d {
                        width: targets.inner.0,
                        height: targets.inner.1,
                        depth_or_array_layers: 1,
                    },
                );
                self.taa_valid = true;
                shown = views[read].clone();
            } else {
                let current = scene.projection;
                let previous = reprojection.previous_projection;
                let uniforms = TemporalUniforms {
                    current: [
                        current.x_scale,
                        current.y_scale,
                        current.y_offset,
                        current.near,
                    ],
                    previous: [
                        previous.x_scale,
                        previous.y_scale,
                        previous.y_offset,
                        previous.near,
                    ],
                    rotation: reprojection
                        .rotation
                        .map(|row| [row[0], row[1], row[2], 0.0]),
                    translation: [
                        reprojection.translation[0],
                        reprojection.translation[1],
                        reprojection.translation[2],
                        0.0,
                    ],
                    viewport: [targets.inner.0 as f32, targets.inner.1 as f32, 0.12, 1.0],
                    jitter: [
                        self.jitter[0],
                        self.jitter[1],
                        self.previous_jitter[0],
                        self.previous_jitter[1],
                    ],
                };
                let buffer =
                    frame
                        .taa
                        .upload(&self.device, &self.queue, bytemuck::bytes_of(&uniforms));
                if let Some(buffer) = buffer {
                    let bindings = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("temporal bindings"),
                        layout: &self.taa_layout,
                        entries: &[
                            wgpu::BindGroupEntry {
                                binding: 0,
                                resource: wgpu::BindingResource::TextureView(&resolved_view),
                            },
                            wgpu::BindGroupEntry {
                                binding: 1,
                                resource: wgpu::BindingResource::TextureView(&views[read]),
                            },
                            wgpu::BindGroupEntry {
                                binding: 2,
                                resource: wgpu::BindingResource::TextureView(&depth_view),
                            },
                            wgpu::BindGroupEntry {
                                binding: 3,
                                resource: wgpu::BindingResource::Sampler(&self.sampler),
                            },
                            wgpu::BindGroupEntry {
                                binding: 4,
                                resource: buffer.as_entire_binding(),
                            },
                        ],
                    });
                    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("temporal filter"),
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view: &views[write],
                            depth_slice: None,
                            resolve_target: None,
                            ops: wgpu::Operations {
                                load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                                store: wgpu::StoreOp::Store,
                            },
                        })],
                        depth_stencil_attachment: None,
                        timestamp_writes: None,
                        occlusion_query_set: None,
                        multiview_mask: None,
                    });
                    pass.set_pipeline(&self.taa);
                    pass.set_bind_group(0, &bindings, &[]);
                    pass.draw(0..3, 0..1);
                    self.taa_index = write;
                    shown = views[write].clone();
                }
            }
        } else {
            self.taa_valid = false;
        }
        let grade = if self.grade.knee > 0.0 || self.grade.exposure != 1.0 || self.grade.adapt {
            [self.grade.exposure.max(0.0) * self.eye, self.grade.knee]
        } else {
            [1.0, 0.0]
        };
        let bloom = if overlay { 0.0 } else { scene.bloom.max(0.0) };
        if let Some(timer) = self.gpu_timer.as_mut() {
            timer.stamp(&mut encoder, "temporal");
        }
        self.bloom(&mut encoder, targets, &shown, bloom, grade, overlay);
        if let Some(timer) = self.gpu_timer.as_mut() {
            timer.stamp(&mut encoder, "bloom");
            timer.resolve(&mut encoder);
        }
        self.frame = frame;
        if std::env::var_os("FFE_PROFILE_MODERN").is_some() {
            let [meshes, mesh_bytes, mesh_nanos] = MESH_PROFILE.with(|p| p.replace([0; 3]));
            eprintln!(
                "MODERN encode stages ms | targets {targets_at:.2} | close_maps {:.2} | colour {:.2} | shadow {:.2} | setup {:.2} | batches {batches_ms:.2} | passes {:.2}",
                close_at - targets_at,
                uploaded_at - close_at,
                shadow_at - uploaded_at,
                before_batches - shadow_at,
                passes_started.elapsed().as_secs_f64() * 1000.0
            );
            eprintln!(
                "MODERN encode total {:.2} ms batches {batches_ms:.2} ms passes {:.2} ms new_meshes {meshes} ({} MiB, {:.2} ms)",
                encode_started.elapsed().as_secs_f64() * 1000.0,
                passes_started.elapsed().as_secs_f64() * 1000.0,
                mesh_bytes >> 20,
                mesh_nanos as f64 / 1.0e6
            );
        }
        encoder
    }

    fn render_pixels(&mut self, scene: &Scene, overlay: bool) -> Result<Vec<u32>, String> {
        let profile = std::env::var_os("FFE_PROFILE_MODERN")
            .is_some()
            .then(std::time::Instant::now);
        let mut encoder = self.encode_scene(scene, overlay);
        let device = &self.device;
        let targets = self.targets.as_ref().unwrap();
        let (width, height) = (targets.width, targets.height);
        let shown = &targets.bloomed;
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: shown,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &targets.readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(targets.padded_row),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        let encode_ms = profile.map(|start| start.elapsed().as_secs_f64() * 1000.0);
        self.queue.submit([encoder.finish()]);
        let slice = targets.readback.slice(..);
        let (sender, receiver) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |result| {
            let _ = sender.send(result);
        });
        device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|error| format!("GPU wait: {error}"))?;
        receiver
            .recv()
            .map_err(|error| format!("GPU readback: {error}"))?
            .map_err(|error| format!("GPU readback: {error}"))?;
        let mapped_ms = profile.map(|start| start.elapsed().as_secs_f64() * 1000.0);
        let mut pixels = Vec::with_capacity((width * height) as usize);
        {
            let data = slice
                .get_mapped_range()
                .map_err(|error| format!("GPU readback: {error}"))?;
            for row in data.chunks_exact(targets.padded_row as usize) {
                let words: &[u32] = bytemuck::cast_slice(&row[..width as usize * 4]);
                let mask = if overlay { u32::MAX } else { 0xff_ffff };
                pixels.extend(words.iter().map(|&word| u32::from_le(word) & mask));
            }
        }
        targets.readback.unmap();
        if self.grade.adapt && !overlay {
            self.update_eye(measure_picture(&pixels, width as usize));
        }
        if let (Some(start), Some(encode), Some(mapped)) = (profile, encode_ms, mapped_ms) {
            eprintln!(
                "MODERN GPU ms encode {encode:.2} execute+map {:.2} copy {:.2}",
                mapped - encode,
                start.elapsed().as_secs_f64() * 1000.0 - mapped
            );
        }
        Ok(pixels)
    }
}

impl Renderer {
    /// The bloom and the last pass: the resolved picture's bright parts at quarter size, blurred
    /// in two axes, then added to it and brought back to the screen's
    /// range in `bloomed`.
    fn bloom(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        targets: &Targets,
        source: &wgpu::TextureView,
        strength: f32,
        grade: [f32; 2],
        overlay: bool,
    ) {
        let device = &self.device;
        let view = |texture: &wgpu::Texture| texture.create_view(&Default::default());
        let bloomed = view(&targets.bloomed);
        let glow = [view(&targets.glow[0]), view(&targets.glow[1])];
        let (inner_width, inner_height) = targets.inner;
        let full = [
            1.0 / inner_width as f32,
            1.0 / inner_height as f32,
            0.0,
            0.0,
        ];
        let quarter = [
            1.0 / targets.glow[0].width() as f32,
            1.0 / targets.glow[0].height() as f32,
            0.0,
            0.0,
        ];
        // The last pass reads the supersampled picture at four points of each output pixel
        // (all at its centre without supersampling, which leaves the picture exact).
        let spread = if targets.inner == (targets.width, targets.height) {
            0.0
        } else {
            1.0
        };
        let output = [
            full[0],
            full[1],
            spread / targets.width as f32,
            spread / targets.height as f32,
        ];
        let pass = |encoder: &mut wgpu::CommandEncoder,
                    pipeline: &wgpu::RenderPipeline,
                    target: &wgpu::TextureView,
                    source: &wgpu::TextureView,
                    extra: &wgpu::TextureView,
                    uniforms: PostUniforms| {
            let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("bloom uniforms"),
                contents: bytemuck::bytes_of(&uniforms),
                usage: wgpu::BufferUsages::UNIFORM,
            });
            let bindings = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("bloom bindings"),
                layout: &self.post_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(source),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(extra),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: buffer.as_entire_binding(),
                    },
                ],
            });
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("bloom"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &bindings, &[]);
            pass.draw(0..3, 0..1);
        };
        let uniforms = |params: [f32; 4], texel: [f32; 4]| PostUniforms { params, texel };
        // Without bloom only the last pass runs (the glow is multiplied by nothing).
        if strength > 0.0 {
            pass(
                encoder,
                &self.bright,
                &glow[0],
                source,
                source,
                uniforms([0.0, 0.0, BLOOM_THRESHOLD, 0.0], full),
            );
            pass(
                encoder,
                &self.blur,
                &glow[1],
                &glow[0],
                &glow[0],
                uniforms([1.0, 0.0, 0.0, 0.0], quarter),
            );
            pass(
                encoder,
                &self.blur,
                &glow[0],
                &glow[1],
                &glow[1],
                uniforms([0.0, 1.0, 0.0, 0.0], quarter),
            );
        }
        pass(
            encoder,
            &self.combine,
            &bloomed,
            source,
            &glow[0],
            uniforms(
                [grade[0], grade[1], u8::from(overlay) as f32, strength],
                output,
            ),
        );
    }

    /// Put the scene's maps in the GPU array, uploading (with mip levels) only those not
    /// already there; returns each one's layer. Layers are reused least recently used first.
    fn upload_maps(&mut self, maps: &[IndexMap]) -> Vec<u32> {
        let device = &self.device;
        let faces = self.face_maps.get_or_insert_with(|| {
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("face maps"),
                size: wgpu::Extent3d {
                    width: MAP_SIZE,
                    height: MAP_SIZE,
                    depth_or_array_layers: MAP_LAYERS,
                },
                mip_level_count: MAP_SIZE.ilog2() + 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rg8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let view = texture.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D2Array),
                ..Default::default()
            });
            FaceMaps {
                texture,
                view,
                layers: vec![None; MAP_LAYERS as usize],
                by_id: Default::default(),
                frame: 0,
            }
        });
        faces.frame += 1;
        let frame = faces.frame;
        let mut out = Vec::with_capacity(maps.len());
        for source in maps {
            let known = (source.id != 0)
                .then(|| faces.by_id.get(&source.id).copied())
                .flatten();
            let layer = match known {
                Some(layer) => layer,
                None => {
                    // An empty layer, else the one used longest ago.
                    let layer = (0..faces.layers.len())
                        .min_by_key(|&k| faces.layers[k].map_or(0, |(_, used)| used))
                        .unwrap_or(0);
                    if let Some((old, _)) = faces.layers[layer].take() {
                        faces.by_id.remove(&old);
                    }
                    upload(&self.queue, &faces.texture, layer as u32, source);
                    if source.id != 0 {
                        faces.by_id.insert(source.id, layer);
                    }
                    layer
                }
            };
            faces.layers[layer] = Some((source.id, frame));
            out.push(layer as u32);
        }
        out
    }
}

impl Renderer {
    /// Put the scene's full-colour maps in their GPU array (RGBA, with mip levels), uploading
    /// only those not already there; returns each one's layer, reused least recently used first.
    fn upload_colour_maps(
        &mut self,
        maps: &[ColourMap],
        close: &[usize],
        packed: &[bool],
    ) -> Vec<u32> {
        let device = &self.device;
        let faces = self.colour_maps.get_or_insert_with(|| {
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("colour maps"),
                size: wgpu::Extent3d {
                    width: MAP_SIZE,
                    height: MAP_SIZE,
                    depth_or_array_layers: MAP_LAYERS + CITY_LAYERS,
                },
                mip_level_count: MAP_SIZE.ilog2() + 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let view = texture.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D2Array),
                ..Default::default()
            });
            FaceMaps {
                texture,
                view,
                layers: vec![None; (MAP_LAYERS + CITY_LAYERS) as usize],
                by_id: Default::default(),
                frame: 0,
            }
        });
        faces.frame += 1;
        let frame = faces.frame;
        self.large_maps.begin(device, maps, close);
        self.fine_maps.hold(device, &self.queue, maps);
        let mut out = vec![NOT_YET; maps.len()];
        for &index in close {
            let preparer = self.city_streaming.then_some((&mut self.preparer, frame));
            if let Some(layer) = self.large_maps.place(&self.queue, &maps[index], preparer) {
                out[index] = layer;
            }
        }
        let mut city_uploads = 0;
        let maps_with_indices = maps.iter().enumerate();
        let packed_at = |index: usize| packed.get(index).copied().unwrap_or(false);
        // Packed detail maps first, so they get the low layers before anything else does.
        let ordered = maps_with_indices
            .clone()
            .filter(|(index, map)| map.id & SHIP_MATERIAL_MAP == 0 && packed_at(*index))
            .chain(
                maps_with_indices
                    .clone()
                    .filter(|(index, map)| map.id & SHIP_MATERIAL_MAP == 0 && !packed_at(*index)),
            )
            .chain(maps_with_indices.filter(|(_, map)| map.id & SHIP_MATERIAL_MAP != 0));
        for (index, source) in ordered {
            if out[index] != NOT_YET {
                continue;
            }
            if let Some(layer) = self.fine_maps.layer(source) {
                out[index] = layer;
                continue;
            }
            let mut known = (source.id != 0)
                .then(|| faces.by_id.get(&source.id).copied())
                .flatten();
            let city = source.id & CITY_MAP != 0;
            let low_wanted = packed_at(index) && !city;
            if let Some(layer) = known {
                // A packed detail map sitting above the low layers moves down.
                if low_wanted && layer >= PACKED_DETAIL_LAYERS {
                    faces.layers[layer] = None;
                    faces.by_id.remove(&source.id);
                    known = None;
                }
            }
            let layer = match known {
                Some(layer) => {
                    count_upload(5);
                    layer
                }
                None => {
                    // Each kind keeps to its own layers, least recently used first.
                    let own = if city {
                        MAP_LAYERS as usize..faces.layers.len()
                    } else {
                        0..MAP_LAYERS as usize
                    };
                    // Not in use this frame first; then the side that suits the map (packed
                    // detail maps low, the rest high); then the least recently used.
                    let layer = own
                        .min_by_key(|&k| {
                            let slot = faces.layers[k];
                            let used = slot.map_or(0, |(_, used)| used);
                            let in_use = slot.is_some_and(|(_, used)| used == frame);
                            let wrong_side = if city {
                                false
                            } else if low_wanted {
                                k >= PACKED_DETAIL_LAYERS
                            } else {
                                k < PACKED_DETAIL_LAYERS
                            };
                            (in_use, wrong_side, used)
                        })
                        .unwrap_or(0);
                    // The low layers are all busy: the map waits rather than land where its
                    // 6-bit packed layer number cannot name it.
                    if low_wanted && layer >= PACKED_DETAIL_LAYERS {
                        continue;
                    }
                    let taken = faces.layers[layer].is_some_and(|(_, used)| used == frame);
                    if city {
                        let spent = self.city_streaming && city_uploads >= CITY_TEXTURES_A_FRAME;
                        if taken || spent {
                            continue;
                        }
                        city_uploads += 1;
                    }
                    if taken {
                        continue;
                    }
                    // While streaming, a big map is resampled on a worker and left out of
                    // the picture (its faces are skipped) until it is ready.
                    let prepared = if self.city_streaming
                        && source.id != 0
                        && u64::from(source.width) * u64::from(source.height) >= prepare::BIG_TEXELS
                    {
                        match self.preparer.take(source, MAP_SIZE, frame) {
                            Some(levels) => Some(levels),
                            None => continue,
                        }
                    } else {
                        None
                    };
                    if let Some((old, _)) = faces.layers[layer].take() {
                        faces.by_id.remove(&old);
                    }
                    count_upload(4);
                    match prepared {
                        Some(levels) => write_levels(
                            &self.queue,
                            &faces.texture,
                            layer as u32,
                            MAP_SIZE,
                            &levels,
                        ),
                        None => upload_colour(
                            &self.queue,
                            &faces.texture,
                            layer as u32,
                            MAP_SIZE,
                            source,
                        ),
                    }
                    if source.id != 0 {
                        faces.by_id.insert(source.id, layer);
                    }
                    layer
                }
            };
            faces.layers[layer] = Some((source.id, frame));
            out[index] = layer as u32;
        }
        self.preparer.prune(frame);
        out
    }
}

/// The colour maps whose layer numbers the shader reads from 6-bit fields: the grass and paving
/// pairs (colour and the data map after it) of landscaped meshes and of full-colour faces.
fn packed_detail_maps(scene: &Scene) -> Vec<bool> {
    let count = scene.colour_maps.len();
    let mut needed = vec![false; count];
    let mut mark = |first: usize| {
        for index in [first, first + 1] {
            if let Some(slot) = needed.get_mut(index) {
                *slot = true;
            }
        }
    };
    for batch in &scene.batches {
        for instance in &batch.meshes {
            if let Some([grass, paving]) = instance.landscaping {
                mark(usize::from(grass));
                mark(usize::from(paving));
            }
        }
        for triangle in batch.triangles.iter().chain(&batch.translucent_faces) {
            let Some(face) = triangle.texture.filter(|_| triangle.fire.is_none()) else {
                continue;
            };
            if face.colour
                && (face.map as usize) < count
                && face.palette != FaceTexture::LIT_SIGN
                && face.palette & 0xf000_0000 != FaceTexture::SHIP_MATERIAL
                && face.palette & 0x8000_0000 != 0
            {
                mark((face.palette & 0xffff) as usize);
                mark(((face.palette >> 16) & 0x7fff) as usize);
            }
        }
    }
    needed
}

/// The high-resolution array is reserved for the nearest visible users of an
/// atlas. Geometry already culled by the caller and shadow-only draws stay out.
fn close_colour_maps(scene: &Scene) -> Vec<usize> {
    const CLOSE_MM: f32 = 200_000.0;
    if !scene.colour_maps.iter().any(|map| map.id & LARGE_MAP != 0) {
        return Vec::new();
    }
    let mut distance = vec![f32::INFINITY; scene.colour_maps.len()];
    let outdoor: Vec<_> = scene
        .colour_maps
        .iter()
        .enumerate()
        .filter_map(|(index, map)| (map.id & (ROCK_DETAIL | GRASS_DETAIL) != 0).then_some(index))
        .collect();
    let projection = &scene.projection;
    for batch in &scene.batches {
        let scale = if batch.depth_scale > 0.0 {
            batch.depth_scale
        } else {
            1.0
        };
        let mut record = |map: u32, [low, high]: [[f32; 3]; 2]| {
            let z = high[2];
            let x = z / projection.x_scale;
            let y = z / projection.y_scale;
            if z < projection.near / scale
                || low[0] > x
                || high[0] < -x
                || low[1] > (1.0 - projection.y_offset) * y
                || high[1] < (-1.0 - projection.y_offset) * y
            {
                return;
            }
            let squared: f32 = (0..3).map(|k| low[k].max(-high[k]).max(0.0).powi(2)).sum();
            let index = map as usize;
            let squared = if scene.colour_maps[index].id & PLAYER_SHIP_MAP != 0 {
                -1.0
            } else {
                squared * scale * scale
            };
            distance[index] = distance[index].min(squared);
        };
        let high = |map: u32| {
            scene
                .colour_maps
                .get(map as usize)
                .is_some_and(|map| map.id & LARGE_MAP != 0)
        };
        for mesh in batch.meshes.iter().filter(|mesh| !mesh.shadow_only) {
            if high(mesh.map) {
                record(mesh.map, mesh.view_bounds());
            }
            if !outdoor.is_empty() && mesh.indices.is_some() && mesh.geology.is_some() {
                let bounds = mesh.view_bounds();
                for &index in &outdoor {
                    record(index as u32, bounds);
                }
            }
        }
        for face in batch.triangles.iter().chain(&batch.translucent_faces) {
            // The large art a face wears: its own picture or a pair of material maps.
            let worn = face.texture.map(|texture| {
                if texture.map == FaceTexture::PAD_NUMBER {
                    [texture.palette.checked_sub(1), None, None]
                } else if [u32::MAX, u32::MAX - 5, u32::MAX - 7, u32::MAX - 19]
                    .contains(&texture.map)
                    || FaceTexture::is_concrete(texture.map)
                {
                    let [colour, data] = texture
                        .palette
                        .checked_sub(1)
                        .map_or([None; 2], |pair| [Some(pair & 0xffff), Some(pair >> 16)]);
                    let imperfections = (FaceTexture::is_concrete(texture.map)
                        && texture.terrain_z[0] <= -1025.0)
                        .then(|| (((-texture.terrain_z[0] - 1.0) as u32) >> 10) - 1);
                    [colour, data, imperfections]
                } else {
                    [texture.colour.then_some(texture.map), None, None]
                }
            });
            for map in worn
                .into_iter()
                .flatten()
                .flatten()
                .filter(|&map| high(map))
            {
                record(
                    map,
                    [
                        std::array::from_fn(|k| {
                            face.positions
                                .map(|p| p[k])
                                .into_iter()
                                .fold(f32::INFINITY, f32::min)
                        }),
                        std::array::from_fn(|k| {
                            face.positions
                                .map(|p| p[k])
                                .into_iter()
                                .fold(f32::NEG_INFINITY, f32::max)
                        }),
                    ],
                );
            }
        }
    }
    let mut maps: Vec<_> = (0..distance.len())
        .filter(|&index| distance[index] <= CLOSE_MM * CLOSE_MM)
        .collect();
    maps.sort_unstable_by(|&a, &b| distance[a].total_cmp(&distance[b]).then(a.cmp(&b)));
    maps
}

// Per-frame upload counters for `FFE_PROFILE_MODERN`: uploads, source texels, then
// uploads by path (large array, fine array, ordinary faces).
thread_local! {
    static UPLOAD_PROFILE: std::cell::Cell<[u64; 6]> = const { std::cell::Cell::new([0; 6]) };
}

thread_local! {
    // Retained meshes sent to the GPU this frame: count, bytes, nanoseconds.
    static MESH_PROFILE: std::cell::Cell<[u64; 3]> = const { std::cell::Cell::new([0; 3]) };
}

fn count_mesh_upload(bytes: u64, time: std::time::Duration) {
    MESH_PROFILE.with(|p| {
        let v = p.get();
        p.set([v[0] + 1, v[1] + bytes, v[2] + time.as_nanos() as u64]);
    });
}

/// Count one upload on `path` (2 large, 3 fine, 4 ordinary) for the profile.
pub(crate) fn count_upload(path: usize) {
    UPLOAD_PROFILE.with(|p| {
        let mut v = p.get();
        v[path] += 1;
        p.set(v);
    });
}

/// Upload one map into `layer`, resampled to a square of side `side` with its mip levels.
fn upload_colour(
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    layer: u32,
    side: u32,
    source: &ColourMap,
) {
    UPLOAD_PROFILE.with(|p| {
        let mut v = p.get();
        v[0] += 1;
        v[1] += (source.width as u64) * (source.height as u64);
        p.set(v);
    });
    write_levels(queue, texture, layer, side, &prepare::levels(source, side));
}

/// Write a map's prepared mip levels (level 0 first, from [`prepare::levels`]) into `layer`.
fn write_levels(
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    layer: u32,
    side: u32,
    levels: &[Vec<u8>],
) {
    for (mip, level) in levels.iter().enumerate() {
        let size = side >> mip;
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: mip as u32,
                origin: wgpu::Origin3d {
                    x: 0,
                    y: 0,
                    z: layer,
                },
                aspect: wgpu::TextureAspect::All,
            },
            level,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(size * 4),
                rows_per_image: Some(size),
            },
            wgpu::Extent3d {
                width: size,
                height: size,
                depth_or_array_layers: 1,
            },
        );
    }
}

/// A map at `size` by `size`, sampled bilinearly at texel centres. Transparency is premultiplied
/// before filtering. A side at least twice the target is first averaged down in halves.
pub fn resample_rgba(map: &ColourMap, size: u32) -> Vec<u8> {
    // Exterior surface maps can store occlusion or height in the alpha channel.
    let premultiply = map.id & SURFACE_DETAIL == 0;
    let (mut width, mut height) = (map.width.max(1) as usize, map.height.max(1) as usize);
    let bytes = width * height * 4;
    if map.width == size && map.height == size && map.rgba.len() >= bytes {
        let mut out = map.rgba[..bytes].to_vec();
        if premultiply {
            for texel in out.chunks_exact_mut(4) {
                let alpha = u32::from(texel[3]);
                if alpha < 255 {
                    for channel in &mut texel[..3] {
                        *channel = ((u32::from(*channel) * alpha + 127) / 255) as u8;
                    }
                }
            }
        }
        return out;
    }
    // Eight-bit premultiplied texels, one buffer per halving: a full-resolution source
    // costs 4 bytes a texel instead of an f32 quadruple.
    let source = |k: usize| map.rgba.get(k).copied().unwrap_or(0);
    let mut level = vec![0u8; width * height * 4];
    for (at, texel) in level.chunks_exact_mut(4).enumerate() {
        let alpha = source(at * 4 + 3);
        texel[3] = alpha;
        for (c, channel) in texel[..3].iter_mut().enumerate() {
            let value = u32::from(source(at * 4 + c));
            *channel = if premultiply {
                ((value * u32::from(alpha) + 127) / 255) as u8
            } else {
                value as u8
            };
        }
    }
    let size = size as usize;
    while width >= size * 2 || height >= size * 2 {
        let (sx, sy) = (
            if width >= size * 2 { 2 } else { 1 },
            if height >= size * 2 { 2 } else { 1 },
        );
        let (w, h) = (width / sx, height / sy);
        let count = (sx * sy) as u32;
        let mut next = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                for c in 0..4 {
                    let mut sum = 0u32;
                    for dy in 0..sy {
                        for dx in 0..sx {
                            let at = ((y * sy + dy) * width + x * sx + dx) * 4 + c;
                            sum += u32::from(level[at]);
                        }
                    }
                    next[(y * w + x) * 4 + c] = ((sum + count / 2) / count) as u8;
                }
            }
        }
        level = next;
        (width, height) = (w, h);
    }
    let mut out = Vec::with_capacity(size * size * 4);
    for y in 0..size {
        let fy = ((y as f32 + 0.5) * height as f32 / size as f32 - 0.5).max(0.0);
        let (y0, ty) = (fy.floor() as usize, fy.fract());
        let y1 = (y0 + 1).min(height - 1);
        let y0 = y0.min(height - 1);
        for x in 0..size {
            let fx = ((x as f32 + 0.5) * width as f32 / size as f32 - 0.5).max(0.0);
            let (x0, tx) = (fx.floor() as usize, fx.fract());
            let x1 = (x0 + 1).min(width - 1);
            let x0 = x0.min(width - 1);
            let texel = |x: usize, y: usize, k: usize| f32::from(level[(y * width + x) * 4 + k]);
            for k in 0..4 {
                let top = texel(x0, y0, k) * (1.0 - tx) + texel(x1, y0, k) * tx;
                let bottom = texel(x0, y1, k) * (1.0 - tx) + texel(x1, y1, k) * tx;
                out.push((top * (1.0 - ty) + bottom * ty).round() as u8);
            }
        }
    }
    out
}

/// The next mip level of an RGBA square: each pixel the average of four.
fn halve_rgba(level: &[u8], size: u32) -> Vec<u8> {
    let (size, half) = (size as usize, (size / 2) as usize);
    let mut out = vec![0; half * half * 4];
    for (y, row) in out.chunks_exact_mut(half.max(1) * 4).enumerate() {
        let above = &level[2 * y * size * 4..][..half * 8];
        let below = &level[(2 * y + 1) * size * 4..][..half * 8];
        for ((pixel, a), b) in row
            .chunks_exact_mut(4)
            .zip(above.chunks_exact(8))
            .zip(below.chunks_exact(8))
        {
            for c in 0..4 {
                let sum =
                    u32::from(a[c]) + u32::from(a[c + 4]) + u32::from(b[c]) + u32::from(b[c + 4]);
                pixel[c] = ((sum + 2) / 4) as u8;
            }
        }
    }
    out
}

/// The face maps' GPU array and which map each layer holds: `(id, frame last used)`.
struct FaceMaps {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    layers: Vec<Option<(u64, u64)>>,
    /// Which layer holds each map id, so a frame's maps are found without a scan.
    by_id: std::collections::HashMap<u64, usize>,
    frame: u64,
}

/// Upload one map into `layer` of the array, with its mip levels.
fn upload(queue: &wgpu::Queue, texture: &wgpu::Texture, layer: u32, source: &IndexMap) {
    let levels = MAP_SIZE.ilog2() + 1;
    let mut level = resample(source, MAP_SIZE);
    for mip in 0..levels {
        let size = MAP_SIZE >> mip;
        let bytes: Vec<u8> = level.iter().flat_map(|t| t.to_le_bytes()).collect();
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: mip,
                origin: wgpu::Origin3d {
                    x: 0,
                    y: 0,
                    z: layer,
                },
                aspect: wgpu::TextureAspect::All,
            },
            &bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(size * 2),
                rows_per_image: Some(size),
            },
            wgpu::Extent3d {
                width: size,
                height: size,
                depth_or_array_layers: 1,
            },
        );
        level = halve(&level, size);
    }
}

/// A map at `size` by `size`, each texel the nearest of the source (indices cannot be blended).
fn resample(map: &IndexMap, size: u32) -> Vec<u16> {
    let (width, height) = (map.width.max(1), map.height.max(1));
    (0..size * size)
        .map(|at| {
            let (x, y) = (at % size, at / size);
            let from = (y * height / size) * width + x * width / size;
            map.texels.get(from as usize).copied().unwrap_or(0)
        })
        .collect()
}

/// The next mip level: each texel the index most of its four share (the first of them when they
/// all differ) with their mean detail.
fn halve(level: &[u16], size: u32) -> Vec<u16> {
    let half = (size / 2).max(1) as usize;
    let size = size as usize;
    let mut out = Vec::with_capacity(half * half);
    for y in 0..half {
        for x in 0..half {
            let at = |dx: usize, dy: usize| {
                level[(2 * y + dy).min(size - 1) * size + (2 * x + dx).min(size - 1)]
            };
            let four = [at(0, 0), at(1, 0), at(0, 1), at(1, 1)];
            let count = |t: u16| four.iter().filter(|o| *o & 0xff == t & 0xff).count();
            let index = four.iter().copied().max_by_key(|t| count(*t)).unwrap_or(0) & 0xff;
            let detail = four.iter().map(|t| u32::from(t >> 8)).sum::<u32>() / 4;
            out.push(index | (detail as u16) << 8);
        }
    }
    out
}

/// A line cut to the part at least `near` ahead of the eye, or `None` when none of it is.
fn clip_line([a, b]: [[f32; 3]; 2], near: f32) -> Option<[[f32; 3]; 2]> {
    match (a[2] >= near, b[2] >= near) {
        (true, true) => Some([a, b]),
        (false, false) => None,
        (front, _) => {
            let (inside, outside) = if front { (a, b) } else { (b, a) };
            let t = (inside[2] - near) / (inside[2] - outside[2]);
            let cut: [f32; 3] = std::array::from_fn(|k| inside[k] + (outside[k] - inside[k]) * t);
            Some(if front { [a, cut] } else { [cut, b] })
        }
    }
}

/// An atmosphere in units of its outer radius, or `None` when it has no thickness.
/// Conservative plane tests against the normalized atmosphere sphere.
fn shell_in_view(shell: &Shell, projection: &Projection) -> bool {
    let [x, y, z] = shell.centre;
    let sx = projection.x_scale;
    let sy = projection.y_scale;
    let top = 1.0 - projection.y_offset;
    let bottom = 1.0 + projection.y_offset;
    z >= -1.0
        && (x * sx).abs() <= z + sx.hypot(1.0)
        && y * sy <= z * top + sy.hypot(top)
        && -y * sy <= z * bottom + sy.hypot(bottom)
}

fn shell(atmosphere: &Atmosphere, skin: f32) -> Option<Shell> {
    let outer = atmosphere.outer;
    (outer > atmosphere.radius && atmosphere.radius > 0.0 && outer.is_finite()).then(|| Shell {
        centre: atmosphere.centre.map(|c| c / outer),
        radius: atmosphere.radius / outer,
        colour: atmosphere.colour,
        density: atmosphere.density,
        sun: atmosphere.sun,
        glow: atmosphere.glow,
        skin,
        flags: u32::from(atmosphere.blue_daylight) | (u32::from(atmosphere.ground_backdrop) << 1),
        absorption: atmosphere.absorption,
    })
}

/// An image as BGRA bytes, opaque, except the `key` colour, which is transparent.
fn bgra_words(pixels: &[u32], key: Option<u32>) -> Vec<u32> {
    pixels
        .iter()
        .map(|p| {
            let rgb = p & 0xff_ffff;
            let alpha = if Some(rgb) == key { 0 } else { 0xff00_0000 };
            (rgb | alpha).to_le()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_large_reduction_averages_every_texel() {
        // One white column in four: a two-sample bilinear reduction would miss it.
        let rgba: Vec<u8> = (0..16)
            .flat_map(|k| [if k % 4 == 0 { 255 } else { 0 }, 0, 0, 255])
            .collect();
        let map = super::ColourMap {
            id: 0,
            width: 4,
            height: 4,
            rgba: rgba.into(),
        };
        assert_eq!(super::resample_rgba(&map, 1), [64, 0, 0, 255]);
    }

    use super::*;

    #[test]
    fn kept_buffers_grow_to_fit_and_keep_their_room() {
        // A first small write still asks for a page, so tiny lists share one buffer.
        assert_eq!(FrameBuffer::grown(0, 1), 4096);
        assert_eq!(FrameBuffer::grown(0, 5000), 8192);
        // Growing by half again avoids a reallocation for every few more bytes.
        assert_eq!(FrameBuffer::grown(8192, 9000), 12288);
        assert_eq!(FrameBuffer::grown(8192, 20000), 20480);
    }

    fn triangle(z: f32, colour: [f32; 4]) -> Triangle {
        Triangle {
            positions: [[-z, -z, z], [z, -z, z], [0.0, z, z]],
            colours: [colour; 3],
            texture: None,
            fire: None,
            normals: None,
        }
    }

    #[test]
    fn the_eye_adapts_to_what_is_lit_and_ignores_space() {
        let dark = vec![0x00_00_00u32; 4000];
        assert_eq!(measure_picture(&dark, 80), None, "nothing lit says nothing");
        let grey = vec![0x4d_4d_4du32; 4000];
        let (mean, covered) = measure_picture(&grey, 80).unwrap();
        assert!(
            (mean - 0.302).abs() < 0.01 && covered > 0.99,
            "{mean} {covered}"
        );
        // A mostly black picture with a few lit pixels is not boosted: it drifts back to 1.
        let mut space = vec![0u32; 4000];
        space[..60].fill(0x10_10_10);
        let measured = measure_picture(&space, 80);
        assert!(
            adapt_exposure(1.4, measured, 0.1) < 1.4,
            "returns to normal"
        );
        // A dim lit scene is brightened, a bright one darkened; neither past the range, and
        // darkening is quicker than brightening.
        let dim = Some((0.1, 1.0));
        let bright = Some((0.8, 1.0));
        let up = adapt_exposure(1.0, dim, 0.1);
        let down = adapt_exposure(1.0, bright, 0.1);
        assert!(up > 1.0 && down < 1.0, "{up} {down}");
        assert!(1.0 - down > up - 1.0, "darkening is quicker: {down} {up}");
        let mut e = 1.0;
        for _ in 0..400 {
            e = adapt_exposure(e, Some((0.001, 1.0)), 0.1);
        }
        assert!((e - ADAPT_RANGE.1).abs() < 1e-3, "clamped high: {e}");
        for _ in 0..400 {
            e = adapt_exposure(e, Some((0.99, 1.0)), 0.1);
        }
        assert!((e - ADAPT_RANGE.0).abs() < 1e-3, "clamped low: {e}");
        // A long pause (a loading stall) moves it no further than a quarter second would.
        assert_eq!(
            adapt_exposure(1.0, dim, 30.0),
            adapt_exposure(1.0, dim, 0.25)
        );
    }

    #[test]
    fn port_pavement_keeps_its_depth_when_a_corner_passes_behind_the_eye() {
        let Ok(mut renderer) = Renderer::new() else {
            return;
        };
        // A long surface in front of and behind the cockpit, with a slightly
        // higher terrain face that the pavement's depth offset should beat.
        let surface = |height, colour, texture| Triangle {
            positions: [
                [0.0, height, -10.0],
                [-16.0, height, 12.0],
                [16.0, height, 12.0],
            ],
            colours: [colour; 3],
            normals: Some([[0.0, 1.0, 0.0]; 3]),
            texture,
            fire: None,
        };
        let ground = surface(-1.5, [1.0, 0.0, 1.0, 1.0], None);
        let pavement = surface(
            -2.0,
            [0.5, 0.5, 0.5, 1.0],
            Some(FaceTexture::pavement([[0.0; 2]; 3]).with_pad_depth(1.0)),
        );
        let mut scene = Scene {
            width: 64,
            height: 64,
            background: None,
            projection: Projection {
                x_scale: 1.0,
                y_scale: 1.0,
                near: 0.1,
                y_offset: 0.0,
            },
            batches: vec![Batch {
                depth_scale: 1.0,
                triangles: vec![ground],
                ..Default::default()
            }],
            maps: vec![],
            palettes: vec![],
            colour_maps: vec![],
            water: Default::default(),
            shadow_sun: None,
            local_lights: vec![],
            secondary_stars: vec![],
            surface_shadow: None,
            bloom: 0.0,
            time: 0.0,
            sky: None,
            supersample: 1.0,
        };
        let pixel = 53 * 64 + 32;
        let bare_ground = renderer.render(&scene).unwrap()[pixel];
        assert_ne!(bare_ground, 0);
        scene.batches[0].triangles = vec![pavement];
        let bare_pavement = renderer.render(&scene).unwrap()[pixel];
        assert_ne!(bare_pavement, 0);
        assert_ne!(bare_pavement, bare_ground);
        scene.batches[0].triangles.insert(0, ground);
        assert_eq!(renderer.render(&scene).unwrap()[pixel], bare_pavement);
    }

    #[test]
    fn each_concrete_finish_has_its_own_map() {
        let mut seen = Vec::new();
        for style in [
            Concrete::Polished,
            Concrete::Industrial,
            Concrete::Slabs,
            Concrete::Cracked,
            Concrete::Dirty,
            Concrete::Frosted,
            Concrete::Dusty,
        ] {
            let map = FaceTexture::concrete(style, [[0.0; 2]; 3]).map;
            assert!(FaceTexture::is_concrete(map), "{style:?}");
            assert!(!seen.contains(&map), "{style:?} repeats");
            seen.push(map);
        }
        assert_eq!(seen.len(), Concrete::COUNT as usize);
        assert!(!FaceTexture::is_concrete(u32::MAX));
        assert!(!FaceTexture::is_concrete(u32::MAX - 19));
    }

    #[test]
    fn a_tiled_material_does_not_repeat_exactly_one_tile_apart() {
        let Ok(mut renderer) = Renderer::new() else {
            return;
        };
        let map = |id, width, height, rgba: Vec<u8>| ColourMap {
            id,
            width,
            height,
            rgba: rgba.into(),
        };
        // A chequer albedo (so each tile has structure) and a flat, smooth data map.
        let dark = [40u8, 40, 40, 255];
        let light = [230u8, 230, 230, 255];
        let chequer = [dark, light, light, dark].concat();
        // The pavement tiles every two uv units: this face spans four tiles across, 16 pixels
        // each, fronto-parallel, so pixels 16 apart on a row sit at the same place in two tiles.
        let mut face = triangle(10.0, [0.5, 0.5, 0.5, 1.0]);
        face.texture = Some(
            FaceTexture::pavement([[0.0, 0.0], [8.0, 0.0], [4.0, 8.0]]).with_surface_maps(0, 1),
        );
        let scene = Scene {
            width: 64,
            height: 64,
            background: None,
            projection: Projection {
                x_scale: 1.0,
                y_scale: 1.0,
                near: 1.0,
                y_offset: 0.0,
            },
            batches: vec![Batch {
                triangles: vec![face],
                ..Default::default()
            }],
            maps: vec![],
            palettes: vec![],
            colour_maps: vec![
                map(1, 2, 2, chequer.to_vec()),
                map(2, 1, 1, vec![128, 128, 232, 255]),
            ],
            water: Default::default(),
            shadow_sun: Some([0.0, 0.0, -1.0]),
            local_lights: vec![],
            secondary_stars: Vec::new(),
            surface_shadow: None,
            bloom: 0.0,
            time: 0.0,
            sky: None,
            supersample: 1.0,
        };
        let pixels = renderer.render(&scene).unwrap();
        let row = 58 * 64;
        let red = |x: usize| (pixels[row + x] >> 16 & 0xff) as i32;
        // How alike two neighbouring tiles are: the mean difference between tile one (16..32)
        // and tile two (32..48), at the best of a few pixels' alignment.
        let alike = (-2i32..=2)
            .map(|shift| {
                (16..32)
                    .map(|x| (red(x) - red((x as i32 + 16 + shift) as usize)).abs())
                    .sum::<i32>()
            })
            .min()
            .unwrap();
        // Plain tiling measures about 85 here (a repeat), shifted tiles about 225.
        assert!(alike > 160, "neighbouring tiles repeat: {alike}");
        // And the structure is still there: the chequer is not averaged to one grey.
        let spread = (4..58).map(red).max().unwrap() - (4..58).map(red).min().unwrap();
        assert!(spread > 10, "the pattern survives the blend: {spread}");
    }

    #[test]
    fn a_shore_face_shows_water_where_its_field_is_negative_and_land_where_positive() {
        let Ok(mut renderer) = Renderer::new() else {
            return;
        };
        let scene = |sea: bool| {
            // A ground face is green; a sea face carries its own water colour.
            let mut face = triangle(
                40.0,
                if sea {
                    [0.03, 0.15, 0.25, 1.0]
                } else {
                    [0.12, 0.30, 0.10, 0.5]
                },
            );
            // Metres across the face, the field running from sea at the left corner to land at
            // the others, so the shore crosses the face.
            face.texture = Some(FaceTexture::coast(
                [[0.0, 0.0], [400.0, 0.0], [200.0, 400.0]],
                [-1.0, 1.0, 1.0],
                sea,
            ));
            Scene {
                width: 64,
                height: 64,
                background: None,
                projection: Projection {
                    x_scale: 1.0,
                    y_scale: 1.0,
                    near: 1.0,
                    y_offset: 0.0,
                },
                batches: vec![Batch {
                    triangles: vec![face],
                    ..Default::default()
                }],
                maps: vec![],
                palettes: vec![],
                colour_maps: vec![],
                water: Default::default(),
                shadow_sun: None,
                local_lights: vec![],
                secondary_stars: Vec::new(),
                surface_shadow: None,
                bloom: 0.0,
                time: 0.0,
                sky: None,
                supersample: 1.0,
            }
        };
        let rgb = |p: u32| {
            [
                (p >> 16 & 255) as i32,
                (p >> 8 & 255) as i32,
                (p & 255) as i32,
            ]
        };
        for sea in [false, true] {
            let mut scene = scene(sea);
            let pixels = renderer.render(&scene).unwrap();
            // Bottom row: the left end is the sea corner, the right end is land.
            let left = rgb(pixels[60 * 64 + 5]);
            let right = rgb(pixels[60 * 64 + 58]);
            assert!(
                left[2] > left[1],
                "water at the sea corner (sea face {sea}): {left:?}"
            );
            assert!(
                right[2] < right[1] + 30,
                "land at the land end (sea face {sea}): {right:?}"
            );
            assert!(
                right[0] > left[0],
                "the land end is warmer than the water (sea face {sea}): {left:?} {right:?}"
            );
            let face = scene.batches[0].triangles[0].texture.as_mut().unwrap();
            for uv in &mut face.uvs {
                uv[0] -= 32768.0;
                uv[1] += 32768.0;
            }
            face.terrain_z = [32768.0; 3];
            let rebased = renderer.render(&scene).unwrap();
            assert!(
                pixels.iter().zip(&rebased).all(|(&a, &b)| {
                    rgb(a)
                        .into_iter()
                        .zip(rgb(b))
                        .all(|(a, b)| (a - b).abs() <= 2)
                }),
                "terrain material changed across a rebasing boundary"
            );
        }

        // With a stationary view, the same coast must show moving surf and a shifting waterline.
        let mut fixed = scene(false);
        fixed.water.wind = 0.9;
        fixed.batches[0].triangles[0].texture.as_mut().unwrap().uvs =
            [[0.0, 0.0], [32.0, 0.0], [16.0, 32.0]];
        let at_low_tide = renderer.render(&fixed).unwrap();
        fixed.time = 0.7;
        let later = renderer.render(&fixed).unwrap();
        assert_ne!(
            at_low_tide, later,
            "the breakers should move with the camera fixed"
        );
        fixed.water.tide = 1.5;
        let at_high_tide = renderer.render(&fixed).unwrap();
        let warm = |pixels: &[u32]| {
            pixels
                .iter()
                .filter(|&&p| {
                    let [r, g, b] = rgb(p);
                    g > b + 7 && r > 16
                })
                .count()
        };
        let low = warm(&later);
        let high = warm(&at_high_tide);
        assert!(
            high < low,
            "rising water should cover part of the beach: {low} -> {high}"
        );

        // The same material contract on the indexed terrain path.
        let mut indexed = scene(false);
        indexed.water.metres_per_unit = 1.0;
        indexed.water.centre = [0.0, 0.0, 10000.0];
        let batch = &mut indexed.batches[0];
        batch.daylight = Some(1.0);
        batch.shadow_scale = -1.0;
        let face = batch.triangles.pop().unwrap();
        let vertices = (0..3)
            .map(|i| MeshVertex {
                position: face.positions[i],
                landscape: -2.0,
                normal: [0.0, 0.0, -1.0],
                uv: [[0.0, 0.0], [8.0, 0.0], [4.0, 8.0]][i],
                colour: [0.32, 0.70, 0.17, [-16.0, 16.0, 16.0][i]],
                canopy: 0.0,
                terrain_y: 0.0,
                relief: [0.0; 3],
            })
            .collect();
        batch.meshes.push(MeshInstance {
            mesh: std::sync::Arc::new(StaticMesh {
                vertices,
                bounds: [[-40.0, -40.0, 40.0], [40.0; 3]],
            }),
            rows: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            origin: [0.0; 3],
            map: 0,
            landscaping: None,
            opacity: 1.0,
            shadow_only: false,
            woodland: None,
            geology: None,
            relief_weight: 0.0,
            windows: 0,
            indices: Some(&[0, 1, 2]),
        });
        indexed.colour_maps.push(ColourMap {
            id: 997,
            width: 1,
            height: 1,
            rgba: vec![255; 4].into(),
        });
        let pixels = renderer.render(&indexed).unwrap();
        let [_, green, blue] = rgb(pixels[60 * 64 + 5]);
        assert!(
            blue > green,
            "the indexed sea corner is water: {green}, {blue}"
        );
        let [_, green, blue] = rgb(pixels[60 * 64 + 58]);
        assert!(green > blue, "the indexed land corner is ground");
        indexed.time = 0.7;
        assert!(
            pixels != renderer.render(&indexed).unwrap(),
            "the indexed sea animates"
        );

        let sea_pixel = 60 * 64 + 5;
        let calm_surface = renderer.render(&indexed).unwrap()[sea_pixel];
        let original = indexed.batches[0].meshes[0].mesh.clone();
        indexed.batches[0].meshes[0].mesh = std::sync::Arc::new(StaticMesh {
            vertices: original
                .vertices
                .iter()
                .map(|vertex| MeshVertex {
                    normal: [0.8, 0.0, -0.6],
                    ..*vertex
                })
                .collect(),
            bounds: original.bounds,
        });
        assert_eq!(
            renderer.render(&indexed).unwrap()[sea_pixel],
            calm_surface,
            "the ocean does not inherit the slope of the underlying terrain"
        );
        indexed.batches[0].meshes[0].mesh = original;

        let land_pixel = 60 * 64 + 58;
        let clear_ground = renderer.render(&indexed).unwrap()[land_pixel];
        indexed.local_lights.push(LocalLight {
            position: [0.0, 0.0, 4.0],
            radius: 160.0,
            colour: [3.0, 1.5, 0.4],
            direction: Some([0.0, 0.0, 1.0]),
        });
        let lit_ground = renderer.render(&indexed).unwrap()[land_pixel];
        assert!(
            rgb(lit_ground)[0] > rgb(clear_ground)[0] + 10,
            "lamps must illuminate the retained land"
        );
        indexed.local_lights.clear();
        let mesh = &mut indexed.batches[0].meshes[0].mesh;
        *mesh = std::sync::Arc::new(StaticMesh {
            vertices: mesh
                .vertices
                .iter()
                .map(|vertex| MeshVertex {
                    canopy: 0.4,
                    ..*vertex
                })
                .collect(),
            bounds: mesh.bounds,
        });
        assert_eq!(renderer.render(&indexed).unwrap()[land_pixel], clear_ground);
        indexed.batches[0].shadow_scale = -32_000.0;
        let covered = renderer.render(&indexed).unwrap()[land_pixel];
        assert!(
            rgb(covered)[1] < rgb(clear_ground)[1],
            "woodland marks the distant land"
        );
        indexed.batches[0].meshes[0].woodland = Some(TerrainWoodland {
            origin: [0.0, 32768.0, 0.0],
            seed: 1024,
        });
        let procedural = renderer.render(&indexed).unwrap()[land_pixel];
        assert_ne!(
            procedural, covered,
            "woodland density is evaluated from the field"
        );
    }

    #[test]
    fn terrain_receives_the_suns_shadows_but_casts_none() {
        let scene = |batches: Vec<Batch>| Scene {
            width: 64,
            height: 64,
            background: None,
            projection: Projection {
                x_scale: 1.0,
                y_scale: 1.0,
                near: 1.0,
                y_offset: 0.0,
            },
            batches,
            maps: vec![],
            palettes: vec![],
            colour_maps: vec![],
            water: Default::default(),
            shadow_sun: Some([0.0, 1.0, -1.0]),
            local_lights: vec![],
            secondary_stars: Vec::new(),
            surface_shadow: None,
            bloom: 0.0,
            time: 0.0,
            sky: None,
            supersample: 1.0,
        };
        let batch = |scale: f32, z: f32| Batch {
            triangles: vec![triangle(z, [0.5, 0.5, 0.5, 1.0])],
            shadow_scale: scale,
            ..Default::default()
        };
        // An object and terrain: only the object's one triangle is drawn into the map.
        let (_, casters) =
            solar_shadow(&scene(vec![batch(1.0, 100.0), batch(-1.0, 200.0)]), 2048).unwrap();
        assert_eq!(casters.len(), 3, "the object's triangle only");
        // Terrain alone has nothing to fit the map to, and casts nothing.
        assert!(solar_shadow(&scene(vec![batch(-1.0, 200.0)]), 2048).is_none());
        // And the same object alone gives the same map.
        let (_, alone) = solar_shadow(&scene(vec![batch(1.0, 100.0)]), 2048).unwrap();
        assert_eq!(alone, casters);
        let mut offscreen = batch(1.0, 100.0);
        offscreen
            .shadow_geometry
            .push(offscreen.triangles.pop().unwrap().positions);
        let (_, offscreen_casters) = solar_shadow(&scene(vec![offscreen]), 2048).unwrap();
        assert_eq!(offscreen_casters, casters);
    }

    #[test]
    fn the_grade_is_off_by_default_and_rolls_highlights_off_when_asked() {
        let Ok(mut renderer) = Renderer::new() else {
            return;
        };
        let scene = |grey: f32| Scene {
            width: 64,
            height: 48,
            background: None,
            projection: Projection {
                x_scale: 1.0,
                y_scale: 1.0,
                near: 1.0,
                y_offset: 0.0,
            },
            batches: vec![Batch {
                triangles: vec![triangle(40.0, [grey, grey, grey, 1.0])],
                ..Default::default()
            }],
            maps: vec![],
            palettes: vec![],
            colour_maps: vec![],
            water: Default::default(),
            shadow_sun: None,
            local_lights: vec![],
            secondary_stars: Vec::new(),
            surface_shadow: None,
            bloom: 0.0,
            time: 0.0,
            sky: None,
            supersample: 1.0,
        };
        let at = 24 * 64 + 32;
        let grey =
            |renderer: &mut Renderer, level: f32| renderer.render(&scene(level)).unwrap()[at] & 255;
        let (mid, high) = (grey(&mut renderer, 0.5), grey(&mut renderer, 0.95));
        assert!(
            mid.abs_diff(128) <= 1 && high.abs_diff(242) <= 1,
            "default: the picture as drawn ({mid}, {high})"
        );
        renderer.set_grade(Grade {
            adapt: false,
            ..Grade::filmic()
        });
        assert!(
            grey(&mut renderer, 0.5).abs_diff(mid) <= 4,
            "a mid grey stays where it was"
        );
        let rolled = grey(&mut renderer, 0.95);
        assert!(
            rolled < high && rolled + 40 > high,
            "shoulder: {rolled} vs {high}"
        );
        // A highlight past white keeps going up, never down, and is not clipped to a flat edge.
        let (a, b) = (grey(&mut renderer, 1.2), grey(&mut renderer, 3.0));
        assert!(rolled < a && a < b && b <= 255, "{rolled} {a} {b}");
        renderer.set_grade(Grade {
            exposure: 0.5,
            knee: 0.0,
            adapt: false,
        });
        let halved = grey(&mut renderer, 0.5);
        assert!(
            halved.abs_diff(64) <= 1,
            "exposure halves the light: {halved}"
        );
        renderer.set_grade(Grade::default());
        assert_eq!(
            grey(&mut renderer, 0.5),
            mid,
            "off again restores it exactly"
        );
    }

    #[test]
    fn tiled_surface_normals_and_roughness_affect_lighting() {
        let Ok(mut renderer) = Renderer::new() else {
            return;
        };
        let map = |id, pixel: [u8; 4]| ColourMap {
            id: id | SURFACE_DETAIL | LARGE_MAP,
            width: 1,
            height: 1,
            rgba: pixel.to_vec().into(),
        };
        let mut face = triangle(10.0, [0.4, 0.4, 0.4, 1.0]);
        face.texture = Some(
            FaceTexture::pavement([[0.0, 0.0], [2.0, 0.0], [1.0, 2.0]]).with_surface_maps(0, 1),
        );
        let mut scene = Scene {
            width: 64,
            height: 64,
            background: None,
            projection: Projection {
                x_scale: 1.0,
                y_scale: 1.0,
                near: 1.0,
                y_offset: 0.0,
            },
            batches: vec![Batch {
                triangles: vec![face],
                ..Default::default()
            }],
            maps: vec![],
            palettes: vec![],
            colour_maps: vec![map(1, [140, 140, 140, 255]), map(2, [128, 128, 48, 255])],
            water: Default::default(),
            shadow_sun: Some([0.0, 0.0, -1.0]),
            local_lights: vec![],
            secondary_stars: Vec::new(),
            surface_shadow: None,
            bloom: 0.0,
            time: 0.0,
            sky: None,
            supersample: 1.0,
        };
        let at = 32 * 64 + 32;
        let polished = renderer.render(&scene).unwrap()[at] & 255;
        scene.colour_maps[1] = map(3, [128, 128, 232, 255]);
        let rough = renderer.render(&scene).unwrap()[at] & 255;
        scene.colour_maps[1] = map(4, [250, 128, 48, 255]);
        let tilted = renderer.render(&scene).unwrap()[at] & 255;
        assert!(
            polished > rough + 10 && polished > tilted + 10,
            "polished {polished}, rough {rough}, tilted normal {tilted}"
        );
        scene.colour_maps[0] = map(5, [140, 140, 140, 96]);
        let occluded = renderer.render(&scene).unwrap()[at] & 255;
        assert!(occluded < tilted, "occluded {occluded}, open {tilted}");
    }

    #[test]
    fn ship_material_maps_change_the_hull_and_glow_in_shadow() {
        let Ok(mut renderer) = Renderer::new() else {
            return;
        };
        let map = |id, pixel: [u8; 4]| ColourMap {
            id: id | SURFACE_DETAIL | if id == 1 { 0 } else { SHIP_MATERIAL_MAP },
            width: 1,
            height: 1,
            rgba: pixel.to_vec().into(),
        };
        let mut face = triangle(10.0, [1.0; 4]);
        face.normals = Some([[0.0, 0.0, -1.0]; 3]);
        face.texture = Some(
            FaceTexture {
                map: 0,
                palette: 0,
                uvs: [[0.0, 0.0], [1.0, 0.0], [0.5, 1.0]],
                colour: true,
                field: [0.0; 3],
                terrain_z: [0.0; 3],
            }
            .with_ship_material(1, 2),
        );
        let mut scene = Scene {
            width: 64,
            height: 64,
            background: None,
            projection: Projection {
                x_scale: 1.0,
                y_scale: 1.0,
                near: 1.0,
                y_offset: 0.0,
            },
            batches: vec![Batch {
                triangles: vec![face],
                light: Some(Light {
                    direction: [0.0, 0.0, -1.0],
                    colour: [0.6; 3],
                    ambient: 0.0,
                    ship: true,
                    building: false,
                    hull: None,
                }),
                ..Batch::default()
            }],
            maps: vec![],
            palettes: vec![],
            colour_maps: vec![
                map(1, [96, 96, 96, 255]),
                map(2, [128, 128, 64, 0]),
                map(3, [0, 0, 0, 128]),
            ],
            water: Default::default(),
            shadow_sun: None,
            local_lights: vec![],
            secondary_stars: vec![],
            surface_shadow: None,
            bloom: 0.0,
            time: 0.0,
            sky: None,
            supersample: 1.0,
        };
        let centre = |renderer: &mut Renderer, scene: &Scene| {
            renderer.render(scene).unwrap()[32 * 64 + 32] & 255
        };
        let polished = centre(&mut renderer, &scene);
        scene.colour_maps[1] = map(4, [128, 128, 220, 0]);
        let rough = centre(&mut renderer, &scene);
        assert!(polished > rough);
        scene.colour_maps[1] = map(5, [128, 128, 220, 255]);
        assert_ne!(centre(&mut renderer, &scene), rough);
        scene.colour_maps[1] = map(6, [235, 128, 220, 0]);
        assert!(centre(&mut renderer, &scene) < rough);
        scene.batches[0].light.as_mut().unwrap().direction = [0.0, 0.0, 1.0];
        let dark = centre(&mut renderer, &scene);
        scene.colour_maps[2] = map(7, [0, 0, 150, 128]);
        assert!(centre(&mut renderer, &scene) > dark + 100);
    }

    #[test]
    fn facilities_keep_emission_separate_from_reflected_daylight() {
        let Ok(mut renderer) = Renderer::new() else {
            return;
        };
        let mut face = triangle(10.0, [1.0; 4]);
        face.texture = Some(FaceTexture {
            map: 0,
            palette: 0,
            uvs: [[0.5; 2]; 3],
            colour: true,
            field: [0.0; 3],
            terrain_z: [0.0; 3],
        });
        let map = |id, pixel: [u8; 4]| ColourMap {
            id,
            width: 1,
            height: 1,
            rgba: pixel.to_vec().into(),
        };
        let mut scene = Scene {
            width: 32,
            height: 24,
            background: None,
            projection: Projection {
                x_scale: 1.0,
                y_scale: 1.0,
                near: 1.0,
                y_offset: 0.0,
            },
            batches: vec![Batch {
                triangles: vec![face],
                daylight: Some(0.065),
                facility: Some(FacilityLighting {
                    sky: [0.0; 3],
                    emission_map: None,
                }),
                ..Batch::default()
            }],
            water: Default::default(),
            shadow_sun: None,
            local_lights: Vec::new(),
            secondary_stars: Vec::new(),
            surface_shadow: None,
            bloom: 0.0,
            time: 0.0,
            sky: None,
            supersample: 1.0,
            maps: vec![],
            palettes: vec![],
            colour_maps: vec![map(1, [220, 220, 220, 255]), map(2, [0, 150, 230, 255])],
        };
        let centre = 12 * 32 + 16;
        let wall = renderer.render(&scene).unwrap()[centre];
        assert!(wall & 255 < 24, "neutral walls should stay dark");
        scene.batches[0].light = Some(Light {
            direction: [0.0, 0.0, 1.0],
            colour: [2.0; 3],
            ambient: 0.0,
            ship: false,
            building: true,
            hull: None,
        });
        let backlit = renderer.render(&scene).unwrap()[centre] & 255;
        scene.batches[0].light.as_mut().unwrap().direction[2] = -1.0;
        let sunlit = renderer.render(&scene).unwrap()[centre] & 255;
        assert!(
            backlit < 20 && sunlit > 180,
            "wall {backlit} backlit, {sunlit} sunlit"
        );
        scene.batches[0].light.as_mut().unwrap().direction[2] = 1.0;
        scene.secondary_stars.push(StellarLight {
            direction: [0.0, 0.0, -1.0],
            colour: [0.65, 0.24, 0.08],
            angular_radius: 0.01,
            visibility: 1.0,
        });
        let companion = renderer.render(&scene).unwrap()[centre];
        assert!(
            (companion >> 16) & 255 > 100,
            "companion light: #{companion:06x}"
        );
        scene.secondary_stars[0].visibility = 0.0;
        assert_eq!(renderer.render(&scene).unwrap()[centre] & 255, backlit);
        scene.secondary_stars.clear();
        scene.batches[0].light = None;
        scene.batches[0].shadow_scale = 1.0;
        scene.local_lights.push(LocalLight {
            position: [0.0, 0.0, 5.0],
            radius: 25.0,
            colour: [0.9, 0.4, 0.1],
            direction: Some([0.0, 0.0, 1.0]),
        });
        let spill = renderer.render(&scene).unwrap()[centre];
        assert!(
            (spill >> 16) & 255 > ((wall >> 16) & 255) + 80,
            "nearby reflective geometry should pick up the lamp colour"
        );
        scene.local_lights[0].direction = Some([0.0, 0.0, -1.0]);
        assert_eq!(renderer.render(&scene).unwrap()[centre], wall);
        scene.local_lights.clear();
        scene.batches[0].facility.as_mut().unwrap().emission_map = Some(1);
        let light = renderer.render(&scene).unwrap()[centre];
        assert!(light & 255 > 190, "authored lights should stay bright");
        scene.batches[0].facility.as_mut().unwrap().emission_map = None;
        scene.colour_maps[0] = map(3, [246, 224, 130, 255]);
        let window = renderer.render(&scene).unwrap()[centre];
        assert!(
            (window >> 8) & 255 > 100,
            "warm legacy windows should remain visible"
        );
    }

    #[test]
    fn solar_shadow_reaches_a_different_draw_batch() {
        let Ok(mut renderer) = Renderer::new() else {
            return;
        };
        let mut caster = triangle(8_000.0, [0.2, 0.2, 0.2, 1.0]);
        for p in &mut caster.positions {
            p[0] *= 0.1;
            p[1] = p[1] * 0.1 + 2_000.0;
        }
        let scene = |sun| Scene {
            width: 96,
            height: 96,
            background: None,
            projection: Projection {
                x_scale: 1.0,
                y_scale: 1.0,
                near: 1.0,
                y_offset: 0.0,
            },
            batches: vec![
                Batch {
                    triangles: vec![triangle(10_000.0, [0.8, 0.8, 0.8, 1.0])],
                    shadow_scale: -1.0,
                    ..Batch::default()
                },
                Batch {
                    triangles: vec![caster],
                    shadow_scale: 1.0,
                    ..Batch::default()
                },
            ],
            water: Default::default(),
            shadow_sun: sun,
            local_lights: Vec::new(),
            secondary_stars: Vec::new(),
            surface_shadow: None,
            bloom: 0.0,
            time: 0.0,
            sky: None,
            supersample: 1.0,
            maps: vec![],
            palettes: vec![],
            colour_maps: vec![],
        };
        let centre = 48 * 96 + 48;
        let clear = renderer.render(&scene(None)).unwrap()[centre];
        let shadow = renderer.render(&scene(Some([0.0, 1.0, -1.0]))).unwrap()[centre];
        let moved = renderer.render(&scene(Some([1.0, 1.0, -1.0]))).unwrap()[centre];
        assert!(
            (shadow & 255) + 40 < (clear & 255),
            "clear {clear:06x}, shadow {shadow:06x}"
        );
        assert_eq!(moved, clear);

        // At grazing angles a smooth wall can shadow itself across successive
        // shadow texels, and the bands then travel as the sun moves.
        let mut wall = scene(None);
        wall.batches[0].shadow_scale = 1.0;
        wall.batches.truncate(1);
        wall.surface_shadow = Some(SurfaceShadow {
            origin: [0.0; 3],
            north: [0.0, 1.0, 0.0],
            east: [1.0, 0.0, 0.0],
            angular_radius: 0.005,
        });
        wall.batches[0].triangles[0].positions = [
            [-100_000.0, -100_000.0, 50_000.0],
            [100_000.0, -100_000.0, 50_000.0],
            [0.0, 100_000.0, 50_000.0],
        ];
        let clear_wall = renderer.render(&wall).unwrap();
        for tilt in [-0.10, -0.15] {
            wall.shadow_sun = Some([1.0, 0.35, tilt]);
            let lit_wall = renderer.render(&wall).unwrap();
            for y in 32..64 {
                for x in 32..64 {
                    let index = y * 96 + x;
                    assert_eq!(
                        lit_wall[index], clear_wall[index],
                        "self-shadow at {x},{y} with sun tilt {tilt}"
                    );
                }
            }
        }

        // The same silhouette, now a retained terrain tile, should cast
        // through the body-fixed surface map onto a separate terrain batch.
        let mut land = scene(Some([0.0, 1.0, -1.0]));
        for point in &mut land.batches[0].triangles[0].positions {
            *point = point.map(|v| v * 50.0);
        }
        land.batches[1].triangles.clear();
        land.batches[1].shadow_scale = -1.0;
        land.batches[1].meshes.push(MeshInstance {
            mesh: std::sync::Arc::new(StaticMesh {
                vertices: caster
                    .positions
                    .map(|position| MeshVertex {
                        position: position.map(|v| v * 50.0),
                        normal: [0.0, 0.0, -1.0],
                        landscape: -2.0,
                        uv: [0.0; 2],
                        colour: [0.4; 4],
                        canopy: 0.0,
                        terrain_y: 0.0,
                        relief: [0.0; 3],
                    })
                    .to_vec(),
                bounds: [
                    [-40_000.0, 60_000.0, 400_000.0],
                    [40_000.0, 140_000.0, 400_000.0],
                ],
            }),
            rows: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            origin: [0.0; 3],
            map: 0,
            landscaping: None,
            opacity: 1.0,
            shadow_only: false,
            woodland: None,
            geology: None,
            relief_weight: 0.0,
            windows: 0,
            indices: Some(&[0, 1, 2]),
        });
        land.colour_maps.push(ColourMap {
            id: 7,
            width: 1,
            height: 1,
            rgba: vec![255; 4].into(),
        });
        let unshadowed = renderer.render(&land).unwrap()[centre];
        land.surface_shadow = Some(SurfaceShadow {
            origin: [0.0; 3],
            north: [0.0, 1.0, 0.0],
            east: [1.0, 0.0, 0.0],
            angular_radius: 0.005,
        });
        let terrain_shadow = renderer.render(&land).unwrap()[centre];
        assert!(
            (terrain_shadow & 255) + 30 < (unshadowed & 255),
            "terrain shadow #{terrain_shadow:06x}, clear #{unshadowed:06x}"
        );
    }

    #[test]
    fn aerial_perspective_increases_with_surface_distance() {
        let Ok(mut renderer) = Renderer::new() else {
            eprintln!("no GPU adapter; skipped");
            return;
        };
        let scene = |depth, fog| Scene {
            width: 32,
            height: 24,
            background: None,
            projection: Projection {
                x_scale: 1.0,
                y_scale: 1.0,
                near: 1.0,
                y_offset: 0.0,
            },
            batches: vec![Batch {
                triangles: vec![triangle(depth, [0.6, 0.1, 0.0, 1.0])],
                fog,
                ..Batch::default()
            }],
            maps: vec![],
            palettes: vec![],
            colour_maps: vec![],
            water: Default::default(),
            shadow_sun: None,
            local_lights: Vec::new(),
            secondary_stars: Vec::new(),
            surface_shadow: None,
            bloom: 0.0,
            time: 0.0,
            sky: None,
            supersample: 1.0,
        };
        let fog = Atmosphere {
            centre: [0.0, -10000.0, 0.0],
            radius: 9990.0,
            outer: 10100.0,
            colour: [0.3, 0.5, 0.8],
            sun: [0.0, 1.0, 0.0],
            density: 1.0,
            glow: [1.0; 3],
            scattering: true,
            absorption: [0.0; 3],
            blue_daylight: false,
            ground_backdrop: false,
            clouds: None,
            ground_air: None,
            skin: None,
        };
        let at = |renderer: &mut Renderer, depth, fog| {
            renderer.render(&scene(depth, fog)).unwrap()[12 * 32 + 16]
        };
        let clear = at(&mut renderer, 150.0, None);
        let near = at(&mut renderer, 10.0, Some(fog.clone()));
        let far = at(&mut renderer, 150.0, Some(fog.clone()));
        let blue = |rgb| rgb & 255;
        assert_eq!(blue(clear), 0);
        assert!(
            blue(far) > blue(near) + 12,
            "near {near:06x}, far {far:06x}"
        );

        // A local view can have no terrain triangles immediately below the
        // reference limb, for example while a distant tile is streaming.
        let mut gap = scene(150.0, None);
        gap.batches[0].triangles.clear();
        gap.batches[0].atmospheres.push(Atmosphere {
            blue_daylight: true,
            ground_backdrop: true,
            ..fog
        });
        let pixels = renderer.render(&gap).unwrap();
        let above = pixels[11 * 32 + 16];
        let below = pixels[13 * 32 + 16];
        assert!(blue(below) > 25, "uncovered horizon ray: #{below:06x}");
        assert!(
            blue(above).abs_diff(blue(below)) < 64,
            "horizon seam: #{above:06x} / #{below:06x}"
        );
        gap.batches[0].atmospheres[0].sun = [0.0, -1.0, 0.0];
        let night = renderer.render(&gap).unwrap()[13 * 32 + 16];
        assert!(blue(night) < blue(below) / 2, "night horizon: #{night:06x}");
    }

    /// A white-lit-from-nowhere craft facing up, in front of a black background.
    fn craft_scene(environment: Option<Environment>) -> Scene {
        let mut face = triangle(5.0, [1.0, 1.0, 1.0, 1.0]);
        face.normals = Some([[0.0, 1.0, 0.0]; 3]);
        Scene {
            width: 64,
            height: 48,
            background: Some(Image {
                width: 1,
                height: 1,
                pixels: vec![0],
            }),
            projection: Projection {
                x_scale: 1.0,
                y_scale: 1.0,
                near: 1.0,
                y_offset: 0.0,
            },
            batches: vec![Batch {
                triangles: vec![face],
                // The star is out of sight: only the air's light reaches the craft.
                light: Some(Light {
                    direction: [0.0, -1.0, 0.0],
                    colour: [0.0; 3],
                    ambient: 0.0,
                    ship: true,
                    building: false,
                    hull: None,
                }),
                environment,
                ..Batch::default()
            }],
            maps: vec![],
            palettes: vec![],
            colour_maps: vec![],
            water: Default::default(),
            shadow_sun: None,
            local_lights: Vec::new(),
            secondary_stars: Vec::new(),
            surface_shadow: None,
            bloom: 0.0,
            time: 0.0,
            sky: None,
            supersample: 1.0,
        }
    }

    #[test]
    fn the_picture_draws_at_every_cost_and_the_cost_choices_are_clamped() {
        assert_eq!(
            Quality {
                samples: 3,
                shadow_size: 100,
                occlusion: true,
                taa: false,
            }
            .clamped(),
            Quality {
                samples: 2,
                shadow_size: 512,
                occlusion: true,
                taa: false,
            }
        );
        assert_eq!(
            Quality {
                samples: 9,
                shadow_size: 0,
                occlusion: true,
                taa: false,
            }
            .clamped(),
            Quality {
                samples: 4,
                shadow_size: 0,
                occlusion: true,
                taa: false,
            }
        );
        let mut seen = Vec::new();
        for (samples, shadow_size) in [(1, 0), (2, 1024), (4, 2048), (4, 4096)] {
            let Ok(mut renderer) = Renderer::with_quality(Quality {
                samples,
                shadow_size,
                occlusion: true,
                taa: false,
            }) else {
                eprintln!("no GPU adapter; skipped");
                return;
            };
            assert!(renderer.quality().samples <= samples);
            let mut plain = craft_scene(None);
            plain.batches[0].light = None;
            plain.batches[0].triangles[0].normals = None;
            let pixels = renderer.render(&plain).unwrap();
            assert_eq!(pixels.len(), 64 * 48);
            // The white face in the middle, the background in the corner, whatever the cost.
            assert_eq!(pixels[24 * 64 + 32], 0xffffff, "{samples} samples");
            assert_eq!(pixels[0], 0);
            seen.push(pixels[24 * 64 + 32]);
        }
        assert!(seen.windows(2).all(|pair| pair[0] == pair[1]), "{seen:x?}");
    }

    /// A wall of city piece (a thin box's front) standing on paving, seen from the front and above.
    fn paved_wall_scene() -> Scene {
        let vertex = |position: [f32; 3], landscape: f32, normal: [f32; 3]| MeshVertex {
            position,
            landscape,
            normal,
            uv: [0.0; 2],
            colour: [1.0; 4],
            canopy: 0.0,
            terrain_y: 0.0,
            relief: [0.0; 3],
        };
        let quad = |corners: [[f32; 3]; 4], landscape: f32, normal: [f32; 3]| {
            [0, 1, 2, 0, 2, 3].map(|i| vertex(corners[i], landscape, normal))
        };
        let ground = quad(
            [
                [-60.0, -10.0, 10.0],
                [-60.0, -10.0, 90.0],
                [60.0, -10.0, 90.0],
                [60.0, -10.0, 10.0],
            ],
            CITY_FLOOR,
            [0.0, 1.0, 0.0],
        );
        let wall = quad(
            [
                [-6.0, -10.0, 40.0],
                [-6.0, 30.0, 40.0],
                [6.0, 30.0, 40.0],
                [6.0, -10.0, 40.0],
            ],
            CITY_FACADE,
            [0.0, 0.0, -1.0],
        );
        let placed = |vertices: Vec<MeshVertex>, bounds: [[f32; 3]; 2]| MeshInstance {
            mesh: std::sync::Arc::new(StaticMesh { vertices, bounds }),
            rows: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            origin: [0.0; 3],
            map: 0,
            landscaping: None,
            opacity: 1.0,
            shadow_only: false,
            woodland: None,
            geology: None,
            relief_weight: 0.0,
            windows: 0,
            indices: None,
        };
        Scene {
            width: 64,
            height: 48,
            background: Some(Image {
                width: 1,
                height: 1,
                pixels: vec![0],
            }),
            projection: Projection {
                x_scale: 1.0,
                y_scale: 1.0,
                near: 1.0,
                y_offset: 0.0,
            },
            batches: vec![Batch {
                meshes: vec![
                    placed(ground.to_vec(), [[-60.0, -10.0, 10.0], [60.0, -10.0, 90.0]]),
                    // A box's footprint, though only its front is drawn.
                    placed(wall.to_vec(), [[-6.0, -10.0, 40.0], [6.0, 30.0, 52.0]]),
                ],
                light: Some(Light {
                    direction: [0.0, 1.0, 0.0],
                    colour: [0.0; 3],
                    ambient: 0.0,
                    ship: false,
                    building: true,
                    hull: None,
                }),
                shadow_scale: 1.0,
                ..Batch::default()
            }],
            maps: vec![],
            palettes: vec![],
            colour_maps: vec![ColourMap {
                id: 1,
                width: 1,
                height: 1,
                rgba: vec![255; 4].into(),
            }],
            water: Default::default(),
            shadow_sun: None,
            local_lights: Vec::new(),
            secondary_stars: Vec::new(),
            surface_shadow: None,
            bloom: 0.0,
            time: 0.0,
            sky: None,
            supersample: 1.0,
        }
    }

    #[test]
    fn a_building_shades_the_paving_round_its_foot_and_only_there() {
        let render = |occlusion| {
            let Ok(mut renderer) = Renderer::with_quality(Quality {
                samples: 1,
                shadow_size: 0,
                occlusion,
                taa: false,
            }) else {
                return None;
            };
            Some(renderer.render(&paved_wall_scene()).unwrap())
        };
        let (Some(open), Some(shaded)) = (render(false), render(true)) else {
            eprintln!("no GPU adapter; skipped");
            return;
        };
        let level = |p: u32| ((p >> 16) & 0xff) + ((p >> 8) & 0xff) + (p & 0xff);
        let darker: Vec<usize> = (0..open.len())
            .filter(|&k| level(shaded[k]) + 12 < level(open[k]))
            .collect();
        assert!(!darker.is_empty(), "no paving was shaded");
        assert!(
            (0..open.len()).all(|k| level(shaded[k]) <= level(open[k])),
            "shading brightened something"
        );
        // The paving well away from the building keeps its light.
        let columns: Vec<usize> = darker.iter().map(|k| k % 64).collect();
        let (left, right) = (columns.iter().min().unwrap(), columns.iter().max().unwrap());
        assert!(
            *left > 2 && *right < 61,
            "shading spreads over the whole floor: {left}..{right}"
        );
    }

    #[test]
    fn sky_light_reaches_a_craft_the_star_does_not_light_and_follows_its_facing() {
        let Ok(mut renderer) = Renderer::new() else {
            eprintln!("no GPU adapter; skipped");
            return;
        };
        let at = |renderer: &mut Renderer, environment| {
            renderer.render(&craft_scene(environment)).unwrap()[24 * 64 + 32]
        };
        let none = at(&mut renderer, None);
        let sky = [0.30, 0.30, 0.30];
        let facing_up = at(
            &mut renderer,
            Some(Environment {
                up: [0.0, 1.0, 0.0],
                sky,
                ground: [0.0; 3],
            }),
        );
        let facing_down = at(
            &mut renderer,
            Some(Environment {
                up: [0.0, -1.0, 0.0],
                sky,
                ground: [0.0; 3],
            }),
        );
        let red = |rgb: u32| (rgb >> 16) & 255;
        // Unlit, the craft is dark; the sky lifts a face that looks up at it, and a face that
        // looks down at the ground does not get it.
        assert!(red(none) < 8, "{none:06x}");
        assert!(red(facing_up) > red(none) + 40, "{facing_up:06x}");
        assert!(red(facing_down) < red(facing_up) / 2, "{facing_down:06x}");
    }

    #[test]
    fn a_device_that_goes_away_is_reported_as_lost() {
        let Ok(renderer) = Renderer::new() else {
            return;
        };
        assert!(!renderer.lost());
        // Destroying it is the one loss a test can cause.
        renderer.device().destroy();
        let _ = renderer.device().poll(wgpu::PollType::wait_indefinitely());
        assert!(renderer.lost());
    }

    #[test]
    fn engine_levels_are_quantized_and_clamped() {
        let engine = Engine::new(EngineState::Boost)
            .with_pressure(0.5)
            .with_throttle(2.0)
            .with_damage(-1.0);
        assert_eq!(engine.state, EngineState::Boost);
        assert_eq!(engine.pressure, 128);
        assert_eq!(engine.throttle, 255);
        assert_eq!(engine.damage, 0);
        assert!((Engine::fraction(engine.pressure) - 0.502).abs() < 0.01);
        assert_eq!(EngineState::Manoeuvring.code(), 6.0);
    }

    #[test]
    fn engine_plumes_brighten_with_their_state_and_reshape_in_air() {
        let Ok(mut renderer) = Renderer::new() else {
            eprintln!("no GPU adapter; skipped");
            return;
        };
        let scene = |state: EngineState, pressure: f32, damage: f32, time: f32| Scene {
            width: 64,
            height: 48,
            background: Some(Image {
                width: 1,
                height: 1,
                pixels: vec![0x000000],
            }),
            projection: Projection {
                x_scale: 1.0,
                y_scale: 1.0,
                near: 1.0,
                y_offset: 0.0,
            },
            batches: vec![Batch {
                flames: vec![Flame {
                    a: [0.0, 0.0, 20.0],
                    b: [0.0, 10.0, 20.0],
                    width: 3.0,
                    end: 1.0,
                    core: [1.0, 0.9, 0.6],
                    edge: [1.0, 0.45, 0.1],
                    seed: 3.0,
                    body: false,
                    engine: Engine::new(state)
                        .with_pressure(pressure)
                        .with_throttle(0.8)
                        .with_damage(damage),
                }],
                ..Batch::default()
            }],
            maps: vec![],
            palettes: vec![],
            colour_maps: vec![],
            water: Default::default(),
            shadow_sun: None,
            local_lights: Vec::new(),
            secondary_stars: Vec::new(),
            surface_shadow: None,
            bloom: 0.0,
            time,
            sky: None,
            supersample: 1.0,
        };
        let brightness = |pixels: &[u32]| {
            pixels
                .iter()
                .map(|p| ((p >> 16) & 0xff) + ((p >> 8) & 0xff) + (p & 0xff))
                .sum::<u32>()
        };
        let lit = |renderer: &mut Renderer, state, pressure, damage, time| {
            brightness(
                &renderer
                    .render(&scene(state, pressure, damage, time))
                    .unwrap(),
            )
        };
        let idle = lit(&mut renderer, EngineState::Idle, 0.0, 0.0, 0.0);
        let low = lit(&mut renderer, EngineState::Low, 0.0, 0.0, 0.0);
        let full = lit(&mut renderer, EngineState::Full, 0.0, 0.0, 0.0);
        let boost = lit(&mut renderer, EngineState::Boost, 0.0, 0.0, 0.0);
        assert!(
            idle < low && low < full && full < boost,
            "idle {idle} low {low} full {full} boost {boost}"
        );
        // The air reshapes the plume: the same engine looks different near a planet.
        let vacuum = renderer
            .render(&scene(EngineState::Full, 0.0, 0.0, 0.0))
            .unwrap();
        let air = renderer
            .render(&scene(EngineState::Full, 1.0, 0.0, 0.0))
            .unwrap();
        assert_ne!(vacuum, air, "atmospheric pressure must reshape the exhaust");
        // Damage dims the plume and makes it flicker frame to frame.
        let whole = lit(&mut renderer, EngineState::Damaged, 0.0, 0.0, 0.0);
        let broken = lit(&mut renderer, EngineState::Damaged, 0.0, 1.0, 0.0);
        let later = lit(&mut renderer, EngineState::Damaged, 0.0, 1.0, 0.11);
        assert!(broken < whole, "damage dims it: {broken} vs {whole}");
        assert_ne!(broken, later, "a damaged engine flickers");

        let close_view = |state| {
            let mut close = scene(state, 0.0, 0.0, 0.11);
            close.width = 256;
            close.height = 128;
            let flame = &mut close.batches[0].flames[0];
            flame.a = [-7.0, 0.0, 20.0];
            flame.b = [5.0, 0.0, 20.0];
            flame.width = 4.0;
            close
        };
        let channels = |pixels: &[u32]| {
            pixels.iter().fold([0u32; 2], |[red, blue], pixel| {
                [red + ((pixel >> 16) & 255), blue + (pixel & 255)]
            })
        };
        for state in [EngineState::Full, EngineState::Boost] {
            let pixels = renderer.render(&close_view(state)).unwrap();
            if let Some(dir) = std::env::var_os("FFE_EXHAUST_SHOTS") {
                let mut ppm = b"P6\n256 128\n255\n".to_vec();
                for &pixel in &pixels {
                    ppm.extend([(pixel >> 16) as u8, (pixel >> 8) as u8, pixel as u8]);
                }
                let file = std::path::Path::new(&dir).join(format!("{state:?}.ppm"));
                std::fs::write(file, ppm).unwrap();
            }
            let [red, blue] = channels(&pixels);
            if state == EngineState::Boost {
                assert!(red > blue * 2, "boost is orange: red {red}, blue {blue}");
            } else {
                assert!(
                    blue > red * 2,
                    "normal thrust is blue: red {red}, blue {blue}"
                );
            }
            for y in [42, 86] {
                for x in 103..180 {
                    assert_eq!(pixels[y * 256 + x], 0, "{state:?} leaked light at {x}, {y}");
                }
            }
            assert_eq!(pixels[64 * 256 + 248], 0, "{state:?} tail must fade out");
        }
        let off = renderer.render(&close_view(EngineState::Off)).unwrap();
        assert_eq!(brightness(&off), 0, "engines off leaves the nozzle dark");
    }

    #[test]
    fn nearer_faces_win_and_the_background_shows_around_them() {
        let Ok(mut renderer) = Renderer::new() else {
            eprintln!("no GPU adapter; skipped");
            return;
        };
        let scene = Scene {
            width: 64,
            height: 48,
            background: Some(Image {
                width: 1,
                height: 1,
                pixels: vec![0x203040],
            }),
            projection: Projection {
                x_scale: 1.0,
                y_scale: 1.0,
                near: 1.0,
                y_offset: 0.0,
            },
            // Drawn far after near: the depth test, not the order, decides.
            batches: vec![Batch {
                triangles: vec![
                    triangle(10.0, [0.0, 0.0, 1.0, 1.0]),
                    triangle(5.0, [1.0, 0.0, 0.0, 1.0]),
                    triangle(20.0, [0.0, 1.0, 0.0, 1.0]),
                ],
                lines: vec![],
                atmospheres: vec![],
                sprites: vec![],
                translucent_faces: vec![],
                flames: vec![],
                volumes: vec![],
                sparks: vec![],
                light: None,
                environment: None,
                fog: None,
                shadow_scale: 0.0,
                depth_scale: 0.0,
                shadow_geometry: Vec::new(),
                meshes: Vec::new(),
                daylight: None,
                facility: None,
                ring_shadow: None,
            }],
            maps: vec![],
            palettes: vec![],
            colour_maps: vec![],
            water: Default::default(),
            shadow_sun: None,
            local_lights: Vec::new(),
            secondary_stars: Vec::new(),
            surface_shadow: None,
            bloom: 0.0,
            time: 0.0,
            sky: None,
            supersample: 1.0,
        };
        let pixels = renderer.render(&scene).unwrap();
        assert_eq!(pixels.len(), 64 * 48);
        assert_eq!(pixels[24 * 64 + 32], 0xff0000);
        assert_eq!(pixels[0], 0x203040);
        // Behind the eye nothing is drawn.
        let behind = Scene {
            batches: vec![Batch {
                triangles: vec![triangle(-5.0, [1.0, 1.0, 1.0, 1.0])],
                lines: vec![],
                atmospheres: vec![],
                sprites: vec![],
                translucent_faces: vec![],
                flames: vec![],
                volumes: vec![],
                sparks: vec![],
                light: None,
                environment: None,
                fog: None,
                shadow_scale: 0.0,
                depth_scale: 0.0,
                shadow_geometry: Vec::new(),
                meshes: Vec::new(),
                daylight: None,
                facility: None,
                ring_shadow: None,
            }],
            ..scene.clone()
        };
        let pixels = renderer.render(&behind).unwrap();
        assert!(pixels.iter().all(|&p| p == 0x203040));
        // A later batch is drawn over an earlier one whatever its depth, and a later face at the
        // same depth wins within a batch.
        let layered = Scene {
            batches: vec![
                Batch {
                    triangles: vec![triangle(5.0, [1.0, 0.0, 0.0, 1.0])],
                    lines: vec![],
                    atmospheres: vec![],
                    sprites: vec![],
                    translucent_faces: vec![],
                    flames: vec![],
                    volumes: vec![],
                    sparks: vec![],
                    light: None,
                    environment: None,
                    fog: None,
                    shadow_scale: 0.0,
                    depth_scale: 0.0,
                    shadow_geometry: Vec::new(),
                    meshes: Vec::new(),
                    daylight: None,
                    facility: None,
                    ring_shadow: None,
                },
                Batch {
                    triangles: vec![
                        triangle(50.0, [0.0, 1.0, 0.0, 1.0]),
                        triangle(50.0, [0.0, 0.0, 1.0, 1.0]),
                    ],
                    lines: vec![],
                    atmospheres: vec![],
                    sprites: vec![],
                    translucent_faces: vec![],
                    flames: vec![],
                    volumes: vec![],
                    sparks: vec![],
                    light: None,
                    environment: None,
                    fog: None,
                    shadow_scale: 0.0,
                    depth_scale: 0.0,
                    shadow_geometry: Vec::new(),
                    meshes: Vec::new(),
                    daylight: None,
                    facility: None,
                    ring_shadow: None,
                },
            ],
            ..scene
        };
        let pixels = renderer.render(&layered.clone()).unwrap();
        assert_eq!(pixels[24 * 64 + 32], 0x0000ff);
        let mut shared = layered.clone();
        shared.batches[0].depth_scale = 2.0;
        shared.batches[1].depth_scale = 1.0;
        let pixels = renderer.render(&shared).unwrap();
        assert_eq!(pixels[24 * 64 + 32], 0xff0000);
        // The same surface in coarser units is now behind the facility.
        shared.batches[0].depth_scale = 16.0;
        let pixels = renderer.render(&shared).unwrap();
        assert_eq!(pixels[24 * 64 + 32], 0x0000ff);
        let mut retained = layered.clone();
        let face = retained.batches[0].triangles.pop().unwrap();
        retained.batches.truncate(1);
        retained.colour_maps.push(ColourMap {
            id: 999,
            width: 1,
            height: 1,
            rgba: [255, 0, 0, 255].into(),
        });
        retained.batches[0].meshes.push(MeshInstance {
            mesh: std::sync::Arc::new(StaticMesh {
                vertices: face
                    .positions
                    .map(|position| MeshVertex {
                        position,
                        landscape: 0.0,
                        normal: [0.0, 0.0, -1.0],
                        uv: [0.5; 2],
                        colour: [1.0; 4],
                        canopy: 0.0,
                        terrain_y: 0.0,
                        relief: [0.0; 3],
                    })
                    .to_vec(),
                bounds: [[-5.0, -5.0, 5.0], [5.0, 5.0, 5.0]],
            }),
            origin: [0.0; 3],
            rows: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            map: 0,
            landscaping: None,
            opacity: 1.0,
            shadow_only: false,
            woodland: None,
            geology: None,
            relief_weight: 0.0,
            windows: 0,
            indices: None,
        });
        let pixels = renderer.render(&retained).unwrap();
        assert_eq!(pixels[24 * 64 + 32], 0xff0000);
        retained.batches[0].meshes[0].indices = Some(&[0, 1, 2]);
        let pixels = renderer.render(&retained).unwrap();
        assert_eq!(pixels[24 * 64 + 32], 0xff0000, "indexed retained mesh");
        let mut displaced = retained.clone();
        let instance = &mut displaced.batches[0].meshes[0];
        instance.mesh = std::sync::Arc::new(StaticMesh {
            vertices: instance
                .mesh
                .vertices
                .iter()
                .map(|vertex| MeshVertex {
                    relief: [0.0, 12.0, 0.0],
                    ..*vertex
                })
                .collect(),
            bounds: [[-5.0, -5.0, 5.0], [5.0, 17.0, 5.0]],
        });
        instance.relief_weight = 1.0;
        assert_eq!(
            renderer.render(&displaced).unwrap()[24 * 64 + 32],
            0x203040,
            "the height offset changes triangle coverage"
        );
        displaced.batches[0].meshes[0].relief_weight = 0.0;
        assert_eq!(renderer.render(&displaced).unwrap(), pixels);
        drop(displaced);
        retained.batches[0].meshes[0].indices = None;
        let mut window = triangle(5.0, [0.0, 1.0, 0.0, 0.5]);
        window.texture = Some(FaceTexture::window_light());
        retained.batches[0].translucent_faces.push(window);
        let pixel = renderer.render(&retained).unwrap()[24 * 64 + 32];
        assert!(pixel >> 16 > 100 && (pixel >> 8) & 255 > 100 && pixel & 255 == 0);
        retained.batches[0].translucent_faces.clear();
        retained.batches[0].sprites.push(Sprite {
            position: [0.0, 0.0, 5.05],
            size: 6.0,
            colour: [0.0, 1.0, 0.0],
            depth_test_at_source: true,
            ..Sprite::default()
        });
        let pixels = renderer.render(&retained).unwrap();
        assert_eq!(pixels[24 * 64 + 32], 0xff0000, "wall occludes the beacon");
        retained.batches[0].sprites.clear();
        retained.batches[0].meshes[0].origin[0] = 25.0;
        let pixels = renderer.render(&retained).unwrap();
        assert_eq!(pixels[24 * 64 + 32], 0x203040);
        assert_eq!(renderer.meshes.len(), 1);
        // Drawn twice the size and filtered down: the same picture size and colours.
        let finer = renderer
            .render(&Scene {
                supersample: 2.0,
                ..layered.clone()
            })
            .unwrap();
        assert_eq!(finer.len(), 64 * 48);
        assert_eq!(finer[24 * 64 + 32], 0x0000ff);
        assert_eq!(finer[0], 0x203040);
        // A textured face: the left half of its map is index 1 (red in its palette) and the
        // right index 0 (a hole); the detail doubles the right-hand red column's brightness...
        // which red cannot exceed, so it stays red.
        let mut texels = vec![128u16 << 8; 4 * 4];
        for row in texels.chunks_mut(4) {
            row[0] = 1 | 128 << 8;
            row[1] = 1 | 255 << 8;
        }
        let mut palette: Palette = [[0.0; 4]; PALETTE_SIZE];
        palette[1] = [1.0, 0.0, 0.0, 1.0];
        // White corners show the texture as it is.
        let mut face = triangle(5.0, [1.0, 1.0, 1.0, 1.0]);
        face.texture = Some(FaceTexture {
            map: 0,
            palette: 0,
            uvs: [[0.0, 1.0], [1.0, 1.0], [0.5, 0.0]],
            colour: false,
            field: [0.0; 3],
            terrain_z: [0.0; 3],
        });
        let textured = Scene {
            batches: vec![Batch {
                triangles: vec![face],
                ..Batch::default()
            }],
            maps: vec![IndexMap {
                id: 0,
                width: 4,
                height: 4,
                texels: texels.into(),
            }],
            palettes: vec![palette],
            ..layered
        };
        let pixels = renderer.render(&textured).unwrap();
        assert_eq!(pixels[30 * 64 + 26], 0xff0000);
        assert_eq!(pixels[30 * 64 + 38], 0x203040);
        // A full-colour map (FFED3D's art): its left half green, its right half transparent,
        // shown in its own colours under white corners.
        let mut rgba = Vec::new();
        for _ in 0..4 {
            rgba.extend([0, 255, 0, 255, 0, 255, 0, 255, 0, 0, 0, 0, 0, 0, 0, 0]);
        }
        let mut coloured = textured.clone();
        if let Some(face) = coloured.batches[0].triangles[0].texture.as_mut() {
            face.colour = true;
        }
        coloured.colour_maps = vec![ColourMap {
            id: 7,
            width: 4,
            height: 4,
            rgba: rgba.into(),
        }];
        let pixels = renderer.render(&coloured).unwrap();
        assert_eq!(pixels[30 * 64 + 26], 0x00ff00);
        assert_eq!(pixels[30 * 64 + 38], 0x203040);
        // An atmosphere round a planet straight ahead, lit from behind the eye: the haze shows
        // just outside the planet's edge, not far away from it.
        let hazy = Scene {
            batches: vec![Batch {
                atmospheres: vec![Atmosphere {
                    centre: [0.0, 0.0, 100.0],
                    radius: 20.0,
                    outer: 26.0,
                    colour: [0.4, 0.6, 1.0],
                    sun: [0.0, 0.0, -1.0],
                    density: 1.0,
                    glow: [1.0; 3],
                    scattering: false,
                    absorption: [0.0; 3],
                    blue_daylight: false,
                    ground_backdrop: false,
                    clouds: None,
                    ground_air: None,
                    skin: None,
                }],
                ..Batch::default()
            }],
            maps: vec![],
            palettes: vec![],
            water: Default::default(),
            shadow_sun: None,
            local_lights: Vec::new(),
            secondary_stars: Vec::new(),
            surface_shadow: None,
            bloom: 0.0,
            time: 0.0,
            sky: None,
            supersample: 1.0,
            ..textured
        };
        let pixels = renderer.render(&hazy).unwrap();
        let blue = |p: u32| p & 0xff;
        // The planet's edge is at 20/100 of the half-width (6.4 pixels from the centre).
        assert!(blue(pixels[24 * 64 + 32 + 7]) > 0x60, "haze at the limb");
        assert_eq!(
            pixels[2 * 64 + 2],
            0x203040,
            "clear sky far from the planet"
        );
        // FFED3D's atmosphere shading round the same planet, the star off to the right: a thin
        // sky-blue limb on the lit side, a darker one on the other, nothing over the planet's disc
        // and nothing far from it.
        let skinned = |sun: [f32; 3]| Scene {
            batches: vec![Batch {
                atmospheres: vec![Atmosphere {
                    centre: [0.0, 0.0, 100.0],
                    radius: 20.0,
                    outer: 22.0,
                    colour: [0.0; 3],
                    sun,
                    density: 1.0,
                    glow: [1.0; 3],
                    scattering: false,
                    absorption: [0.0; 3],
                    blue_daylight: false,
                    ground_backdrop: false,
                    clouds: None,
                    ground_air: None,
                    skin: Some(AtmosphereSkin {
                        opacity: 1.0,
                        stretch: 0.15,
                        g: -0.95,
                        surface_tweak: 1.0,
                        sun_glow: true,
                        shade: true,
                        light: [1.0; 3],
                        gradient_size: [2, 2],
                        gradient: vec![[0.2, 0.4, 1.0, 1.0]; 4],
                    }),
                }],
                ..Batch::default()
            }],
            ..hazy.clone()
        };
        let pixels = renderer.render(&skinned([1.0, 0.0, 0.0])).unwrap();
        let (lit_side, dark_side) = (pixels[24 * 64 + 32 + 6], pixels[24 * 64 + 32 - 7]);
        assert!(blue(lit_side) > 0x40, "a lit limb: {lit_side:06x}");
        assert!(
            blue(lit_side) > blue(dark_side),
            "lit {lit_side:06x} dark {dark_side:06x}"
        );
        assert_eq!(
            pixels[24 * 64 + 32],
            0x203040,
            "the planet's disc is left alone"
        );
        assert_eq!(
            pixels[2 * 64 + 2],
            0x203040,
            "clear sky far from the planet"
        );
        // Two lights: one in front of a face shows, one behind it is hidden by it.
        let light = |position: [f32; 3]| Sprite {
            position,
            size: 6.0,
            colour: [1.0, 1.0, 0.0],
            halo_size: 0.0,
            halo: [0.0; 3],
            photosphere: false,
            streak: 0.0,
            depth_test_at_source: false,
        };
        let lit = Scene {
            batches: vec![Batch {
                triangles: vec![triangle(10.0, [0.0, 0.0, 1.0, 1.0])],
                sprites: vec![light([0.0, 0.0, 5.0]), light([5.0, 0.0, 20.0])],
                ..Batch::default()
            }],
            ..hazy
        };
        let pixels = renderer.render(&lit.clone()).unwrap();
        // Yellow light added to the blue face behind it.
        assert_eq!(pixels[24 * 64 + 32], 0xffffff, "the near light");
        // A five-pixel line across the picture, one end behind the eye (cut at the near plane).
        let ruled = Scene {
            batches: vec![Batch {
                lines: vec![Line {
                    positions: [[-10.0, 0.0, 10.0], [30.0, 0.0, -10.0]],
                    colour: [1.0, 0.0, 1.0, 1.0],
                    width: 5.0,
                }],
                ..Batch::default()
            }],
            ..lit.clone()
        };
        let line = renderer.render(&ruled).unwrap();
        assert_eq!(line[24 * 64 + 4], 0xff00ff, "on the line");
        assert_eq!(line[20 * 64 + 4], 0x203040, "four pixels off it");
        // A flame along the view's middle row adds warm light there (white-hot at the nozzle)
        // and none far above it; a burning face is fire-coloured where it is hottest.
        let burning = Scene {
            batches: vec![Batch {
                flames: vec![Flame {
                    a: [-5.0, 0.0, 20.0],
                    b: [5.0, 0.0, 20.0],
                    width: 3.0,
                    end: 1.0,
                    core: [1.0, 0.9, 0.6],
                    edge: [1.0, 0.3, 0.0],
                    seed: 0.0,
                    body: false,
                    ..Default::default()
                }],
                ..Batch::default()
            }],
            ..ruled.clone()
        };
        let flame = renderer.render(&burning).unwrap();
        let warm = |p: u32| p != 0x203040 && (p >> 16 & 0xff) >= (p & 0xff);
        assert!(warm(flame[24 * 64 + 26]), "the plume near its nozzle");
        assert_eq!(flame[4 * 64 + 26], 0x203040, "nothing far above it");
        let mut rear = burning.clone();
        rear.batches[0].flames[0].a = [0.0, 0.0, 20.0];
        rear.batches[0].flames[0].b = [0.0, 0.0, 10.0];
        rear.batches[0].flames[0].width = 8.0;
        let rear = renderer.render(&rear).unwrap();
        let (left, right) = (rear[24 * 64 + 29], rear[24 * 64 + 34]);
        assert!(warm(left) && warm(right), "both sides of the nozzle glow");
        assert_eq!(left, right, "depth must not stretch the end-on glow");

        // The rift and its flash share the mouth plane even when the flash is
        // large enough to surround the hull. Both are visible beside the hull.
        let mouth = Volume {
            kind: VolumeKind::Rift,
            centre: [0.0, 0.0, 10.1],
            radius: 5.0,
            axis: [0.0, 0.0, 1.0],
            up: [0.0, 1.0, 0.0],
            colour: [1.0, 0.3, 0.02],
            params: [0.0, 5.0, 1.0, 1.0],
            ..Volume::default()
        };
        let mut hull = triangle(10.0, [0.0, 0.0, 1.0, 1.0]);
        hull.positions = [[-2.0, -2.0, 10.0], [2.0, -2.0, 10.0], [0.0, 2.0, 10.0]];
        let mut jump = Scene {
            batches: vec![
                Batch {
                    depth_scale: 1.0,
                    triangles: vec![hull],
                    ..Batch::default()
                },
                Batch {
                    depth_scale: 1.0,
                    volumes: vec![
                        mouth,
                        Volume {
                            kind: VolumeKind::RiftGlow,
                            radius: 12.0,
                            ..mouth
                        },
                    ],
                    ..Batch::default()
                },
            ],
            ..ruled.clone()
        };
        let behind = renderer.render(&jump).unwrap();
        assert_eq!(behind[24 * 64 + 32], 0x0000ff, "the hull hides the rift");
        assert_ne!(behind[24 * 64 + 43], 0x203040, "the rift shows beside it");
        jump.batches[1].volumes[0].centre[2] = 9.0;
        let ahead = renderer.render(&jump).unwrap();
        assert_ne!(
            ahead[24 * 64 + 32],
            0x0000ff,
            "a foreground rift is visible"
        );

        let mut face = triangle(5.0, [1.0, 0.5, 0.0, 1.0]);
        face.fire = Some([[0.0, 1.0], [1.0, 1.0], [0.5, 0.0]]);
        let fire = renderer
            .render(&Scene {
                batches: vec![Batch {
                    triangles: vec![face],
                    ..Batch::default()
                }],
                ..ruled.clone()
            })
            .unwrap();
        assert!(warm(fire[30 * 64 + 32]), "a burning face");
        // A fireball with body over a light grey face is drawn over it, not added to it: at its
        // middle it is its own orange, where added light would have run to white.
        let mut grey = triangle(20.0, [0.7, 0.7, 0.7, 1.0]);
        grey.positions = [[-40.0, -40.0, 20.0], [40.0, -40.0, 20.0], [0.0, 40.0, 20.0]];
        let fireball = |body: bool| Scene {
            batches: vec![Batch {
                triangles: vec![grey],
                flames: vec![Flame {
                    a: [0.0, 0.0, 10.0],
                    b: [0.0, 0.0, 10.0],
                    width: 8.0,
                    end: 8.0,
                    core: [0.6, 0.3, 0.06],
                    edge: [0.36, 0.08, 0.01],
                    seed: 0.0,
                    body,
                    ..Default::default()
                }],
                ..Batch::default()
            }],
            ..ruled.clone()
        };
        let rgb = |p: u32| [p >> 16 & 0xff, p >> 8 & 0xff, p & 0xff];
        let added = rgb(renderer.render(&fireball(false)).unwrap()[24 * 64 + 32]);
        let over = rgb(renderer.render(&fireball(true)).unwrap()[24 * 64 + 32]);
        assert!(
            over[0] > over[1] && over[1] > over[2],
            "fire-coloured: {over:?}"
        );
        assert!(
            added[2] > over[2] + 80,
            "added light runs towards white: {added:?}"
        );
        // A generated sky shows through the background's sky colour: what is seen there is space,
        // dark and not blue, whatever the colour let through.
        let starry = Scene {
            batches: vec![],
            sky: Some(Sky {
                rows: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
                key: 0x203040,
                stars: true,
                seed: 1.0,
                strength: 1.0,
                star_motion: None,
                lenses: [[0.0; 4]; 4],
            }),
            ..ruled.clone()
        };
        let sky = renderer.render(&starry).unwrap();
        let mut sums = [0u32; 3];
        for pixel in &sky {
            for (sum, shift) in sums.iter_mut().zip([16, 8, 0]) {
                *sum += pixel >> shift & 0xff;
            }
        }
        let [r, g, b] = sums.map(|sum| sum as f32 / sky.len() as f32);
        assert!(r + g + b > 1.0, "the sky shows ({r} {g} {b})");
        assert!(r.max(g).max(b) < 48.0, "space is dark ({r} {g} {b})");
        assert!(b < r * 1.25 + 2.0, "space is not blue ({r} {g} {b})");
        let mut moving = starry.clone();
        moving.sky.as_mut().unwrap().star_motion = Some([1.12, 0.04]);
        assert_ne!(renderer.render(&moving).unwrap(), sky);
        moving.sky.as_mut().unwrap().star_motion = Some([1.0, 0.0]);
        assert_eq!(renderer.render(&moving).unwrap(), sky);
        moving.sky.as_mut().unwrap().stars = false;
        let mist = renderer.render(&moving).unwrap();
        moving.sky.as_mut().unwrap().star_motion = Some([1.12, 0.04]);
        assert_eq!(renderer.render(&moving).unwrap(), mist);
        // Bloom: a white face glows onto the dark round it only when bloom is on.
        let bright = Scene {
            background: None,
            batches: vec![Batch {
                triangles: vec![Triangle {
                    positions: [
                        [-10.0, -10.0, 100.0],
                        [10.0, -10.0, 100.0],
                        [0.0, 10.0, 100.0],
                    ],
                    colours: [[1.0; 4]; 3],
                    texture: None,
                    fire: None,
                    normals: None,
                }],
                ..Batch::default()
            }],
            ..ruled
        };
        let plain = renderer.render(&bright).unwrap();
        let glowing = renderer
            .render(&Scene {
                bloom: 1.0,
                ..bright
            })
            .unwrap();
        // Six pixels above the centre, past the small triangle's apex (2.4 pixels up).
        let near = 18 * 64 + 32;
        assert_eq!(plain[near], 0, "no glow without bloom");
        assert!(glowing[near] & 0xff > 0, "glow round a bright face");
        let halo = &glowing[near..near + 16];
        for pair in halo.windows(2) {
            assert!(
                (pair[1] & 0xff) <= (pair[0] & 0xff) + 1,
                "the halo fades without gaps"
            );
        }
        assert_eq!(
            glowing[24 * 64 + 32],
            0xffffff,
            "the face itself stays white"
        );
        // The far light lands 5/20 of the half-width (8 pixels) right of centre, inside the face.
        assert_eq!(
            pixels[24 * 64 + 40],
            0x0000ff,
            "the far light is behind the face"
        );
    }

    #[test]
    fn gpu_sparks_draw_from_one_burst_record() {
        let Ok(mut renderer) = Renderer::new() else {
            return;
        };
        let scene = Scene {
            width: 64,
            height: 48,
            background: Some(Image {
                width: 1,
                height: 1,
                pixels: vec![0x203040],
            }),
            projection: Projection {
                x_scale: 1.0,
                y_scale: 1.0,
                near: 1.0,
                y_offset: 0.0,
            },
            batches: vec![Batch {
                sparks: vec![Sparks {
                    centre: [0.0, 0.0, 10.0],
                    reach: 6.0,
                    colour: [1.0, 0.6, 0.2],
                    count: 128,
                    seed: 7,
                    strength: 2.0,
                    life: 1.2,
                    gravity: [0.0; 3],
                }],
                ..Batch::default()
            }],
            maps: vec![],
            palettes: vec![],
            colour_maps: vec![],
            water: Default::default(),
            shadow_sun: None,
            local_lights: Vec::new(),
            secondary_stars: Vec::new(),
            surface_shadow: None,
            bloom: 0.0,
            time: 0.0,
            sky: None,
            supersample: 1.0,
        };
        let pixels = renderer.render(&scene).unwrap();
        let lit = pixels.iter().filter(|&&p| p != 0x203040).count();
        assert!(lit > 0, "one burst record lights many sparks");
    }

    #[test]
    fn lit_faces_follow_the_models_shaders_and_unlit_faces_are_untouched() {
        let Ok(mut renderer) = Renderer::new() else {
            return;
        };
        let scene = |ship: bool, normals: Option<[[f32; 3]; 3]>, direction: [f32; 3]| Scene {
            width: 64,
            height: 48,
            background: Some(Image {
                width: 1,
                height: 1,
                pixels: vec![0x203040],
            }),
            projection: Projection {
                x_scale: 1.0,
                y_scale: 1.0,
                near: 1.0,
                y_offset: 0.0,
            },
            batches: vec![Batch {
                triangles: vec![Triangle {
                    normals,
                    ..triangle(10.0, [1.0, 0.0, 0.0, 1.0])
                }],
                light: Some(Light {
                    direction,
                    colour: [1.0; 3],
                    ambient: 32.0 / 255.0,
                    ship,
                    building: false,
                    hull: None,
                }),
                ..Batch::default()
            }],
            maps: vec![],
            palettes: vec![],
            colour_maps: vec![],
            water: Default::default(),
            shadow_sun: None,
            local_lights: Vec::new(),
            secondary_stars: Vec::new(),
            surface_shadow: None,
            bloom: 0.0,
            time: 0.0,
            sky: None,
            supersample: 1.0,
        };
        let facing = Some([[0.0, 0.0, -1.0]; 3]);
        let centre = |pixels: Vec<u32>| pixels[24 * 64 + 32];
        let red = |pixel: u32| ((pixel >> 16) & 0xff) as i32;
        // Without normals the face keeps its colour, light or no light.
        let plain = centre(
            renderer
                .render(&scene(true, None, [1.0, 0.0, 0.0]))
                .unwrap(),
        );
        assert_eq!(plain, 0xff0000);
        // Light across the face (N.L = 0): ships.fx leaves max(0.05, 0) * 2 of the colour...
        let ship = centre(
            renderer
                .render(&scene(true, facing, [1.0, 0.0, 0.0]))
                .unwrap(),
        );
        assert!((red(ship) - 26).abs() <= 2, "ship {ship:06x}");
        assert_eq!(ship & 0xffff, 0, "only red, as the surface is red");
        // ... models.fx its 0.04 floor.
        let model = centre(
            renderer
                .render(&scene(false, facing, [1.0, 0.0, 0.0]))
                .unwrap(),
        );
        assert!((red(model) - 10).abs() <= 2, "model {model:06x}");
        // Light straight at the face and the eye lights it fully (and its highlight whitens it).
        let bright = centre(
            renderer
                .render(&scene(true, facing, [0.0, 0.0, -1.0]))
                .unwrap(),
        );
        assert_eq!(bright, 0xffffff, "{bright:06x}");
        // Light from behind the face leaves only the floor.
        let behind = centre(
            renderer
                .render(&scene(true, facing, [0.0, 0.0, 1.0]))
                .unwrap(),
        );
        assert!((red(behind) - 26).abs() <= 2, "behind {behind:06x}");
    }

    #[test]
    fn a_map_already_at_the_layers_size_is_premultiplied_the_same_way() {
        // Every colour against every alpha, as the resampling path rounds it.
        let rgba: Vec<u8> = (0..256_u32 * 256)
            .flat_map(|k| {
                [
                    (k % 256) as u8,
                    (k % 256) as u8,
                    (k % 256) as u8,
                    (k / 256) as u8,
                ]
            })
            .collect();
        let map = ColourMap {
            id: 1,
            width: 256,
            height: 256,
            rgba: rgba.into(),
        };
        for (k, texel) in resample_rgba(&map, 256).chunks_exact(4).enumerate() {
            let (colour, alpha) = ((k % 256) as f32, (k / 256) as f32);
            assert_eq!(f32::from(texel[0]), (colour * (alpha / 255.0)).round());
            assert_eq!(f32::from(texel[3]), alpha);
        }
        assert_eq!(
            halve_rgba(&[0, 1, 2, 3, 4, 5, 6, 7].repeat(2), 2),
            [2, 3, 4, 5]
        );
    }

    #[test]
    fn city_art_has_its_own_layers_and_arrives_a_few_at_a_time() {
        let Ok(mut renderer) = Renderer::new() else {
            return;
        };
        let map = |id: u64| ColourMap {
            id,
            width: 4,
            height: 4,
            rgba: vec![255; 64].into(),
        };
        let mut maps = vec![map(1)];
        maps.extend((0..6).map(|k| map(CITY_MAP | (10 + k))));
        let city = MAP_LAYERS..MAP_LAYERS + CITY_LAYERS;
        renderer.stream_city_art(true);
        // Maps are prepared on worker threads while streaming, so each waits a few frames for its
        // levels; what is placed stays put, and never more than a few city maps a frame.
        let mut seen = vec![NOT_YET; maps.len()];
        let mut most_new = 0;
        for _ in 0..400 {
            let layers = renderer.upload_colour_maps(&maps, &[], &[]);
            let new = (0..maps.len())
                .filter(|&k| seen[k] == NOT_YET && layers[k] != NOT_YET)
                .count();
            most_new = most_new.max(new);
            for k in 0..maps.len() {
                if seen[k] != NOT_YET {
                    assert_eq!(layers[k], seen[k], "a placed map moved");
                }
                seen[k] = layers[k];
            }
            if seen.iter().all(|&layer| layer != NOT_YET) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(seen[0] < MAP_LAYERS);
        assert!(seen[1..].iter().all(|layer| city.contains(layer)));
        assert!(most_new <= 5, "{most_new} arrived in one frame");
        // A still picture has them all at once.
        renderer.stream_city_art(false);
        let others: Vec<_> = (0..10).map(|k| map(CITY_MAP | (100 + k))).collect();
        let layers = renderer.upload_colour_maps(&others, &[], &[]);
        assert!(layers.iter().all(|layer| city.contains(layer)));
    }

    #[test]
    fn packed_detail_maps_stay_in_the_low_layers_and_other_maps_prefer_the_high_ones() {
        let Ok(mut renderer) = Renderer::new() else {
            return;
        };
        let map = |id: u64| ColourMap {
            id,
            width: 4,
            height: 4,
            rgba: vec![255; 64].into(),
        };
        let low = PACKED_DETAIL_LAYERS as u32;
        let maps: Vec<_> = (1..=90).map(map).collect();
        // The last two are packed detail maps: they get low layers even though the earlier maps
        // would otherwise have filled everything.
        let mut packed = vec![false; maps.len()];
        packed[88] = true;
        packed[89] = true;
        let layers = renderer.upload_colour_maps(&maps, &[], &packed);
        assert!(layers[88] < low && layers[89] < low, "{layers:?}");
        assert!(layers[..88].iter().all(|&layer| layer < MAP_LAYERS));
        assert!(layers[0] >= low, "an unpacked map takes a high layer first");
        // A map that was loaded as an ordinary one and is later named by a packed pair moves down.
        let packed_now = {
            let mut flags = vec![false; maps.len()];
            flags[0] = true;
            flags
        };
        let again = renderer.upload_colour_maps(&maps, &[], &packed_now);
        assert!(again[0] < low, "{again:?}");
        // Nothing hands out one layer to two maps in a frame.
        let mut seen = std::collections::HashSet::new();
        assert!(again.iter().all(|&layer| seen.insert(layer)));
    }

    #[test]
    fn close_atlases_take_priority_over_far_and_offscreen_atlases() {
        let mut scene = craft_scene(None);
        scene.colour_maps = (0..4)
            .map(|id| ColourMap {
                id: LARGE_MAP | id,
                width: 1024,
                height: 1024,
                rgba: Vec::new().into(),
            })
            .collect();
        scene.batches[0].triangles = [
            (0, 250_000.0, 0.0),
            (1, 90_000.0, 0.0),
            (2, 1_000.0, 8_000.0),
            (3, 20_000.0, 0.0),
        ]
        .map(|(map, depth, offset)| {
            let mut face = triangle(depth, [1.0; 4]);
            face.positions = [
                [offset - 1.0, -1.0, depth],
                [offset + 1.0, -1.0, depth],
                [offset, 1.0, depth],
            ];
            face.texture = Some(FaceTexture {
                map,
                palette: 0,
                uvs: [[0.0; 2]; 3],
                colour: true,
                field: [0.0; 3],
                terrain_z: [0.0; 3],
            });
            face
        })
        .to_vec();
        assert_eq!(close_colour_maps(&scene), [3, 1]);

        scene.colour_maps[0].id |= PLAYER_SHIP_MAP;
        assert_eq!(close_colour_maps(&scene), [0, 3, 1]);
        scene.colour_maps[0].id &= !PLAYER_SHIP_MAP;

        scene.batches[0].triangles[3].texture =
            Some(FaceTexture::pavement([[0.0; 2]; 3]).with_surface_maps(0, 3));
        assert_eq!(close_colour_maps(&scene), [0, 3, 1]);
    }

    #[test]
    fn the_temporal_filter_keeps_a_still_picture_exact() {
        let Ok(mut renderer) = Renderer::with_quality(Quality {
            samples: 4,
            shadow_size: 0,
            occlusion: false,
            taa: true,
        }) else {
            eprintln!("no GPU adapter; skipped");
            return;
        };
        let scene = craft_scene(None);
        renderer.set_reprojection(Some(Reprojection {
            rotation: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            translation: [0.0; 3],
            previous_projection: scene.projection,
        }));
        // The first frame starts the history; the second blends it under an unchanged
        // picture, which must come out exactly the same.
        let first = renderer.render(&scene).unwrap();
        let second = renderer.render(&scene).unwrap();
        assert_eq!(first, second);
    }

    #[test]
    fn the_temporal_filter_follows_a_moving_eye() {
        let Ok(mut renderer) = Renderer::with_quality(Quality {
            samples: 4,
            shadow_size: 0,
            occlusion: false,
            taa: true,
        }) else {
            eprintln!("no GPU adapter; skipped");
            return;
        };
        let scene = craft_scene(None);
        let projection = scene.projection;
        // A few frames of a turning, advancing eye: the history is reprojected and
        // the projection jittered each frame.
        for step in 0..6 {
            let turn = 0.02 * (step + 1) as f32;
            renderer.set_reprojection(Some(Reprojection {
                rotation: [
                    [turn.cos(), 0.0, -turn.sin()],
                    [0.0, 1.0, 0.0],
                    [turn.sin(), 0.0, turn.cos()],
                ],
                translation: [0.0, 0.0, 1.0],
                previous_projection: projection,
            }));
            let pixels = renderer.render(&scene).unwrap();
            assert_eq!(pixels.len(), 64 * 48);
            // The craft still fills part of the view after the reprojection.
            let lit = pixels.iter().filter(|pixel| **pixel != pixels[0]).count();
            assert!(lit > 100, "step {step}: {lit} lit pixels");
        }
    }

    #[test]
    fn weather_lays_snow_on_top_faces_and_wets_them() {
        let Ok(mut renderer) = Renderer::new() else {
            eprintln!("no GPU adapter; skipped");
            return;
        };
        let mut scene = craft_scene(None);
        let centre = |pixels: &[u32]| (pixels[24 * 64 + 32] >> 16) & 0xff;
        let plain = centre(&renderer.render(&scene).unwrap());
        // The face looks up (its normal is the view's up), so snow settles on it.
        scene.water.snow = 1.0;
        let snowy = centre(&renderer.render(&scene).unwrap());
        assert!(snowy > plain, "snow {snowy} against {plain}");
        // Rain darkens the same face.
        scene.water.snow = 0.0;
        scene.water.wet = 1.0;
        let soaked = centre(&renderer.render(&scene).unwrap());
        assert!(soaked <= plain, "wet {soaked} against {plain}");
    }

    #[test]
    fn rain_splashes_on_the_ground_over_time() {
        let Ok(mut renderer) = Renderer::new() else {
            eprintln!("no GPU adapter; skipped");
            return;
        };
        let mut scene = craft_scene(None);
        // A face across many cells of the ground tile, so some of it always has
        // a drop striking.
        scene.batches[0].triangles[0].texture = Some(FaceTexture {
            map: u32::MAX - 3,
            palette: 0,
            uvs: [[0.0, 0.0], [64.0, 0.0], [0.0, 64.0]],
            colour: false,
            field: [0.0; 3],
            terrain_z: [0.0; 3],
        });
        scene.water.wet = 1.0;
        scene.water.rain = 1.0;
        let mut dry = scene.clone();
        dry.water.rain = 0.0;
        let still = renderer.render(&dry).unwrap();
        let mut changed = false;
        for step in 1..=12 {
            scene.time = step as f32 * 0.17;
            changed |= renderer.render(&scene).unwrap() != still;
        }
        assert!(changed, "no splash changed the picture over twelve frames");
    }
}
