//! F6 model viewer: every imported model executed by the verified port and drawn
//! in the original render order. A development view, not the faithful renderer:
//! the camera, light, flat colour mapping and fill are diagnostic choices, and
//! curved surfaces, text and labels are not drawn. Thruster glows (F1738) are
//! the original's queued F1805 quads drawn by the ported textured rasteriser.
//! Textured faces follow the original F1708/F1712 entry and F1644/F1647
//! rasterisers with the cache v8 descriptor table (verified, see
//! `docs/notes/textures.md`); without v8 they show as a lit grey stand-in.
use crate::ships::ShipStats;
use crate::textures::TextureSet;
use ffe_content::{AssetKind, VerifiedCache};
use ffe_core::model::{evaluate, VertexContext, JITTER_SEED};
use ffe_core::model_animation::{
    door_step, time_word, top_level_locals, START_TICS, TICS_PER_FRAME,
};
use ffe_core::model_commands::{material, VisibilityContext};
use ffe_core::model_dot::{
    object_dot, particle_clipped, point_dot, DotShape, DotTables, ObjectDotTables, ObjectModel,
};
use ffe_core::model_execute::{
    execute_live, execute_scene, resolve_colour, ChildEnvironment, ChildModel, ChildModels,
    ChildOutcome, ChildRun, Execution, InstanceContext, Primitive,
};
use ffe_core::model_fill::near_outline;
use ffe_core::model_instance::{Vertices, NEAR_SENTINEL};
use ffe_core::model_lighting::{default_lighting, pack, star_shades, Lighting};
use ffe_core::model_math::SineTable;
use ffe_core::model_normals::{self, NormalContext};
use ffe_core::model_texture::{
    draw_quad, draw_triangle, flat_colour, quad_uv, textured_colours, textured_path, triangle_uv,
};
use ffe_core::model_thruster::{line_colour, Shape as ThrusterShape};
use ffe_core::star_points::{StarField, StarTables};
use ffe_core::terrain_emit::{GROUP_CLOSE, GROUP_OPEN};
use std::cell::Cell;

/// Invert a 3x3 matrix represented by rows.
pub(crate) fn invert(m: [[f64; 3]; 3]) -> Option<[[f64; 3]; 3]> {
    let cofactor = |r: usize, c: usize| {
        let (r1, r2) = ((r + 1) % 3, (r + 2) % 3);
        let (c1, c2) = ((c + 1) % 3, (c + 2) % 3);
        m[r1][c1] * m[r2][c2] - m[r1][c2] * m[r2][c1]
    };
    let determinant = (0..3).map(|c| m[0][c] * cofactor(0, c)).sum::<f64>();
    if !determinant.is_finite() || determinant.abs() <= 1e-12 {
        return None;
    }
    Some(std::array::from_fn(|r| {
        std::array::from_fn(|c| cofactor(c, r) / determinant)
    }))
}

/// One screen-space primitive in draw order (logical 320x158 view coordinates).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Shape {
    Fill(Vec<(i32, i32)>, [u8; 3]),
    /// A triangle shaded from its corners' colours (the planet surface's detail
    /// entries).
    Gouraud(Vec<(i32, i32)>, Vec<[u8; 3]>),
    /// An on-view flat triangle or quad (F1804/F1809 entry, points in face
    /// order), drawn by F1604 or F1607.
    Flat(Vec<(i32, i32)>, [u8; 3]),
    /// A polygon entry's F1560 edges in order (`model_polygon::edges`), filled
    /// by F1468/F1560/F1613.
    Polygon(Vec<[[i16; 2]; 2]>, [u8; 3]),
    Line((i32, i32), (i32, i32), [u8; 3]),
    /// An F1811 curve entry's four points in entry order, drawn by F1546.
    Curve([[i16; 2]; 4], [u8; 3]),
    Point((i32, i32), [u8; 3]),
    Textured(Textured),
    /// An F1808/F1806 textured entry with explicit per-vertex coordinates
    /// (F1645/F1648) rather than the descriptor's corner table.
    TexturedUv(Textured, Vec<[i16; 2]>),
    /// A thruster glow (F1738's F1805 entry): drawn like [`Shape::Textured`] (F1647
    /// over bitmap 0x123 or 0x65), but left out of the viewer's fit so that the
    /// model keeps its size as the plume grows with thrust.
    Glow(Textured),
    /// F1812: a model-name-table string in the original bitmap font at the
    /// label's queued screen point (colour 15, clipped, unshadowed).
    Label((i32, i32), Vec<u8>),
    /// A particle or dot (F1611): horizontal runs `[x, y, width]` in one colour.
    Spans(Vec<[i32; 3]>, [u8; 3]),
}

/// A textured F1807/F1805 queue entry: screen points in queue order (the face's
/// vertices v0..), the descriptor's bitmap dword and the slot colours that
/// `DATA_009252` receives (RGB of the F1326 colours).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Textured {
    pub points: Vec<(i32, i32)>,
    pub bitmap: u32,
    pub slots: Vec<[u8; 3]>,
}

/// A drawn face's corners in the executor's view space (x right, y up, z ahead; the
/// original projects them as `160 + 256x/z`, `79 - 256y/z`) and its flat colour, kept for
/// the modern engine (`crate::modern`), which draws the face itself at the window's
/// resolution. The classic shape beside it is unchanged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Solid {
    pub views: smallvec::SmallVec<[[i32; 3]; 4]>,
    pub rgb: [u8; 3],
    /// The original's texture for a textured face (F1643's path), else `None`.
    pub texture: Option<SolidTexture>,
    /// For a point of light (one view): its sizes, drawn as a round glow, else `None`.
    pub sprite: Option<Sprite>,
    /// The views are an open line through the points (a line or a curve), not a face.
    pub path: bool,
    /// A complex polygon's outline (opcode 5): the views are its loops one after another, these
    /// their lengths, filled as polygons (not as fans).
    pub outline: Option<Vec<usize>>,
    /// An engine plume: the views are its two ends (A at the nozzle, B), drawn as a flame.
    pub flame: Option<Plume>,
}

/// An engine plume as the modern engine draws it: its width at the nozzle and at its end (view
/// units) and its hot and cool colours (the glow's own slots).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plume {
    pub widths: [i32; 2],
    pub core: [u8; 3],
    pub edge: [u8; 3],
    /// Drawn over what lies behind it (fire with body, smoke) rather than adding its light.
    pub body: bool,
    /// What the engine is doing, for the modern exhaust's shading.
    pub engine: ffe_render::Engine,
}

/// A point of light (a dot, F1699 to F1801): the core's size in the original's pixels (F1611's
/// particle diameter, 0 for one pixel) in [`Solid::rgb`], and the halo's size and colour when
/// it has one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sprite {
    pub size: i32,
    pub halo: Option<(i32, [u8; 3])>,
}

/// A planet's atmosphere as F1877 has it (view space, the planet's own units): the centre,
/// the surface radius, the ring's outer radius (`radius * (1 + word8 / 32768)`), the haze
/// colour (the record's material through the palette) and the light vector (pointing the way
/// the light travels, as F1878 reads it).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shell {
    /// The planet's model slot (FFED3D's `textures.cfg` section).
    pub model: u32,
    pub centre: [i32; 3],
    pub radius: i64,
    pub outer: i64,
    pub rgb: [u8; 3],
    pub light: [i32; 3],
}

/// A textured face's bitmap, its slot colours (as [`Textured`]) and each corner's texel
/// coordinates in the bitmap (F1644/F1647's corner table, or the entry's own for the planet
/// surface's F1806/F1808), in the face's vertex order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SolidTexture {
    pub bitmap: u32,
    pub slots: Vec<[u8; 3]>,
    pub uv: Vec<[i16; 2]>,
    /// The bitmap's row stride (64, or 128 for the others: F1643) and its rows (at least
    /// the stride, so the corner table stays inside it).
    pub width: u32,
    pub height: u32,
    /// The bitmap's own width and height (FFED3D's art covers exactly these).
    pub image: [u32; 2],
    /// A model face's texture record (`material & 0xfff`, `DATA_007811`), which names
    /// FFED3D's `tex(400 + record)`; `None` for other textured shapes.
    pub record: Option<u32>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Frame {
    pub shapes: Vec<Shape>,
    /// For each shape that is a model face, its [`Solid`] (aligned with
    /// [`Self::shapes`]; may be shorter, the rest are `None`).
    pub solids: Vec<Option<Solid>>,
    pub shape_owners: Vec<usize>,
    /// Which ordered shapes came from a curved surface queue.
    pub surface_faces: Vec<Option<usize>>,
    /// The model and resolved coordinate frame of each curved surface.
    pub surface_poses: Vec<SurfacePose>,
    pub render_children: Vec<ffe_core::model_execute::RenderChild>,
    pub animation_word: u16,
    /// The planets' atmospheres, for the modern engine, which draws them in place of the
    /// ring F1877 queues (those shapes carry an empty [`Solid`], so they are set aside).
    pub atmospheres: Vec<Shell>,
    /// The light the frame was drawn in: a view-space vector the way the light travels, 32768
    /// long (F1876's `+0x134`), for the modern engine's smooth shading.
    pub light: Option<[i32; 3]>,
    /// Where the model's origin was drawn, in view space (the modern engine's eclipses).
    pub origin: Option<[i32; 3]>,
    /// The F1777 depth key of each shape, aligned with [`Self::shapes`], in the
    /// original's far-to-near order. Curved-surface entries (F1840/F1841) are
    /// merged into this order, so a ship draws over a planet it is in front of.
    pub keys: Vec<u32>,
    /// Primitives the viewer does not draw yet: labels whose string is missing
    /// from the cache, and surfaces whose bitmap is absent from it.
    pub skipped: usize,
    /// Opcode 10 text records the executor ran but the viewer does not draw yet
    /// (the glyph programs are not imported or executed).
    pub texts: usize,
    /// Why child models were left out of this frame, if they were.
    pub children_error: Option<String>,
    /// The F1476 state after this frame's jittered vertices: the next frame's
    /// [`AnimationInputs::jitter`] continues the original's single stream.
    pub jitter: [u32; 2],
}

mod elite_ii;
pub use elite_ii::{
    remove_flat_curves, remove_models, remove_surfaces, swap_shapes, take_backdrop, ElitePose,
    ELITE_II_BANK, ELITE_II_GROUND,
};

#[derive(Clone)]
pub struct ViewerModel {
    pub index: u32,
    pub vertex_count: u32,
    pub scale: u32,
    vertices: Vec<u8>,
    commands: Vec<u8>,
    normals: Vec<u8>,
    normal_count: u32,
    /// Largest object-space vertex distance at input 0, or the evaluation error.
    radius: Result<f64, String>,
    /// Largest object-space z of a vertex at input 0 (a station's docking face).
    front: Option<f64>,
    bounds: Option<[[f32; 3]; 2]>,
}

/// The global words and locals a top-level model runs with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AnimationInputs {
    pub globals: [u16; 64],
    pub locals: [i32; 64],
    /// The F1476 state jittered vertices (opcodes 7/8) draw from, such as the
    /// flickering far end of a thruster plume. The original keeps one stream
    /// running across frames; pass the previous [`Frame::jitter`] to animate.
    pub jitter: [u32; 2],
    /// Run the root model's detail branches (F1751, opcodes 11/12) against the object's real
    /// view depth and scale, as the original does for every object, instead of the viewer's
    /// nearest-depth full detail. Off by default; space dust turns it on, because its clouds
    /// drop dots with distance.
    pub depth_detail: bool,
    /// F1751's detail words `DATA_008812` and `DATA_008813` (player block `+0x10`, `+0x14`),
    /// added to the object's scale before the depth test: F228 writes them from the "Level
    /// of Shape Detail" radio (Low -1/-2, Medium 0/0, High and Very High 1/1). The default
    /// game runs High, which the executed original reads as `1, 1`; they only matter when
    /// [`Self::depth_detail`] is set, and [`Self::original`] leaves them 0.
    pub detail: [i32; 2],
}

impl AnimationInputs {
    /// What the original passes a drawn object whose other words are zero
    /// (`ffe_core::model_animation`, `docs/notes/animation.md`): global 0 is
    /// `GameTics >> 10` (F1534), global 1 the gear/door word; local 0 is 0 and
    /// locals 12..17 hold the shades (F1680). Locals 1..11 are stale stack data
    /// in the original; zero here.
    pub fn original(tics: u32, state_word: u16, shades: &[[u8; 3]; 8]) -> Self {
        let mut globals = [0u16; 64];
        globals[0] = time_word(tics);
        globals[1] = state_word;
        Self {
            globals,
            locals: top_level_locals(shades).0,
            jitter: JITTER_SEED,
            depth_detail: false,
            detail: [0, 0],
        }
    }

    /// The diagnostic test input: every global and local holds `value`, except
    /// global word 4 (opcode 30 light points, whose tables are not imported).
    pub fn test(value: u16) -> Self {
        let mut globals = [value; 64];
        globals[4] = 0;
        Self {
            globals,
            locals: [i32::from(value); 64],
            jitter: JITTER_SEED,
            depth_detail: false,
            detail: [0, 0],
        }
    }
}

/// The model the galaxy map draws a sector's stars with.
pub const STAR_MODEL: u32 = 0xab;

/// Time-acceleration multipliers the viewer cycles through (diagnostic; the
/// original's own acceleration levels are not modelled here).
const RATES: [u32; 4] = [1, 10, 100, 1000];

/// The words a planet surface's order queue may hold in the flight view. The
/// original's buffer is 50,000 words and the game exits when one more is asked
/// for; a planet at a few radii completely fills that queue, which would leave a
/// large hole in the surface, so the viewer draws it with room to spare instead
/// (EXP-009 in `docs/DEVIATIONS.md`). The emitters' reference oracles still use
/// the original 50,000-word limit.
pub const SURFACE_QUEUE_WORDS: usize = 0x2_0000;

/// A curved surface's coordinate frame in view space.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SurfacePose {
    pub model: u32,
    pub origin: [i32; 3],
    pub axes: [[i32; 3]; 3],
}

/// The generated queue between registration and drawing.
struct SurfaceBatch {
    pose: SurfacePose,
    /// The planet's atmosphere, when its record has one.
    shell: Option<Shell>,
    words: Vec<u32>,
    order: Vec<(u32, usize)>,
    /// Each entry's corners in view space (by the position of its words), for the
    /// modern engine.
    views: std::collections::HashMap<usize, Vec<[i32; 3]>>,
}

/// One textured surface entry before palette resolution: its screen points, the
/// F1620 bitmap dword, and the slot table's raw F1326 colour words.
struct TerrainTexture {
    /// F1777 key of the queue entry's header (the group's key for ring entries).
    key: u32,
    points: Vec<(i32, i32)>,
    bitmap: u32,
    slots: Vec<(usize, u16)>,
    uv: Option<Vec<[i16; 2]>>,
}

/// One colour word from the 22-step terrain ramp (F1840's slot table).
fn ramp_word(w: &[u32], at: usize, band: u32, first: usize) -> u16 {
    let step = ((band.min(511) * 22) >> 9).min(21) as usize;
    let word = w[at + 2 + first + step / 2];
    let value = if step % 2 == 0 { word } else { word >> 16 };
    (value & 0xfff) as u16
}

