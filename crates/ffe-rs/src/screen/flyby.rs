//! The built-in intro: a flight in from deep space to Earth's starport.
//!
//! It needs no one's game files. The camera follows a ship (First Encounters'
//! model 56) down on a path of its own, drawn by the flight view with the
//! system's real planets, Sun, starport and, in Modern, the settlements and
//! ground on the way in. Nothing in it comes from Frontier: Elite II.

use super::*;
use crate::flight::Mode;
use crate::navigation::{Kind, Navigator};
use crate::original_flight::UNITS_PER_FLIGHT_UNIT;
use ffe_content::fe2_intro::UNITS_PER_SECOND;
use ffe_content::VerifiedCache;
use std::sync::Arc;

type Point = [f64; 3];

/// The start of play whose system is Sol.
const SOL_START: u8 = 2;
/// How long the flight lasts before it begins again, seconds.
pub const SECONDS: f64 = 72.0;
/// The ship that is followed.
const SHIP: u32 = 56;
/// The ship's place before the camera, metres ahead and below.
const AHEAD_M: f64 = 170.0;
const BELOW_M: f64 = 24.0;
/// First Encounters' flight unit in metres.
const METRES: f64 = 9.7;
/// The height over the port at the end, and the start's range in planet radii.
const END_HEIGHT_M: f64 = 450.0;
const START_RADII: f64 = 9.0;

pub struct Flyby {
    nav: Navigator,
    cache: Arc<VerifiedCache>,
    earth: usize,
    port: usize,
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
    v.map(|x| x / length)
}

fn mix(a: Point, b: Point, t: f64) -> Point {
    std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t)
}

/// Axes (right, up, forward) looking along `forward`, `up` the roll reference.
fn axes(forward: Point, up: Point) -> [Point; 3] {
    let forward = unit(forward);
    let right = unit(cross(up, forward));
    [right, cross(forward, right), forward]
}

