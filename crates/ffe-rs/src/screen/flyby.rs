//! The built-in intro: our own staging of the story of Frontier's opening, for
//! those without Elite II.
//!
//! A credit and the title, an Imperial Courier coming in from space to land at
//! Earth's starport, Eagle fighters attacking it, its escape, a run through a
//! ring station and the fight that follows. It needs no one's game files: the
//! ships, ports, planets, lasers, hyperspace clouds, blasts, engines and
//! undercarriages are First Encounters' own, drawn by the flight view in both
//! graphics engines. The shot order and timing follow the owner's shot list
//! (`docs/notes/frontier-intro-shots.md`); every movement is written in
//! [`shots`], by eye. The credit and title are the lettering of the game's own
//! intro.

mod shots;

use super::*;
use crate::flight::Mode;
use crate::navigation::{Kind, Navigator};
use crate::original_flight::UNITS_PER_FLIGHT_UNIT;
use ffe_content::fe2_intro::UNITS_PER_SECOND;
use ffe_content::VerifiedCache;
use shots::{Effect, Place, Sites, Sizes};
use std::sync::Arc;

type Point = [f64; 3];

/// The start of play whose system is Sol.
const SOL_START: u8 = 2;
/// The ring station the story flies through: the game's own, and the one Modern
/// draws from FFED3D's art in its place.
const CLASSIC_RING: u32 = 73;
const RING_STATION: u32 = 78;
/// The laser the fighters use (equipment code).
const LASER: u8 = 0x88;

pub struct Flyby {
    nav: Navigator,
    cache: Arc<VerifiedCache>,
    earth: usize,
    /// The orbital station of the launcher's posed picture.
    station: usize,
    sites: Sites,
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

/// The direction of the Sun from `at` (flight-unit millimetres), a unit vector.
fn sun_at(nav: &Navigator, at: [i64; 3]) -> Point {
    let star = nav
        .bodies
        .iter()
        .find(|b| b.kind == Kind::Star)
        .map_or([0; 3], |star| star.position);
    unit(std::array::from_fn(|k| (star[k] - at[k]) as f64))
}

/// A station's orientation for the intro: turned so that each of its three axes makes the same
/// angle with the Sun, so whichever way it faces, its hull and its flat sides are all lit (the
/// station's own tilt is not part of the story, only that the fight is in daylight). It is its
/// own transpose, so rows and columns agree.
fn lit_station(sun: Point) -> [[f64; 3]; 3] {
    let diagonal = [1.0 / 3f64.sqrt(); 3];
    let bisector = unit(std::array::from_fn(|k| sun[k] + diagonal[k]));
    std::array::from_fn(|i| {
        std::array::from_fn(|j| 2.0 * bisector[i] * bisector[j] - f64::from(u8::from(i == j)))
    })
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
        // The station the Sun is highest over, so the fight is in daylight.
        let station = nav
            .bodies
            .iter()
            .enumerate()
            .filter(|(_, b)| b.kind == Kind::Station && b.parent == Some(earth))
            .max_by(|a, b| sun_height(a.1.position).total_cmp(&sun_height(b.1.position)))
            .map(|(index, _)| index)
            .ok_or("The built-in intro needs a station over Earth.")?;
        let sites = sites(&nav, earth, port)?;
        Ok(Self {
            nav,
            cache,
            earth,
            station,
            sites,
        })
    }

    /// The length of the intro, in the Elite II intro's time units.
    pub fn length() -> f64 {
        f64::from(shots::LENGTH)
    }
}

/// Earth, the Sun and the landing pad, which the shots are placed against.
fn sites(nav: &Navigator, earth: usize, port: usize) -> Result<Sites, String> {
    let flight = |p: [i64; 3]| -> Point { p.map(|v| v as f64 / UNITS_PER_FLIGHT_UNIT) };
    let planet = &nav.bodies[earth];
    let body = &nav.bodies[port];
    let pad = nav.precise_pad_point(port, 0).unwrap_or(body.position);
    let (centre, origin) = (flight(planet.position), flight(pad));
    let up = unit(std::array::from_fn(|k| origin[k] - centre[k]));
    // East along the port's own first row, level with the ground.
    let row = body.orientation[0];
    let east = unit(std::array::from_fn(|k| row[k] - up[k] * dot(row, up)));
    let sun = sun_at(nav, planet.position);
    Ok(Sites {
        earth: centre,
        radius: crate::navigation::surface_radius(planet, false),
        sun,
        pad: Place {
            origin,
            axes: [east, up, cross(east, up)],
        },
    })
}