/// A complex polygon's outline (screen entries) lifted onto its plane in view space: the plane
/// through the vertices the outline resolved (`views`), each screen point taken back along its
/// view ray to it (F1479 run backwards), curves stepped 16 times. The loops one after another and
/// their lengths; `None` when the plane is edge-on or behind the eye, or there is no outline.
fn outline_views(
    entries: &[ffe_core::model_polygon::Entry],
    views: &[[i32; 3]],
) -> Option<(Vec<[i32; 3]>, Vec<usize>)> {
    use ffe_core::model_polygon::Entry;
    let points: Vec<[f64; 3]> = views.iter().map(|v| v.map(f64::from)).collect();
    let first = *points.first()?;
    let sub = |a: [f64; 3], b: [f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let cross = |a: [f64; 3], b: [f64; 3]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let size = |a: [f64; 3]| (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
    // The plane's normal from the widest triangle of the resolved points.
    let mut normal = [0.0; 3];
    for (i, b) in points.iter().enumerate().skip(1) {
        for c in &points[i + 1..] {
            let n = cross(sub(*b, first), sub(*c, first));
            if size(n) > size(normal) {
                normal = n;
            }
        }
    }
    if size(normal) <= 0.0 {
        return None;
    }
    let reach = normal[0] * first[0] + normal[1] * first[1] + normal[2] * first[2];
    let lift = |[x, y]: [f64; 2]| -> Option<[i32; 3]> {
        let ray = [(x - 160.0) / 256.0, (79.0 - y) / 256.0, 1.0];
        let facing = normal[0] * ray[0] + normal[1] * ray[1] + normal[2] * ray[2];
        let t = reach / facing;
        (facing.abs() > 1.0e-9 && t > 0.0 && t.is_finite())
            .then(|| ray.map(|c| (c * t).round() as i32))
    };
    let at = |p: [i16; 2]| [f64::from(p[0]), f64::from(p[1])];
    let mut loops: Vec<Vec<[f64; 2]>> = Vec::new();
    let start = |loops: &mut Vec<Vec<[f64; 2]>>, p: [f64; 2]| {
        if loops.last().and_then(|l| l.last()) != Some(&p) {
            loops.push(vec![p]);
        }
    };
    for entry in entries {
        match entry {
            Entry::Edge([a, b]) => {
                start(&mut loops, at(*a));
                loops.last_mut()?.push(at(*b));
            }
            Entry::To(b) => loops.last_mut()?.push(at(*b)),
            Entry::Curve([a, b, c, d]) => {
                start(&mut loops, at(*a));
                let [a, b, c, d] = [*a, *b, *c, *d].map(at);
                for step in 1..=16 {
                    let t = f64::from(step) / 16.0;
                    let u = 1.0 - t;
                    let w = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
                    let point = std::array::from_fn(|k| {
                        w[0] * a[k] + w[1] * b[k] + w[2] * c[k] + w[3] * d[k]
                    });
                    loops.last_mut()?.push(point);
                }
            }
        }
    }
    let mut views = Vec::new();
    let mut lengths = Vec::new();
    for mut ring in loops {
        ring.dedup();
        if ring.len() > 1 && ring.first() == ring.last() {
            ring.pop();
        }
        if ring.len() < 3 {
            continue;
        }
        for point in &ring {
            views.push(lift(*point)?);
        }
        lengths.push(ring.len());
    }
    (!lengths.is_empty()).then_some((views, lengths))
}

/// An engine plume for the modern engine from a thruster glow: the original's quad corners on the
/// screen give its width at the nozzle (A); the shaft (bitmap 0x65) runs from A to B and narrows to
/// a third, the core (0x123) is round at A. Its hot colour is the glow's brightest slot and its
/// cool one the dimmest lit slot.
fn plume(
    points: &[[i16; 2]],
    [a, b]: [[i32; 3]; 2],
    bitmap: u32,
    slots: &[[u8; 3]],
    thrust: u16,
) -> Option<(Vec<[i32; 3]>, Plume)> {
    if a[2] <= 0 || points.len() < 3 {
        return None;
    }
    let screen = |v: [i32; 3]| {
        let z = f64::from(v[2].max(1));
        [
            160.0 + 256.0 * f64::from(v[0]) / z,
            79.0 - 256.0 * f64::from(v[1]) / z,
        ]
    };
    let (sa, sb) = (screen(a), screen(b));
    let along = [sb[0] - sa[0], sb[1] - sa[1]];
    let length = (along[0] * along[0] + along[1] * along[1]).sqrt();
    // The quad's half width across the plume (or its half size, for the round core).
    let half = points
        .iter()
        .map(|p| {
            let (x, y) = (f64::from(p[0]) - sa[0], f64::from(p[1]) - sa[1]);
            if length > 0.5 {
                (x * along[1] - y * along[0]).abs() / length
            } else {
                (x * x + y * y).sqrt()
            }
        })
        .fold(0.0, f64::max);
    let width = (2.0 * half * f64::from(a[2]) / 256.0).max(1.0) as i32;
    let lit: Vec<[u8; 3]> = slots
        .iter()
        .skip(1)
        .copied()
        .filter(|c| *c != [0; 3])
        .collect();
    let bright = |c: &[u8; 3]| u32::from(c[0]) + u32::from(c[1]) + u32::from(c[2]);
    let core = *lit.iter().max_by_key(|c| bright(c))?;
    let edge = *lit.iter().min_by_key(|c| bright(c))?;
    let round = bitmap & 0xfff == 0x123;
    let ends = if round { vec![a, a] } else { vec![a, b] };
    let widths = if round {
        [width, width]
    } else {
        [width, (width / 3).max(1)]
    };
    // What the plume is doing: the round core is the nozzle's own glow, a short shaft is a
    // manoeuvring burst, and the rest follows the thrust word (a model with no thrust
    // preamble burns at full).
    let throttle = if thrust == 0 {
        1.0
    } else {
        f32::from(thrust) / 4095.0
    };
    let spacing = (0..3)
        .map(|k| f64::from(b[k] - a[k]).powi(2))
        .sum::<f64>()
        .sqrt();
    let state = if round {
        ffe_render::EngineState::Idle
    } else if spacing < f64::from(width) * 2.0 {
        ffe_render::EngineState::Manoeuvring
    } else if throttle < 0.34 {
        ffe_render::EngineState::Low
    } else {
        ffe_render::EngineState::Full
    };
    Some((
        ends,
        Plume {
            widths,
            core,
            edge,
            body: false,
            engine: ffe_render::Engine::new(state).with_throttle(throttle),
        },
    ))
}

#[cfg(test)]
mod plume_tests {
    use super::*;

    fn slots() -> [[u8; 3]; 6] {
        [
            [255, 200, 100],
            [255, 120, 40],
            [180, 60, 10],
            [120, 30, 5],
            [60, 10, 0],
            [20, 0, 0],
        ]
    }

    #[test]
    fn a_plumes_state_comes_from_its_shape_and_thrust() {
        // The original's quad corners, round A's screen point (160, 79) at depth 100.
        let points = [[155, 79], [155, 89], [165, 89], [165, 79]];
        let long = [[0, 0, 100], [0, 100, 100]];
        let state = |views, bitmap, thrust| {
            plume(&points, views, bitmap, &slots(), thrust)
                .unwrap()
                .1
                .engine
                .state
        };
        // The round core at the nozzle is the idle glow; a long shaft at full thrust is full.
        assert_eq!(
            state([[0, 0, 100], [0, 0, 100]], 0x123, 4095),
            ffe_render::EngineState::Idle
        );
        assert_eq!(state(long, 0x65, 4095), ffe_render::EngineState::Full);
        assert_eq!(state(long, 0x65, 320), ffe_render::EngineState::Low);
        // A short shaft is a manoeuvring burst, whatever the thrust.
        assert_eq!(
            state([[0, 0, 100], [0, 5, 100]], 0x65, 4095),
            ffe_render::EngineState::Manoeuvring
        );
    }
}

/// F1546's cubic curve through four points (entry order: the ends first and last) in view
/// space, as 33 points for the modern engine: the same curve F1549's forward differences step
/// along on the screen, but drawn finer and in perspective.
fn bezier(points: [[i32; 3]; 4]) -> Vec<[i32; 3]> {
    let [a, b, c, d] = points.map(|p| p.map(f64::from));
    (0..=32)
        .map(|step| {
            let t = f64::from(step) / 32.0;
            let u = 1.0 - t;
            let weights = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
            std::array::from_fn(|k| {
                (weights[0] * a[k] + weights[1] * b[k] + weights[2] * c[k] + weights[3] * d[k])
                    .round() as i32
            })
        })
        .collect()
}

/// Every curved surface in this execution and its executed children, in the
/// order the children ran. Child primitives join the root `ordered` list, but a
/// child's surfaces stay in its own [`Execution`]; the planet in the intro's
/// model-176 scene is one (model 449).
fn all_surfaces<'a>(
    result: &'a Execution,
    model: u32,
    out: &mut Vec<(u32, &'a ffe_core::model_execute::SurfaceEmission)>,
) {
    out.extend(result.surfaces.iter().map(|surface| (model, surface)));
    for run in &result.children {
        if let ChildOutcome::Executed(child) = &run.outcome {
            all_surfaces(child, u32::from(run.model), out);
        }
    }
}

/// The first child (or descendant) that could not run, in command order.
fn child_error(runs: &[ChildRun]) -> Option<String> {
    for run in runs {
        match &run.outcome {
            ffe_core::model_execute::ChildOutcome::Failed(error) => {
                return Some(format!(
                    "Child model {} at {:#x}: {error}",
                    run.model, run.offset
                ));
            }
            ffe_core::model_execute::ChildOutcome::Executed(child) => {
                if let Some(error) = child_error(&child.children) {
                    return Some(format!(
                        "Child model {} at {:#x}: {error}",
                        run.model, run.offset
                    ));
                }
            }
            _ => {}
        }
    }
    None
}

pub struct ModelViewer {
    models: Vec<ViewerModel>,
    table: SineTable,
    selected: usize,
    yaw: i32,
    pitch: i32,
    zoom: i32,
    /// `Some(value)`: the constant test input; `None`: the original inputs over
    /// the viewer's own game clock.
    test: Option<u16>,
    /// The viewer's `GameTics` (day fraction), advanced at the original rate.
    tics: u32,
    rate: usize,
    /// Global word 1 and its F865 direction byte.
    door: u16,
    door_state: i8,
    textures: TextureSet,
    lighting: Lighting,
    /// F960's shade table (`DATA_007234`), kept while a star's table is in use.
    default_shades: [[u8; 3]; 8],
    /// Models numbered from here take their parent's selected basis, as every
    /// model of the Elite II intro does.
    inherit_from: Option<u32>,
    /// `DATA_007759`: the six star shade tables F1535 selects from.
    star_shades: Vec<[[u8; 3]; 8]>,
    /// The terrain tables and height maps (cache v17), for curved surfaces.
    terrain: Option<(Vec<u8>, Vec<u8>)>,
    /// The seed (`+0xa0`) of the surface being drawn, set by the caller.
    pub surface_seed: std::cell::Cell<u32>,
    /// `DATA_008812`, the "Level of Shape Detail" value F1876 reads (the
    /// executed boot's default is 1; see [`Self::set_surface_detail`]).
    surface_detail: std::cell::Cell<i32>,
    modern_terrain: std::cell::Cell<bool>,
    surface_shell_only: std::cell::Cell<bool>,
    /// Modern: the unrounded view-space position of the planet the next render draws. With
    /// it, a heading-stable planet's terrain is subdivided in the planet's own frame (see
    /// [`Self::set_surface_frame`]).
    surface_frame: std::cell::Cell<Option<([f64; 3], f64)>>,
    /// How far (view units) the last planet-frame surface landed from the view-space one.
    surface_frame_error: std::cell::Cell<Option<f64>>,
    /// F1877's `DATA_008814..8817` from the last planet surface drawn: the
    /// background flag and colour the original clears the next upper view to.
    /// [`ModelViewer::clear_haze_sky`] begins a frame's scene.
    pub haze_sky: std::cell::Cell<Option<[u8; 3]>>,
    /// `DATA_008815..8817`: the sky colour F1877 last stored. It persists
    /// across frames, and the next F1877 call reads it on entry.
    sky_colour: std::cell::Cell<[u8; 3]>,
    /// The longest axis vector of the last surface drawn: the planet's radius in
    /// the model's units.
    pub surface_extent: std::cell::Cell<f64>,
    surface_radii: std::cell::RefCell<std::collections::HashMap<u32, f64>>,
    pub(crate) glass_dome: Option<std::sync::Arc<crate::modern_station::GlassDome>>,
    /// Model faces already taken for drawing a model's own shape.
    shapes: std::cell::RefCell<
        std::collections::HashMap<u32, std::sync::Arc<[crate::glass_wire::ModelFace]>>,
    >,
    #[allow(clippy::type_complexity)]
    surface_layouts: std::cell::RefCell<
        std::collections::HashMap<
            (u32, u32),
            std::sync::Arc<[ffe_core::model_execute::RenderChild]>,
        >,
    >,
    /// F1533/F1536 model scale offsets: world millimetres per post-scale unit.
    world_units: Vec<f64>,
    /// F1533's inner collision radius (`+0x140`) per model, in world millimetres.
    collision_radii: Vec<i64>,
    /// Descriptor +0x18 and +0x1c per table slot (cache v10); empty without it.
    descriptors: Vec<[i32; 2]>,
    ship_stats: Vec<Option<ShipStats>>,
    /// `DATA_004682`, split into its NUL-terminated entries (cache v11).
    model_strings: Vec<Vec<u8>>,
    /// `DATA_007648`, F1398's character widths (cache v27).
    char_widths: Option<[i8; 256]>,
    /// Font model slots 0..2's glyph programs (cache v14).
    glyphs: Vec<Option<GlyphSet>>,
    /// The object string F1747's `0x3016`/`0x3022` expand (the drawn object's
    /// word at +0x124, its registration). Empty object strings remain empty.
    registration: Vec<u8>,
    /// What the intro's lettered slab says in place of its publisher's name.
    slab_text: std::sync::Mutex<Option<Vec<u8>>>,
    /// The tombstone's F1344 expansion for FF9C00..`03`: the commander name and
    /// game date FFE's game-over models engrave on model 172/175.
    commander: Vec<u8>,
    game_date: Vec<u8>,
    /// Global word 15 (the ship's forward thrust, object +0xba); `None` leaves it
    /// to the animation input. See [`ModelViewer::set_thrust`].
    thrust: Option<u16>,
    /// The F1476 state the next frame draws from, and the state the last
    /// rendered frame ended with (taken over when the clock advances).
    jitter: [u32; 2],
    jitter_next: Cell<[u32; 2]>,
    /// The galaxy map's star light-point tables (cache v23).
    stars: Option<StarTables>,
    /// The small-dot size tables (cache v25) and the ambient colour their halos mix with.
    dots: Option<DotTables>,
    /// The sprites and per-model classes of far objects' dots (cache v35).
    object_dots: Option<ObjectDotTables>,
    sky: [u8; 3],
    /// The background colour word registered with the runtime palette before a
    /// scene (F1330's first `F1326` call on `DATA_009217`). `Screen` sets it
    /// from the space/haze colour; the intro from F961's F1575 argument.
    background: Cell<u16>,
    /// Which part of a frame's palette cycle the renderer is in (see [`PalettePass`]).
    pass: Cell<PalettePass>,
    /// F1330 builds since the viewer was made (a test and diagnostic counter).
    builds: Cell<u32>,
    /// The galaxy tables and system strings (cache v21, v22) that name a star's label.
    names: Option<(Vec<u8>, Vec<u8>)>,
}

/// Where a render sits in the frame's palette cycle. The original registers every
/// object's colours (F1326) while it queues the frame, builds the 64-box palette
/// once (F1330) and then draws (F1327 resolves). The viewer follows that for a
/// frame whose caller runs its objects twice: `Register` (execute and register,
/// nothing built or drawn), `finish_registration` (one build), then `Draw`.
/// `Single` is a render that is its own whole frame (the intro, the galaxy map,
/// the model viewer): clear, register, build and draw in one call. `Probe` runs a
/// model only to read a measurement and touches no palette state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PalettePass {
    Single,
    Register,
    Draw,
    Probe,
}

/// The engine settings the viewer's E key steps through: off (the animation
/// input), half and full plume (4095, where ship models stop lengthening it).
const THRUST_STEPS: [Option<u16>; 3] = [None, Some(2048), Some(4095)];

/// One font model's per-character command programs (cache v14): F1747 executes
/// the program for each character and reads its final return word for the next
/// pen vertex. Starts are relative to `bytes`; characters may alias a program.
#[derive(Debug, Clone)]
pub struct GlyphSet {
    vertex_count: u32,
    scale: u32,
    /// The font vertex a control code (a new line) moves the pen to (cache v24).
    newline: Option<u32>,
    starts: Vec<u32>,
    bytes: Vec<u8>,
}

impl GlyphSet {
    /// Decode a `base:model-glyphs/NNN` payload: `count` u32 starts, then the
    /// program block.
    pub fn from_payload(
        payload: &[u8],
        count: u32,
        vertex_count: u32,
        scale: u32,
        newline: Option<u32>,
    ) -> Option<Self> {
        let offsets = count as usize * 4;
        if payload.len() <= offsets || count == 0 {
            return None;
        }
        Some(Self {
            vertex_count,
            scale,
            newline,
            starts: payload[..offsets]
                .chunks_exact(4)
                .map(|entry| u32::from_le_bytes([entry[0], entry[1], entry[2], entry[3]]))
                .collect(),
            bytes: payload[offsets..].to_vec(),
        })
    }

    /// The program for `code`, when the set defines it.
    pub fn program(&self, code: u8) -> Option<&[u8]> {
        let index = usize::from(code.checked_sub(ffe_core::model_commands::GLYPH_FIRST_CHAR)?);
        let start = *self.starts.get(index)? as usize;
        let end = self
            .starts
            .iter()
            .map(|offset| *offset as usize)
            .filter(|offset| *offset > start)
            .min()
            .unwrap_or(self.bytes.len());
        self.bytes.get(start..end)
    }
}

/// The model global that ship models read as their forward thrust: global word 15
/// is object word `+0x9c + 2 * 15` = `+0xba` (F1473), the z word of the vector F598
/// clamps to the ship's per-axis limits and stores at +0xb6/+0xb8/+0xba. The ships'
/// thruster preamble skips the glows when this word is zero or has bit 15 set, sets
/// local 1 to `min(thrust, 4095) << 4` (zero below 5120) and interpolates each
/// plume end (vertex B, curve vertex opcode 19) by local 1. See
/// `docs/notes/thrusters.md`.
pub const THRUST_GLOBAL: usize = 15;

/// The imported models as child calls see the model table.
struct ChildTable<'a>(&'a ModelViewer);

impl ChildModels for ChildTable<'_> {
    fn inherits_basis(&self, index: u16) -> Option<bool> {
        self.0.inherit_from.map(|from| u32::from(index) >= from)
    }

    fn model(&self, index: u16) -> Result<ChildModel<'_>, String> {
        let viewer = self.0;
        let model = viewer
            .find(u32::from(index))
            .ok_or_else(|| format!("Child model {index} is not in the cache."))?;
        let [scale_offset, radius] = *viewer
            .descriptors
            .get(usize::from(index))
            .ok_or_else(|| format!("Child model {index} has no descriptor."))?;
        Ok(ChildModel {
            commands: &model.commands,
            vertices: &model.vertices,
            vertex_count: model.vertex_count,
            normals: &model.normals,
            normal_count: model.normal_count,
            scale: model.scale as i32,
            scale_offset,
            radius,
        })
    }
}

const GENERATION: u32 = 2;

/// A planet's surface set up in the planet's own frame: axes along the planet's, the eye at
/// the origin (see [`ModelViewer::set_surface_frame`]).
struct PlanetScene {
    scene: ffe_core::terrain_draw::Scene,
    /// The light in that frame, at the length F1518 gives it.
    light: [i32; 3],
    /// Rows turning a vector in that frame into view space.
    to_view: [[f64; 3]; 3],
    /// What rounding the planet's position to whole (even) units took off it, in that frame.
    remainder: [f64; 3],
}

/// What [`ModelViewer::planet_scene`] needs of the render: the instance's rows and matrix,
/// its unrounded view-space position and the view-space light.
struct PlanetFrame {
    scale: f64,
    rows: [[f64; 3]; 3],
    matrix: [i32; 9],
    position: [f64; 3],
    light: [f64; 3],
}

/// Without the v9 lighting tables: a diagnostic light and a plain 7..0 ramp.
const FALLBACK_LIGHTING: Lighting = Lighting {
    light: [13107, -16384, 24576],
    shades: [
        [7; 3], [6; 3], [5; 3], [4; 3], [3; 3], [2; 3], [1; 3], [0; 3],
    ],
};

