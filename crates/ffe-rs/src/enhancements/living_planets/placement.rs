//! Living planets (`enhancement-25`): the settlements round the player, placed
//! on the real terrain. `ffe_core::settlement` invents them from the system's
//! population band; this keeps each planet's settlements, measures the ground
//! under each once, a little every frame, with the same terrain query the drawn
//! ground comes from, plans each on that ground in the background
//! (`ffe_core::town_plan`), and each frame lists the ones near the player for
//! the renderer.

use super::{Body, Kind, Library, Navigator};
use crate::model_viewer::ModelViewer;
use crate::modern_terrain::{Anchor, Field, RadialSurface, Survey, Taken, SINK};
use crate::original_flight::UNITS_PER_FLIGHT_UNIT;
use ffe_content::VerifiedCache;
use ffe_core::galaxy::Tables;
use ffe_core::planet::{Character, Tier};
use ffe_core::settlement::{self, Built, Climate, Hub, Part, Profile, Settlement, Shape};
use ffe_core::surface::SurfaceTools;
use ffe_core::town_plan::{self, Ground, Plan};
use std::collections::HashMap;
use std::sync::mpsc;
use std::sync::Arc;

/// The farthest a settlement's edge is listed from the player, in millimetres
/// along the surface: 60 km (a tower is still a few pixels).
const RANGE_MM: f64 = 6.0e7;
/// Above this altitude (300 km) nothing is listed; the planet is only a disc.
const ALTITUDE_MM: f64 = 3.0e8;
/// The most ground heights measured in one frame (about 3 ms), so approaching a
/// planet does not stall.
const SAMPLES_PER_FRAME: usize = 200;
/// Each part of a port holds a square of ground this far either side, metres,
/// and the landing field in its middle holds more. The town stands between them
/// and around them.
const PORT_HOLD: f64 = 95.0;
const FIELD_HOLD: f64 = 330.0;
/// The most settlements being planned at once.
const MOST_PLANNING: usize = 2;
/// One settlement near the player, in flight space.
#[derive(Clone)]
pub struct Patch {
    /// The settlement's anchor on the ground, in flight units.
    pub origin: [f64; 3],
    /// East, up and north in flight space (unit vectors).
    pub axes: [[f64; 3]; 3],
    pub built: Arc<Vec<Built>>,
    /// Its paving, roads, aprons, pads and fields, and its standing furniture.
    pub floors: Arc<Vec<crate::modern_floor::Chunk>>,
    /// Its plan, for the traffic and drones.
    pub plan: Arc<Plan>,
    /// How weathered its buildings are, 0 to 1.
    pub grime: f32,
    /// A port's own town, planned round the port's parts.
    pub port: bool,
    pub climate: Climate,
    /// The planet's centre and ground radius in flight units, for the horizon.
    pub planet: ([f64; 3], f64),
    /// The ground measured under it, which the drawn terrain is levelled to.
    pub ground: Arc<Field>,
    /// The ground it has built on, where nothing grows.
    pub taken: Arc<Taken>,
}

enum Site {
    /// Not yet stood on the terrain.
    Wanted,
    /// Its ground is being measured.
    Measuring(Box<Survey>),
    /// It is being planned on its ground.
    Planning(mpsc::Receiver<Site>),
    /// Nothing can be built there.
    Failed,
    Ready(Stood),
}

/// A settlement standing on its measured ground.
struct Stood {
    ground: Arc<Field>,
    built: Arc<Vec<Built>>,
    floors: Arc<Vec<crate::modern_floor::Chunk>>,
    plan: Arc<Plan>,
    taken: Arc<Taken>,
}

struct BodyLife {
    /// The ground's distance from the planet's centre where its starports stand
    /// (millimetres): the terrain's own radius, which lies between the body's
    /// base sphere and its outer radius.
    ground: f64,
    /// Whether `ground` was read off a starport; elsewhere it is only an
    /// estimate, and mountains may stand far above it.
    measured: bool,
    profile: Option<Profile>,
    character: Character,
    settlements: Vec<Settlement>,
    sites: Vec<Site>,
}