fn smooth(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl Flyby {
    pub fn new(cache: Arc<VerifiedCache>) -> Result<Self, String> {
        let nav = Navigator::new_game(&cache, SOL_START)?;
        let earth = nav
            .bodies
            .iter()
            .position(|b| b.kind == Kind::Planet && b.name == "Earth")
            .ok_or("The built-in intro needs Earth.")?;
        let sun = nav
            .bodies
            .iter()
            .find(|b| b.kind == Kind::Star)
            .ok_or("The built-in intro needs the Sun.")?
            .position;
        // The open-air starport on Earth with the Sun highest over it.
        let centre = nav.bodies[earth].position;
        let sun_height = |at: [i64; 3]| {
            let out = unit(std::array::from_fn(|k| (at[k] - centre[k]) as f64));
            let to_sun = unit(std::array::from_fn(|k| (sun[k] - at[k]) as f64));
            dot(out, to_sun)
        };
        let port = nav
            .bodies
            .iter()
            .enumerate()
            .filter(|(_, b)| b.kind == Kind::Starport && b.open_air && b.parent == Some(earth))
            .max_by(|a, b| sun_height(a.1.position).total_cmp(&sun_height(b.1.position)))
            .map(|(index, _)| index)
            .ok_or("The built-in intro needs a starport on Earth.")?;
        Ok(Self {
            nav,
            cache,
            earth,
            port,
        })
    }

    /// The length of the flight, in the Elite II intro's time units.
    pub fn length() -> f64 {
        SECONDS * UNITS_PER_SECOND
    }

    /// The camera and the ship it follows at `seconds` into the flight: from
    /// far out over the day side, down in a long curve to a low run at the port.
    fn pose(&self, seconds: f64) -> (Point, [Point; 3], Point) {
        let planet = &self.nav.bodies[self.earth];
        let port = &self.nav.bodies[self.port];
        let radius = crate::navigation::surface_radius(planet, false);
        let centre: Point = planet.position.map(|v| v as f64 / UNITS_PER_FLIGHT_UNIT);
        let at: Point = port.position.map(|v| v as f64 / UNITS_PER_FLIGHT_UNIT);
        let up = unit(std::array::from_fn(|k| at[k] - centre[k]));
        // The way the approach comes from: along the ground, away from the
        // port, turned a quarter round the planet's pole.
        let pole: Point = std::array::from_fn(|k| planet.orientation[1][k]);
        let side = unit(cross(pole, up));
        let s = (seconds / SECONDS).clamp(0.0, 1.0);
        let end = END_HEIGHT_M / METRES;
        // Height over the port: from far out to the low run, geometrically.
        let start = radius * START_RADII;
        let height = start * (end / start).powf(smooth(s * 1.08));
        // Standing off along the ground, closing as the height falls.
        let stand_off = (height * 0.9).min(radius * 2.0).max(1_800.0 / METRES);
        let back = unit(mix(side, up, 0.0));
        let position: Point = std::array::from_fn(|k| at[k] + up[k] * height - back[k] * stand_off);
        // Look at the port, a little above it, leading it by the ship's run.
        let aim: Point = std::array::from_fn(|k| at[k] + up[k] * 30.0 / METRES);
        let forward = unit(std::array::from_fn(|k| aim[k] - position[k]));
        // A slow roll through the space leg, levelling again by the approach, so
        // the stars drift across the view instead of hanging still.
        let roll = 1.4 * smooth(seconds / 30.0) * (1.0 - smooth((seconds - 30.0) / 25.0));
        let (sin, cos) = roll.sin_cos();
        let turned = cross(forward, up);
        let tilted: Point = std::array::from_fn(|k| up[k] * cos + turned[k] * sin);
        let frame = axes(forward, tilted);
        // The ship flies ahead and a little below the camera.
        let ship: Point = std::array::from_fn(|k| {
            position[k] + frame[2][k] * AHEAD_M / METRES - frame[1][k] * BELOW_M / METRES
        });
        (position, frame, ship)
    }
}

impl Screen {
    /// Draw the built-in intro `time` units in (see `UNITS_PER_SECOND`).
    pub fn draw_flyby(
        &mut self,
        player: &mut Flyby,
        viewer: Option<&ModelViewer>,
        time: u32,
    ) -> Result<(), String> {
        let seconds = (f64::from(time) / UNITS_PER_SECOND) % SECONDS;
        let (position, frame, ship) = player.pose(seconds);
        // The speed the camera moves at, which sets the streaks of dust past it.
        let (before, _, _) = player.pose((seconds - 0.1).max(0.0));
        let (after, _, _) = player.pose((seconds + 0.1).min(SECONDS));
        let velocity: Point = std::array::from_fn(|k| (after[k] - before[k]) / 0.2);
        let nav = &player.nav;
        let state = Flight {
            mode: Mode::Flight,
            position,
            velocity,
            system_flight: true,
            axes: Some(frame),
            ..Flight::default()
        };
        self.discs = nav
            .bodies
            .iter()
            .filter(|b| matches!(b.kind, Kind::Star | Kind::Planet | Kind::Moon))
            .map(|b| {
                let length = b.position.iter().map(|v| (*v as f64).powi(2)).sum::<f64>();
                Disc {
                    system_type: Some(b.system_type),
                    centre: b.position.map(|v| v as f64 / UNITS_PER_FLIGHT_UNIT),
                    radius: crate::navigation::surface_radius(b, false),
                    light: b.position.map(|v| (v as f64) / length.sqrt().max(1.0)),
                    colours: match b.kind {
                        Kind::Star => (17, 17),
                        Kind::Planet => (12, 4),
                        _ => (10, 3),
                    },
                    star: b.kind == Kind::Star,
                    temperature: u16::try_from(b.temperature)
                        .ok()
                        .filter(|t| *t > 0 && (b.kind != Kind::Star || *t >= 1000)),
                    model: Some((b.model, b.seed)),
                    orientation: b.orientation,
                }
            })
            .collect();
        self.stations = nav
            .bodies
            .iter()
            .filter(|b| matches!(b.kind, Kind::Station | Kind::Starport))
            .map(|b| SystemStation {
                model: b.model,
                centre: b.position.map(|v| v as f64 / UNITS_PER_FLIGHT_UNIT),
                orientation: b.orientation,
                speed: b.spin,
                door: 0,
                tics: time,
                seed: b.seed,
                surface: None,
            })
            .collect();
        self.ships = vec![SystemShip {
            model: SHIP,
            centre: ship,
            axes: frame,
            flash: false,
            dead: false,
        }];
        self.sun = nav
            .bodies
            .iter()
            .find(|b| b.kind == Kind::Star)
            .map(|star| {
                unit(std::array::from_fn(|k| {
                    star.position[k] as f64 / UNITS_PER_FLIGHT_UNIT - position[k]
                }))
            });
        self.set_terrain_bodies(nav.current_system_code(), &nav.bodies, self.surface_detail);
        self.showcase = true;
        // The ground under the port is fetched ahead of the descent.
        let planet = &nav.bodies[player.earth];
        let port = &nav.bodies[player.port];
        let relative: Point =
            std::array::from_fn(|k| (port.position[k] - planet.position[k]) as f64 / 1000.0);
        self.terrain_approach = Self::body_local_rows(planet.orientation).map(|rows| {
            (
                planet.model,
                planet.seed,
                rows.map(|axis| axis.into_iter().zip(relative).map(|(a, b)| a * b).sum()),
            )
        });
        // In Modern the settlements and ground on the way in.
        self.scenery = if self.capture {
            player
                .nav
                .scenery(&player.cache, viewer, position, self.surface_detail)
        } else {
            Vec::new()
        };
        self.weather_seconds = seconds;
        // Modern's own weather and clouds, as in flight.
        self.draw(&state, ViewState::default(), viewer, true, "");
        self.discs.clear();
        self.stations.clear();
        self.ships.clear();
        self.scenery.clear();
        self.sun = None;
        self.showcase = false;
        self.terrain_approach = None;
        self.dust_visible = true;
        Ok(())
    }
}

/// The intro shown in place of the game's own: the player's Elite II, or the
/// built-in flight when that is not there.
pub enum Showcase {
    EliteIi(Box<EliteIi>),
    Flyby(Box<Flyby>),
}

impl Showcase {
    /// How long it runs before it begins again, in its time units.
    pub fn length(&self) -> f64 {
        match self {
            Showcase::EliteIi(_) => f64::from(ffe_content::fe2_intro::length()),
            Showcase::Flyby(_) => Flyby::length(),
        }
    }
}

impl Screen {
    /// Draw `showcase` `time` units in. `viewer` is the game's own model viewer.
    pub fn draw_showcase(
        &mut self,
        showcase: &mut Showcase,
        viewer: Option<&ModelViewer>,
        time: u32,
    ) -> Result<(), String> {
        match showcase {
            Showcase::EliteIi(player) => self.draw_elite_ii(player, time),
            Showcase::Flyby(player) => self.draw_flyby(player, viewer, time),
        }
    }
}