impl ModelViewer {
    pub fn new(cache: &VerifiedCache) -> Result<Self, String> {
        let table = SineTable::from_bytes(
            cache
                .asset("base:math/sine")
                .ok_or("The model viewer needs cache v6 or later (sine table).")?,
        )?;
        let mut models = Vec::new();
        for record in &cache.manifest().files {
            let AssetKind::ModelCommands {
                index,
                vertex_count,
                ..
            } = record.asset
            else {
                continue;
            };
            let find = |kind: &str| {
                let id = format!("base:model-{kind}/{index:03}");
                let record = cache.manifest().files.iter().find(|r| r.id == id);
                Some((record?, cache.asset(&id)?))
            };
            let (Some((vertex_record, vertices)), Some((normal_record, normals))) =
                (find("vertices"), find("normals"))
            else {
                continue;
            };
            let (
                AssetKind::ModelVertices { scale, .. },
                AssetKind::ModelNormals { normal_count, .. },
            ) = (&vertex_record.asset, &normal_record.asset)
            else {
                continue;
            };
            models.push(ViewerModel::new(
                index,
                vertex_count,
                *scale,
                vertices,
                cache.asset(&record.id).ok_or("Missing command payload.")?,
                normals,
                *normal_count,
            ));
        }
        let mut viewer = Self::from_models(models, table)?;
        viewer.char_widths = cache
            .asset("base:text/char-widths")
            .filter(|widths| widths.len() == 256)
            .map(|widths| std::array::from_fn(|index| widths[index] as i8));
        viewer.textures = TextureSet::from_cache(cache);
        viewer.stars = cache
            .asset("base:world/star-points")
            .and_then(|bytes| StarTables::new(bytes).ok());
        viewer.dots = cache
            .asset("base:world/dot-tables")
            .and_then(|bytes| DotTables::new(bytes).ok());
        viewer.object_dots = cache
            .asset("base:world/object-dots")
            .and_then(|bytes| ObjectDotTables::new(bytes).ok());
        viewer.names = cache
            .asset("base:world/galaxy-tables")
            .zip(cache.asset("base:text/system-strings"))
            .map(|(tables, strings)| (tables.to_vec(), strings.to_vec()));
        viewer.terrain = cache
            .asset("base:terrain/tables")
            .zip(cache.asset("base:terrain/maps"))
            .map(|(t, m)| (t.to_vec(), m.to_vec()));
        if let Some(lighting) = cache
            .asset("base:lighting/default")
            .and_then(|bytes| default_lighting(bytes).ok())
        {
            viewer.lighting = lighting;
            viewer.default_shades = lighting.shades;
        }
        if let Some(tables) = cache
            .asset("base:lighting/star-shades")
            .and_then(|bytes| star_shades(bytes).ok())
        {
            viewer.star_shades = tables;
        }
        if let Some(records) = cache.asset("base:model/records") {
            viewer.world_units = records
                .chunks_exact(20)
                .map(|record| {
                    let offset = i32::from_le_bytes(record[4..8].try_into().unwrap());
                    2.0_f64.powi(offset)
                })
                .collect();
            viewer.collision_radii = records
                .chunks_exact(20)
                .map(|record| {
                    ffe_core::objects::ModelInfo::from_record(record)
                        .map_or(0, |info| info.radii().1)
                })
                .collect();
        }
        if let Some(table) = cache.asset("base:model/descriptors") {
            viewer.descriptors = table
                .chunks_exact(8)
                .map(|entry| {
                    std::array::from_fn(|i| {
                        i32::from_le_bytes([
                            entry[4 * i],
                            entry[4 * i + 1],
                            entry[4 * i + 2],
                            entry[4 * i + 3],
                        ])
                    })
                })
                .collect();
        }
        if let Some(table) = cache.asset("base:ship/stats") {
            viewer.ship_stats = table.chunks_exact(48).map(ShipStats::from_block).collect();
        }
        if let Some(table) = cache.asset("base:text/model-names") {
            let mut strings: Vec<Vec<u8>> =
                table.split(|byte| *byte == 0).map(<[u8]>::to_vec).collect();
            if table.last() == Some(&0) {
                strings.pop();
            }
            viewer.model_strings = strings;
        }
        viewer.glyphs = (0..3)
            .map(|index| {
                let id = format!("base:model-glyphs/{index:03}");
                let record = cache.manifest().files.iter().find(|r| r.id == id)?;
                let AssetKind::GlyphPrograms {
                    count,
                    vertex_count,
                    scale,
                    newline_vertex,
                    ..
                } = record.asset
                else {
                    return None;
                };
                GlyphSet::from_payload(
                    cache.asset(&id)?,
                    count,
                    vertex_count,
                    scale,
                    newline_vertex,
                )
            })
            .collect();
        Ok(viewer)
    }

    /// The model's original ship statistics (cache v12), if it has any.
    pub fn ship_stats(&self, index: u32) -> Option<ShipStats> {
        self.ship_stats.get(index as usize).copied().flatten()
    }

    /// Use these textures (bitmaps, descriptor table, colour map).
    pub fn set_textures(&mut self, textures: TextureSet) {
        self.textures = textures;
    }

    /// Rasterise a textured shape with the original affine mapping (F1644/F1647
    /// and the F1650-F1653 spans), calling `plot` with each pixel's RGB.
    /// Texels without a slot colour (7 and above, never written by face entries;
    /// stale `DATA_009252` contents in the original) are drawn black, the zeroed
    /// start-up value. Returns false when the bitmap is missing.
    /// A textured shape's [`SolidTexture`], with `uv` its own texel coordinates or, for
    /// `None`, the corner table F1644/F1647 use. `None` when the bitmap is missing.
    pub fn solid_texture(
        &self,
        textured: &Textured,
        uv: Option<&[[i16; 2]]>,
    ) -> Option<SolidTexture> {
        let map = self.textures.map(textured.bitmap & 0xfff)?;
        let width = if map.width == 64 { 64 } else { 128 };
        let uv = match (uv, textured.points.len()) {
            (Some(uv), _) => uv.to_vec(),
            (None, 3) => triangle_uv(map.width).to_vec(),
            (None, 4) => quad_uv(map.width, (textured.bitmap >> 12 & 7) as u8).to_vec(),
            _ => return None,
        };
        Some(SolidTexture {
            bitmap: textured.bitmap,
            slots: textured.slots.clone(),
            uv,
            width,
            height: (map.texels.len() as u32 / width).max(width),
            image: [map.width, map.texels.len() as u32 / map.width.max(1)],
            record: None,
        })
    }

    /// A textured face's bitmap for the modern engine: its colour indices over its whole
    /// stride and rows (index 0 where the bitmap has no texel), and whether it skips index 0.
    pub fn bitmap_indices(&self, texture: &SolidTexture) -> Option<(Vec<u8>, bool)> {
        let map = self.textures.map(texture.bitmap & 0xfff)?;
        let indices = (0..(texture.width * texture.height) as usize)
            .map(|at| map.texels.get(at).copied().unwrap_or(0))
            .collect();
        Some((indices, map.masked_zero))
    }

    pub fn rasterise(&self, shape: &Textured, plot: impl FnMut(i32, i32, [u8; 3])) -> bool {
        self.rasterise_with(shape, None, plot)
    }

    /// F1645/F1648: [`Self::rasterise`] with the entry's own texture coordinates
    /// instead of F1643's descriptor corners.
    pub fn rasterise_uv(
        &self,
        shape: &Textured,
        uv: &[[i16; 2]],
        plot: impl FnMut(i32, i32, [u8; 3]),
    ) -> bool {
        self.rasterise_with(shape, Some(uv), plot)
    }

    fn rasterise_with(
        &self,
        shape: &Textured,
        uv: Option<&[[i16; 2]]>,
        mut plot: impl FnMut(i32, i32, [u8; 3]),
    ) -> bool {
        let Some(map) = self.textures.map(shape.bitmap & 0xfff) else {
            return false;
        };
        let point = |i: usize| [shape.points[i].0 as i16, shape.points[i].1 as i16];
        let colour = |texel: u8| {
            shape
                .slots
                .get(usize::from(texel))
                .copied()
                .unwrap_or([0; 3])
        };
        let plot = |x, y, texel| plot(x, y, colour(texel));
        match shape.points.len() {
            3 => draw_triangle(
                [point(0), point(1), point(2)],
                uv.and_then(|uv| uv.get(..3))
                    .map(|uv| [uv[0], uv[1], uv[2]])
                    .unwrap_or_else(|| triangle_uv(map.width)),
                map,
                plot,
            ),
            4 => draw_quad(
                [point(0), point(1), point(2), point(3)],
                uv.and_then(|uv| uv.get(..4))
                    .map(|uv| [uv[0], uv[1], uv[2], uv[3]])
                    .unwrap_or_else(|| quad_uv(map.width, (shape.bitmap >> 12 & 7) as u8)),
                map,
                plot,
            ),
            _ => return false,
        };
        true
    }

    /// A nibble colour as the original shows it: packed by F1326 (no clamp), then
    /// the fixed low palette where `DATA_007770` maps it, else 4-bit VGA levels.
    /// The 12-bit mask only guards the table lookup against an out-of-range sum.
    fn rgb(&self, colour: [u8; 3]) -> [u8; 3] {
        self.textures.rgb(pack(colour) & 0xfff)
    }

    pub fn from_models(mut models: Vec<ViewerModel>, table: SineTable) -> Result<Self, String> {
        if models.is_empty() {
            return Err("The game content holds no models.".to_owned());
        }
        models.sort_by_key(|m| m.index);
        let glass_dome = models
            .iter()
            .find(|model| model.index == crate::modern_station::GLASS_DOME)
            .and_then(crate::modern_station::GlassDome::from_model)
            .map(std::sync::Arc::new);
        Ok(Self {
            models,
            table,
            selected: 0,
            yaw: 30,
            pitch: -20,
            zoom: 0,
            test: None,
            tics: START_TICS,
            rate: 0,
            door: 0,
            door_state: 0,
            textures: TextureSet::default(),
            lighting: FALLBACK_LIGHTING,
            default_shades: FALLBACK_LIGHTING.shades,
            inherit_from: None,
            star_shades: Vec::new(),
            terrain: None,
            surface_seed: std::cell::Cell::new(0),
            surface_detail: std::cell::Cell::new(1),
            modern_terrain: std::cell::Cell::new(false),
            surface_shell_only: std::cell::Cell::new(false),
            surface_frame: std::cell::Cell::new(None),
            surface_frame_error: std::cell::Cell::new(None),
            haze_sky: std::cell::Cell::new(None),
            sky_colour: std::cell::Cell::new([0; 3]),
            surface_extent: std::cell::Cell::new(0.0),
            surface_radii: Default::default(),
            glass_dome,
            shapes: Default::default(),
            surface_layouts: Default::default(),
            world_units: Vec::new(),
            collision_radii: Vec::new(),
            descriptors: Vec::new(),
            ship_stats: Vec::new(),
            model_strings: Vec::new(),
            char_widths: None,
            glyphs: Vec::new(),
            registration: Vec::new(),
            slab_text: Default::default(),
            commander: Vec::new(),
            game_date: Vec::new(),
            thrust: None,
            jitter: JITTER_SEED,
            jitter_next: Cell::new(JITTER_SEED),
            stars: None,
            dots: None,
            object_dots: None,
            sky: [0; 3],
            background: Cell::new(0),
            pass: Cell::new(PalettePass::Single),
            builds: Cell::new(0),
            names: None,
        })
    }

    pub fn len(&self) -> usize {
        self.models.len()
    }

    pub fn is_empty(&self) -> bool {
        self.models.is_empty()
    }

    pub fn selected(&self) -> usize {
        self.selected
    }

