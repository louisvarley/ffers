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
    remove_models, take_backdrop, ElitePose, ELITE_II_BANK, ELITE_II_GROUND,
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
}

/// The intro's scene for the frame being drawn.
#[derive(Clone)]
pub(super) struct Director {
    scene: Scene,
    phase: u16,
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
    pub fn new(cache: &VerifiedCache, intro: Intro) -> Result<Self, String> {
        let mut viewer = ModelViewer::elite_ii(cache, &intro)?;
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
        Ok(Self {
            viewer,
            intro,
            nav,
            earth,
            site,
            reported: false,
        })
    }

    fn disc(body: &Body) -> Disc {
        let from_star = unit(body.position.map(|v| v as f64));
        Disc {
            system_type: Some(body.system_type),
            centre: body.position.map(|v| v as f64 / UNITS_PER_FLIGHT_UNIT),
            radius: crate::navigation::surface_radius(body, false),
            light: from_star,
            colours: match body.kind {
                Kind::Star => (17, 17),
                Kind::Planet => (12, 4),
                _ => (10, 3),
            },
            star: body.kind == Kind::Star,
            temperature: u16::try_from(body.temperature)
                .ok()
                .filter(|t| *t > 0 && (body.kind != Kind::Star || *t >= 1000)),
            model: Some((body.model, body.seed)),
            orientation: body.orientation,
        }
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
            let discs: Vec<Disc> = self
                .nav
                .bodies
                .iter()
                .filter(|b| matches!(b.kind, Kind::Star | Kind::Planet | Kind::Moon))
                .map(Self::disc)
                .collect();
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
            let mut disc = Self::disc(star);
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
                let mut disc = Self::disc(earth);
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

impl Screen {
    /// Draw the Elite II intro at `time` (see `fe2_intro::UNITS_PER_SECOND`).
    pub fn draw_elite_ii(&mut self, player: &mut EliteIi, time: u32) -> Result<(), String> {
        player
            .viewer
            .set_registration(&player.intro.at(time).scene.name);
        let (state, discs, director) = player.stage(time)?;
        self.set_terrain_bodies(
            player.nav.current_system_code(),
            &player.nav.bodies,
            self.surface_detail,
        );
        self.sun = discs
            .iter()
            .find(|disc| disc.star)
            .map(|star| unit(std::array::from_fn(|k| star.centre[k] - state.position[k])));
        self.discs = discs;
        self.stations.clear();
        self.weather_seconds = f64::from(time) / UNITS_PER_SECOND;
        self.showcase = true;
        self.dust_visible = false;
        self.director = Some(director);
        // Modern's weather would hide what the intro's scenes are there to show.
        let weather = std::mem::replace(
            &mut self.weather_override,
            crate::modern3d::WeatherOverride::Clear,
        );
        self.draw(&state, ViewState::default(), Some(&player.viewer), true, "");
        self.weather_override = weather;
        self.director = None;
        self.showcase = false;
        self.discs.clear();
        self.sun = None;
        self.dust_visible = true;
        if let Some(error) = self.director_error.take() {
            if !player.reported {
                eprintln!("Elite II intro: {error}");
                player.reported = true;
            }
        }
        Ok(())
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
                if self.capture {
                    // Slot 93 is the intro's own cloud and hill scenery, with no First Encounters
                    // model to stand for it: Modern has its own clouds and ground.
                    remove_models(&mut frame, &[(ELITE_II_BANK + 93) as u16]);
                    if director.ground.is_some() {
                        let backdrop = take_backdrop(&mut frame);
                        self.draw_shapes(viewer, &backdrop);
                    }
                    self.draw_frame_layered(viewer, &frame, pose.model, pose.rows, pose.origin);
                } else {
                    self.draw_frame(viewer, &frame);
                }
            }
            Err(error) => self.director_error = Some(error),
        }
    }
}