/// How far below its centre the Courier's art reaches, in flight units.
const COURIER_ART_UNDERSIDE: f64 = 2.45;

/// The radius of a model in flight units, or `fallback` without the viewer.
fn size(viewer: Option<&ModelViewer>, model: u32, fallback: f64) -> f64 {
    viewer
        .and_then(|viewer| {
            let radius = viewer.find(model)?.radius()?;
            Some(radius / model_scale(viewer)?)
        })
        .unwrap_or(fallback)
}

/// The posed picture: places are to the right, up and ahead of the camera, in
/// flight units.
const STILL_SHIP: Point = [-2.95, -2.95, 23.0];
/// The ship pictured: the Turner Class.
const STILL_MODEL: u32 = 0x2e;
/// The way the ship's nose points, in the same axes, and its roll.
const STILL_HEADING: Point = [0.45, 0.3, 0.84];
const STILL_ROLL: f64 = -0.15;
const STILL_STATION: Point = [-40.0, 49.0, 650.0];
/// The original's station and the plain one Modern shows without its art are far
/// bigger than the art pack's ring, so they stand farther off along the same line
/// of sight.
const STILL_FARTHER_CLASSIC: f64 = 8.5;
const STILL_FARTHER_NO_ART: f64 = 2.0;
const STILL_CLOUD: Point = [305.0, 6.0, 1000.0];
/// Steps of the cloud's size ramp before the picture: far enough to be open and blue.
const STILL_CLOUD_AGE: u32 = 100;
/// How far short of its station the picture is taken from: across, up and ahead.
const STILL_FROM: Point = [136.0, 24.0, 416.0];

/// The posed picture's camera: x across, y away from Earth, z away from the
/// Sun's side, so that the Sun lights what it looks at.
fn still_place(nav: &Navigator, earth: usize, station: usize) -> Place {
    let flight = |i: usize| -> Point {
        nav.bodies[i]
            .position
            .map(|v| v as f64 / UNITS_PER_FLIGHT_UNIT)
    };
    let (station_at, planet) = (flight(station), flight(earth));
    let y = unit(std::array::from_fn(|k| station_at[k] - planet[k]));
    let toward_sun = sun_at(nav, nav.bodies[station].position);
    let z = unit(std::array::from_fn(|k| {
        y[k] * dot(toward_sun, y) - toward_sun[k]
    }));
    let x = cross(y, z);
    let origin = std::array::from_fn(|k| {
        station_at[k] - x[k] * STILL_FROM[0] - y[k] * STILL_FROM[1] - z[k] * STILL_FROM[2]
    });
    Place {
        origin,
        axes: [x, y, z],
    }
}

/// How many 20 ms frames a burst of laser fire strikes the same place.
const STRIKE_STEPS: u32 = 12;

/// What the game's own effects make of what `spawn` adds at `at` (called once for
/// each 20 ms step, with the step's number), `age` seconds on: they are run as
/// flight runs them (`Navigator::tick_effects`), so the sparks, pods and halving
/// of a light ship's blast come out as they do in play.
fn aged(
    viewer: Option<&ModelViewer>,
    at: Point,
    age: f64,
    mut spawn: impl FnMut(&mut ffe_core::npc::Random, [i64; 3], u32) -> Vec<ffe_core::effects::Effect>,
) -> Vec<SystemEffect> {
    let position = at.map(|v| (v * UNITS_PER_FLIGHT_UNIT) as i64);
    // The game's own pair of random words, turned by where it is, so each blast
    // takes a shape of its own and every frame of it agrees.
    let bits = at.map(|v| (v * 64.0) as i64 as u32);
    let mut random = ffe_core::npc::Random::new(
        ffe_core::npc::SHARED_SEED[0] ^ bits[0].wrapping_mul(0x9e37_79b1) ^ bits[2],
        ffe_core::npc::SHARED_SEED[1] ^ bits[1].wrapping_mul(0x85eb_ca6b),
    );
    let mut table = ffe_core::effects::Effects::new();
    for step in 0..=(age / 0.02) as u32 {
        let born = spawn(&mut random, position, step);
        if !born.is_empty() {
            table.push_burst(born);
        }
        table.tick(0.02, 994, position, &mut random);
    }
    table
        .iter()
        .filter(|effect| effect.alive())
        .map(|effect| SystemEffect::from_effect(viewer, effect, UNITS_PER_FLIGHT_UNIT))
        .collect()
}