    /// Every model the viewer can draw, in table order.
    pub fn indices(&self) -> impl Iterator<Item = u32> + '_ {
        self.models.iter().map(|model| model.index)
    }

    pub fn model(&self) -> &ViewerModel {
        &self.models[self.selected]
    }

    /// The turn in degrees (yaw, pitch) and the zoom in quarter-octave steps.
    pub fn view_angles(&self) -> (i32, i32, i32) {
        (self.yaw, self.pitch, self.zoom)
    }

    /// Move through the model list, wrapping.
    pub fn step(&mut self, step: i32) {
        let count = self.models.len() as i32;
        self.selected = (self.selected as i32 + step).rem_euclid(count) as usize;
    }

    /// Rotate in 5-degree steps.
    pub fn turn(&mut self, yaw: i32, pitch: i32) {
        self.yaw = (self.yaw + 5 * yaw.clamp(-1, 1)).rem_euclid(360);
        self.pitch = (self.pitch + 5 * pitch.clamp(-1, 1)).rem_euclid(360);
    }

    /// Zoom in quarter-octave steps, bounded.
    pub fn zoom(&mut self, step: i32) {
        self.zoom = (self.zoom + step.clamp(-1, 1)).clamp(-8, 12);
    }

    /// Use the constant test input `value` instead of the clock.
    pub fn set_animation(&mut self, value: u16) {
        self.test = Some(value);
    }

    /// Back to the original inputs over the viewer's clock.
    pub fn use_clock(&mut self) {
        self.test = None;
    }

    /// The test input in use, if any.
    pub fn animation(&self) -> Option<u16> {
        self.test
    }

    /// The clock's `GameTics`, the gear/door word and the acceleration.
    pub fn clock(&self) -> (u32, u16, u32) {
        (self.tics, self.door, RATES[self.rate])
    }

    pub fn set_clock(&mut self, tics: u32) {
        self.tics = tics;
    }

    /// Advance the clock by real milliseconds: `timer_delta(ms, 994 * rate)` tics,
    /// as the original's accelerated counter, and move the gear/door word by
    /// F865 with that frame time. Runs in test mode too, so returning to the
    /// clock continues from where it is.
    pub fn advance(&mut self, elapsed_ms: u32) {
        let acceleration = TICS_PER_FRAME * RATES[self.rate];
        let Ok(delta) = ffe_core::timer_delta(elapsed_ms, acceleration) else {
            return;
        };
        self.tics = self.tics.wrapping_add(delta);
        (self.door, self.door_state) = door_step(self.door, self.door_state, delta);
        // A new frame of game time: jittered vertices continue the stream.
        if delta != 0 {
            self.jitter = self.jitter_next.get();
        }
    }

    /// Start moving the gear/door word the other way (F865's +0xc9 = 1 opens
    /// towards 0xffff, -1 closes towards 0).
    pub fn toggle_door(&mut self) {
        self.door_state = if self.door_state > 0 || (self.door_state == 0 && self.door == 0xffff) {
            -1
        } else {
            1
        };
    }

    pub fn cycle_rate(&mut self) {
        self.rate = (self.rate + 1) % RATES.len();
    }

    /// The inputs the selected model runs with now.
    pub fn inputs(&self) -> AnimationInputs {
        let mut inputs = match self.test {
            Some(value) => AnimationInputs::test(value),
            None => AnimationInputs::original(self.tics, self.door, &self.lighting.shades),
        };
        inputs.jitter = self.jitter;
        inputs
    }

    /// A generated station's orientation at game time `tics` (F866: rotation
    /// speed `speed`, orientation word 0): row k is station axis k in its
    /// parent's frame, as unit vectors. The station spins about its own z axis,
    /// the docking axis, by `((tics << (speed - 1)) >> 16)` / 65536 turns; model
    /// 74 is generated with speed 10 (one turn per 2^23 tics, about 169 s at
    /// acceleration 1). Identity for speed 0.
    pub fn lift_rows(&self, angle: u16) -> [[f64; 3]; 3] {
        let matrix = ffe_core::model_animation::build_yzt(&self.table, 0, i32::from(angle));
        std::array::from_fn(|k| {
            std::array::from_fn(|j| f64::from(matrix[3 * k + j]) / 2_147_483_648.0)
        })
    }

    pub fn station_rows(&self, tics: u32, speed: i8) -> [[f64; 3]; 3] {
        let rotation = ffe_core::model_animation::OrbitalRotation::station(speed);
        let matrix = rotation
            .matrix(&self.table, tics)
            .unwrap_or(ffe_core::model::IDENTITY);
        std::array::from_fn(|k| {
            std::array::from_fn(|j| f64::from(matrix[3 * k + j]) / 2_147_483_648.0)
        })
    }

    /// The shades every instance copies (locals 12..17).
    pub fn shades(&self) -> [[u8; 3]; 8] {
        self.lighting.shades
    }

    /// F1680's descriptor fields for a model: the distance classes at which an object stops
    /// being drawn (`far`) and becomes a dot (`dot`). `None` for a cache without them (before
    /// v35) or a model with no descriptor, which the caller draws as before.
    pub fn object_model(&self, index: u32) -> Option<ObjectModel> {
        self.object_dots.as_ref()?.model(index)
    }

    /// F1700's dot for a far object (F1680's object flag): the sprites of a planet or moon
    /// too small to draw as a model, or the particle of a star. `screen` is the projected
    /// centre, `radius` and `depth` F1680's operands (`SpecialDiv(radius, depth)` is the size).
    /// `Ok(None)` when nothing reaches the view; `Err` when the original's shaded sphere (not
    /// ported) would be drawn, so the caller draws the model instead.
    pub fn object_dot_frame(
        &self,
        model: ObjectModel,
        screen: [i16; 2],
        radius: i32,
        depth: i32,
    ) -> Result<Option<Frame>, String> {
        let tables = self
            .object_dots
            .as_ref()
            .ok_or("The cache has no object dot tables.")?;
        let size = ffe_core::model_thruster::special_divide(radius, depth)?;
        let shade = self.lighting.shades[0];
        let Some(dot) = object_dot(
            screen,
            size,
            radius,
            depth,
            model.colour,
            model.unlit,
            shade,
            tables,
            self.sky,
        )?
        else {
            return Ok(None);
        };
        let mut frame = Frame::default();
        for (span, colour) in dot.spans(tables) {
            frame.shapes.push(Shape::Spans(
                vec![[span.x, span.y, span.width]],
                self.rgb(colour),
            ));
            // A far object sorts behind everything the queue holds.
            frame.keys.push(u32::MAX);
        }
        Ok(Some(frame))
    }

    /// The descriptor fields F1680's set-up reads for a model (scale, key scale, cull radius,
    /// far and dot classes), for [`ffe_core::model_animation::setup_object`].
    pub fn object_descriptor(&self, index: u32) -> Option<ffe_core::model_animation::Descriptor> {
        let classes = self.object_model(index)?;
        let model = self.find(index)?;
        let [scale_offset, radius] = *self.descriptors.get(index as usize)?;
        Some(ffe_core::model_animation::Descriptor {
            scale: model.scale as i32,
            scale_offset,
            radius,
            far: classes.far,
            dot: classes.dot,
        })
    }

    /// [`Self::object_descriptor`] for a cache without the dot/far class table
    /// (before v35): the scale, key scale and cull radius are in the descriptor
    /// tables, and no object is treated as far or a dot.
    pub fn f1680_descriptor(&self, index: u32) -> Option<ffe_core::model_animation::Descriptor> {
        self.object_descriptor(index).or_else(|| {
            let model = self.find(index)?;
            let [scale_offset, radius] = *self.descriptors.get(index as usize)?;
            Some(ffe_core::model_animation::Descriptor {
                scale: model.scale as i32,
                scale_offset,
                radius,
                far: i32::MAX,
                dot: i32::MAX,
            })
        })
    }

    /// F1535: the lighting star's class byte (`+0x14c`) picks its shade
    /// table, `DATA_007759 + 24 * (class & 7)`, for every model drawn. `None`
    /// (no star, or the two class values past the six defined tables, which
    /// read the data after the table in the original) keeps F960's default.
    pub fn set_star_class(&mut self, class: Option<u8>) {
        self.lighting.shades = class
            .and_then(|class| self.star_shades.get(usize::from(class & 7)))
            .copied()
            .unwrap_or(self.default_shades);
    }

    /// F960 initialises the front end independently of the last system's light.
    pub fn begin_intro(&mut self) {
        self.set_star_class(None);
        self.set_sky([0; 3]);
    }

    /// Set `DATA_008812`, the "Level of Shape Detail" F1876 reads. The original
    /// stores the chosen row less one: the executed boot's default "High" is 1,
    /// and the game clamps a negative value to 0 (`F917`). The viewer starts at
    /// 1, the intro's value; callers with a preference update it.
    /// Modern: subdivide the next planet's terrain in the planet's own frame, the eye at its
    /// origin, instead of in view space. The frame supplies the unrounded view-space
    /// position and the scale before camera projection. `None` turns it off.
    ///
    /// The terrain's arithmetic is integer and rounds at every level of the subdivision. In
    /// view space every turn of the camera rounds every vertex differently, so the whole
    /// ground jitters by a few units (tenths of a metre) each frame while the view turns,
    /// most visibly when looking down at nearby ground. In the planet's frame the result
    /// depends only on where the eye is; the finished vertices are turned into view space in
    /// floating point.
    pub fn set_surface_frame(&self, frame: Option<([f64; 3], f64)>) {
        self.surface_frame.set(frame);
    }

    /// For the last surface set up in the planet's frame: the largest distance, in view units,
    /// between its origin and axes turned back into view space and where the view-space run
    /// put them (about one unit of rounding). Above 64 the planet frame is not used.
    pub fn surface_frame_error(&self) -> Option<f64> {
        self.surface_frame_error.get()
    }

    pub fn set_modern_terrain(&self, enabled: bool) {
        self.modern_terrain.set(enabled);
    }

    pub fn set_surface_detail(&self, detail: i32) {
        self.surface_detail.set(detail.max(0));
    }

    /// The current `DATA_008812` value.
    pub fn surface_detail(&self) -> i32 {
        self.surface_detail.get()
    }

    /// Set the forward thrust ships read from global word 15 ([`THRUST_GLOBAL`],
    /// object +0xba), or `None` to leave that word to the animation input. Ship
    /// thruster glows appear for 320..=0x7fff and lengthen with it up to 4095.
    pub fn set_thrust(&mut self, value: Option<u16>) {
        self.thrust = value;
    }

    pub fn thrust(&self) -> Option<u16> {
        self.thrust
    }

    /// Supply the F1345 (`0x40xx`) strings to a synthetic viewer.
    pub fn set_model_strings(&mut self, strings: Vec<Vec<u8>>) {
        self.model_strings = strings;
    }

    /// Letter the intro's slab with `text`, or give it its own name back.
    pub fn set_slab_text(&self, text: Option<&[u8]>) {
        if let Ok(mut slab) = self.slab_text.lock() {
            *slab = text.map(<[u8]>::to_vec);
        }
    }

    /// The drawn object's registration string (object +0x124), which F1747's
    /// `0x3016`/`0x3022` expand. Empty object strings remain empty.
    pub fn set_registration(&mut self, text: &[u8]) {
        self.registration = text.to_vec();
    }

    /// The commander name and short date FFE's game-over tombstone models
    /// (172/175) engrave through FF9C00..`03`. Model 172 shows "GAME OVER" and
    /// the obituary; model 175 shows the underlined name/date variant.
    pub fn set_game_over_text(&mut self, commander: &[u8], date: &[u8]) {
        self.commander = commander.to_vec();
        self.game_date = date.to_vec();
    }

    /// Supply the glyph sets for synthetic viewers (index = font model slot).
    pub fn set_glyph_sets(&mut self, sets: Vec<Option<GlyphSet>>) {
        self.glyphs = sets;
    }

    /// F1343/F1345's direct model-string case. Other FF-code families need
    /// their own handlers and are rejected rather than guessed.
    fn model_string(&self, code: u16) -> Result<&[u8], String> {
        if !(0x4000..0x8000).contains(&code) {
            return Err(format!("Unsupported model string code {code:#06x}."));
        }
        self.model_strings
            .get(usize::from(code & 0x3fff))
            .map(Vec::as_slice)
            .ok_or_else(|| format!("Model string {code:#06x} is not in the cache."))
    }

    /// Step the engines through off, half and full thrust ([`THRUST_STEPS`]).
    pub fn cycle_thrust(&mut self) {
        let position = THRUST_STEPS.iter().position(|t| *t == self.thrust);
        self.thrust = THRUST_STEPS[position.map_or(0, |p| (p + 1) % THRUST_STEPS.len())];
    }

    /// Execute the selected model and project its ordered primitives. A first pass
    /// at the bounding-radius distance measures the drawn extent; the second fits
    /// it to about 70 pixels from the centre, then applies the zoom.
    pub fn render(&self) -> Result<Frame, String> {
        let radius = self.model().radius.clone()?.max(1.0);
        let first = (radius * 256.0 / 60.0).max(128.0);
        let probe = self.render_at(first)?;
        let extent = probe
            .shapes
            .iter()
            .flat_map(|shape| match shape {
                Shape::Fill(points, _) | Shape::Flat(points, _) => points.clone(),
                Shape::Polygon(edges, _) => edges
                    .iter()
                    .flatten()
                    .map(|[x, y]| (i32::from(*x), i32::from(*y)))
                    .collect(),
                Shape::Line(a, b, _) => vec![*a, *b],
                Shape::Curve(points, _) => points
                    .iter()
                    .map(|[x, y]| (i32::from(*x), i32::from(*y)))
                    .collect(),
                Shape::Point(p, _) => vec![*p],
                Shape::Textured(textured) | Shape::TexturedUv(textured, _) => {
                    textured.points.clone()
                }
                Shape::Gouraud(points, _) => points.clone(),
                Shape::Glow(_) => Vec::new(),
                Shape::Label(_, _) => Vec::new(),
                Shape::Spans(spans, _) => spans.iter().map(|s| (s[0], s[1])).collect(),
            })
            .map(|(x, y)| (x - 160).abs().max((y - 79).abs()))
            .max()
            .unwrap_or(0);
        let fitted = if extent > 0 {
            (first * f64::from(extent) / 70.0).max(128.0)
        } else {
            first
        };
        let frame = self.render_at(fitted * 2f64.powf(-f64::from(self.zoom) / 4.0))?;
        self.jitter_next.set(frame.jitter);
        Ok(frame)
    }

    /// The light direction as a unit vector: the original default light (F960,
    /// `DATA_007231`) from a v9 cache.
    pub fn light_direction(&self) -> [f64; 3] {
        let light = self.lighting.light.map(f64::from);
        let length = light.iter().map(|v| v * v).sum::<f64>().sqrt().max(1.0);
        light.map(|v| v / length)
    }

    /// FUNC_001110's closest external camera for a ship model: its descriptor
    /// radius word (+0x1c) shifted left by its scale (+0x14) + 8, in the camera's
    /// distance units. `None` without the v10 descriptor table.
    pub fn camera_minimum(&self, index: u32) -> Option<i32> {
        let model = self.find(index)?;
        let [_, radius] = *self.descriptors.get(index as usize)?;
        Some(((radius & 0xffff) as u32).wrapping_shl(model.scale + 8) as i32)
    }

    /// The model with this table index, if imported.
    pub fn find(&self, index: u32) -> Option<&ViewerModel> {
        self.models.iter().find(|m| m.index == index)
    }

    /// The faces model `index` draws, in its own frame, its door open.
    pub(crate) fn shape(&self, index: u32) -> std::sync::Arc<[crate::glass_wire::ModelFace]> {
        if let Some(faces) = self.shapes.borrow().get(&index) {
            return faces.clone();
        }
        let faces: std::sync::Arc<[_]> = crate::glass_wire::faces_of(self, index, 0).into();
        self.shapes.borrow_mut().insert(index, faces.clone());
        faces
    }

    /// Decode a port in a stable site frame. The modern renderer applies the
    /// live view transform and its own mesh visibility after placement.
    pub(crate) fn surface_layout(
        &self,
        model: u32,
        seed: u32,
    ) -> std::sync::Arc<[ffe_core::model_execute::RenderChild]> {
        let mut layouts = self.surface_layouts.borrow_mut();
        if let Some(layout) = layouts.get(&(model, seed)) {
            return layout.clone();
        }
        if layouts.len() >= 128 {
            layouts.clear();
        }
        let layout =
            std::sync::Arc::from(self.read_surface_layout(model, seed).unwrap_or_default());
        layouts.insert((model, seed), std::sync::Arc::clone(&layout));
        layout
    }

    fn read_surface_layout(
        &self,
        model: u32,
        seed: u32,
    ) -> Result<Vec<ffe_core::model_execute::RenderChild>, String> {
        let Some(model) = self.find(model) else {
            return Ok(Vec::new());
        };
        let light = [0, 32_768, 0];
        let mut inputs = AnimationInputs::original(START_TICS, 0, &self.lighting.shades);
        inputs.globals[2] = seed as u16;
        inputs.globals[3] = (seed >> 16) as u16;
        let mut context = VertexContext {
            scale: model.scale,
            globals: inputs.globals,
            locals: inputs.locals,
            direction: light,
            ..Default::default()
        };
        let instance = InstanceContext {
            position: [0; 3],
            generation: GENERATION,
            key_scale: 0,
            operand_scale: model.scale as i32,
            textures: true,
        };
        let mut vertices =
            Vertices::new(&model.vertices, model.vertex_count)?.with_normal_records(&model.normals);
        vertices.set_jitter(inputs.jitter);
        ffe_core::model_execute::model_placements(
            &model.commands,
            &mut vertices,
            &mut context,
            &self.table,
            instance,
            &ChildEnvironment {
                models: &ChildTable(self),
                inherit_basis: false,
                shades: self.lighting.shades,
                light,
                arena: 0,
            },
        )
    }

    /// Render model `index` in a scene camera. `rows[k]` is object axis k in view
    /// space (unit vectors), `position` the model origin in view space, both in
    /// the model's own (post-scale) units; `light_view` the light direction in
    /// view space. Full detail, input 0.
    pub fn render_scene(
        &self,
        index: u32,
        rows: [[f64; 3]; 3],
        position: [f64; 3],
        light_view: [f64; 3],
    ) -> Result<Frame, String> {
        self.render_scene_with(index, rows, position, light_view, &AnimationInputs::test(0))
    }

    /// [`Self::render_scene`] with explicit animation inputs, e.g.
    /// `AnimationInputs::original(tics, 0, &viewer.shades())` for a model at a
    /// game time.
    pub fn render_scene_with(
        &self,
        index: u32,
        rows: [[f64; 3]; 3],
        position: [f64; 3],
        light_view: [f64; 3],
        inputs: &AnimationInputs,
    ) -> Result<Frame, String> {
        self.render_scene_with_scale(index, None, rows, position, light_view, inputs)
    }

    /// [`render_scene_with`] with F1536's object scale override: the original
    /// draws model 0x9d at the *hit ship's* scale (`+0x7e` from the ship
    /// statistics' `+0x14`), not the flash model's own zero scale.
    pub fn render_scene_with_scale(
        &self,
        index: u32,
        scale: Option<u32>,
        rows: [[f64; 3]; 3],
        position: [f64; 3],
        light_view: [f64; 3],
        inputs: &AnimationInputs,
    ) -> Result<Frame, String> {
        self.render_scene_with_scale_key(index, scale, 0, rows, position, light_view, inputs)
    }

    /// [`Self::render_scene_with_scale`] for an object whose view position F1680 has shifted
    /// right by `key_scale` (its `+0x130`): F1777's depth keys put the shift back, so the
    /// object sorts at its true depth among the others.
    #[allow(clippy::too_many_arguments)]
    pub fn render_scene_with_scale_key(
        &self,
        index: u32,
        scale: Option<u32>,
        key_scale: i32,
        rows: [[f64; 3]; 3],
        position: [f64; 3],
        light_view: [f64; 3],
        inputs: &AnimationInputs,
    ) -> Result<Frame, String> {
        let model = self
            .find(index)
            .ok_or_else(|| format!("Model {index} is not in the cache."))?;
        if position.iter().any(|v| v.abs() > 1.5e9) {
            return Err("Model too far for the 32-bit view space.".to_owned());
        }
        let scaled;
        let model = match scale {
            Some(scale) => {
                scaled = model.with_scale(scale);
                &scaled
            }
            None => model,
        };
        self.render_with(
            model,
            rows,
            position.map(|v| v as i32),
            light_view,
            inputs,
            key_scale,
        )
    }

    /// [`render_scene_with`] for a scene object drawn through F1680: `key_scale` is the
    /// instance's `+0x130`, which every child call subtracts from its own scale. A planet
    /// passes its descriptor's scale offset, keeping the ring child (model 314) inside the
    /// 0..31 shift range instead of overflowing at 31.
    pub fn render_scene_with_instance(
        &self,
        index: u32,
        rows: [[f64; 3]; 3],
        position: [f64; 3],
        light_view: [f64; 3],
        inputs: &AnimationInputs,
        key_scale: i32,
    ) -> Result<Frame, String> {
        let model = self
            .find(index)
            .ok_or_else(|| format!("Model {index} is not in the cache."))?;
        if position.iter().any(|v| v.abs() > 1.5e9) {
            return Err("Model too far for the 32-bit view space.".to_owned());
        }
        self.render_with(
            model,
            rows,
            position.map(|v| v as i32),
            light_view,
            inputs,
            key_scale,
        )
    }

    /// [`Self::render_scene_with_instance`] with F1680's other half: the operand
    /// scale `+0x148`, which shifts the model's vertices. F1680 lowers it when the
    /// relative position has to be shifted right to stay inside the 32-bit view
    /// space (`e = desc[+0x18] + obj[+0x7e] - shift < 0`); the matching key scale
    /// is then `desc[+0x18] - e`, so F1777's depth key still puts the object at its
    /// true depth. A distant body drawn at the descriptor's own scale without this
    /// is `2^-e` times too large, and its children inherit the same wrong scale.
    #[allow(clippy::too_many_arguments)]
    pub fn render_scene_with_instance_scale(
        &self,
        index: u32,
        operand_scale: u32,
        key_scale: i32,
        rows: [[f64; 3]; 3],
        position: [f64; 3],
        light_view: [f64; 3],
        inputs: &AnimationInputs,
    ) -> Result<Frame, String> {
        let model = self
            .find(index)
            .ok_or_else(|| format!("Model {index} is not in the cache."))?;
        if position.iter().any(|v| v.abs() > 1.5e9) {
            return Err("Model too far for the 32-bit view space.".to_owned());
        }
        let scaled;
        let model = if operand_scale == model.scale {
            model
        } else {
            scaled = model.with_scale(operand_scale);
            &scaled
        };
        self.render_with(
            model,
            rows,
            position.map(|v| v as i32),
            light_view,
            inputs,
            key_scale,
        )
    }

    /// Resolve the atmosphere and any authored rings for an indexed globe.
    pub(crate) fn render_body_layers(
        &self,
        index: u32,
        rows: [[f64; 3]; 3],
        position: [f64; 3],
        light: [f64; 3],
        inputs: &AnimationInputs,
        key_scale: i32,
    ) -> Result<Frame, String> {
        let previous = self.surface_shell_only.replace(true);
        let frame =
            self.render_scene_with_instance(index, rows, position, light, inputs, key_scale);
        self.surface_shell_only.set(previous);
        frame
    }

    /// The matrix F1675 builds: yaw `a` about the vertical, then pitch `b` (binary angles).
    pub fn matrix_yzt(&self, a: i32, b: i32) -> [i32; 9] {
        ffe_core::model_animation::build_yzt(&self.table, a, b)
    }

    /// A curved surface's radius in model units, for the Modern engine. It depends on the
    /// model, not the viewer or seed, and is read with the palette-neutral probe so asking
    /// for it never disturbs the frame's colours.
    pub(crate) fn surface_radius(&self, model: u32) -> f64 {
        if let Some(&radius) = self.surface_radii.borrow().get(&model) {
            return radius;
        }
        let radius = self.probe_surface_extent(model);
        self.surface_radii.borrow_mut().insert(model, radius);
        radius
    }

    /// Physical conversion for F1536: geometry already includes descriptor scale;
    /// the object's additional scale offset converts it to world millimetres.
    pub fn world_units_per_model_unit(&self, index: u32) -> Option<f64> {
        self.world_units.get(index as usize).copied()
    }

    /// The descriptor's scale offset (`+0x18`), F1680's instance `+0x130` for a scene
    /// object. Child calls subtract it from their scale (F1750).
    pub fn model_scale_offset(&self, index: u32) -> Option<i32> {
        Some(self.descriptors.get(index as usize)?[0])
    }

    /// F984: a model's size as the 3D system map measures it, its scale (`+0x14`) plus its
    /// scale offset (`+0x18`) plus ten: the nearest exponent the map's camera may reach.
    pub fn model_distance_exponent(&self, index: u32) -> Option<i32> {
        let model = self.find(index)?;
        let [scale_offset, _] = *self.descriptors.get(index as usize)?;
        Some(model.scale as i32 + scale_offset + 10)
    }

    /// F1686's cull radius of a model: its descriptor's radius shifted by its scale.
    pub fn model_radius(&self, index: u32) -> Option<i32> {
        let model = self.find(index)?;
        let [_, radius] = *self.descriptors.get(index as usize)?;
        Some(radius.wrapping_shl(model.scale))
    }

    /// F830: the name of a system code (cache v21 and v22).
    pub fn system_name(&self, code: u32) -> Option<Vec<u8>> {
        let (tables, strings) = self.names.as_ref()?;
        let tables = ffe_core::sector::Tables::new(tables).ok()?;
        let strings = ffe_core::sector::Strings::new(strings).ok()?;
        tables.system_name(&strings, code)
    }

    /// One of the system strings (cache v22) by its F830 selector (`0x84xx`).
    pub fn system_string(&self, selector: u32) -> Option<Vec<u8>> {
        let (_, strings) = self.names.as_ref()?;
        let strings = ffe_core::sector::Strings::new(strings).ok()?;
        let index = (selector & 0x1ff).checked_sub(1)? as usize;
        strings.get(index).map(<[u8]>::to_vec)
    }

    /// The ambient colour a dot's halo mixes with (`DATA_008815`).
    pub fn set_sky(&mut self, colour: [u8; 3]) {
        self.sky = colour;
    }

    /// The background colour word `F1330` registers before building
    /// (`F1575`/`F1326` on `DATA_009217`).
    pub fn set_background(&self, colour: u16) {
        self.background.set(colour & 0xfff);
    }

    /// The background word last set.
    pub fn background(&self) -> u16 {
        self.background.get()
    }

    /// Register the background and build the palette; for a frame with no
    /// model (the intro's cleared loop point).
    pub fn prepare_palette(&self) {
        self.textures.register_colour(self.background.get());
        self.textures.build_palette();
        self.builds.set(self.builds.get() + 1);
    }

    /// Begin a frame whose objects are rendered twice: clear F1328's cube and
    /// switch to the registration pass. Renders until [`Self::finish_registration`]
    /// execute their models and register colours but build and draw nothing, and
    /// return frames without shapes (jitter, text counts and child errors are as in
    /// the real render).
    pub fn begin_registration(&self) {
        self.textures.clear_palette_cube();
        self.pass.set(PalettePass::Register);
        self.haze_sky.set(None);
    }

    /// F1330 once for the whole frame: register the background, build the 64
    /// boxes around every colour the frame queued, and switch to the drawing pass,
    /// whose renders resolve through that palette without registering again.
    pub fn finish_registration(&self) {
        self.prepare_palette();
        self.pass.set(PalettePass::Draw);
    }

    /// The frame is drawn: the next render is a whole frame again.
    pub fn end_frame_palette(&self) {
        self.pass.set(PalettePass::Single);
    }

    /// F1680's probe of a surface model: the radius of its curved surface in model
    /// units (the axes' longest length), read by running the model once far away.
    /// It registers, builds and draws nothing.
    pub fn probe_surface_extent(&self, model: u32) -> f64 {
        let previous = self.pass.replace(PalettePass::Probe);
        self.surface_extent.set(0.0);
        let unit = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let _ = self.render_scene(model, unit, [0.0, 0.0, 1.0e6], [0.0, 0.0, 1.0]);
        self.pass.set(previous);
        self.surface_extent.get()
    }

    /// How many F1330 builds this viewer has run.
    pub fn palette_builds(&self) -> u32 {
        self.builds.get()
    }

    /// The resolved RGB of a colour word through the runtime upper palette
    /// (or the low palette when the fixed map names it).
    pub fn palette_rgb(&self, colour: u16) -> Option<[u8; 3]> {
        self.textures.palette_rgb(colour)
    }

    /// One palette entry by video index (0..255), expanded by four.
    pub fn palette_entry(&self, index: u8) -> Option<[u8; 3]> {
        self.textures.palette_entry(index)
    }

    /// The current 128 upper entries as six-bit RGB (bank order).
    pub fn palette_upper6(&self) -> Option<Vec<[u8; 3]>> {
        self.textures.palette_upper6()
    }

    /// Begin a frame's scene: F1052 sets `DATA_008814` to 0 before F1536 draws
    /// the objects, and F1877 sets it again for a planet whose haze holds the eye.
    pub fn clear_haze_sky(&self) {
        self.haze_sky.set(None);
    }

    /// F1877's background colour from the scene just drawn, when a planet's
    /// atmosphere set it (`DATA_008814` non-zero).
    pub fn haze_sky(&self) -> Option<[u8; 3]> {
        self.haze_sky.get()
    }

    /// The star light-point tables, when the cache has them (v23).
    pub fn star_tables(&self) -> Option<&StarTables> {
        self.stars.as_ref()
    }

    /// Run the galaxy map's star model (0xab, opcode 30 `0x801e`) over one sector's star
    /// records (`records`, six bytes per star as F841 writes them): the stalk lines, points
    /// and labels of F1769 in the original's depth order. `matrix` is the object-to-view
    /// rotation (rows in Q31), `position` the object's origin in view space.
    pub fn execute_stars(
        &self,
        field: &StarField,
        records: &[u8],
        matrix: [i32; 9],
        position: [i32; 3],
    ) -> Result<Execution, String> {
        let tables = self
            .stars
            .as_ref()
            .ok_or("The star tables need cache v23.")?;
        let model = self
            .find(STAR_MODEL)
            .ok_or("The star model is not in the cache.")?;
        if field.types.len() > records.len() / 6 || records.len() > model.vertices.len() {
            return Err("The star records do not match the model.".to_owned());
        }
        let mut padded = records.to_vec();
        padded.resize(model.vertices.len(), 0);
        let mut vertices = Vertices::new(&padded, model.vertex_count)?.with_stars(tables, field);
        let mut context = VertexContext {
            matrix,
            basis: matrix,
            scale: model.scale,
            ..Default::default()
        };
        context.globals[1] = if field.stalks { 0x20 } else { 0 };
        context.globals[2] = field.code as u16;
        context.globals[3] = (field.code >> 16) as u16;
        context.globals[4] = field.types.len() as u16;
        let instance = InstanceContext {
            position,
            generation: GENERATION,
            key_scale: 0,
            operand_scale: model.scale as i32,
            textures: false,
        };
        let visibility = VisibilityContext {
            depth: 1,
            scale: 0,
            detail: [0, 0],
            normals: &[],
        };
        execute_live(
            &model.commands,
            &mut vertices,
            &mut context,
            &visibility,
            Some(&self.table),
            instance,
            4096,
        )
    }

    fn render_at(&self, distance: f64) -> Result<Frame, String> {
        let distance = distance.max(128.0);
        let (yaw, pitch) = (
            f64::from(self.yaw).to_radians(),
            f64::from(self.pitch).to_radians(),
        );
        let rotate = |[x, y, z]: [f64; 3]| {
            let (rx, rz) = (x * yaw.cos() - z * yaw.sin(), x * yaw.sin() + z * yaw.cos());
            [
                rx,
                y * pitch.cos() - rz * pitch.sin(),
                y * pitch.sin() + rz * pitch.cos(),
            ]
        };
        // Row k is object axis k in view space, as vertex evaluation reads the frame.
        let rows = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]].map(rotate);
        if distance > 1.5e9 {
            return Err("Model too large for the viewer's 32-bit view space.".to_owned());
        }
        self.render_with(
            self.model(),
            rows,
            [0, 0, distance as i32],
            // The default light, taken as view-relative in this inspection view.
            self.light_direction(),
            &self.inputs(),
            0,
        )
    }

    fn render_with(
        &self,
        model: &ViewerModel,
        rows: [[f64; 3]; 3],
        position: [i32; 3],
        light_view: [f64; 3],
        inputs: &AnimationInputs,
        key_scale: i32,
    ) -> Result<Frame, String> {
        let mut matrix = [0i32; 9];
        for (k, row) in rows.iter().enumerate() {
            for (axis, value) in row.iter().enumerate() {
                matrix[3 * k + axis] = (value * 2_147_483_647.0).round() as i32;
            }
        }
        self.render_matrix(
            model, matrix, rows, position, light_view, inputs, key_scale, None,
        )
    }

    /// Run `model` with an exact object matrix (rows in Q31, as the original keeps it) and
    /// draw what it queues. `rows` are the same axes as unit vectors (for the observer and the
    /// light). `key_scale` is F1680's instance `+0x130`: child calls subtract it from their
    /// scale, so a scene planet passes its descriptor scale offset (the ring child would
    /// otherwise shift by 31 and overflow). `stars` replaces the model's vertex records with
    /// a sector's star records and gives its light points their tables (the galaxy map's
    /// model 0xab).
    #[allow(clippy::too_many_arguments)]
    pub fn render_matrix(
        &self,
        model: &ViewerModel,
        matrix: [i32; 9],
        rows: [[f64; 3]; 3],
        position: [i32; 3],
        light_view: [f64; 3],
        inputs: &AnimationInputs,
        key_scale: i32,
        stars: Option<(&StarField, &[u8])>,
    ) -> Result<Frame, String> {
        // Camera and light in object space, record units, for the original normal
        // test: the camera sits at -position in view space.
        let unit = 2f64.powi(model.scale as i32);
        let observer = rows.map(|row| {
            let along: f64 = row
                .iter()
                .zip(position)
                .map(|(a, p)| a * f64::from(p))
                .sum();
            (-along / unit) as i32
        });
        let length = light_view.iter().map(|v| v * v).sum::<f64>().sqrt();
        let light = rows.map(|row| {
            // F1518 normalises the light to length 0x8000.
            (row.iter().zip(light_view).map(|(a, b)| a * b).sum::<f64>() / length * 32_768.0) as i32
        });
        let normals = model_normals::evaluate(
            &model.normals,
            model.normal_count,
            &model.vertices,
            model.vertex_count,
            &NormalContext {
                scale: model.scale,
                observer_scale: model.scale,
                observer,
                light,
                shades: self.lighting.shades,
            },
        )?;
        let padded;
        let mut vertices = match (stars, &self.stars) {
            (Some((field, records)), Some(tables)) => {
                if field.types.len() > records.len() / 6 || records.len() > model.vertices.len() {
                    return Err("The star records do not match the model.".to_owned());
                }
                let mut bytes = records.to_vec();
                bytes.resize(model.vertices.len(), 0);
                padded = bytes;
                Vertices::new(&padded, model.vertex_count)?
                    .with_normal_records(&model.normals)
                    .with_stars(tables, field)
            }
            (Some(_), None) => return Err("The star tables need cache v23.".to_owned()),
            (None, _) => Vertices::new(&model.vertices, model.vertex_count)?
                .with_normal_records(&model.normals),
        };
        vertices.set_jitter(inputs.jitter);
        let mut context = VertexContext {
            matrix,
            basis: matrix,
            scale: model.scale,
            globals: inputs.globals,
            locals: inputs.locals,
            // F1685: +0x38 is the light (+0x134) turned into the object frame,
            // which opcode 25 (F1771) aligns the basis with (a planet's rings).
            direction: light,
            ..Default::default()
        };
        if let Some(thrust) = self.thrust {
            context.globals[THRUST_GLOBAL] = thrust;
        }
        let thrust_word = context.globals[THRUST_GLOBAL];
        // F1683 sets +0x148 from descriptor +0x14 (the model scale) and +0x130 to 0;
        // thruster widths (F1738) shift by it.
        let instance = InstanceContext {
            position,
            generation: GENERATION,
            key_scale,
            operand_scale: model.scale as i32,
            textures: true,
        };
        // Detail branches see the nearest depth (the viewer wants full detail), unless the
        // caller asks for F1751's real inputs: the object's view depth (`+0xc`) and scale
        // (`+0x148`). The detail word (DATA_008813) is 0 at the boot.
        let visibility = VisibilityContext {
            depth: if inputs.depth_detail { position[2] } else { 1 },
            scale: if inputs.depth_detail {
                model.scale as i32
            } else {
                0
            },
            detail: if inputs.depth_detail {
                inputs.detail
            } else {
                [0, 0]
            },
            normals: &normals,
        };
        // With the v10 descriptor table, child models run inside their parent
        // (`execute_scene`); without it, child calls are only recorded.
        let mut children_error = None;
        let scene = if self.descriptors.is_empty() {
            None
        } else {
            let environment = ChildEnvironment {
                models: &ChildTable(self),
                inherit_basis: false,
                shades: self.lighting.shades,
                // The top-level light (+0x134) in the frame children are set up in.
                light: light_view.map(|v| (v / length * 32_768.0) as i32),
                arena: 0,
            };
            // Transactional: on an error, vertices and context are unchanged.
            match execute_scene(
                &model.commands,
                &mut vertices,
                &mut context,
                &visibility,
                Some(&self.table),
                instance,
                4096,
                &environment,
            ) {
                Ok(result) => Some(result),
                Err(error) => {
                    children_error = Some(error);
                    None
                }
            }
        };
        // Without children (no v10 table, or a child that cannot run yet).
        let result = match scene {
            Some(result) => result,
            None => execute_live(
                &model.commands,
                &mut vertices,
                &mut context,
                &visibility,
                Some(&self.table),
                instance,
                4096,
            )?,
        };
        if children_error.is_none() {
            children_error = child_error(&result.children);
        }
        // F1326 registration happens while the original queues its primitives
        // (model faces, text glyphs and the curved-surface entries), before
        // F1330 builds. Text glyphs are executed and surface queues generated
        // here so every colour they use is in the cube for this build. Start
        // from an empty cube so the boxes are cut around this frame's colours.
        let pass = self.pass.get();
        let registers = matches!(pass, PalettePass::Single | PalettePass::Register);
        if pass == PalettePass::Single {
            self.textures.clear_palette_cube();
        }
        if registers {
            self.register_execution_colours(&result);
        }
        let mut frame = Frame {
            children_error,
            render_children: result.render_children.clone(),
            animation_word: inputs.globals[1],
            jitter: vertices.jitter(),
            texts: result.texts.iter().filter(|text| !text.culled).count(),
            ..Frame::default()
        };
        let mut text_runs = Vec::new();
        self.collect_texts(
            &result,
            model.index,
            &mut vertices,
            instance,
            light_view,
            &mut frame,
            &mut text_runs,
        )?;
        self.collect_child_texts(&result.children, light_view, &mut frame, &mut text_runs)?;
        // Text glyph colours are F1326-registered by F1747 before the build. The
        // visible glyph faces use the font's fixed low-palette materials, and the
        // text instance colour (the GAME!TEK cyan) is only added to local faces;
        // registering it would put a dynamic cell in model 177's empty upper
        // palette, which the executed original does not have.
        // F1876/F1877 read the instance's `+0x134` light in view space (their
        // eye direction is built from the view-space axes), not the object-
        // space vector the normal test uses: with the object one the Hope
        // pad's low sun read as below the horizon and the start was night.
        let view_light = {
            let length = light_view
                .iter()
                .map(|v| v * v)
                .sum::<f64>()
                .sqrt()
                .max(1e-9);
            light_view.map(|v| (v / length * 32_768.0) as i32)
        };
        frame.light = Some(view_light);
        frame.origin = Some(position);
        let planet_frame = self
            .surface_frame
            .get()
            .map(|(position, scale)| PlanetFrame {
                scale,
                rows,
                matrix,
                position,
                light: light_view,
            });
        let (surfaces, skipped, haze) =
            self.collect_surfaces(&result, view_light, model.index, planet_frame.as_ref());
        frame.skipped += skipped;
        if registers {
            for batch in &surfaces {
                self.register_surface_colours(batch);
            }
        }
        // F1330 runs after the scene has registered its colours and before it
        // draws. A render that is its own frame builds here; a frame rendered in
        // two passes builds once between them (`finish_registration`), so every
        // object's colours are in the one cube like the original's F1789 frame.
        match pass {
            PalettePass::Single => self.prepare_palette(),
            // Nothing is built or drawn yet, and a probe measures only.
            PalettePass::Register | PalettePass::Probe => return Ok(frame),
            PalettePass::Draw => {}
        }
        if let Some(word) = haze {
            self.haze_sky.set(Some(self.textures.rgb(word)));
        }
        // F1747's glyphs are drawn where their text took its place in the depth
        // order (`Primitive::Text`); a text the order did not take is drawn last.
        let mut glyph_runs: Vec<Option<Vec<Execution>>> = Vec::new();
        let mut unplaced = Vec::new();
        for (queued, run) in text_runs {
            match queued {
                Some(id) => {
                    if glyph_runs.len() <= id {
                        glyph_runs.resize_with(id + 1, || None);
                    }
                    glyph_runs[id].get_or_insert_with(Vec::new).push(run);
                }
                None => unplaced.push(run),
            }
        }
        self.draw_primitives(&result, &mut frame, &glyph_runs, thrust_word)?;
        for run in &unplaced {
            self.draw_primitives(run, &mut frame, &[], thrust_word)?;
        }
        // F1840/F1841 queue their entries into the same F1778 list as the model's
        // faces; merge them by key so the planet is not painted over a nearer ship.
        frame.surface_poses = surfaces.iter().map(|batch| batch.pose.clone()).collect();
        let surface_shapes = self.surface_shapes(&surfaces);
        Self::merge_surface_shapes(&mut frame, surface_shapes);
        frame
            .atmospheres
            .extend(surfaces.iter().filter_map(|batch| batch.shell.clone()));
        Ok(frame)
    }

    /// One F1805/F1807/F1806/F1808 queue entry as a texture recipe. `at` is the
    /// entry's header word (`at + 2` is its handler); `explicit` selects the
    /// F1806/F1808 form with its own u/v pairs and a slot table written at a
    /// base offset (`tex >> 16`), as F1645/F1648 and their entry handlers read
    /// them. `None` when the words are short or the bitmap is not in the cache.
    ///
    /// The recipe keeps the slot colour words (F1326) rather than RGB, so the
    /// caller can register them with the runtime palette before F1330 builds.
    fn terrain_texture(
        &self,
        w: &[u32],
        at: usize,
        key: u32,
        corners: usize,
        explicit: bool,
    ) -> Option<TerrainTexture> {
        let entry = at + 2;
        let words = match (corners, explicit) {
            (3, false) => 12,
            (4, false) => 13,
            (3, true) => 20,
            (4, true) => 22,
            _ => return None,
        };
        w.get(entry..entry + words)?;
        let (tex_at, uv_at, count_at, colours_at) = match (corners, explicit) {
            (3, false) => (4, None, 5, 5),
            (4, false) => (5, None, 6, 6),
            (3, true) => (7, Some(4), 8, 9),
            (4, true) => (9, Some(5), 10, 11),
            _ => return None,
        };
        let points = (0..corners)
            .map(|k| {
                let word = w[entry + 1 + k];
                (i32::from(word as i16), i32::from((word >> 16) as i16))
            })
            .collect::<Vec<_>>();
        let tex = w[entry + tex_at];
        let id = tex & 0xfff;
        // F1620/F1643: a missing bitmap has nothing to draw.
        self.textures.map(id)?;
        let slots: Vec<(usize, u16)> = if explicit {
            let base = ((tex >> 16) as u16) as usize;
            let count = (w[entry + count_at] & 0xffff) as usize;
            let mut slots = Vec::with_capacity(count);
            for k in 0..count {
                let word = *w.get(entry + colours_at + k / 2)?;
                let colour = if k % 2 == 0 { word } else { word >> 16 };
                slots.push((base + k, (colour & 0xffff) as u16));
            }
            slots
        } else {
            (0..7)
                .map(|k| (k, (w[entry + colours_at + k] & 0xffff) as u16))
                .collect()
        };
        let uv: Option<Vec<[i16; 2]>> = uv_at.map(|first| {
            (0..corners)
                .map(|k| {
                    let word = w[entry + first + k];
                    [word as i16, (word >> 16) as i16]
                })
                .collect()
        });
        Some(TerrainTexture {
            key,
            points,
            bitmap: if explicit { id } else { tex },
            slots,
            uv,
        })
    }

    /// Resolve a surface recipe's slot colours through the built palette.
    fn texture_shape(&self, recipe: &TerrainTexture) -> Shape {
        let length = recipe
            .slots
            .iter()
            .map(|(index, _)| index + 1)
            .max()
            .unwrap_or(0);
        let mut slots = vec![[0u8; 3]; length];
        for (index, word) in &recipe.slots {
            slots[*index] = self.textures.rgb(*word);
        }
        let textured = Textured {
            points: recipe.points.clone(),
            bitmap: recipe.bitmap,
            slots,
        };
        match &recipe.uv {
            Some(uv) => Shape::TexturedUv(textured, uv.clone()),
            None => Shape::Textured(textured),
        }
    }

    /// Opcode 31: generate the curved surfaces through the ported F1876 and its
    /// emitter and keep the queue, far-to-near order, for drawing after F1330.
    /// The skip count and F1877's raw haze colour word are returned as well.
    fn collect_surfaces(
        &self,
        result: &Execution,
        light: [i32; 3],
        model: u32,
        planet_frame: Option<&PlanetFrame>,
    ) -> (Vec<SurfaceBatch>, usize, Option<u16>) {
        use ffe_core::terrain::Terrain;
        use ffe_core::terrain_draw::Scene;
        use ffe_core::terrain_emit::{draw_planet, Queue, Shading};
        use ffe_core::terrain_haze::{Haze, Sky};
        let mut batches = Vec::new();
        let mut skipped = 0usize;
        let mut haze = None;
        let mut emissions = Vec::new();
        all_surfaces(result, model, &mut emissions);
        for (model, emission) in emissions {
            let (Some((table, maps)), Some(origin), Some(vectors)) =
                (&self.terrain, emission.origin, emission.axes)
            else {
                skipped += 1;
                continue;
            };
            let surface = &emission.surface;
            self.surface_extent.set(
                vectors
                    .iter()
                    .map(|v| v.iter().map(|c| f64::from(*c).powi(2)).sum::<f64>().sqrt())
                    .fold(0.0, f64::max),
            );
            let word0 = i32::from(surface.word);
            let material = [
                ((word0 >> 8) & 15) as u8,
                ((word0 >> 4) & 15) as u8,
                (word0 & 15) as u8,
            ];
            let mut stream: Vec<u8> = surface.entries.iter().flatten().copied().collect();
            stream.extend([0, 0]);
            let scene = Scene {
                seed: self.surface_seed.get(),
                origin,
                axes: std::array::from_fn(|k| vectors[k / 3][k % 3]),
                kind: surface.parameters[0].max(0) as usize,
                detail: self.surface_detail.get(),
                zoom: 0,
            };
            // A scaled-down matrix (distant planets) shortens the light vector.
            let length = light
                .iter()
                .map(|c| f64::from(*c).powi(2))
                .sum::<f64>()
                .sqrt();
            let light = if length > 0.0 {
                light.map(|c| (f64::from(c) / length * 32_768.0) as i32)
            } else {
                light
            };
            let shell = || {
                (i32::from(surface.parameters[1]).wrapping_shl(16) != 0).then(|| {
                    let radius = self.surface_extent.get();
                    Shell {
                        model,
                        centre: origin,
                        radius: radius as i64,
                        outer: (radius * (1.0 + f64::from(surface.parameters[1]) / 32768.0)) as i64,
                        rgb: self.rgb(material),
                        light,
                    }
                })
            };
            if self.surface_shell_only.get() {
                batches.push(SurfaceBatch {
                    pose: SurfacePose {
                        model,
                        origin,
                        axes: vectors,
                    },
                    shell: shell(),
                    views: Default::default(),
                    words: Vec::new(),
                    order: Vec::new(),
                });
                continue;
            }
            let shading = Shading {
                light,
                shades: self.lighting.shades,
                detail: scene.detail,
                atmosphere: None,
                material: [8, 8, 8],
            };
            let mut terrain = Terrain::new(table, maps);
            let modern = self.modern_terrain.get();
            let mut planet = None;
            if modern {
                // Liquid shores keep their finer screen-space refinement.
                // On solid ground, detail follows the eye's position alone.
                let kind = crate::modern_world::Kind::from_model(model);
                if kind.heading_stable() {
                    terrain.enable_radial_detail();
                    // ...and the ground's vertices on that position alone.
                    planet = planet_frame
                        .and_then(|frame| self.planet_scene(model, emission, frame, &scene));
                    if let Some(planet) = &planet {
                        terrain.set_view_rotation(planet.to_view);
                    }
                } else {
                    terrain.enable_visual_detail();
                }
            }
            let mut queue = Queue::with_limit(SURFACE_QUEUE_WORDS * if modern { 3 } else { 1 });
            queue.views = Some(Vec::new());
            // An overflow of the original's arenas or queue ends the drawing early;
            // what was queued stands.
            let record = Haze {
                origin,
                axes: scene.axes,
                material,
                strength: i32::from(surface.parameters[1]).wrapping_shl(16),
                scale: i32::from(surface.parameters[2]),
                light,
                shades: self.lighting.shades,
            };
            let shading = Shading {
                material,
                ..shading
            };
            // F1877 reads `DATA_008815..8817` on entry: the sky colour an
            // earlier call left, which only F1052's flag clear leaves alone. A
            // star's corona ring fades into it.
            let mut sky = Sky {
                colour: self.sky_colour.get(),
                flag: 0,
            };
            let (planet_scene, planet_shading) = match &planet {
                Some(planet) => (
                    planet.scene,
                    Shading {
                        light: planet.light,
                        ..shading
                    },
                ),
                None => (scene, shading),
            };
            let mut outcome = draw_planet(
                &mut terrain,
                &planet_scene,
                &stream,
                &planet_shading,
                &record,
                emission.context.scale as i32,
                &self.table,
                &mut sky,
                &mut queue,
            );
            if let (Ok(_), Some(planet), Some(views)) = (&outcome, &planet, queue.views.as_mut()) {
                let (view, remainder) = (planet.to_view, planet.remainder);
                // The corners were made in the planet's frame, from the eye's position rounded
                // to whole units; turn them into view space from the unrounded eye.
                for (_, corners) in views.iter_mut() {
                    for corner in corners.iter_mut() {
                        let p: [f64; 3] =
                            std::array::from_fn(|k| f64::from(corner[k]) + remainder[k]);
                        *corner = view.map(|row| {
                            (row[0] * p[0] + row[1] * p[1] + row[2] * p[2]).round() as i32
                        });
                    }
                }
            }
            if modern && outcome.is_err() {
                let mut terrain = Terrain::new(table, maps);
                queue = Queue::with_limit(SURFACE_QUEUE_WORDS);
                queue.views = Some(Vec::new());
                sky = Sky {
                    colour: self.sky_colour.get(),
                    flag: 0,
                };
                outcome = draw_planet(
                    &mut terrain,
                    &scene,
                    &stream,
                    &shading,
                    &record,
                    emission.context.scale as i32,
                    &self.table,
                    &mut sky,
                    &mut queue,
                );
            }
            // A failed patch leaves the rest of the planet undrawn; the caller
            // reports the frame's skipped count rather than logging every frame.
            let _ = &outcome;
            // F1877 writes the background flag and colour when the eye is in
            // the atmosphere: the original's F1052 clears the next upper view to
            // it (`DATA_008814..8817`), and only draws stars when the flag is 0.
            if sky.flag != 0 {
                self.sky_colour.set(sky.colour);
                let [red, green, blue] = sky.colour;
                haze = Some(u16::from(red) << 8 | u16::from(green) << 4 | u16::from(blue));
            }
            let mut order = queue.headers();
            order.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));
            let shell = if outcome.is_ok() { shell() } else { None };
            batches.push(SurfaceBatch {
                pose: SurfacePose {
                    model,
                    origin,
                    axes: vectors,
                },
                shell,
                views: queue.views.take().unwrap_or_default().into_iter().collect(),
                words: queue.words,
                order,
            });
        }
        (batches, skipped, haze)
    }

    /// The scene of `emission`'s surface in the planet's own frame (see [`PlanetScene`]). `None` (stay in view space) unless the surface is the rendered model's own,
    /// placed by the instance matrix itself, and its vertices resolve.
    fn planet_scene(
        &self,
        model: u32,
        emission: &ffe_core::model_execute::SurfaceEmission,
        frame: &PlanetFrame,
        scene: &ffe_core::terrain_draw::Scene,
    ) -> Option<PlanetScene> {
        if emission.context.matrix != frame.matrix || emission.context.basis != frame.matrix {
            return None;
        }
        let owner = self.find(model)?;
        let length = |v: [f64; 3]| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        let scale = frame.scale;
        if !(scale > 0.0 && scale < 1.0) {
            return None;
        }
        // The instance matrix takes object vectors to view space: `view = sum(o[k] * rows[k])`.
        // It is not quite a rotation: the original turns a planet's rows with integer
        // arithmetic, which leaves them a few parts in 100,000 off unit length (and square),
        // tens of metres at a planet's radius. So the planet frame is the object frame itself,
        // with a scale measured before camera projection, which can also introduce skew.
        let to_view: [[f64; 3]; 3] =
            std::array::from_fn(|i| std::array::from_fn(|k| frame.rows[k][i] / scale));
        let to_planet = invert(to_view)?;
        let turn = |v: [f64; 3]| to_planet.map(|row| row[0] * v[0] + row[1] * v[1] + row[2] * v[2]);
        // In its own frame the instance matrix is the scale alone.
        let mut context = emission.context.clone();
        let mut matrix = [0i32; 9];
        for k in 0..3 {
            matrix[4 * k] = (scale * 2_147_483_647.0).round() as i32;
        }
        context.matrix = matrix;
        context.basis = matrix;
        // Whole and even units: the radial midpoints round half units to even, which gives
        // the same mesh, shifted, only for an even shift; the rest goes on afterwards.
        let exact = turn(frame.position);
        let position = exact.map(|v| (v / 2.0).round() as i32 * 2);
        let mut vertices = Vertices::new(&owner.vertices, owner.vertex_count)
            .ok()?
            .with_normal_records(&owner.normals);
        let surface = &emission.surface;
        let origin = vertices
            .resolve(surface.origin as i8, &context, position, GENERATION, false)
            .ok()?;
        let mut axes = [0i32; 9];
        for (k, index) in surface.axes.iter().enumerate() {
            let axis = vertices
                .resolve(*index as i8, &context, position, GENERATION, false)
                .ok()?;
            for i in 0..3 {
                axes[3 * k + i] = axis.object[i].wrapping_sub(origin.object[i]);
            }
        }
        let light = turn(frame.light);
        let size = length(light).max(1e-9);
        let remainder: [f64; 3] = std::array::from_fn(|k| exact[k] - f64::from(position[k]));
        // The same surface as the view-space run placed it: the origin and the axes turned
        // back into view space must land where that run put them (a few units of its
        // rounding apart). Anything else means the frames disagree; stay in view space.
        let back = |p: [f64; 3]| to_view.map(|row| row[0] * p[0] + row[1] * p[1] + row[2] * p[2]);
        let origin_view = back(std::array::from_fn(|k| {
            f64::from(origin.view[k]) + remainder[k]
        }));
        let mut worst = (0..3)
            .map(|k| (origin_view[k] - f64::from(scene.origin[k])).abs())
            .fold(0.0, f64::max);
        for k in 0..3 {
            let axis = back(std::array::from_fn(|i| f64::from(axes[3 * k + i])));
            for (got, want) in axis.into_iter().zip(&scene.axes[3 * k..3 * k + 3]) {
                worst = worst.max((got - f64::from(*want)).abs());
            }
        }
        self.surface_frame_error.set(Some(worst));
        if worst.is_nan() || worst > 64.0 {
            return None;
        }
        Some(PlanetScene {
            scene: ffe_core::terrain_draw::Scene {
                origin: origin.view,
                axes,
                ..*scene
            },
            light: light.map(|v| (v / size * 32_768.0) as i32),
            to_view,
            remainder,
        })
    }

    /// Register every colour a surface queue will resolve (F1326 while F1840
    /// queues, before F1330 builds).
    fn register_surface_colours(&self, batch: &SurfaceBatch) {
        let w = &batch.words;
        for (key, at) in &batch.order {
            let handler = w[*at + 2];
            if handler == GROUP_OPEN {
                let mut pos = *at + 3;
                while pos < w.len() && w[pos] != GROUP_CLOSE {
                    match w[pos] & 0xff {
                        5 => {
                            // F1879's textured ring quad (bitmap 0x43 and its
                            // seven slot colours) is drawn through the palette.
                            if let Some(recipe) = self.terrain_texture(w, pos - 2, *key, 4, false) {
                                for (_, word) in &recipe.slots {
                                    self.textures.register_colour(*word);
                                }
                            } else {
                                for k in 6..=12 {
                                    self.textures.register_colour((w[pos + k] & 0xfff) as u16);
                                }
                            }
                            pos += 13;
                        }
                        10 => {
                            self.textures.register_colour((w[pos + 5] & 0xfff) as u16);
                            pos += 6;
                        }
                        _ => break,
                    }
                }
                continue;
            }
            let corners = match handler & 0xff {
                4 | 7 | 8 => 3,
                5 | 6 | 9 => 4,
                _ => continue,
            };
            let explicit = matches!(handler & 0xff, 6 | 8);
            if let Some(recipe) = self.terrain_texture(w, *at, *key, corners, explicit) {
                for (_, word) in &recipe.slots {
                    self.textures.register_colour(*word);
                }
                continue;
            }
            for word in self.surface_fallback_colours(w, *at, handler & 0xff) {
                self.textures.register_colour(word);
            }
        }
    }

    /// The colour words the flat/Gouraud fallback for an entry resolves.
    fn surface_fallback_colours(&self, w: &[u32], at: usize, handler: u32) -> Vec<u16> {
        match handler {
            8 => (0..3)
                .map(|k| ramp_word(w, at, w[at + 6 + k] >> 16, 9))
                .collect(),
            6 => vec![
                ramp_word(w, at, w[at + 7] >> 16, 11),
                ramp_word(w, at, w[at + 8] >> 16, 11),
                ramp_word(w, at, 0, 11),
                ramp_word(w, at, 0, 11),
            ],
            other => vec![match other {
                4 => (w[at + 6] & 0xfff) as u16,
                7 => (w[at + 10] & 0xfff) as u16,
                _ => (w[at + 11] & 0xfff) as u16,
            }],
        }
    }

    /// The surfaces' queues as depth-keyed shapes, far to near after the palette
    /// build. Flat entries are F1804 triangles; the rest are F1805/F1807
    /// descriptor textures or F1806/F1808 explicit-coordinate textures, drawn by
    /// F1644/F1647. F1877's haze ring entries keep the group's key.
    fn surface_shapes(&self, batches: &[SurfaceBatch]) -> Vec<(u32, Shape, Option<Solid>, usize)> {
        let mut all = Vec::new();
        for (surface, batch) in batches.iter().enumerate() {
            let mut shapes = Vec::new();
            let w = &batch.words;
            // With an atmosphere the modern engine draws, the ring's shapes are set aside.
            let ring = || {
                batch.shell.as_ref().map(|_| Solid {
                    views: Default::default(),
                    rgb: [0; 3],
                    texture: None,
                    path: false,
                    outline: None,
                    flame: None,
                    sprite: None,
                })
            };
            for &(key, at) in &batch.order {
                let handler = w[at + 2];
                if handler == GROUP_OPEN {
                    // The atmosphere ring: bare entries up to the close marker.
                    let mut pos = at + 3;
                    while pos < w.len() && w[pos] != GROUP_CLOSE {
                        let point = |k: usize| {
                            let word = w[pos + k];
                            (i32::from(word as i16), i32::from((word >> 16) as i16))
                        };
                        let colour = |value: u32| self.textures.rgb((value & 0xfff) as u16);
                        match w[pos] & 0xff {
                            5 => {
                                // F1879's textured ring quad. Its words after the
                                // handler are the regular F1805 layout: four
                                // points, the descriptor dword (bitmap 0x43), then
                                // the seven slot colours. Draw the real texture
                                // through the palette; the old two-colour Gouraud
                                // stand-in interpolated RGB and put colours on the
                                // planet's limb that no palette entry held.
                                if let Some(texture) =
                                    self.terrain_texture(w, pos - 2, key, 4, false)
                                {
                                    shapes.push((key, self.texture_shape(&texture), ring()));
                                    pos += 13;
                                    continue;
                                }
                                // Corners (outer, inner, inner, outer); the seven colours
                                // run from the inner edge to the outer.
                                let (inner, outer) = (colour(w[pos + 6]), colour(w[pos + 12]));
                                let points = [point(1), point(2), point(3), point(4)];
                                let colours = [outer, inner, inner, outer];
                                shapes.push((
                                    key,
                                    Shape::Gouraud(
                                        vec![points[0], points[1], points[2]],
                                        vec![colours[0], colours[1], colours[2]],
                                    ),
                                    ring(),
                                ));
                                shapes.push((
                                    key,
                                    Shape::Gouraud(
                                        vec![points[0], points[2], points[3]],
                                        vec![colours[0], colours[2], colours[3]],
                                    ),
                                    ring(),
                                ));
                                pos += 13;
                            }
                            10 => {
                                let points = vec![point(1), point(2), point(3), point(4)];
                                shapes.push((key, Shape::Fill(points, colour(w[pos + 5])), ring()));
                                pos += 6;
                            }
                            _ => break,
                        }
                    }
                    continue;
                }
                let corners = match handler & 0xff {
                    4 | 7 | 8 => 3,
                    5 | 6 | 9 => 4,
                    _ => continue,
                };
                let points: Vec<(i32, i32)> = (0..corners)
                    .map(|k| {
                        let word = w[at + 3 + k];
                        (i32::from(word as i16), i32::from((word >> 16) as i16))
                    })
                    .collect();
                // F1805/F1807 (descriptor coordinates) and F1806/F1808 (explicit
                // coordinates, the planet surface) draw the real bitmap when the
                // cache carries it. Without it, the old flat/gouraud stand-in runs.
                let explicit = matches!(handler & 0xff, 6 | 8);
                // The entry's corners in view space, for the modern engine.
                let views = batch.views.get(&(at + 2)).filter(|v| v.len() == corners);
                if let Some(texture) = self.terrain_texture(w, at, key, corners, explicit) {
                    let shape = self.texture_shape(&texture);
                    let solid = views.and_then(|views| {
                        let (textured, uv) = match &shape {
                            Shape::Textured(textured) => (textured, None),
                            Shape::TexturedUv(textured, uv) => (textured, Some(&uv[..])),
                            _ => return None,
                        };
                        Some(Solid {
                            views: views.clone().into(),
                            rgb: textured
                                .slots
                                .get(textured.slots.len() / 2)
                                .copied()
                                .unwrap_or_default(),
                            texture: Some(self.solid_texture(textured, uv)?),
                            path: false,
                            outline: None,
                            flame: None,
                            sprite: None,
                        })
                    });
                    shapes.push((texture.key, shape, solid));
                    continue;
                }
                // The detail entries (F1808, F1806) colour each corner from the 22-step
                // ramp by its height band and blend across the face; the textured
                // ones (F1807, F1805) take the middle of their seven slots, the flat
                // ones their colour.
                let colour = |word: u16| self.textures.rgb(word);
                let solid = |views: Vec<[i32; 3]>, rgb| Solid {
                    views: views.into(),
                    rgb,
                    texture: None,
                    path: false,
                    outline: None,
                    flame: None,
                    sprite: None,
                };
                match handler & 0xff {
                    8 => {
                        let colours = self
                            .surface_fallback_colours(w, at, 8)
                            .into_iter()
                            .map(colour)
                            .collect::<Vec<_>>();
                        let face = views.map(|v| solid(v.clone(), colours[0]));
                        shapes.push((key, Shape::Gouraud(points, colours), face));
                    }
                    6 => {
                        let colours = self.surface_fallback_colours(w, at, 6);
                        shapes.push((
                            key,
                            Shape::Gouraud(
                                vec![points[0], points[1], points[2]],
                                vec![colour(colours[0]), colour(colours[1]), colour(colours[2])],
                            ),
                            views.map(|v| solid(vec![v[0], v[1], v[2]], colour(colours[0]))),
                        ));
                        shapes.push((
                            key,
                            Shape::Gouraud(
                                vec![points[0], points[2], points[3]],
                                vec![colour(colours[0]), colour(colours[2]), colour(colours[3])],
                            ),
                            views.map(|v| solid(vec![v[0], v[2], v[3]], colour(colours[0]))),
                        ));
                    }
                    other => {
                        let colours = self.surface_fallback_colours(w, at, other);
                        let rgb = self.textures.rgb(colours[0]);
                        let solid = views.map(|v| solid(v.clone(), rgb));
                        shapes.push((key, Shape::Fill(points, rgb), solid));
                    }
                }
            }
            all.extend(
                shapes
                    .into_iter()
                    .map(|(key, shape, solid)| (key, shape, solid, surface)),
            );
        }
        all
    }

    /// Insert curved-surface shapes into a frame's far-to-near order (F1788's
    /// descending key). Primitives and glyph faces are already in that order;
    /// each surface entry goes just after every shape whose key is at least its
    /// own, so a near ship draws over a far planet as the original's one queue
    /// does. Equal keys keep the primitive before the surface, and surfaces in
    /// their queue order.
    fn merge_surface_shapes(frame: &mut Frame, shapes: Vec<(u32, Shape, Option<Solid>, usize)>) {
        if shapes.is_empty() {
            return;
        }
        let original_len = frame.shapes.len();
        frame.solids.resize(original_len, None);
        frame.surface_faces.resize(original_len, None);
        frame.shape_owners.resize(original_len, 0);
        if frame.keys.len() == original_len && frame.keys.windows(2).all(|k| k[0] >= k[1]) {
            let total = original_len + shapes.len();
            let mut surfaces = shapes;
            surfaces.sort_by_key(|shape| std::cmp::Reverse(shape.0));
            let mut surfaces = surfaces.into_iter().peekable();
            let original = std::mem::replace(&mut frame.keys, Vec::with_capacity(total))
                .into_iter()
                .zip(std::mem::replace(
                    &mut frame.shapes,
                    Vec::with_capacity(total),
                ))
                .zip(std::mem::replace(
                    &mut frame.solids,
                    Vec::with_capacity(total),
                ))
                .zip(std::mem::replace(
                    &mut frame.surface_faces,
                    Vec::with_capacity(total),
                ))
                .zip(std::mem::replace(
                    &mut frame.shape_owners,
                    Vec::with_capacity(total),
                ));
            let mut push = |key, shape, solid, surface, owner| {
                frame.keys.push(key);
                frame.shapes.push(shape);
                frame.solids.push(solid);
                frame.surface_faces.push(surface);
                frame.shape_owners.push(owner);
            };
            for ((((key, shape), solid), surface), owner) in original {
                while surfaces.peek().is_some_and(|surface| surface.0 > key) {
                    let (key, shape, solid, surface) = surfaces.next().unwrap();
                    push(key, shape, solid, Some(surface), 0);
                }
                push(key, shape, solid, surface, owner);
            }
            for (key, shape, solid, surface) in surfaces {
                push(key, shape, solid, Some(surface), 0);
            }
            return;
        }
        for (key, shape, solid, surface) in shapes {
            let at = frame
                .keys
                .iter()
                .position(|value| *value < key)
                .unwrap_or(frame.keys.len());
            frame.keys.insert(at, key);
            frame.shape_owners.resize(frame.shapes.len(), 0);
            frame.shape_owners.insert(at, 0);
            frame.surface_faces.insert(at, Some(surface));
            frame.shapes.insert(at, shape);
            frame.solids.insert(at, solid);
        }
    }

    /// F1721's fill colour: F1692/F1693, then F1691's descriptor colour for a
    /// textured material (the flat path's [`flat_colour`]). Without the
    /// descriptor table a textured polygon falls back to grey.
    /// One beam fill's colour (F1761's): the side through F1694 and F1691, the lit half
    /// adding the instance's shade 7 byte by byte; a cap through F1693 with its normal's
    /// colour, then F1691.
    fn beam_colour(
        &self,
        beam: &ffe_core::model_execute::BeamEmission,
        colour: ffe_core::model_beam::BeamColour,
    ) -> [u8; 3] {
        use ffe_core::model_beam::BeamColour;
        let (value, normal, shaded) = match colour {
            BeamColour::Side { shaded } => (beam.beam.material, [0; 3], shaded),
            BeamColour::Cap { material, normal } => (material, normal, false),
        };
        let instance = beam.context.colour;
        let rgb = self
            .textures
            .descriptors()
            .and_then(|table| flat_colour(value, instance, normal, table).ok())
            .unwrap_or_else(|| resolve_colour(value, instance, normal));
        if shaded {
            let shade = self.shades()[7];
            std::array::from_fn(|i| rgb[i].wrapping_add(shade[i]))
        } else {
            rgb
        }
    }

    fn polygon_colour(&self, polygon: &ffe_core::model_execute::PolygonEmission) -> [u8; 3] {
        if material(polygon.polygon.material).texture == 0 {
            return polygon.colour;
        }
        self.textures
            .descriptors()
            .and_then(|table| {
                flat_colour(
                    polygon.polygon.material,
                    polygon.context.colour,
                    polygon.shade,
                    table,
                )
                .ok()
            })
            .unwrap_or([5; 3])
    }

    /// Register every colour the executed primitives resolve to, before the
    /// build. The original calls F1326 while queueing its fills, i.e. after
    /// executing the model and before F1330 draws with the palette.
    fn register_execution_colours(&self, result: &Execution) {
        let descriptors = self.textures.descriptors();
        for primitive in &result.ordered {
            match primitive {
                Primitive::Face(emission) => {
                    let textured = material(emission.face.material).texture != 0;
                    let colour = emission.context.colour;
                    let rgb = match (textured, descriptors) {
                        (true, Some(table)) => {
                            flat_colour(emission.face.material, colour, emission.shade, table).ok()
                        }
                        (true, None) => Some(std::array::from_fn(|i| 5 + emission.shade[i])),
                        (false, _) => Some(resolve_colour(
                            emission.face.material,
                            colour,
                            emission.shade,
                        )),
                    };
                    if let Some(rgb) = rgb {
                        self.register_frame_colour(rgb);
                    }
                    if textured {
                        if let Some(table) = descriptors {
                            if let Ok(entry) = textured_colours(
                                emission.face.material,
                                colour,
                                emission.shade,
                                table,
                            ) {
                                for slot in entry.colours {
                                    self.textures.register_colour(slot);
                                }
                            }
                        }
                    }
                }
                Primitive::Line(line) => {
                    self.register_frame_colour(resolve_colour(
                        line.material,
                        line.context.colour,
                        [0; 3],
                    ));
                }
                Primitive::Point(point) => {
                    self.register_frame_colour(resolve_colour(
                        point.material,
                        point.context.colour,
                        [0; 3],
                    ));
                }
                Primitive::Spline(spline) => self.register_frame_colour(spline.colour),
                Primitive::Chain(chain) => self.register_frame_colour(resolve_colour(
                    chain.chain.material,
                    chain.context.colour,
                    [0; 3],
                )),
                Primitive::Polygon(polygon) => {
                    self.register_frame_colour(self.polygon_colour(polygon));
                }
                Primitive::Beam(beam) => {
                    for fill in &beam.outline.fills {
                        self.register_frame_colour(self.beam_colour(beam, fill.colour));
                    }
                }
                Primitive::Thruster(entry) => match &entry.shape {
                    ThrusterShape::Glow { colours, .. } => {
                        for colour in colours {
                            self.register_frame_colour(*colour);
                        }
                    }
                    ThrusterShape::Line { colour, .. } => {
                        let colour = match descriptors {
                            Some(table) => {
                                line_colour(entry.material, *colour, table).unwrap_or(*colour)
                            }
                            None => *colour,
                        };
                        self.register_frame_colour(colour);
                    }
                },
                Primitive::Label(_) | Primitive::SystemLabel(_) | Primitive::Text(_) => {}
            }
        }
    }

    fn register_frame_colour(&self, colour: [u8; 3]) {
        self.textures.register_colour(pack(colour) & 0xfff);
    }

    /// Turn one executed stream's render-ordered primitives into shapes.
    fn draw_primitives(
        &self,
        result: &Execution,
        frame: &mut Frame,
        texts: &[Option<Vec<Execution>>],
        thrust: u16,
    ) -> Result<(), String> {
        let point =
            |p: [i16; 2]| (p != NEAR_SENTINEL).then_some((i32::from(p[0]), i32::from(p[1])));
        for (index, primitive) in result.ordered.iter().enumerate() {
            let key = result.ordered_keys.get(index).copied().unwrap_or_default();
            // Every shape keeps its key with it: a `continue` below must not
            // shift the alignment between `shapes` and `keys`.
            macro_rules! push {
                ($shape:expr) => {{
                    push!($shape, None)
                }};
                ($shape:expr, $solid:expr) => {{
                    frame.solids.resize(frame.shapes.len(), None);
                    frame.shape_owners.resize(frame.shapes.len(), 0);
                    frame
                        .shape_owners
                        .push(result.ordered_instances.get(index).copied().unwrap_or(0));
                    frame.shapes.push($shape);
                    frame.keys.push(key);
                    frame.solids.push($solid);
                }};
            }
            match primitive {
                Primitive::Face(emission) => {
                    let face = &emission.face;
                    // The shade of the face's own (parent or child) normal table.
                    let shade = emission.shade;
                    let textured = material(face.material).texture != 0;
                    let descriptors = self.textures.descriptors();
                    let colour = emission.context.colour;
                    let rgb = self.rgb(match (textured, descriptors) {
                        // F1693/F1691 flat colour (the textured path is chosen below).
                        (true, Some(table)) => flat_colour(face.material, colour, shade, table)?,
                        // No v8 descriptor table: lit grey stand-in.
                        (true, None) => std::array::from_fn(|i| 5 + shade[i]),
                        (false, _) => resolve_colour(face.material, colour, shade),
                    });
                    let count = face.vertices.len();
                    if emission.screen.is_empty() || emission.screen.len() != count {
                        continue;
                    }
                    let mut solid = (emission.views.len() == count && count >= 2).then(|| Solid {
                        views: emission.views.clone().into(),
                        rgb,
                        texture: None,
                        path: false,
                        outline: None,
                        flame: None,
                        sprite: None,
                    });
                    let behind = emission.screen.contains(&NEAR_SENTINEL);
                    let on_view = !behind
                        && emission.screen.iter().all(|[x, y]| {
                            (0..320).contains(&i32::from(*x))
                                && (0..ffe_core::model_execute::view_height())
                                    .contains(&i32::from(*y))
                        });
                    let textured_entry = descriptors.is_some()
                        && count >= 3
                        && !behind
                        && textured_path(
                            true,
                            face.material,
                            &emission
                                .screen
                                .iter()
                                .map(|p| p.map(i32::from))
                                .collect::<Vec<_>>(),
                        );
                    // F1714: a flat face reaching off the view (or behind the near
                    // plane) is queued as a polygon outline and span-filled.
                    if !textured_entry
                        && !on_view
                        && matches!(count, 3 | 4)
                        && emission.views.len() == count
                    {
                        let vertices: Vec<([i16; 2], [i32; 3])> = emission
                            .screen
                            .iter()
                            .copied()
                            .zip(emission.views.iter().copied())
                            .collect();
                        let outline = near_outline(&vertices);
                        let edges: Vec<[[i16; 2]; 2]> =
                            outline.windows(2).map(|pair| [pair[0], pair[1]]).collect();
                        if !edges.is_empty() {
                            push!(Shape::Polygon(edges, rgb), solid);
                        }
                        continue;
                    }
                    let points: Vec<(i32, i32)> =
                        emission.screen.iter().filter_map(|p| point(*p)).collect();
                    if points.len() != count {
                        continue;
                    }
                    let screens: Vec<[i32; 2]> = points.iter().map(|&(x, y)| [x, y]).collect();
                    if let Some(table) = descriptors.filter(|_| points.len() >= 3) {
                        if textured_path(true, face.material, &screens) {
                            let entry = textured_colours(face.material, colour, shade, table)?;
                            let slots: Vec<[u8; 3]> = entry
                                .colours
                                .iter()
                                .map(|c| self.textures.rgb(*c))
                                .collect();
                            let textured = Textured {
                                points,
                                bitmap: entry.bitmap,
                                slots,
                            };
                            if let Some(solid) = solid.as_mut() {
                                solid.texture =
                                    self.solid_texture(&textured, None).map(|texture| {
                                        SolidTexture {
                                            record: Some(u32::from(
                                                material(face.material).texture,
                                            )),
                                            ..texture
                                        }
                                    });
                            }
                            push!(Shape::Textured(textured), solid);
                            continue;
                        }
                    }
                    push!(
                        if points.len() == 2 {
                            Shape::Line(points[0], points[1], rgb)
                        } else if on_view && matches!(points.len(), 3 | 4) {
                            Shape::Flat(points, rgb)
                        } else {
                            Shape::Fill(points, rgb)
                        },
                        solid
                    );
                }
                Primitive::Line(line) => {
                    let rgb = self.rgb(resolve_colour(line.material, line.context.colour, [0; 3]));
                    // F1803: F1704's clipped, stored end points, drawn by F1616.
                    if let Some([a, b]) = line.screen {
                        let point = |[x, y]: [i16; 2]| (i32::from(x), i32::from(y));
                        let solid = line.views.map(|views| Solid {
                            views: views.to_vec().into(),
                            rgb,
                            texture: None,
                            path: true,
                            outline: None,
                            flame: None,
                            sprite: None,
                        });
                        push!(Shape::Line(point(a), point(b), rgb), solid);
                    }
                }
                Primitive::Point(emitted) => {
                    let rgb = self.rgb(resolve_colour(
                        emitted.material,
                        emitted.context.colour,
                        [0; 3],
                    ));
                    // An unlit point is a dot (F1699 to F1801): a halo and a core, or one
                    // particle. A lit one is a shaded sphere, not ported: a pixel.
                    let dot = match (&self.dots, emitted.screen, emitted.view) {
                        (Some(tables), Some(screen), Some(view))
                            if material(emitted.material).unlit =>
                        {
                            point_dot(
                                emitted.material,
                                emitted.angle,
                                emitted.scale,
                                emitted.context.colour,
                                screen,
                                [view[0], view[1]],
                                view[2],
                                tables,
                                self.sky,
                            )
                            .ok()
                        }
                        _ => None,
                    };
                    match dot {
                        Some(Some(dot)) => {
                            let (x, y) = (dot.x, dot.y);
                            let particles: Vec<(i32, [u8; 3])> = match dot.shape {
                                DotShape::One { size, colour } => vec![(size, colour)],
                                DotShape::Two {
                                    halo_size,
                                    halo,
                                    core_size,
                                    core,
                                } => vec![(halo_size, halo), (core_size, core)],
                            };
                            // For the modern engine, the dot as one light at its view
                            // position; its other particle is set aside with it.
                            let (core, halo) = match dot.shape {
                                DotShape::One { size, colour } => ((size, colour), None),
                                DotShape::Two {
                                    halo_size,
                                    halo,
                                    core_size,
                                    core,
                                } => ((core_size, core), Some((halo_size, self.rgb(halo)))),
                            };
                            let mut light = emitted.view.map(|view| Solid {
                                views: vec![view].into(),
                                rgb: self.rgb(core.1),
                                texture: None,
                                path: false,
                                outline: None,
                                flame: None,
                                sprite: Some(Sprite { size: core.0, halo }),
                            });
                            for (size, colour) in particles {
                                let spans = ffe_core::model_dot::particle_clipped(x, y, size)
                                    .into_iter()
                                    .map(|s| [s.x, s.y, s.width])
                                    .collect();
                                let solid = match light.take() {
                                    Some(light) => Some(light),
                                    None => emitted.view.map(|_| Solid {
                                        views: Default::default(),
                                        rgb: [0; 3],
                                        texture: None,
                                        path: false,
                                        outline: None,
                                        flame: None,
                                        sprite: None,
                                    }),
                                };
                                push!(Shape::Spans(spans, self.rgb(colour)), solid);
                            }
                        }
                        // Off the view or too near: nothing.
                        Some(None) => {}
                        None => {
                            if let Some(p) = emitted.screen.and_then(point) {
                                let light = emitted.view.map(|view| Solid {
                                    views: vec![view].into(),
                                    rgb,
                                    texture: None,
                                    path: false,
                                    outline: None,
                                    flame: None,
                                    sprite: Some(Sprite {
                                        size: 0,
                                        halo: None,
                                    }),
                                });
                                push!(Shape::Point(p, rgb), light);
                            }
                        }
                    }
                }
                Primitive::Spline(spline) => {
                    // F1811: the entry's four points, drawn by F1546.
                    if let Some(points) = spline.points {
                        let rgb = self.rgb(spline.colour);
                        let solid = spline.views.map(|views| Solid {
                            views: bezier(views).into(),
                            rgb,
                            texture: None,
                            path: true,
                            outline: None,
                            flame: None,
                            sprite: None,
                        });
                        push!(Shape::Curve(points, rgb), solid);
                    }
                }
                Primitive::Text(id) => {
                    // The text's glyphs, in its place and under its key.
                    for run in texts
                        .get(*id)
                        .and_then(Option::as_ref)
                        .into_iter()
                        .flatten()
                    {
                        let mut glyphs = Frame::default();
                        self.draw_primitives(run, &mut glyphs, &[], thrust)?;
                        frame.skipped += glyphs.skipped;
                        glyphs.solids.resize(glyphs.shapes.len(), None);
                        for (shape, solid) in glyphs.shapes.into_iter().zip(glyphs.solids) {
                            push!(shape, solid);
                        }
                    }
                }
                Primitive::Chain(chain) => {
                    // F1814: one F1611 particle of the entry's size at each
                    // point F1766 projected (the 0x7f terminator never reaches
                    // `points`).
                    let rgb = resolve_colour(chain.chain.material, chain.context.colour, [0; 3]);
                    let colour = self.rgb(rgb);
                    for (k, [x, y]) in chain.points.iter().enumerate() {
                        let spans = particle_clipped(*x, *y, chain.size)
                            .into_iter()
                            .map(|s| [s.x, s.y, s.width])
                            .collect();
                        // For the modern engine, the particle as a light at its view position.
                        let light = chain.views.get(k).map(|view| Solid {
                            views: vec![*view].into(),
                            rgb: colour,
                            texture: None,
                            path: false,
                            outline: None,
                            flame: None,
                            sprite: Some(Sprite {
                                size: chain.size,
                                halo: None,
                            }),
                        });
                        push!(Shape::Spans(spans, colour), light);
                    }
                }
                Primitive::Beam(beam) => {
                    // F1761's one complex-polygon entry: each fill (the side, or its
                    // two shaded halves, then the visible end caps) through F1560's
                    // edges and the span rasteriser, in queue order.
                    for fill in &beam.outline.fills {
                        let edges = ffe_core::model_polygon::edges(&fill.entries)?;
                        if !edges.is_empty() {
                            let rgb = self.rgb(self.beam_colour(beam, fill.colour));
                            push!(Shape::Polygon(edges, rgb));
                        }
                    }
                }
                Primitive::Polygon(polygon) => {
                    // The original's queued entries and F1547 edge subdivision, filled
                    // by its span rasteriser in F1721's one colour. An abandoned
                    // outline has no entries.
                    let edges = ffe_core::model_polygon::edges(&polygon.outline.entries)?;
                    if !edges.is_empty() {
                        let rgb = self.rgb(self.polygon_colour(polygon));
                        // For the modern engine, the outline lifted onto the polygon's plane.
                        let solid = outline_views(&polygon.outline.entries, &polygon.views).map(
                            |(views, loops)| Solid {
                                views: views.into(),
                                rgb,
                                texture: None,
                                path: false,
                                outline: Some(loops),
                                flame: None,
                                sprite: None,
                            },
                        );
                        push!(Shape::Polygon(edges, rgb), solid);
                    }
                }
                Primitive::Thruster(entry) => match &entry.shape {
                    // F1805: the slot colours through F1326/F1327, then the original
                    // textured quad (F1647) over bitmap 0x123 (core) or 0x65 (shaft).
                    // Both bitmaps skip texel 0, so slot 0, which F1738 never writes
                    // (stale queue memory in the original), is never drawn.
                    ThrusterShape::Glow {
                        points,
                        texture,
                        colours,
                    } => {
                        let mut slots = vec![[0; 3]];
                        slots.extend(colours.iter().map(|c| self.rgb(*c)));
                        let glow = Textured {
                            points: points
                                .iter()
                                .map(|[x, y]| (i32::from(*x), i32::from(*y)))
                                .collect(),
                            bitmap: *texture,
                            slots,
                        };
                        // For the modern engine, a flame: from the nozzle (A) along the plume
                        // for the shaft (0x65), or round the nozzle for the core (0x123), as
                        // wide as the original's quad there, in the glow's own colours.
                        let solid = plume(points, entry.views, *texture, &glow.slots, thrust).map(
                            |(views, plume)| Solid {
                                views: views.into(),
                                rgb: plume.core,
                                texture: None,
                                path: false,
                                outline: None,
                                flame: Some(plume),
                                sprite: None,
                            },
                        );
                        push!(Shape::Glow(glow), solid);
                    }
                    // F1803: the stored end points (x - 1 when positive) in the F1691
                    // colour; the line rasteriser (F1616) is the viewer's own.
                    ThrusterShape::Line { points, colour } => {
                        let colour = match self.textures.descriptors() {
                            Some(table) => line_colour(entry.material, *colour, table)?,
                            None => *colour,
                        };
                        let [a, b] = points.map(|[x, y]| (x, y));
                        let rgb = self.rgb(colour);
                        let solid = Solid {
                            views: entry.views.to_vec().into(),
                            rgb,
                            texture: None,
                            path: true,
                            outline: None,
                            flame: None,
                            sprite: None,
                        };
                        push!(Shape::Line(a, b, rgb), Some(solid));
                    }
                },
                // A star's system name (F1812 with the 0x84xx string), in the bitmap font.
                Primitive::SystemLabel(label) => match self.system_name(label.code) {
                    Some(name) if label.key.is_some() => push!(Shape::Label(
                        (i32::from(label.screen[0]), i32::from(label.screen[1])),
                        name,
                    )),
                    Some(_) => {}
                    None => frame.skipped += 1,
                },
                Primitive::Label(label) => match self.model_string(label.label.string) {
                    Ok(text) => push!(Shape::Label(
                        (i32::from(label.screen[0]), i32::from(label.screen[1])),
                        text.to_vec(),
                    )),
                    Err(_) => frame.skipped += 1,
                },
            }
        }
        Ok(())
    }

    /// The texts of child models (the lift's posters are child models of the lift
    /// and the bay): each executed child's texts are executed in its own instance,
    /// with a fresh vertex cache over its records and the externals its parent gave
    /// it, and their glyph primitives are queued for drawing after the palette
    /// build.
    fn collect_child_texts(
        &self,
        runs: &[ChildRun],
        light_view: [f64; 3],
        frame: &mut Frame,
        out: &mut Vec<(Option<usize>, Execution)>,
    ) -> Result<(), String> {
        for run in runs {
            let (ChildOutcome::Executed(execution), Some(setup)) = (&run.outcome, &run.setup)
            else {
                continue;
            };
            let table = ChildTable(self);
            let child = table.model(run.model)?;
            let mut vertices =
                Vertices::child(child.vertices, child.vertex_count, setup.externals)?
                    .with_normal_records(child.normals);
            frame.texts += execution.texts.iter().filter(|text| !text.culled).count();
            self.collect_texts(
                execution,
                u32::from(run.model),
                &mut vertices,
                setup.instance,
                light_view,
                frame,
                out,
            )?;
            self.collect_child_texts(&execution.children, light_view, frame, out)?;
        }
        Ok(())
    }

    /// Opcode 10 text (F1747): run each character's glyph program through the
    /// executor in a frame at the text's position, and move the pen to the font
    /// vertex the program's final return word names. The glyph geometry is queued
    /// for drawing after the model's own primitives (the original queues it into
    /// the same depth order, which is not modelled yet). Control codes below
    /// 0x20 use the font's component anchors, which are not imported: a string
    /// stops there and is reported in [`Frame::skipped`] rather than guessed.
    #[allow(clippy::too_many_arguments)]
    fn collect_texts(
        &self,
        result: &Execution,
        model: u32,
        parent: &mut Vertices<'_>,
        instance: InstanceContext,
        light_view: [f64; 3],
        frame: &mut Frame,
        out: &mut Vec<(Option<usize>, Execution)>,
    ) -> Result<(), String> {
        for emission in &result.texts {
            if emission.culled {
                continue;
            }
            let text = &emission.text;
            let Some(set) = self
                .glyphs
                .get(usize::from(text.glyphs))
                .and_then(Option::as_ref)
            else {
                frame.skipped += 1;
                continue;
            };
            let Some(font) = self.find(u32::from(text.glyphs)) else {
                frame.skipped += 1;
                continue;
            };
            // The programs must belong to this font model: same vertex list and scale.
            if set.vertex_count != font.vertex_count || set.scale != font.scale {
                frame.skipped += 1;
                continue;
            }
            let Ok(string) = self.expanded_text(text.string, model) else {
                frame.skipped += 1;
                continue;
            };
            let position = parent.resolve(
                text.vertex as i8,
                &emission.context,
                instance.position,
                instance.generation,
                true,
            )?;
            // F1740 picks the text frame (mode 6 copies the parent basis) and
            // F1747 negates its first row when that frame is left-handed.
            let word = u32::from(text.frame);
            let (matrix, _) = ffe_core::model_math::text_frame(
                &emission.context.matrix,
                emission.context.base_handedness,
                &emission.context.basis,
                emission.context.handedness,
                word,
            )
            .map_err(|error| format!("{error} (text at {:#x})", text.offset))?;
            let mut pen = position.view;
            let mut line = pen;
            // F1747 runs the glyphs in a nested instance whose operand scale (+0x148) is the
            // record's size nibble, not the font model's own scale, and whose generation
            // (+0xf0) is a counter that starts at 2 and moves on at every pen move, so
            // each vertex of the font is evaluated afresh for every glyph.
            let size = u32::from(text.size);
            let mut glyph_vertices = Vertices::new(&font.vertices, font.vertex_count)?
                .with_normal_records(&font.normals);
            // F1747 resolves the text's own material through F1692/F1693/F1691
            // (material RGB + instance colour + the text normal's colour) and
            // gives that to the glyph instance as its colour. Without it the
            // font's black faces come out black (the GAME!TEK letters).
            let text_colour =
                resolve_colour(text.material, emission.context.colour, emission.shade);
            let mut glyph_context = VertexContext {
                matrix,
                basis: matrix,
                scale: size,
                globals: emission.context.globals,
                locals: emission.context.locals,
                colour: text_colour,
                ..Default::default()
            };
            // The glyphs are lit as any object: the font's normal records, with the camera and
            // the light in the text's frame (F1685, run once for the string).
            let axes: [[f64; 3]; 3] = std::array::from_fn(|k| {
                std::array::from_fn(|j| f64::from(matrix[3 * k + j]) / 2_147_483_648.0)
            });
            let unit = 2f64.powi(size as i32);
            let observer = axes.map(|row| {
                let along: f64 = row.iter().zip(pen).map(|(a, p)| a * f64::from(p)).sum();
                (-along / unit) as i32
            });
            let length = light_view
                .iter()
                .map(|v| v * v)
                .sum::<f64>()
                .sqrt()
                .max(1e-9);
            let light = axes.map(|row| {
                (row.iter().zip(light_view).map(|(a, b)| a * b).sum::<f64>() / length * 32_768.0)
                    as i32
            });
            let mut normals = model_normals::evaluate(
                &font.normals,
                font.normal_count,
                &font.vertices,
                font.vertex_count,
                &NormalContext {
                    scale: size,
                    observer_scale: size,
                    observer,
                    light,
                    shades: self.lighting.shades,
                },
            )?;
            // The fonts declare no normal records, yet some glyph faces name normals 2 and 3,
            // which the original reads from whatever its buffer held: visible and unlit here.
            normals.resize(
                256,
                ffe_core::model_normals::Normal {
                    culled: false,
                    colour: [0; 3],
                },
            );
            let visibility = VisibilityContext {
                depth: 1,
                scale: 0,
                detail: [0, 0],
                normals: &normals,
            };
            let mut generation = 2u32;
            for &code in &string {
                if code < 0x20 {
                    // A control code starts a new line: the pen returns to the line's start
                    // and the font's newline vertex, seen from there, becomes the next
                    // line's start.
                    let Some(newline) = set.newline else {
                        frame.skipped += 1;
                        break;
                    };
                    pen = line;
                    generation += 1;
                    let next = glyph_vertices.resolve(
                        newline as i8,
                        &glyph_context,
                        pen,
                        generation,
                        false,
                    )?;
                    line = next.view;
                    pen = line;
                    generation += 1;
                    continue;
                }
                let Some(program) = set.program(code) else {
                    frame.skipped += 1;
                    break;
                };
                let Some(anchor) = pen_vertex(program) else {
                    frame.skipped += 1;
                    break;
                };
                let glyph_instance = InstanceContext {
                    position: pen,
                    generation,
                    key_scale: 0,
                    operand_scale: size as i32,
                    textures: true,
                };
                let execution = execute_live(
                    program,
                    &mut glyph_vertices,
                    &mut glyph_context,
                    &visibility,
                    Some(&self.table),
                    glyph_instance,
                    4096,
                )
                .map_err(|error| {
                    format!("{error} (glyph {code:?} of text at {:#x})", text.offset)
                })?;
                out.push((emission.queued, execution));
                let next =
                    glyph_vertices.resolve(anchor as i8, &glyph_context, pen, generation, false)?;
                pen = next.view;
                generation += 1;
            }
        }
        Ok(())
    }

    /// F1344 expansion for the families the models' text commands use: the model
    /// string table (`0x4000..0x8000`), the drawn object's own string
    /// (`0x3016`, and `0x3022` wrapped by F1398 at width 0x23),
    /// and FFE's game-over templates `0x9c00..0x9c03` (models 172/175).
    fn expanded_text(&self, code: u16, _model: u32) -> Result<Vec<u8>, String> {
        match code {
            0x3016 => {
                // F1344 reads the object's +0x124 string, not the model's
                // catalogue name. Intro objects have no supplied registration.
                Ok(self.registration.clone())
            }
            0x3022 => {
                let widths = self
                    .char_widths
                    .as_ref()
                    .ok_or("F1392 needs cache v27 character widths.")?;
                let mut registration = self.registration.clone();
                crate::journal_page::wrap(&mut registration, 0x23, widths, |_| (0, 0));
                Ok(registration)
            }
            SLAB_STRING if self.slab_text.lock().is_ok_and(|slab| slab.is_some()) => Ok(self
                .slab_text
                .lock()
                .ok()
                .and_then(|slab| slab.clone())
                .unwrap_or_default()),
            0x4000..=0x7fff => self.model_string(code).map(<[u8]>::to_vec),
            // DATA_005129..005132, the tombstone's four strings. 0x0d is the
            // glyph font's new line; the strings are otherwise literal.
            0x9c00 => Ok(b"\rGAME\rOVER".to_vec()),
            0x9c01 => {
                if self.commander.is_empty() || self.game_date.is_empty() {
                    return Err("Game-over text needs a commander and date.".to_owned());
                }
                let mut text = b"\r\r\r\r\r\r\r  COMMANDER\r   ".to_vec();
                text.extend_from_slice(&self.commander);
                text.extend_from_slice(b"\r     DIED\r  ");
                text.extend_from_slice(&self.game_date);
                Ok(text)
            }
            0x9c02 => {
                if self.commander.is_empty() {
                    return Err("Game-over text needs a commander.".to_owned());
                }
                let mut text = b"\r_".to_vec();
                text.extend_from_slice(&self.commander);
                Ok(text)
            }
            0x9c03 => {
                if self.game_date.is_empty() {
                    return Err("Game-over text needs a date.".to_owned());
                }
                let mut text = b"\r\r\r\r____".to_vec();
                text.extend_from_slice(&self.game_date);
                Ok(text)
            }
            _ => Err(format!("Unsupported text code {code:#06x}.")),
        }
    }
}

