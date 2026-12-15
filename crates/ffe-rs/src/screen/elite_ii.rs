//! The Frontier: Elite II intro, staged with First Encounters.
//!
//! The intro's own programs still say where everything is and how it moves.
//! Each moment is then drawn by the flight view: its camera is put where the
//! intro's was, relative to a real planet, and the intro's scene goes in with
//! the other objects. Surface scenes stand at a starport on Earth; in space the
//! planet is Earth, where the intro's planet was, and the Sun is where the
//! intro's light came from. Modern keeps the weather clear for it.

use super::*;
use crate::flight::Mode;
use crate::model_viewer::{
    remove_flat_curves, remove_models, take_backdrop, ElitePose, ELITE_II_BANK, ELITE_II_GROUND,
};
use crate::navigation::{Body, Kind, Navigator};
use crate::original_flight::UNITS_PER_FLIGHT_UNIT;
use ffe_content::fe2_intro::{Intro, Scene, UNITS_PER_SECOND};
use ffe_content::VerifiedCache;

type Point = [f64; 3];

/// The start of play whose system is Sol.
const SOL_START: u8 = 2;
/// An astronomical unit in millimetres.
const AU: f64 = 1.495_978_707e14;

/// Where the surface scenes stand: a starport and the ground's directions
/// there, in the system's axes.
struct Site {
    at: Point,
    /// The images of the intro ground's x (east), y (up) and z (north).
    axes: [Point; 3],
}

/// The loaded intro with what staging it needs.
pub struct EliteIi {
    viewer: ModelViewer,
    intro: Intro,
    nav: Navigator,
    earth: usize,
    site: Site,
    reported: bool,
    /// Each ground scene's hills, by scene.
    hills: Vec<(usize, crate::modern_terrain::Hill)>,
}

/// The intro's scene for the frame being drawn.
#[derive(Clone)]
pub(super) struct Director {
    scene: Scene,
    phase: u16,
    /// Which of the intro's scenes this is.
    scene_index: usize,
    /// How the intro's star field stands in the view, in a space scene that has one.
    stars: Option<[Point; 3]>,
    /// The way the light travels, in view space.
    light: Point,
    /// The ground under a surface scene: its placement in view space, and
    /// where things stand on it.
    pub(super) ground: Option<(ElitePose, Vec<Point>)>,
}