/// The settlements of the current system's planets, made as the player nears.
#[derive(Default)]
pub struct PlanetLife {
    system: u32,
    bodies: HashMap<usize, BodyLife>,
    /// A settlement in range has not been stood yet.
    pending: bool,
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// East and north at a point of the sphere with this up, in the frame the up is
/// given in: the same tangent basis everywhere, so a settlement's layout and its
/// samples agree.
fn tangent(up: [f64; 3]) -> ([f64; 3], [f64; 3]) {
    let helper = if up[1].abs() < 0.9 {
        [0.0, 1.0, 0.0]
    } else {
        [1.0, 0.0, 0.0]
    };
    let east = unit(cross(helper, up));
    (east, cross(up, east))
}

fn unit(v: [f64; 3]) -> [f64; 3] {
    let length = dot(v, v).sqrt().max(1e-12);
    v.map(|c| c / length)
}

/// A vector in the planet's frame turned into the system's: `rows` are the
/// planet's, as F1677 turns a surface object's place.
fn to_world(local: [f64; 3], rows: &[[f64; 3]; 3]) -> [f64; 3] {
    std::array::from_fn(|k| (0..3).map(|i| local[i] * rows[i][k]).sum())
}

/// A system-frame vector in the planet's own frame.
fn to_local(world: [f64; 3], rows: &[[f64; 3]; 3]) -> [f64; 3] {
    // The exact inverse of `to_world`: the fixed-point rows are not quite at
    // right angles, and over a planet's radius their transpose misses by a
    // hundred metres and more.
    match crate::model_viewer::invert(*rows) {
        Some(inverse) => {
            std::array::from_fn(|k| (0..3).map(|axis| world[axis] * inverse[axis][k]).sum())
        }
        None => std::array::from_fn(|i| dot(world, rows[i])),
    }
}

/// The ground a port's parts hold, in a settlement's east and north metres.
#[derive(Debug, Clone)]
struct PortGround {
    /// The port's x and z axes as (east, north).
    axes: [[f64; 2]; 2],
    /// Where its parts stand along them.
    stands: Vec<[f64; 2]>,
}

impl PortGround {
    fn holds(&self, at: [f64; 2]) -> bool {
        let local = self.axes.map(|axis| at[0] * axis[0] + at[1] * axis[1]);
        let near =
            |stand: [f64; 2], reach: f64| (0..2).all(|k| (local[k] - stand[k]).abs() < reach);
        near([0.0, 0.0], FIELD_HOLD) || self.stands.iter().any(|&stand| near(stand, PORT_HOLD))
    }
}

/// Plan a settlement on its measured ground and make what is drawn of it, or
/// `Failed` where nothing can stand (open water).
fn stand(
    profile: Profile,
    character: Character,
    settlement: Settlement,
    field: Field,
    port: Option<PortGround>,
) -> Site {
    // Round a port the view lifts everything onto the levelled ground, as the
    // terrain itself is lifted there.
    let surface = |at: [f64; 2]| field.ground(at);
    let plan = {
        let reserved = |at: [f64; 2]| port.as_ref().is_some_and(|port| port.holds(at));
        let ground = Ground {
            height: &surface,
            reserved: &reserved,
            extent: settlement.extent(),
        };
        town_plan::plan(&profile, &character, &settlement, &ground)
    };
    // Modern draws the houses and flats as the bought models where it has them.
    let mut lots = plan.parts.clone();
    let rundown = character.grime + (1.0 - character.wealth) > 0.9;
    let dwellings = crate::modern_props::dwellings(&mut lots, plan.tier, rundown, &plan.routes);
    let (flats, solids): (Vec<_>, Vec<_>) = settlement::build_parts(lots)
        .into_iter()
        .partition(|built| matches!(built.part.shape, Shape::Flat | Shape::Disc));
    let mut taken = Taken::default();
    for built in flats.iter().chain(&solids) {
        taken.mark(&built.part);
    }
    for dwelling in &dwellings {
        taken.mark(&dwelling.part);
    }
    // Nothing grows on the roads, the container yards or at a lamp's foot.
    let mut mark = |at: [f64; 2], size: [f64; 2], yaw: f64| {
        taken.mark(&Part {
            shape: Shape::Flat,
            material: settlement::Material::Asphalt,
            at,
            size: [size[0], 0.1, size[1]],
            yaw,
        });
    };
    for route in &plan.routes {
        for pair in route.points.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let length = (b[0] - a[0]).hypot(b[1] - a[1]);
            mark(
                [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5],
                [length, route.class.width()],
                (b[1] - a[1]).atan2(b[0] - a[0]),
            );
        }
    }
    for container in &plan.containers {
        mark(container.at, [6.1, 2.5], container.yaw);
    }
    for fitting in &plan.fittings {
        let [wide, _, deep] = fitting.kind.size();
        mark(fitting.at, [wide, deep], fitting.yaw);
    }
    let tier = plan.tier;
    let height = surface;
    let mut floors = crate::modern_floor::build(
        flats.iter().map(|built| &built.part),
        profile.climate,
        tier,
        height,
    );
    floors = crate::modern_floor::soiled(floors, character.grime);
    floors.extend(crate::modern_floor::roads(
        &plan.routes,
        &plan.junctions,
        profile.climate,
        tier,
        character.grime,
        height,
    ));
    floors.extend(crate::modern_props::build(
        &plan.lamps,
        &plan.containers,
        &plan.fittings,
        &plan.trees,
        tier == Tier::Advanced,
        height,
    ));
    floors.extend(crate::modern_props::build_dwellings(&dwellings, height));
    // The walls reach down to the drawn ground, which lies just under the paving.
    let built = settlement::fit(solids, |at| surface(at).map(|height| height - SINK));
    if built.is_empty() && floors.is_empty() {
        return Site::Failed;
    }
    Site::Ready(Stood {
        ground: Arc::new(field),
        built: Arc::new(built),
        floors: Arc::new(floors),
        plan: Arc::new(plan),
        taken: Arc::new(taken),
    })
}