/// The string on the slab of the game's intro (model 361).
const SLAB_STRING: u16 = 0x408a;

/// The next pen vertex a glyph program names: bits 6.. of its final return word.
fn pen_vertex(program: &[u8]) -> Option<u8> {
    let last = program.chunks_exact(2).next_back()?;
    Some((u16::from_le_bytes([last[0], last[1]]) >> 6) as u8)
}

impl ViewerModel {
    /// The model with a different F1683 render scale (`+0x7e`). F1536 draws
    /// model 0x9d through the hit ship's scale, not the flash model's own.
    pub fn with_scale(&self, scale: u32) -> Self {
        Self {
            index: self.index,
            vertex_count: self.vertex_count,
            scale,
            vertices: self.vertices.clone(),
            commands: self.commands.clone(),
            normals: self.normals.clone(),
            normal_count: self.normal_count,
            radius: self.radius.clone(),
            front: self.front,
            bounds: self.bounds,
        }
    }

    /// Largest object-space vertex distance at input 0, when evaluable alone.
    /// The model's command stream.
    pub fn commands(&self) -> &[u8] {
        &self.commands
    }

    /// The model's vertex records (six bytes each).
    pub fn vertex_records(&self) -> &[u8] {
        &self.vertices
    }

    pub fn radius(&self) -> Option<f64> {
        self.radius.as_ref().ok().copied()
    }