/// A blast, a strike or a hyperspace cloud of a shot, as the flight view draws them.
fn scripted_effect(viewer: Option<&ModelViewer>, effect: Effect) -> Vec<SystemEffect> {
    let level = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    match effect {
        // F942's burst for a fighter: its own halving by mass, its pods and sparks.
        Effect::Blast { at, age } => aged(viewer, at, age, |random, position, step| {
            if step > 0 {
                return Vec::new();
            }
            let stats = viewer.and_then(|viewer| viewer.ship_stats(shots::EAGLE));
            let cargo = stats.map_or(0, |ship| ship.cargo.max(0) as u16);
            let mut burst = ffe_core::effects::explosion(position, [0.0; 3], cargo, level, random);
            for part in &mut burst {
                part.set_mass(stats.map_or(20, |ship| ship.mass));
            }
            burst
        }),
        // F939's hit particle, one a frame while a laser strikes, as in flight.
        Effect::Strike { at, age } => aged(viewer, at, age, |random, position, step| {
            if step >= STRIKE_STEPS {
                return Vec::new();
            }
            vec![ffe_core::effects::hit(
                position, [0.0; 3], level, 0.0, random,
            )]
        }),
        Effect::Cloud { at, age, orange } => {
            let at = at.map(|v| (v * UNITS_PER_FLIGHT_UNIT) as i64);
            let life = ffe_core::effects::TICS_PER_DAY;
            // The game's cloud where a ship arrives is orange, where it leaves blue.
            let mut cloud = if orange {
                ffe_core::effects::exit_cloud(at, life)
            } else {
                ffe_core::effects::departure_cloud(at, life)
            };
            // One a ship comes out of is shown already open, and blue.
            let age = if orange { age } else { age + 2.0 };
            for _ in 0..(age * 50.0) as u32 {
                cloud.tick(0.02, 994);
            }
            // The shots stand close to their clouds: a smaller one than flight's.
            cloud.shift -= 3;
            vec![SystemEffect::from_effect(
                viewer,
                &cloud,
                UNITS_PER_FLIGHT_UNIT,
            )]
        }
    }
}

/// The moment of the game's own intro whose lettering shows `t` seconds into
/// shot `shot`, and what its slab says.
fn emblem(shot: usize, t: f64, long: f64) -> Option<(u32, Option<&'static [u8]>)> {
    // Seconds of that intro: its slab swings in and stands square, still dark
    // behind its letters, at 3.8; "David Braben's" runs from just after 6 until
    // its second model takes over.
    let (at, slab) = match shot {
        shots::OPENING if (1.5..6.1).contains(&t) => (t + 4.65, None),
        shots::TITLE if t >= 5.0 => {
            let leaving = (t - (long - 0.7)).max(0.0);
            ((t - 5.0).min(3.82) + leaving, Some(&b"FRONTIER"[..]))
        }
        _ => return None,
    };
    let tics = at * 50.0 * f64::from(crate::front_end::TICS_PER_FRAME);
    Some((tics as u32, slab))
}

/// The closing line shown `seconds` into the intro. The original's credits are
/// not repeated: these say what this is.
fn closing(seconds: f64) -> Option<&'static str> {
    match seconds {
        s if s < 192.2 => None,
        s if s < 196.0 => Some("FRONTIER: ELITE II BY DAVID BRABEN"),
        s if s < 199.8 => Some("THIS INTRO IS A NEW STAGING OF ITS STORY"),
        s if s < 203.6 => Some("SHIPS AND SCENERY FROM FIRST ENCOUNTERS"),
        _ => Some("PRESS A KEY TO START"),
    }
}

/// The game's own stations, with the orbital ones turned to catch the light and,
/// in Modern, drawn as the ring the intro was made round.
fn intro_stations(nav: &Navigator, time: u32, modern: bool) -> Vec<SystemStation> {
    let mut stations = SystemStation::all(nav, time);
    for (station, body) in stations.iter_mut().zip(
        nav.bodies
            .iter()
            .filter(|b| matches!(b.kind, Kind::Station | Kind::Starport)),
    ) {
        station.door = 0;
        if body.kind == Kind::Station {
            if modern {
                station.model = RING_STATION;
            }
            station.orientation = lit_station(sun_at(nav, body.position));
        }
    }
    stations
}