/// The solid worlds, by their model slot; the rest are gas giants and stars.
fn solid_world(model: u32) -> bool {
    matches!(model, 118..=133 | 447)
}

/// What kind of place people build on this body, or `None` where there is no
/// ground. Corrosive and dusty thin air, no air and extreme heat or cold all
/// mean sealed domes.
fn world_climate(body: &Body) -> Option<Climate> {
    if !matches!(body.kind, Kind::Planet | Kind::Moon) || !solid_world(body.model) {
        return None;
    }
    let temperature = i32::from(body.temperature);
    let air = body.radius as f64 > body.inner_radius as f64 * 1.002;
    let sealed = !air
        || matches!(body.model, 123 | 124 | 130 | 132 | 133)
        || !(150..=450).contains(&temperature);
    Some(if sealed {
        Climate::Airless
    } else if body.model == 127 {
        Climate::Frozen
    } else {
        settlement::climate(temperature, true)
    })
}

impl Navigator {
    /// The kind of ground round the world nearest `observer` (flight units).
    pub fn ground_climate(&self, observer: [f64; 3]) -> Option<Climate> {
        let range = |body: &Body| -> f64 {
            let to: [f64; 3] = std::array::from_fn(|k| {
                observer[k] * UNITS_PER_FLIGHT_UNIT - body.position[k] as f64
            });
            dot(to, to).sqrt() - body.radius as f64
        };
        self.bodies
            .iter()
            .filter(|body| world_climate(body).is_some())
            .min_by(|a, b| range(a).total_cmp(&range(b)))
            .and_then(world_climate)
    }

    /// The population band (0 to 9) of the current system.
    fn population_band(&self) -> u8 {
        let code = self.entries[self.current].params.code;
        Tables::new(&self.system_tables)
            .map(|tables| tables.market(code).population)
            .map_or(0, |population| population.min(9) as u8)
    }