    /// Largest object-space z of a vertex at input 0, when evaluable alone: for a
    /// station, how far its docking face (the +z end) stands from the centre.
    pub fn front(&self) -> Option<f64> {
        self.front
    }

    pub(crate) fn bounds(&self) -> Option<[[f32; 3]; 2]> {
        self.bounds
    }

    pub fn new(
        index: u32,
        vertex_count: u32,
        scale: u32,
        vertices: &[u8],
        commands: &[u8],
        normals: &[u8],
        normal_count: u32,
    ) -> Self {
        let points = evaluate(
            vertices,
            vertex_count,
            &VertexContext {
                scale,
                ..Default::default()
            },
        );
        let front = points.as_ref().ok().and_then(|points| {
            points
                .iter()
                .map(|p| f64::from(p[2]))
                .max_by(f64::total_cmp)
        });
        let bounds = points.as_ref().ok().and_then(|points| {
            let first = points.first()?.map(|v| v as f32);
            Some(
                points
                    .iter()
                    .skip(1)
                    .fold([first; 2], |[low, high], point| {
                        [
                            std::array::from_fn(|i| low[i].min(point[i] as f32)),
                            std::array::from_fn(|i| high[i].max(point[i] as f32)),
                        ]
                    }),
            )
        });
        let radius = points.map(|points| {
            points
                .iter()
                .map(|p| p.iter().map(|c| f64::from(*c).powi(2)).sum::<f64>().sqrt())
                .fold(0.0, f64::max)
        });
        Self {
            index,
            vertex_count,
            scale,
            vertices: vertices.to_vec(),
            commands: commands.to_vec(),
            normals: normals.to_vec(),
            normal_count,
            radius,
            front,
            bounds,
        }
    }
}

