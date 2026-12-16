//! Modern graphics' drawing of the First Encounters intro's scenes (model 176).
//!
//! The intro stages its own planets and its own copy of a station. Modern draws
//! them with the game's own code: its planets go through the flight view's
//! planet drawing (Sol's Earth, and the art's own red world), its station is station 74 through the
//! flight view's station drawing, and the sky turns as the intro's own star
//! field turns. Where they stand, and when, is read from the intro's frame.

use super::*;
use crate::camera::Camera;
use crate::model_viewer::{remove_models, remove_surfaces};
use crate::navigation::{Kind, Navigator};
use crate::original_flight::UNITS_PER_FLIGHT_UNIT;

type Point = [f64; 3];

/// The intro's planets: the red one it opens on, and the blue one it flies to,
/// seen first far off.
const RED_PLANET: u32 = 445;
const FAR_PLANET: u32 = 447;
const BLUE_PLANET: u32 = 449;
/// The rust FFED3D's own skin for the red planet is coloured with.
const RUST: [u8; 3] = [240, 48, 0];
/// The intro's copy of station 74, near and far, with its arms and entrance.
const STATION: u32 = 74;
const HUBS: [u16; 2] = [463, 453];
const ARMS: [u16; 2] = [238, 464];
const ENTRANCE: u16 = 227;
/// How far station 74's arms stand from its middle, in model units.
const ARM_SPAN: f64 = 319_488.0;
/// The station whose docking tunnel the intro looks out of.
const TUNNEL: u16 = 73;
/// The intro's star field: its nebula and stars turn with its camera.
const STAR_FIELD: [u16; 3] = [315, 316, 444];
/// An astronomical unit in millimetres.
const AU: f64 = 1.495_978_707e14;
const SOL_START: u8 = 2;
/// The lowest the eye passes over a planet, in its radii.
const LOWEST: f64 = 1.01;

/// The bodies of Sol that stand for the intro's planets.
pub(super) struct IntroWorlds {
    nav: Navigator,
}

impl IntroWorlds {
    pub(super) fn new(cache: &ffe_content::VerifiedCache) -> Option<Self> {
        Navigator::new_game(cache, SOL_START)
            .ok()
            .map(|nav| Self { nav })
    }

    /// The Sun and the planet that stands for the intro's `model`.
    fn discs(&self, model: u32) -> Option<(Disc, Disc)> {
        let name = match model {
            // Stands for the red planet's place and size only: see `RUST`.
            RED_PLANET => "Mars",
            FAR_PLANET | BLUE_PLANET => "Earth",
            _ => return None,
        };
        let bodies = &self.nav.bodies;
        let planet = bodies
            .iter()
            .find(|b| b.kind == Kind::Planet && b.name == name)?;
        let star = bodies.iter().find(|b| b.kind == Kind::Star)?;
        Some((Disc::from_body(star, false), Disc::from_body(planet, false)))
    }
}

fn dot(a: Point, b: Point) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn unit(v: Point) -> Point {
    let length = dot(v, v).sqrt().max(1.0e-9);
    v.map(|c| c / length)
}