fn dot(a: Point, b: Point) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: Point, b: Point) -> Point {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn unit(v: Point) -> Point {
    let length = dot(v, v).sqrt().max(1e-12);
    v.map(|value| value / length)
}

fn from_to(from: [i64; 3], to: [i64; 3]) -> Point {
    std::array::from_fn(|k| (to[k] - from[k]) as f64)
}

/// The intro's hill models, with each one's height and foot radius at scale 0 in millimetres.
const HILL_SIZES: [(u16, f64, f64); 3] = [
    (1092, 481_000.0, 1_050_000.0),
    (1098, 385_000.0, 1_050_000.0),
    (1099, 275_000.0, 1_100_000.0),
];
/// Hill pieces this close in plan are one hill seen twice, in millimetres.
const SAME_HILL: f64 = 500_000.0;

/// The three rows of a placement matrix as unit vectors.
fn rows_of(matrix: [i32; 9]) -> [Point; 3] {
    std::array::from_fn(|row| unit(std::array::from_fn(|k| f64::from(matrix[3 * row + k]))))
}

/// The starport on Earth with the Sun highest over it.
fn site(nav: &Navigator, earth: usize) -> Option<Site> {
    let sun = nav.bodies.iter().find(|b| b.kind == Kind::Star)?.position;
    let planet = nav.bodies[earth].position;
    let height = |port: &Body| {
        dot(
            unit(from_to(planet, port.position)),
            unit(from_to(port.position, sun)),
        )
    };
    let port = nav
        .bodies
        .iter()
        .filter(|b| b.kind == Kind::Starport && b.open_air && b.parent == Some(earth))
        .max_by(|a, b| height(a).total_cmp(&height(b)))?;
    let up = unit(from_to(planet, port.position));
    let ahead = port.orientation[2];
    let north = unit(std::array::from_fn(|k| ahead[k] - up[k] * dot(ahead, up)));
    Some(Site {
        at: port.position.map(|v| v as f64 / UNITS_PER_FLIGHT_UNIT),
        axes: [cross(up, north), up, north],
    })
}

impl EliteIi {
    pub fn new(cache: &VerifiedCache, intro: Intro, modern: bool) -> Result<Self, String> {
        let mut viewer = ModelViewer::elite_ii(cache, &intro, modern)?;
        let nav = Navigator::new_game(cache, SOL_START)?;
        let earth = nav
            .bodies
            .iter()
            .position(|b| b.kind == Kind::Planet && b.name == "Earth")
            .ok_or("The Elite II intro needs Earth.")?;
        let site = site(&nav, earth).ok_or("The Elite II intro needs a starport on Earth.")?;
        // As in flight, the system's star picks the shades its models are lit with.
        let star = nav.bodies.iter().find(|b| b.kind == Kind::Star);
        viewer.set_star_class(star.map(|star| star.class));
        let mut player = Self {
            viewer,
            intro,
            nav,
            earth,
            site,
            reported: false,
            hills: Vec::new(),
        };
        if modern {
            player.hills = player.survey_hills();
        }
        Ok(player)
    }

    /// Where each scene's hills stand, as heights for the ground the game draws. The intro is
    /// looked through once, because a scene's hills are only listed while the camera can see
    /// them and the ground must not change as it turns.
    fn survey_hills(&self) -> Vec<(usize, crate::modern_terrain::Hill)> {
        let Some(scale) = model_scale(&self.viewer) else {
            return Vec::new();
        };
        let mut found: Vec<(usize, [f64; 2], f64, f64)> = Vec::new();
        let step = (UNITS_PER_SECOND / 2.0) as usize;
        for time in (0..ffe_content::fe2_intro::length()).step_by(step) {
            let moment = self.intro.at(time);
            let light = unit(moment.light.map(f64::from));
            let Ok((frame, _)) = self.viewer.render_elite_ii(&moment, light, [0, 0]) else {
                continue;
            };
            let Some(ground) = frame
                .render_children
                .iter()
                .find(|child| child.model == ELITE_II_GROUND)
            else {
                continue;
            };
            let scene = self.intro.scene_index(time);
            let rows = rows_of(ground.matrix);
            let origin = ground.position.map(f64::from);
            for child in &frame.render_children {
                let Some(&(_, height, radius)) =
                    HILL_SIZES.iter().find(|hill| hill.0 == child.model)
                else {
                    continue;
                };
                let from: Point = std::array::from_fn(|k| f64::from(child.position[k]) - origin[k]);
                let at = [dot(rows[0], from), dot(rows[2], from)];
                let known = found.iter().any(|other| {
                    other.0 == scene && (other.1[0] - at[0]).hypot(other.1[1] - at[1]) < SAME_HILL
                });
                if !known {
                    let size = 2f64.powi(child.scale_delta);
                    found.push((scene, at, height * size, radius * size));
                }
            }
        }
        // From the ground model's millimetres to metres in Earth's rotating frame.
        let earth = &self.nav.bodies[self.earth];
        let Some(local) = Screen::body_local_rows(earth.orientation) else {
            return Vec::new();
        };
        let centre = earth.position.map(|v| v as f64 / UNITS_PER_FLIGHT_UNIT);
        let metres = UNITS_PER_FLIGHT_UNIT / 1000.0;
        found
            .into_iter()
            .map(|(scene, [x, z], height, radius)| {
                let axes = &self.site.axes;
                let relative: Point = std::array::from_fn(|k| {
                    let at = self.site.at[k] + (axes[0][k] * x + axes[2][k] * z) / scale;
                    (at - centre[k]) * metres
                });
                let hill = crate::modern_terrain::Hill {
                    centre: local.map(|axis| (0..3).map(|j| axis[j] * relative[j]).sum()),
                    height: height / 1000.0,
                    radius: radius / 1000.0,
                };
                (scene, hill)
            })
            .collect()
    }

    /// The generated ground the surface scenes stand on: Earth's sphere level with the port,
    /// with the hills of `scene`.
    fn staged_ground(&self, scene: usize) -> Option<crate::modern_terrain::StagedGround> {
        let earth = &self.nav.bodies[self.earth];
        let local = Screen::body_local_rows(earth.orientation)?;
        let metres = UNITS_PER_FLIGHT_UNIT / 1000.0;
        let centre = earth.position.map(|v| v as f64 / UNITS_PER_FLIGHT_UNIT);
        let relative: Point = std::array::from_fn(|k| (self.site.at[k] - centre[k]) * metres);
        let at = local.map(|axis| (0..3).map(|j| axis[j] * relative[j]).sum());
        let ground = crate::modern_terrain::StagedGround::new(earth.model, earth.seed, at);
        Some(
            ground.with_hills(
                self.hills
                    .iter()
                    .filter(|hill| hill.0 == scene)
                    .map(|hill| hill.1),
            ),
        )
    }

    /// Modern's title has the game's own planet where the intro draws its circle: Earth, lit
    /// from up and to the left.
    fn title_planet(&self, time: u32, discs: &mut Vec<Disc>) -> Result<(), String> {
        // The way the light travels, and the original's focal length in its pixels.
        const LIGHT: Point = [0.48, -0.60, 0.64];
        const FOCAL: f64 = 256.0;
        let moment = self.intro.at(time);
        let light = unit(moment.light.map(f64::from));
        let (frame, _) = self.viewer.render_elite_ii(&moment, light, [0, 0])?;
        let Some((centre, across)) = crate::modern3d::intro_logo::limb(&frame) else {
            return Ok(());
        };
        let body = &self.nav.bodies[self.earth];
        let light = unit(LIGHT);
        for star in discs.iter_mut().filter(|disc| disc.star) {
            star.centre = light.map(|v| -v * AU / UNITS_PER_FLIGHT_UNIT);
            star.light = light;
        }
        let way = [
            f64::from(centre[0]) - 160.0,
            79.0 - f64::from(centre[1]),
            FOCAL,
        ];
        let angle = (f64::from(across) / dot(way, way).sqrt()).atan();
        let mut disc = Disc::from_body(body, false);
        let range = disc.radius / angle.sin().max(1e-6);
        disc.centre = unit(way).map(|v| v * range);
        disc.light = light;
        discs.push(disc);
        Ok(())
    }

    /// The camera, bodies and scene of one moment.
    fn stage(&self, time: u32) -> Result<(Flight, Vec<Disc>, Director), String> {
        let moment = self.intro.at(time);
        let light = unit(moment.light.map(f64::from));
        // A first pass says where the intro's planet and ground are.
        let (frame, pose) = self.viewer.render_elite_ii(&moment, light, [0, 0])?;
        let scale = model_scale(&self.viewer).ok_or("The cache has no station model.")?;
        let mut director = Director {
            scene: moment.scene.clone(),
            phase: moment.phase,
            scene_index: self.intro.scene_index(time),
            stars: frame
                .render_children
                .iter()
                .find(|child| child.model == STAR_FIELD)
                .map(|child| rows_of(child.matrix)),
            light,
            ground: None,
        };
        let mut state = Flight {
            mode: Mode::Flight,
            position: [0.0; 3],
            system_flight: true,
            axes: Some([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]),
            ..Flight::default()
        };
        let ground = frame
            .render_children
            .iter()
            .find(|child| child.model == ELITE_II_GROUND);
        if let Some(ground) = ground {
            let rows = rows_of(ground.matrix);
            let origin = ground.position.map(f64::from);
            // The camera, which is the view's origin, in the ground's own frame.
            let eye = rows.map(|row| -dot(row, origin));
            let axes = &self.site.axes;
            let carry = |v: Point| -> Point {
                std::array::from_fn(|k| (0..3).map(|i| v[i] * axes[i][k]).sum())
            };
            let offset = carry(eye);
            state.position = std::array::from_fn(|k| self.site.at[k] + offset[k] / scale);
            state.axes = Some(std::array::from_fn(|axis| {
                carry(std::array::from_fn(|i| rows[i][axis]))
            }));
            let discs = Disc::all(&self.nav.bodies, false);
            let stand = frame
                .render_children
                .iter()
                .filter(|child| u32::from(child.model) < ELITE_II_BANK)
                .map(|child| child.position.map(f64::from))
                .collect();
            director.ground = Some((
                ElitePose {
                    model: pose.model,
                    rows,
                    origin,
                },
                stand,
            ));
            // The real Sun lights the real ground.
            let axes = state.axes.unwrap_or_default();
            if let Some(star) = discs.iter().find(|disc| disc.star) {
                let travels = unit(std::array::from_fn(|k| state.position[k] - star.centre[k]));
                director.light = axes.map(|axis| dot(axis, travels));
            }
            return Ok((state, discs, director));
        }
        // In space: the Sun where the intro's light comes from, and Earth where
        // its planet is, as large to the eye.
        let mut discs = Vec::new();
        if let Some(star) = self.nav.bodies.iter().find(|b| b.kind == Kind::Star) {
            let mut disc = Disc::from_body(star, false);
            disc.centre = light.map(|v| -v * AU / UNITS_PER_FLIGHT_UNIT);
            disc.light = light;
            discs.push(disc);
        }
        if let Some(planet) = self.intro.planet.as_ref() {
            let slot = ELITE_II_BANK as u16 + planet.model;
            let own = self
                .viewer
                .find(u32::from(slot))
                .map_or(0, |model| model.scale as i32);
            let earth = &self.nav.bodies[self.earth];
            let units = self
                .viewer
                .world_units_per_model_unit(earth.model)
                .ok_or("The cache has no planet sizes.")?;
            let radius = self.viewer.surface_radius(earth.model) * units / UNITS_PER_FLIGHT_UNIT;
            for child in frame.render_children.iter().filter(|c| c.model == slot) {
                let drawn = f64::from(planet.radius) * 2f64.powi(own + child.scale_delta - 8);
                if drawn <= 0.0 || radius <= 0.0 {
                    continue;
                }
                let rows = rows_of(child.matrix);
                let mut disc = Disc::from_body(earth, false);
                disc.centre = child.position.map(|v| f64::from(v) / drawn * radius);
                disc.radius = radius;
                disc.light = light;
                disc.orientation = rows;
                discs.push(disc);
            }
        }
        Ok((state, discs, director))
    }
}

/// The First Encounters model the intro's own star field is drawn as (its slot 103).
const STAR_FIELD: u16 = 315;

/// The intro's scene model that is the title.
const TITLE_SCENE: u16 = 6;

/// How the sky stands at `seconds` into the intro, in scene `scene`, with a different part of it
/// for each scene's cut. `stars` is where the intro put its own star field: that turns as the
/// camera turns, so Modern's sky turns with it. The title scenes have none, and drift.
fn sky_turn(stars: Option<[Point; 3]>, seconds: f64, scene: usize) -> [[f32; 3]; 3] {
    // A rotation by `angle` about the unit axis (Rodrigues).
    fn rotation(axis: Point, angle: f64) -> [[f64; 3]; 3] {
        let axis = unit(axis);
        let (s, c) = angle.sin_cos();
        let t = 1.0 - c;
        [
            [
                t * axis[0] * axis[0] + c,
                t * axis[0] * axis[1] - s * axis[2],
                t * axis[0] * axis[2] + s * axis[1],
            ],
            [
                t * axis[0] * axis[1] + s * axis[2],
                t * axis[1] * axis[1] + c,
                t * axis[1] * axis[2] - s * axis[0],
            ],
            [
                t * axis[0] * axis[2] - s * axis[1],
                t * axis[1] * axis[2] + s * axis[0],
                t * axis[2] * axis[2] + c,
            ],
        ]
    }
    let cut = rotation([0.3, 1.0, 0.1], scene as f64 * 0.9);
    // Rows are the images of the sky's axes in the view, as the star field's are.
    let (first, second) = match stars {
        Some(rows) => (cut, rows),
        None => (rotation([0.4, 1.0, 0.25], seconds * 0.016), cut),
    };
    std::array::from_fn(|i| {
        std::array::from_fn(|k| (0..3).map(|j| first[i][j] * second[j][k]).sum::<f64>() as f32)
    })
}

/// The intro's explosion in progress, which Modern draws as its own.
#[derive(Default)]
pub(crate) struct HeldBlast {
    scene: usize,
    /// When it began, and where its heart was then.
    start: Option<(f64, [f64; 3])>,
    /// When the heart was last drawn, and where.
    heart: (f64, [f64; 3]),
}

impl HeldBlast {
    /// Take the original's explosion out of `frame`: its discs, sparks and wreckage. Returns
    /// where it is and how long ago it began.
    fn take(&mut self, frame: &mut Frame, scene: usize, seconds: f64) -> Option<([f32; 3], f64)> {
        // The explosion's models, and the one of them that stays at its centre.
        const PIECES: [u16; 9] = [1080, 1081, 1082, 1083, 1084, 1085, 1086, 1087, 1088];
        const HEART: u16 = 1081;
        let exploding = frame
            .render_children
            .iter()
            .any(|child| PIECES.contains(&child.model));
        let heart = frame
            .render_children
            .iter()
            .find(|child| child.model == HEART)
            .map(|child| child.position.map(f64::from));
        remove_models(frame, &PIECES);
        let begun = self
            .start
            .is_some_and(|(start, _)| self.scene == scene && seconds >= start);
        if !exploding {
            self.start = None;
            return None;
        }
        if !begun {
            self.start = heart.map(|at| (seconds, at));
            self.scene = scene;
        }
        let (start, first) = self.start?;
        if let Some(at) = heart {
            self.heart = (seconds, at);
        }
        // The heart burns out before the wreckage does: carry on the way it was drifting.
        let (seen, at) = self.heart;
        let drift = if seen > start {
            (seconds - seen).max(0.0) / (seen - start)
        } else {
            0.0
        };
        let centre = std::array::from_fn(|k| (at[k] + (at[k] - first[k]) * drift) as f32);
        Some((centre, seconds - start))
    }
}

/// The laser the intro's shots are drawn as (an equipment code, the game's red ray).
const INTRO_LASER: u8 = 0x88;

/// A shot of the intro: from the gun to where it ends, in view space.
type Shot = [[i32; 3]; 2];

/// The intro's laser shots as they were last lit.
#[derive(Default)]
pub(crate) struct HeldBeams {
    scene: usize,
    seen: f64,
    shots: Vec<Shot>,
}

impl HeldBeams {
    /// Take the intro's own beams out of `frame` and return the shots to draw. The intro switches
    /// them on and off about four times a second, which reads as a flicker too quick to follow,
    /// so Modern keeps each lit through the gaps: a burst is one steady shot that ends a moment
    /// after the original's.
    fn take(&mut self, frame: &mut Frame, scene: usize, seconds: f64) -> Vec<Shot> {
        // The models that are laser beams, and how long one outlives its last lit frame.
        const BEAMS: [u16; 2] = [1070, 1090];
        const HOLD: f64 = 0.35;
        let lit: Vec<Shot> = frame
            .solids
            .iter()
            .enumerate()
            .filter_map(|(at, solid)| {
                let owner = frame.shape_owners.get(at)?.checked_sub(1)?;
                let child = frame.render_children.get(owner)?;
                let ends = Shot::try_from(solid.as_ref()?.views.as_slice()).ok()?;
                BEAMS.contains(&child.model).then_some(ends)
            })
            .collect();
        remove_models(frame, &BEAMS);
        if !lit.is_empty() {
            (self.scene, self.seen) = (scene, seconds);
            self.shots = lit;
        } else if scene != self.scene || !(0.0..=HOLD).contains(&(seconds - self.seen)) {
            // A cut, or the intro starting over, ends them at once.
            self.shots.clear();
        }
        self.shots.clone()
    }
}

/// The intro's hyperspace clouds, orange then blue, and the lightning drawn round them.
const ORANGE_CLOUD: u16 = 1071;
const BLUE_CLOUD: u16 = 1072;
const CLOUD_LIGHTNING: u16 = 1073;

/// Take the intro's hyperspace clouds out of `frame` and return Modern's own for each: the same
/// torn tunnel and lightning as in flight, where the intro has its cloud, in its colour.
fn take_clouds(frame: &mut Frame, seconds: f64) -> Vec<Vec<ffe_render::Volume>> {
    // The tunnel's mouth against the outermost of the original's rings, which is its glow.
    const MOUTH: f64 = 0.6;
    // Each cloud's owner, whether it is the orange one, its centre and its size on the screen.
    let mut found: Vec<(usize, bool, [i32; 3], i32)> = Vec::new();
    for (at, shape) in frame.shapes.iter().enumerate() {
        let Shape::Spans(rows, _) = shape else {
            continue;
        };
        let owner = frame.shape_owners.get(at).copied().unwrap_or(0);
        let model = owner
            .checked_sub(1)
            .and_then(|child| frame.render_children.get(child))
            .map(|child| child.model);
        let Some(model @ (ORANGE_CLOUD | BLUE_CLOUD)) = model else {
            continue;
        };
        let Some(&centre) = frame
            .solids
            .get(at)
            .and_then(Option::as_ref)
            .and_then(|solid| solid.views.first())
        else {
            continue;
        };
        let wide = rows.iter().map(|row| row[2]).max().unwrap_or(0);
        let (top, bottom) = rows.iter().fold((i32::MAX, i32::MIN), |(low, high), row| {
            (low.min(row[1]), high.max(row[1]))
        });
        let across = wide.max(bottom.saturating_sub(top));
        match found.iter_mut().find(|cloud| cloud.0 == owner) {
            Some(cloud) => cloud.3 = cloud.3.max(across),
            None => found.push((owner, model == ORANGE_CLOUD, centre, across)),
        }
    }
    remove_models(frame, &[ORANGE_CLOUD, BLUE_CLOUD, CLOUD_LIGHTNING]);
    found
        .into_iter()
        .filter(|cloud| cloud.2[2] > 0)
        .map(|(_, orange, centre, across)| {
            // The original projects at 256 pixels a unit of depth.
            let radius = f64::from(across) / 2.0 * f64::from(centre[2]) / 256.0 * MOUTH;
            crate::modern_rift::volumes(&crate::modern_rift::Rift {
                centre: centre.map(|v| v as f32),
                radius: radius as f32,
                axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
                // The settled colours: arrivals orange, departures blue.
                size: if orange { u16::MAX } else { 0 },
                exit: orange,
                seconds,
            })
        })
        .collect()
}

/// The intro's ships, which Modern draws with its own models.
const SHIPS: [u16; 4] = [23, 56, 186, 215];

/// Settle which of the flat pieces lying on the ground is on top. The intro paints runways, pads
/// and their markings one over another at exactly the ground's height, where a depth buffer cannot
/// tell them apart and they tear through each other. Each later piece is drawn a hair nearer along
/// its own lines of sight, which leaves it where it was on the screen.
fn stack_ground_paint(frame: &mut Frame, ground: &ElitePose) {
    // How far off the ground's plane a face may be and still lie on it, in millimetres.
    const FLAT: f64 = 2_000.0;
    // A fraction of the distance: a couple of centimetres over the runway per layer.
    const STEP: f64 = 0.001;
    const LAYERS: u32 = 24;
    let up = ground.rows[1];
    let mut last = None;
    let mut layer = 0;
    for (index, solid) in frame.solids.iter_mut().enumerate() {
        let Some(solid) = solid else { continue };
        let flat = solid.sprite.is_none()
            && solid.views.len() >= 3
            && solid.views.iter().all(|v| {
                let from: Point = std::array::from_fn(|k| f64::from(v[k]) - ground.origin[k]);
                dot(up, from).abs() < FLAT
            });
        if !flat {
            continue;
        }
        let owner = frame.shape_owners.get(index).copied();
        if last != Some(owner) {
            layer = (layer + 1).min(LAYERS);
            last = Some(owner);
        }
        let nearer = 1.0 - f64::from(layer) * STEP;
        for view in &mut solid.views {
            *view = view.map(|c| (f64::from(c) * nearer).round() as i32);
        }
    }
}

impl Screen {
    /// Draw the Elite II intro at `time` (see `fe2_intro::UNITS_PER_SECOND`).
    pub fn draw_elite_ii(&mut self, player: &mut EliteIi, time: u32) -> Result<(), String> {
        player
            .viewer
            .set_registration(&player.intro.at(time).scene.name);
        let (state, mut discs, director) = player.stage(time)?;
        if self.capture && director.scene.model == TITLE_SCENE {
            player.title_planet(time, &mut discs)?;
        }
        self.set_terrain_bodies(
            player.nav.current_system_code(),
            &player.nav.bodies,
            self.surface_detail,
        );
        let sun = discs
            .iter()
            .find(|disc| disc.star)
            .map(|star| unit(std::array::from_fn(|k| star.centre[k] - state.position[k])));
        self.weather_seconds = f64::from(time) / UNITS_PER_SECOND;
        let staged = player.staged_ground(director.scene_index);
        if let Some(streamer) = &mut self.terrain_streamer {
            streamer.set_staged(staged.filter(|_| director.ground.is_some()));
        }
        let scene = stage::Stage {
            discs,
            sun,
            // Over the ground the camera is a real one, and its sky is already right.
            sky_turn: director.ground.is_none().then(|| {
                sky_turn(
                    director.stars,
                    f64::from(time) / UNITS_PER_SECOND,
                    director.scene_index,
                )
            }),
            director: Some(director),
            // Modern's weather would hide what the intro's scenes are there to show.
            clear_weather: true,
            ..stage::Stage::default()
        };
        self.draw_staged(scene, &state, Some(&player.viewer));
        if let Some(error) = self.director_error.take() {
            if !player.reported {
                eprintln!("Elite II intro: {error}");
                player.reported = true;
            }
        }
        Ok(())
    }

    /// One of the intro's shots, drawn by the beam model flight uses, glowing as its beams do.
    fn draw_intro_beam(&mut self, viewer: &ModelViewer, [from, to]: Shot, light: Point) {
        let way: Point = std::array::from_fn(|k| f64::from(to[k]) - f64::from(from[k]));
        let length = dot(way, way).sqrt();
        if length < 1.0 {
            return;
        }
        let forward = unit(way);
        // Any roll will do for a ray; take one that is not along it.
        let up = if forward[1].abs() < 0.9 {
            [0.0, 1.0, 0.0]
        } else {
            [1.0, 0.0, 0.0]
        };
        let right = unit(cross(up, forward));
        let rows = [right, cross(forward, right), forward];
        let tics = (self.weather_seconds * UNITS_PER_SECOND) as u32;
        let reach = crate::combat::hit_length(length);
        let shot = self.beam_model(
            viewer,
            rows,
            from.map(f64::from),
            light,
            tics,
            INTRO_LASER,
            reach,
        );
        if let Some(frame) = shot {
            // The intro's positions are millimetres, as flight's are: its own shot's ends.
            let colour = ray_colour(&frame.shapes).map_or([255, 60, 40], |rgb| {
                [(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8]
            });
            let lit = crate::modern_laser::Shot {
                from: from.map(|v| v as f32),
                to: to.map(|v| v as f32),
                colour,
                hit: true,
                beam: false,
                muzzle: true,
                seed: tics,
                metre: 1000.0,
            };
            self.place_light_show(crate::modern_laser::pieces(&lit), None);
        }
    }

    /// Put the intro's scene in with the flight view's objects.
    pub(super) fn draw_director(&mut self, viewer: &ModelViewer) {
        let Some(director) = self.director.clone() else {
            return;
        };
        let moment = ffe_content::fe2_intro::Moment {
            scene: &director.scene,
            phase: director.phase,
            light: [0; 3],
        };
        match viewer.render_elite_ii(&moment, director.light, self.jitter.cursor) {
            Ok((mut frame, pose)) => {
                self.jitter.cursor = frame.jitter;
                if let Some(error) = frame.children_error.as_ref() {
                    self.director_error = Some(error.clone());
                }
                if self.capture && director.scene.model == TITLE_SCENE {
                    // Modern draws the title smoothly from the same frame.
                    self.title = crate::modern3d::intro_logo::title(&frame, self.weather_seconds);
                } else if self.capture {
                    // The two credits in First Encounters' glyph pictures are set sharply.
                    if let Some(credit) = crate::modern3d::intro_logo::credit(&frame) {
                        self.title = vec![credit];
                        remove_models(&mut frame, &crate::modern3d::intro_logo::CREDITS);
                    }
                    // Slot 93 is the intro's own cloud and hill scenery, with no First Encounters
                    // model to stand for it: Modern has its own clouds and ground.
                    remove_models(&mut frame, &[(ELITE_II_BANK + 93) as u16]);
                    if director.ground.is_some() {
                        // The intro's stand-in woodland: green slabs half under the ground, and
                        // park trees drawn as lights. Modern's ground has its own trees.
                        remove_models(&mut frame, &[338, 374]);
                    }
                    // The ships Modern replaces leave no part of the original behind.
                    remove_flat_curves(&mut frame, &SHIPS);
                    let beams = self.held_beams.take(
                        &mut frame,
                        director.scene_index,
                        self.weather_seconds,
                    );
                    let clouds = take_clouds(&mut frame, self.weather_seconds);
                    let blast =
                        self.blast
                            .take(&mut frame, director.scene_index, self.weather_seconds);
                    if let Some((ground, _)) = director.ground.as_ref() {
                        // The hills are part of the ground the game draws (`survey_hills`).
                        remove_models(&mut frame, &HILL_SIZES.map(|hill| hill.0));
                        stack_ground_paint(&mut frame, ground);
                    }
                    if director.ground.is_some() {
                        let backdrop = take_backdrop(&mut frame);
                        self.draw_shapes(viewer, &backdrop);
                    }
                    // The jumps' clouds stand behind the ships that make them.
                    for volumes in clouds {
                        let pieces = crate::modern_blast::Pieces {
                            solids: Vec::new(),
                            volumes,
                        };
                        self.place_light_show(pieces, None);
                    }
                    // The game's fireball, at its size for a light ship, where one went up.
                    if let Some((centre, age)) = blast {
                        let pieces = crate::modern_blast::pieces(&crate::modern_blast::Blast {
                            centre,
                            // The intro's positions are millimetres, as flight's are.
                            radius: (BLAST_RADIUS * SMALL_BLAST * UNITS_PER_FLIGHT_UNIT) as f32,
                            age,
                            seed: director.scene_index as u32,
                            axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
                            sun: director.light.map(|v| -v as f32),
                            surroundings: crate::modern_blast::Surroundings::Space,
                            metre: 1000.0,
                        });
                        let light = director.light.map(|v| (v * 32_768.0) as i32);
                        self.place_light_show(pieces, Some(light));
                    }
                    self.draw_frame_layered(viewer, &frame, pose.model, pose.rows, pose.origin);
                    // The intro's shots, as the game's own lasers.
                    for shot in beams {
                        self.draw_intro_beam(viewer, shot, director.light);
                    }
                } else {
                    self.draw_frame(viewer, &frame);
                }
            }
            Err(error) => self.director_error = Some(error),
        }
    }
}