impl ModelViewer {
    /// The collision sphere's lowest point along local up, in model units: where the
    /// ground contact holds the object (F1533's inner radius, `+0x140`).
    pub fn sphere_bottom(&self, index: u32) -> Option<f64> {
        let units = *self.world_units.get(index as usize)?;
        let radius = self.collision_radii.get(index as usize).copied()?;
        (units > 0.0).then(|| -(radius as f64) / units)
    }
}

#[cfg(test)]
mod object_text_tests {
    use super::*;

    #[test]
    fn object_text_does_not_substitute_the_catalogue_name() {
        let table = SineTable::from_bytes(&vec![0; 16384 * 4]).unwrap();
        let model = ViewerModel::new(0, 0, 0, &[], &[0, 0], &[], 0);
        let mut viewer = ModelViewer::from_models(vec![model], table).unwrap();
        viewer.set_model_strings(vec![b"LONG SHIP CATALOGUE NAME".to_vec()]);
        assert!(viewer.expanded_text(0x3016, 0).unwrap().is_empty());
        assert!(viewer.expanded_text(0x3022, 0).is_err());
        viewer.char_widths = Some([1; 256]);
        viewer.set_registration(b"AB-123");
        assert_eq!(viewer.expanded_text(0x3016, 0).unwrap(), b"AB-123");
        assert_eq!(viewer.expanded_text(0x3022, 0).unwrap(), b"AB-123");
    }