impl Screen {
    /// A posed scene for the launcher's pictures: a Turner Class, the intro's
    /// station behind and a ship's hyperspace cloud, all drawn as flight draws them.
    pub fn draw_flyby_still(
        &mut self,
        player: &Flyby,
        viewer: Option<&ModelViewer>,
        art: bool,
    ) -> Result<(), String> {
        let nav = &player.nav;
        // The camera looks with the Sun behind it; places are right, up and ahead of it.
        let picture = still_place(nav, player.earth, player.station);
        let (eye, frame) = (picture.origin, picture.axes);
        let place = |p: Point| -> Point { picture.world(p) };
        let (sin, cos) = STILL_ROLL.sin_cos();
        let forward = unit(picture.direction(STILL_HEADING));
        let side = cross(forward, frame[1]);
        let up: Point = std::array::from_fn(|k| frame[1][k] * cos + side[k] * sin);
        let ship = SystemShip {
            model: STILL_MODEL,
            centre: place(STILL_SHIP),
            axes: axes(forward, up),
            flash: false,
            dead: false,
        };
        let mut stations = intro_stations(nav, 0, self.capture);
        let ours = nav
            .bodies
            .iter()
            .enumerate()
            .filter(|(_, b)| matches!(b.kind, Kind::Station | Kind::Starport))
            .position(|(index, _)| index == player.station);
        if let Some(station) = ours.and_then(|index| stations.get_mut(index)) {
            let far = match (self.capture, art) {
                (false, _) => STILL_FARTHER_CLASSIC,
                (true, false) => STILL_FARTHER_NO_ART,
                (true, true) => 1.0,
            };
            station.centre = place(STILL_STATION.map(|v| v * far));
        }
        let at = place(STILL_CLOUD).map(|v| (v * UNITS_PER_FLIGHT_UNIT) as i64);
        let mut cloud = ffe_core::effects::departure_cloud(at, ffe_core::effects::TICS_PER_DAY);
        for _ in 0..STILL_CLOUD_AGE {
            cloud.tick(0.02, 994);
        }
        let state = Flight {
            mode: Mode::Flight,
            position: eye,
            system_flight: true,
            axes: Some(frame),
            ..Flight::default()
        };
        self.set_terrain_bodies(nav.current_system_code(), &nav.bodies, self.surface_detail);
        self.weather_seconds = 0.0;
        let scene = stage::Stage {
            discs: Disc::all(&nav.bodies, false),
            stations,
            ships: vec![ship],
            effects: vec![SystemEffect::from_effect(
                viewer,
                &cloud,
                UNITS_PER_FLIGHT_UNIT,
            )],
            sun: sun_toward(&nav.bodies, eye),
            ..stage::Stage::default()
        };
        self.draw_staged(scene, &state, viewer);
        Ok(())
    }