fn cross(a: Point, b: Point) -> Point {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// Row `row` of a child's placement, as a unit vector.
fn row(child: &ffe_core::model_execute::RenderChild, row: usize) -> Point {
    unit(std::array::from_fn(|k| {
        f64::from(child.matrix[3 * row + k])
    }))
}

/// One of the intro's planets as its frame places it.
struct Planet {
    model: u32,
    /// View space, in the intro's model units.
    centre: Point,
    /// The eye's distance from its middle, in the planet's own radii.
    height: f64,
    /// Its own right and up.
    axes: [Point; 2],
    /// The colour of its air.
    air: Option<[u8; 3]>,
}

/// Take the intro's planets out of `frame`.
fn take_planets(frame: &mut Frame) -> Vec<Planet> {
    let planets = frame
        .surface_poses
        .iter()
        .filter(|pose| [RED_PLANET, FAR_PLANET, BLUE_PLANET].contains(&pose.model))
        .map(|pose| {
            let centre = pose.origin.map(f64::from);
            let axes = pose.axes.map(|axis| axis.map(f64::from));
            // A planet may be flattened: measure the eye along its own axes.
            let height = axes
                .iter()
                .map(|&axis| (dot(centre, axis) / dot(axis, axis).max(1.0)).powi(2))
                .sum::<f64>()
                .sqrt();
            Planet {
                model: pose.model,
                centre,
                height,
                axes: [unit(axes[0]), unit(axes[1])],
                air: frame
                    .atmospheres
                    .iter()
                    .find(|shell| shell.model == pose.model && shell.centre == pose.origin)
                    .map(|shell| shell.rgb),
            }
        })
        .collect();
    remove_surfaces(frame);
    planets
}

/// The intro's station as station 74 stands for it.
struct Station {
    rows: [Point; 3],
    origin: Point,
    /// The arms' turn: its cosine and sine.
    turn: [f32; 2],
    door: u16,
}

/// Take the intro's station out of `frame`.
fn take_station(frame: &mut Frame) -> Option<Station> {
    let children = &frame.render_children;
    let hub = children.iter().find(|c| HUBS.contains(&c.model))?;
    // The hub's own rows are the station's right, forward and downward.
    let (right, up, forward) = (row(hub, 0), row(hub, 2).map(|v| -v), row(hub, 1));
    let arm = children
        .iter()
        .find(|c| ARMS.contains(&c.model) && dot(row(c, 1), up) > 0.9)?;
    let away: Point = std::array::from_fn(|k| f64::from(arm.position[k] - hub.position[k]));
    // The far copy is built smaller.
    let size = dot(away, away).sqrt() / ARM_SPAN;
    let face = row(arm, 0);
    let station = Station {
        rows: [right, up, forward].map(|axis| axis.map(|v| v * size)),
        origin: hub.position.map(f64::from),
        turn: [dot(face, right) as f32, -dot(face, forward) as f32],
        door: children
            .iter()
            .find(|c| c.model == ENTRANCE)
            .map_or(0, |c| c.animation_word),
    };
    remove_models(frame, &[HUBS[0], HUBS[1], ARMS[0], ARMS[1], ENTRANCE]);
    Some(station)
}

impl Screen {
    /// Draw model 176's `frame` for Modern.
    pub(super) fn draw_first_intro(
        &mut self,
        viewer: &ModelViewer,
        mut frame: Frame,
        rows: [[f64; 3]; 3],
        origin: [f64; 3],
        seconds: f64,
    ) {
        self.weather_seconds = seconds;
        self.turn_intro_sky(&frame);
        let light = viewer.light_direction();
        for planet in take_planets(&mut frame) {
            self.draw_intro_planet(viewer, &planet, light);
        }
        if let Some(station) = take_station(&mut frame) {
            let root = Self::facility_pose(STATION, station.door, station.rows, station.origin);
            self.draw_modern_station_turned(viewer, root, station.turn, light);
        }
        let has = |model| frame.render_children.iter().any(|c| c.model == model);
        let tunnel = has(TUNNEL) && has(ENTRANCE);
        let first = self.batches.len();
        // Every face goes to the GPU: one that cannot (a flat curve of a ship) must
        // not leave what was painted before it in the original's pixels.
        self.showcase = true;
        self.draw_frame_layered(viewer, &frame, crate::front_end::MODEL_SECOND, rows, origin);
        self.showcase = false;
        if tunnel {
            // Looking out of the tunnel is the lift's view: the airlock's inner door
            // would stand across it.
            for (_, parts) in self.facility_parts.iter_mut().filter(|(b, _)| **b >= first) {
                parts.geometry = Some(crate::modern_station::Geometry::Lift);
            }
        }
    }

    /// The generated sky, turned as the intro's star field is.
    fn turn_intro_sky(&mut self, frame: &Frame) {
        let Some(sky) = self.sky_view.as_mut() else {
            return;
        };
        let Some(field) = frame
            .render_children
            .iter()
            .find(|c| STAR_FIELD.contains(&c.model))
        else {
            return;
        };
        let stars: [Point; 3] = std::array::from_fn(|k| row(field, k));
        let tilt = sky.rows;
        sky.rows = std::array::from_fn(|i| {
            std::array::from_fn(|k| (0..3).map(|j| tilt[i][j] * stars[j][k] as f32).sum::<f32>())
        });
    }

    /// One of the intro's planets, drawn by the flight view's planet drawing at the
    /// place and size on screen the intro gives it, lit from the intro's light.
    fn draw_intro_planet(&mut self, viewer: &ModelViewer, planet: &Planet, light: Point) {
        let Some(worlds) = self.intro_worlds.take() else {
            return;
        };
        if let (Some((mut star, mut disc)), Some(scale)) =
            (worlds.discs(planet.model), model_scale(viewer))
        {
            let travel = unit(light);
            // The radius the drawing gives this world's surface, in flight units.
            if let Some((model, units)) = disc
                .model
                .and_then(|(m, _)| Some((m, viewer.world_units_per_model_unit(m)?)))
            {
                disc.radius = viewer.surface_radius(model) * units / UNITS_PER_FLIGHT_UNIT;
            }
            // The world at its real size, as far off as keeps its size on screen; the
            // eye stays above the ground.
            let away = disc.radius * planet.height.max(LOWEST);
            disc.centre = unit(planet.centre).map(|v| v * away);
            let [right, up] = planet.axes;
            disc.orientation = [right, up, cross(right, up)];
            disc.light = travel;
            star.centre = travel.map(|v| -v * AU / UNITS_PER_FLIGHT_UNIT);
            star.light = travel;
            let camera = Camera {
                position: [0.0; 3],
                axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            };
            self.set_terrain_bodies(
                worlds.nav.current_system_code(),
                &worlds.nav.bodies,
                self.surface_detail,
            );
            let held = std::mem::replace(&mut self.discs, vec![disc, star]);
            self.object_scale = scale;
            self.casters = self
                .discs
                .iter()
                .map(|disc| (camera.point(disc.centre), disc.radius, disc.star))
                .collect();
            self.showcase = true;
            self.in_discs = true;
            let (globes, shells, clouds) = (
                self.orbital_bodies.len(),
                self.atmospheres.len(),
                self.clouds.len(),
            );
            self.globe_only = planet.model == RED_PLANET;
            self.draw_modern_discs(&camera, Some(viewer));
            if std::mem::take(&mut self.globe_only) {
                // The art has a skin for this planet itself: the globe takes it, with
                // the intro's own air and none of Mars's weather.
                for (batch, globe) in &mut self.orbital_bodies[globes..] {
                    globe.colour = RUST;
                    if let Some(Some(pose)) = self.batch_models.get_mut(*batch) {
                        pose.model = RED_PLANET;
                    }
                }
                for (_, shell) in &mut self.atmospheres[shells..] {
                    shell.model = RED_PLANET;
                    shell.rgb = planet.air.unwrap_or(shell.rgb);
                }
                self.clouds.truncate(clouds);
            }
            self.in_discs = false;
            self.showcase = false;
            self.discs = held;
        }
        self.intro_worlds = Some(worlds);
    }
}