    /// What the current system's places are like.
    pub fn character(&self) -> Character {
        let code = self.entries[self.current].params.code;
        Tables::new(&self.system_tables).map_or_else(
            |_| Character::default(),
            |tables| {
                let market = tables.market(code);
                Character::new(
                    tables.tech_level(code),
                    market.population.min(9) as u8,
                    &market.stock,
                    market.danger,
                    market.allegiance >> 6,
                )
            },
        )
    }

    /// The ground the parts of the port at `direction` of body `index` hold, in
    /// a settlement's tangent frame there.
    fn port_ground(
        &self,
        viewer: &ModelViewer,
        index: usize,
        direction: [f64; 3],
    ) -> Option<PortGround> {
        let body = &self.bodies[index];
        let (port, at) = self
            .bodies
            .iter()
            .filter(|port| port.kind == Kind::Starport && port.parent == Some(index))
            .map(|port| {
                let relative: [f64; 3] =
                    std::array::from_fn(|k| (port.position[k] - body.position[k]) as f64);
                (port, unit(to_local(relative, &body.orientation)))
            })
            .max_by(|a, b| dot(a.1, direction).total_cmp(&dot(b.1, direction)))?;
        // Only the port the settlement is centred on.
        if dot(at, direction) < 0.999_999 {
            return None;
        }
        let (east, north) = tangent(direction);
        let axes = [0, 2].map(|row| {
            let axis = unit(to_local(port.orientation[row], &body.orientation));
            let on = [dot(axis, east), dot(axis, north)];
            let length = on[0].hypot(on[1]).max(1e-9);
            on.map(|v| v / length)
        });
        let mut stands = crate::modern_station::surface_stands(viewer, port.model, port.seed);
        // A port with no layout of its own still holds its middle.
        if stands.is_empty() {
            stands.push([0.0, 0.0]);
        }
        Some(PortGround { axes, stands })
    }

    /// A planet or moon's life, made on first need.
    fn body_life(&self, index: usize, band: u8) -> BodyLife {
        let body: &Body = &self.bodies[index];
        let mut hubs_at: Vec<f64> = Vec::new();
        let hubs: Vec<Hub> = self
            .bodies
            .iter()
            .filter(|port| {
                port.kind == Kind::Starport && port.open_air && port.parent == Some(index)
            })
            .map(|port| {
                let relative: [f64; 3] =
                    std::array::from_fn(|k| (port.position[k] - body.position[k]) as f64);
                hubs_at.push(dot(relative, relative).sqrt());
                Hub {
                    direction: unit(to_local(relative, &body.orientation)),
                    // The way a ship leaves the port: against its third row (the
                    // docking axis points into the bay), as the launch camera looks.
                    heading: Some(to_local(port.orientation[2], &body.orientation).map(|v| -v)),
                }
            })
            .collect();
        // Without a port to read it from: terrain lies at about nine tenths
        // of the outer radius (`inner_radius` is only its lowest point).
        let measured = !hubs_at.is_empty();
        let ground = if hubs_at.is_empty() {
            (body.radius as f64 * 0.9).max(body.inner_radius as f64)
        } else {
            hubs_at.iter().sum::<f64>() / hubs_at.len() as f64
        };
        // Every solid world of a populated system is settled; one with starports
        // carries the whole population, the others far less.
        let profile = world_climate(body)
            .and_then(|climate| Profile::new(band, !hubs.is_empty(), climate, body.seed));
        let settlements = profile
            .map(|profile| settlement::settlements(&profile, ground as i64, &hubs))
            .unwrap_or_default();
        BodyLife {
            ground,
            measured,
            profile,
            character: self.character(),
            sites: settlements.iter().map(|_| Site::Wanted).collect(),
            settlements,
        }
    }

    /// Whether a settlement in range was still being measured at the last
    /// [`Self::scenery`].
    pub fn scenery_pending(&self) -> bool {
        self.life.pending
    }