    /// Draw the built-in intro `time` units in (see `UNITS_PER_SECOND`).
    pub fn draw_flyby(
        &mut self,
        player: &mut Flyby,
        viewer: Option<&ModelViewer>,
        time: u32,
    ) -> Result<(), String> {
        let time = time % shots::LENGTH;
        let seconds = f64::from(time) / UNITS_PER_SECOND;
        let (shot, t, long) = shots::at(time);
        let ring = if self.capture {
            RING_STATION
        } else {
            CLASSIC_RING
        };
        // Modern's art is a drum with a tall opening each side of a central
        // spar; the game's own station is a wide open ring.
        let gate = if self.capture {
            [0.225, 0.09]
        } else {
            [0.4, 0.3]
        };
        let sizes = Sizes {
            courier: size(viewer, shots::COURIER, 4.0),
            eagle: size(viewer, shots::EAGLE, 3.0),
            freighter: size(viewer, shots::FREIGHTER, 20.0),
            station: size(viewer, ring, 90.0),
            // Classic rests the ship where the game does, its collision radius
            // above the pad. Modern's art reaches lower than that.
            rest: if self.capture {
                COURIER_ART_UNDERSIDE
            } else {
                crate::ships::npc_spec(&player.cache, shots::COURIER).map_or(2.0, |ship| {
                    ship.collision_radius as f64 / UNITS_PER_FLIGHT_UNIT
                })
            },
            gate,
            modern: self.capture,
        };
        let mut cut = shots::cut(shot, t, long, &player.sites, sizes);
        let lettering = emblem(shot, t, long);
        if let Some(viewer) = viewer {
            viewer.set_slab_text(lettering.and_then(|(_, slab)| slab));
        }
        let state = Flight {
            mode: Mode::Flight,
            position: cut.eye,
            system_flight: true,
            axes: Some(cut.frame),
            ticks: (seconds * 50.0) as u64,
            ..Flight::default()
        };
        let nav = &player.nav;
        let discs = Disc::all(&nav.bodies, false);
        let sun = cut.light.or(sun_toward(&nav.bodies, cut.eye));
        let mut stations = if cut.ground {
            intro_stations(nav, time, self.capture)
        } else {
            Vec::new()
        };
        if let Some((centre, orientation)) = cut.station {
            stations.push(SystemStation {
                surface: None,
                model: ring,
                centre,
                orientation,
                speed: 0,
                door: 0,
                tics: time,
                seed: 0,
            });
        }
        let ships: Vec<SystemShip> = cut
            .actors
            .iter()
            .map(|actor| SystemShip {
                model: actor.model,
                centre: actor.centre,
                axes: actor.axes,
                flash: actor.flash,
                dead: false,
            })
            .collect();
        let rigs = cut
            .actors
            .iter()
            .map(|actor| stage::Rig {
                thrust: actor.thrust,
                gear: actor.gear,
            })
            .collect();
        let beams = cut
            .beams
            .iter()
            .map(|&(who, reach)| {
                let ship = &cut.actors[who];
                let mm = reach * UNITS_PER_FLIGHT_UNIT;
                ShipBeam {
                    model: ship.model,
                    centre: ship.centre,
                    axes: ship.axes,
                    code: LASER,
                    length: (mm as u64 >> 7).min(0xfffe) as u16,
                }
            })
            .collect();
        let effects = std::mem::take(&mut cut.effects)
            .into_iter()
            .flat_map(|effect| scripted_effect(viewer, effect))
            .collect();
        self.set_terrain_bodies(nav.current_system_code(), &nav.bodies, self.surface_detail);
        // The ground at the port is fetched ahead of the way down.
        let on_the_way = cut.ground || (4..=5).contains(&shot);
        let planet = &nav.bodies[player.earth];
        let pad: Point = std::array::from_fn(|k| {
            player.sites.pad.origin[k] * UNITS_PER_FLIGHT_UNIT - planet.position[k] as f64
        });
        let terrain_approach = Self::body_local_rows(planet.orientation)
            .filter(|_| on_the_way)
            .map(|rows| {
                let local =
                    rows.map(|axis| axis.into_iter().zip(pad).map(|(a, b)| a * b / 1000.0).sum());
                (planet.model, planet.seed, local)
            });
        // In Modern the settlements round the port.
        let scenery = if self.capture && cut.ground {
            player
                .nav
                .scenery(&player.cache, viewer, cut.eye, self.surface_detail)
        } else {
            Vec::new()
        };
        self.weather_seconds = seconds;
        // A cut away from the port leaves its haze behind.
        if !cut.ground {
            self.surface_sky = None;
        }
        let scene = stage::Stage {
            discs,
            stations,
            ships,
            rigs,
            beams,
            effects,
            scenery,
            sun,
            terrain_approach,
            // Rain and cloud would hide what the shots are there to show.
            clear_weather: true,
            emblem: lettering.map(|(tics, _)| tics),
            ..stage::Stage::default()
        };
        self.draw_staged(scene, &state, viewer);
        if let Some(viewer) = viewer {
            viewer.set_slab_text(None);
        }
        // The intro has no console: black below the view, as Frontier's has.
        self.frame[320 * VIEW_HEIGHT..].fill(0);
        self.modern_dashboard = None;
        self.text_layer = Default::default();
        if let Some(line) = closing(seconds) {
            let x = 160usize.saturating_sub(self.text_width(line) / 2);
            self.text_value_rows(x, 146, line.as_bytes(), 0x00ff_ffff, 0, 200);
        }
        self.present();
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