    #[test]
    fn f1392_wraps_the_registration_with_the_35_pixel_f1398_width() {
        let table = SineTable::from_bytes(&vec![0; 16384 * 4]).unwrap();
        let model = ViewerModel::new(0, 0, 0, &[], &[0, 0], &[], 0);
        let mut viewer = ModelViewer::from_models(vec![model], table).unwrap();
        viewer.char_widths = Some([1; 256]);
        let registration = b"12345678901234567890 12345678901234567890";
        viewer.set_registration(registration);

        assert_eq!(viewer.expanded_text(0x3016, 0).unwrap(), registration);
        assert_eq!(
            viewer.expanded_text(0x3022, 0).unwrap(),
            b"12345678901234567890\r12345678901234567890"
        );
    }
}

#[cfg(test)]
#[test]
#[ignore = "Local-only: requires FFE_WORLD_CACHE and FFED3D_DIR"]
fn surface_layouts_cover_the_game_starport_table() {
    let cache =
        ffe_content::read(&std::fs::read(std::env::var_os("FFE_WORLD_CACHE").unwrap()).unwrap())
            .unwrap();
    let viewer = ModelViewer::new(&cache).unwrap();
    let mut art = crate::ffed3d::Models::new(std::path::Path::new(
        &std::env::var_os("FFED3D_DIR").unwrap(),
    ));
    let tables =
        ffe_core::galaxy::Tables::new(cache.asset("base:world/system-tables").unwrap()).unwrap();
    let slots: std::collections::BTreeSet<_> = (0..48)
        .map(|index| tables.dword(ffe_core::galaxy::tables::STARPORT_MODEL + 4 * index))
        .chain([29, 83])
        .collect();
    for model in slots {
        let authored_root = art.bounds(model).is_some() && !art.tris(model).skip;
        for seed in [
            0,
            u32::MAX,
            0x92bc_0a4c,
            0x5c16_a57c,
            0x20c6_5f98,
            0x57ad_35ff,
        ] {
            let children = viewer
                .read_surface_layout(model, seed)
                .unwrap_or_else(|error| panic!("port {model}, seed {seed:08x}: {error}"));
            assert!(authored_root || !children.is_empty(), "empty port {model}");
            assert!(
                authored_root
                    || children.iter().any(|part| {
                        let model = u32::from(part.model);
                        art.bounds(model).is_some() && !art.tris(model).skip
                    }),
                "no FFED3D art for port {model}, seed {seed:08x}"
            );
        }
    }
    let city = |seed| viewer.read_surface_layout(86, seed).unwrap();
    assert!(city(0).iter().any(|part| part.model == 274));
    assert!(!city(8).iter().any(|part| part.model == 274));
    assert!(city(8)
        .iter()
        .any(|part| part.model == 273 && part.position[0] > 1_600_000));
}