    /// The settlements within sight of `observer` (flight units), standing on the
    /// terrain as drawn at this surface `detail`. Quiet when nobody lives on the
    /// planet, or the player is high.
    pub fn scenery(
        &mut self,
        cache: &VerifiedCache,
        viewer: Option<&ModelViewer>,
        observer: [f64; 3],
        detail: i32,
    ) -> Vec<Patch> {
        let code = self.entries[self.current].params.code;
        if self.life.system != code {
            self.life = PlanetLife {
                system: code,
                ..PlanetLife::default()
            };
        }
        self.life.pending = false;
        let mut samples = SAMPLES_PER_FRAME;
        let observer_mm = observer.map(|v| v * UNITS_PER_FLIGHT_UNIT);
        let mut band = None;
        let mut patches = Vec::new();
        for index in 0..self.bodies.len() {
            let body = &self.bodies[index];
            if !matches!(body.kind, Kind::Planet | Kind::Moon) {
                continue;
            }
            let relative: [f64; 3] =
                std::array::from_fn(|k| observer_mm[k] - body.position[k] as f64);
            let distance = dot(relative, relative).sqrt();
            // Out of reach when above the body's outermost radius by the limit.
            if distance - body.radius as f64 > ALTITUDE_MM {
                continue;
            }
            if !self.life.bodies.contains_key(&index) {
                let band = *band.get_or_insert_with(|| self.population_band());
                let made = self.body_life(index, band);
                self.life.bodies.insert(index, made);
            }
            let (position, rows) = {
                let body = &self.bodies[index];
                (body.position, body.orientation)
            };
            let Some(life) = self.life.bodies.get_mut(&index) else {
                continue;
            };
            let radius = life.ground;
            // Well above the ground the planet is only a disc.
            if life.measured && distance - radius > ALTITUDE_MM {
                continue;
            }
            // Only worlds with a sea have water to keep off.
            let model = self.bodies[index].model;
            let sea = model == 127 || crate::modern_world::Kind::from_model(model).temperate();
            let Some(profile) = life.profile else {
                continue;
            };
            let character = life.character;
            let here = unit(to_local(relative, &rows));
            // The settlements within range along the surface, nearest first.
            let mut near: Vec<(usize, f64)> = life
                .settlements
                .iter()
                .enumerate()
                .filter_map(|(k, settlement)| {
                    let arc = dot(here, settlement.direction).clamp(-1.0, 1.0).acos() * radius;
                    (arc - settlement.radius() * 1000.0 < RANGE_MM).then_some((k, arc))
                })
                .collect();
            near.sort_by(|a, b| a.1.total_cmp(&b.1));
            // Take what has been planned since last frame.
            for &(k, _) in &near {
                if let Site::Planning(done) = &life.sites[k] {
                    match done.try_recv() {
                        Ok(site) => life.sites[k] = site,
                        Err(mpsc::TryRecvError::Disconnected) => life.sites[k] = Site::Failed,
                        Err(mpsc::TryRecvError::Empty) => {}
                    }
                }
            }
            let planning = life
                .sites
                .iter()
                .filter(|site| matches!(site, Site::Planning(_)))
                .count();
            // Measure the ground of the nearest unplaced ones, and set at most
            // one a frame to be planned.
            let wanted: Vec<usize> = near
                .iter()
                .map(|(k, _)| *k)
                .filter(|k| matches!(life.sites[*k], Site::Wanted | Site::Measuring(_)))
                .collect();
            let mut set_planning = None;
            if !wanted.is_empty() && samples > 0 && planning < MOST_PLANNING {
                let body = &self.bodies[index];
                let library = Library(cache);
                let tools = cache
                    .asset("base:terrain/tables")
                    .zip(cache.asset("base:terrain/maps"))
                    .map(|(terrain_table, terrain_maps)| SurfaceTools {
                        shapes: &library,
                        terrain_table,
                        terrain_maps,
                        detail,
                    });
                let mut surface = tools
                    .as_ref()
                    .and_then(|tools| RadialSurface::new(body, tools));
                // The ports, in the planet's frame (metres): land is kept round them.
                let ports: Vec<[f64; 3]> = self
                    .bodies
                    .iter()
                    .filter(|port| port.kind == Kind::Starport && port.parent == Some(index))
                    .map(|port| {
                        let relative: [f64; 3] = std::array::from_fn(|k| {
                            (port.position[k] - body.position[k]) as f64 * 0.001
                        });
                        to_local(relative, &body.orientation)
                    })
                    .collect();
                for &k in &wanted {
                    let Some(surface) = surface.as_mut() else {
                        life.sites[k] = Site::Failed;
                        continue;
                    };
                    let settlement = &life.settlements[k];
                    if matches!(life.sites[k], Site::Wanted) {
                        let (east, north) = tangent(settlement.direction);
                        let anchor = Anchor {
                            model: body.model,
                            seed: body.seed,
                            up: settlement.direction,
                            east,
                            north,
                        };
                        let survey = Survey::new(anchor, settlement.extent());
                        life.sites[k] = Site::Measuring(Box::new(survey));
                    }
                    let Site::Measuring(survey) = &mut life.sites[k] else {
                        continue;
                    };
                    let ground = |direction: [f64; 3]| {
                        surface.settled(direction, sea).map(|(radius, land)| {
                            let point = direction.map(|v| v * radius);
                            let kept = crate::modern_terrain::reclaimed(-1.0, point, &ports) > 0.0;
                            (radius, land || kept)
                        })
                    };
                    if !survey.measure(&mut samples, ground) {
                        break;
                    }
                    let Site::Measuring(survey) =
                        std::mem::replace(&mut life.sites[k], Site::Failed)
                    else {
                        continue;
                    };
                    if let Some(field) = survey.finish() {
                        set_planning = Some((k, field));
                        break;
                    }
                }
            }
            if let Some((k, field)) = set_planning {
                let settlement = self.life.bodies[&index].settlements[k];
                let port = viewer
                    .filter(|_| settlement.port)
                    .and_then(|viewer| self.port_ground(viewer, index, settlement.direction));
                let (send, receive) = mpsc::channel();
                std::thread::spawn(move || {
                    let _ = send.send(stand(profile, character, settlement, field, port));
                });
                if let Some(life) = self.life.bodies.get_mut(&index) {
                    life.sites[k] = Site::Planning(receive);
                }
            }
            let Some(life) = self.life.bodies.get(&index) else {
                continue;
            };
            self.life.pending |= near.iter().any(|&(k, _)| {
                matches!(
                    life.sites[k],
                    Site::Wanted | Site::Measuring(_) | Site::Planning(_)
                )
            });
            for (k, _) in near {
                let Site::Ready(stood) = &life.sites[k] else {
                    continue;
                };
                let anchor = stood.ground.anchor();
                let origin_mm: [f64; 3] = {
                    let local = stood.ground.centre().map(|v| v * 1000.0);
                    let turned = to_world(local, &rows);
                    std::array::from_fn(|axis| position[axis] as f64 + turned[axis])
                };
                patches.push(Patch {
                    origin: origin_mm.map(|v| v / UNITS_PER_FLIGHT_UNIT),
                    axes: [anchor.east, anchor.up, anchor.north].map(|v| to_world(v, &rows)),
                    built: Arc::clone(&stood.built),
                    floors: Arc::clone(&stood.floors),
                    plan: Arc::clone(&stood.plan),
                    grime: character.grime,
                    port: life.settlements[k].port,
                    climate: profile.climate,
                    planet: (
                        position.map(|v| v as f64 / UNITS_PER_FLIGHT_UNIT),
                        radius / UNITS_PER_FLIGHT_UNIT,
                    ),
                    ground: Arc::clone(&stood.ground),
                    taken: Arc::clone(&stood.taken),
                });
            }
        }
        patches
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_planet_frame_turns_both_ways() {
        // A quarter turn about the vertical.
        let rows = [[0.0, 0.0, -1.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]];
        let local = [0.3, 0.5, -0.2];
        let back = to_local(to_world(local, &rows), &rows);
        for k in 0..3 {
            assert!((back[k] - local[k]).abs() < 1e-12);
        }
    }
}
