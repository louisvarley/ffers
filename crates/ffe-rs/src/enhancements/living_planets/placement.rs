//! Living planets (`enhancement-25`): the settlements round the player, placed
//! on the real terrain. `ffe_core::settlement` invents them from the system's
//! population band; this keeps each planet's settlements, measures the ground
//! under each once with the same terrain query the drawn ground comes from and
//! plans each on that ground (`ffe_core::town_plan`), both in the background,
//! and each frame lists the ones near the player for the renderer.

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
/// A port with no layout of its own still holds its middle, this far either
/// side, metres.
const FIELD_HOLD: f64 = 230.0;

/// The most settlements being measured and planned at once: two cores are left
/// to the game. One height can take 2 ms (on Earth), a settlement thousands.
fn most_planning() -> usize {
    std::thread::available_parallelism()
        .map_or(2, |cores| cores.get().saturating_sub(2).clamp(2, 6))
}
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
    pub polluted: bool,
    /// What lies loose on its ground, whatever its climate says.
    pub cover: crate::modern_zones::Cover,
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
    /// Its ground is being measured and it is being planned on it.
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
    /// Modern is drawing, which raises a port's deck: domed colonies keep off it.
    raised_decks: bool,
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

/// The ground a port holds, in a settlement's east and north metres: its hall,
/// buildings and pads. The town is planned round and between them.
#[derive(Debug, Clone)]
struct PortGround {
    /// Where the port's origin lies from the settlement's anchor (east, north).
    origin: [f64; 2],
    /// The port's x and z axes as (east, north).
    axes: [[f64; 2]; 2],
    /// Rectangles along those axes, low and high corners.
    held: Vec<[[f64; 2]; 2]>,
    /// The docking bays the port's own model draws no landing place at, which
    /// the town equips with pads and hangars.
    /// Port-local z at the rearmost bay of Sirocco Station, in metres.
    dome_limit: Option<f64>,
}

impl PortGround {
    fn local(&self, at: [f64; 2]) -> [f64; 2] {
        let at = [at[0] - self.origin[0], at[1] - self.origin[1]];
        self.axes.map(|axis| at[0] * axis[0] + at[1] * axis[1])
    }

    fn holds(&self, at: [f64; 2]) -> bool {
        let local = self.local(at);
        self.held
            .iter()
            .any(|[low, high]| (0..2).all(|k| local[k] > low[k] && local[k] < high[k]))
    }
}

/// What a town puts up and plants, with the insides of its domes furnished.
struct Interior {
    lamps: Vec<town_plan::Lamp>,
    trees: Vec<town_plan::Tree>,
    fittings: Vec<town_plan::Fitting>,
    /// Planting beds, laid with the dome floors.
    beds: Vec<Part>,
}

/// Furnish the domes: gardens and lamps among the homes, and a lone great tank
/// broken into a cluster that reads at its true size.
fn interior(
    domes: &[([f64; 2], f64)],
    solids: &[settlement::Built],
    dwellings: &[crate::modern_props::Dwelling],
    plan: &town_plan::Plan,
) -> Interior {
    use town_plan::FittingKind as Kind;
    /// The distance between garden spots, metres.
    const GRID: f64 = 6.5;
    let mut made = Interior {
        lamps: plan.lamps.clone(),
        trees: plan.trees.clone(),
        fittings: Vec::with_capacity(plan.fittings.len()),
        beds: Vec::new(),
    };
    for fitting in &plan.fittings {
        if fitting.kind != Kind::LargeTank || !crate::modern_floor::indoors(domes, fitting.at) {
            made.fittings.push(*fitting);
            continue;
        }
        for (x, z) in [(-2.4, -2.4), (2.4, -2.4), (-2.4, 2.4), (2.4, 2.4)] {
            made.fittings.push(town_plan::Fitting {
                at: [fitting.at[0] + x, fitting.at[1] + z],
                kind: Kind::UprightTank,
                ..*fitting
            });
        }
    }
    // What already stands in a dome, and how far round it to leave clear.
    let standing: Vec<([f64; 2], f64)> = solids
        .iter()
        .map(|built| &built.part)
        .filter(|part| !matches!(part.shape, Shape::Dome | Shape::Tube))
        .chain(dwellings.iter().map(|dwelling| &dwelling.part))
        .map(|part| (part.at, part.size[0].max(part.size[2]) * 0.55 + 1.2))
        .chain(made.fittings.iter().map(|fitting| {
            let [wide, _, deep] = fitting.kind.size();
            (fitting.at, wide.max(deep) * 0.55 + 1.2)
        }))
        .chain(plan.containers.iter().map(|container| (container.at, 4.0)))
        .collect();
    for &(middle, radius) in domes {
        // Only the domes people live in are planted.
        let lived = dwellings
            .iter()
            .any(|dwelling| crate::modern_floor::indoors(&[(middle, radius)], dwelling.part.at));
        if !lived {
            continue;
        }
        let across = (radius / GRID) as i32;
        for i in -across..=across {
            for j in -across..=across {
                let at = [
                    middle[0] + f64::from(i) * GRID,
                    middle[1] + f64::from(j) * GRID,
                ];
                let out = (at[0] - middle[0]).hypot(at[1] - middle[1]);
                if out > radius * 0.86
                    || standing
                        .iter()
                        .any(|&(other, clear)| (at[0] - other[0]).hypot(at[1] - other[1]) < clear)
                {
                    continue;
                }
                let pick = (at[0] * 7.31 + at[1] * 3.77).abs() as u64 % 20;
                // As much of the tree as the glass above it allows.
                let room = radius * 2.0 * 0.42 * (1.0 - (out / radius).powi(2)).sqrt() - 1.0;
                if pick < 11 && room > 3.0 {
                    made.trees.push(town_plan::Tree {
                        at,
                        height: (3.4 + f64::from(pick as u32) * 0.25).min(room),
                        kind: (pick % 3) as u8,
                    });
                    made.beds.push(Part {
                        shape: Shape::Disc,
                        material: settlement::Material::Field(3),
                        at,
                        size: [4.6, 0.1, 4.6],
                        yaw: 0.0,
                    });
                } else if pick >= 17 {
                    made.lamps.push(town_plan::Lamp {
                        at,
                        yaw: 0.0,
                        tall: false,
                    });
                }
            }
        }
    }
    made
}

/// Where the walls of a town stand on the ground, for what banks up there.
fn footings(
    solids: &[settlement::Built],
    dwellings: &[crate::modern_props::Dwelling],
    plan: &town_plan::Plan,
    domes: &[([f64; 2], f64)],
) -> Vec<crate::modern_floor::Footing> {
    use crate::modern_floor::Footing;
    use town_plan::FittingKind as Kind;
    let part = |part: &Part| {
        let round = matches!(part.shape, Shape::Dome | Shape::Disc);
        // A dome's footing stands a little outside its glass.
        let wider = if part.shape == Shape::Dome { 0.7 } else { 0.0 };
        Footing {
            at: part.at,
            half: [
                part.size[0] * 0.5 + wider,
                if round {
                    part.size[0] * 0.5 + wider
                } else {
                    part.size[2] * 0.5
                },
            ],
            yaw: part.yaw,
            round,
        }
    };
    // Small things stand clear of the drifts: only walls hold them.
    let mut found: Vec<Footing> = solids
        .iter()
        .map(|built| &built.part)
        .chain(dwellings.iter().map(|dwelling| &dwelling.part))
        .filter(|part| part.size[0].min(part.size[2]) >= 3.5)
        // Domes bank up outside; what stands within one stays clear.
        .filter(|part| part.shape == Shape::Dome || !crate::modern_floor::indoors(domes, part.at))
        .map(part)
        .collect();
    for fitting in &plan.fittings {
        let [wide, high, deep] = fitting.kind.size();
        // Open frames and masts let the wind through.
        let walled = !matches!(
            fitting.kind,
            Kind::Solar | Kind::SolarLong | Kind::Billboard | Kind::LandingZone | Kind::Gateway
        );
        let indoors = crate::modern_floor::indoors(domes, fitting.at);
        if walled && !indoors && wide.min(deep) >= 3.5 && high >= 2.0 {
            found.push(Footing {
                at: fitting.at,
                half: [wide * 0.42, deep * 0.42],
                yaw: fitting.yaw,
                round: false,
            });
        }
    }
    found
}

/// Plan a settlement on its measured ground and make what is drawn of it, or
/// `Failed` where nothing can stand (open water).
fn stand(
    profile: Profile,
    character: Character,
    settlement: Settlement,
    field: Field,
    port: Option<PortGround>,
    (cover, tint): (crate::modern_zones::Cover, [f32; 3]),
) -> Site {
    // Round a port the view lifts everything onto the levelled ground, as the
    // terrain itself is lifted there.
    let surface = |at: [f64; 2]| field.ground(at);
    let plan = {
        let reserved = |at: [f64; 2]| {
            port.as_ref().is_some_and(|port| {
                port.holds(at)
                    || port
                        .dome_limit
                        .is_some_and(|limit| port.local(at)[1] >= limit)
            })
        };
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
    if let Some(port) = &port {
        taken.mark_where(settlement.extent(), |at| port.holds(at));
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
    // Sealed ground: no snow or dust lies under a dome's glass.
    let domes: Vec<([f64; 2], f64)> = solids
        .iter()
        .filter(|built| {
            built.part.shape == Shape::Dome && built.part.material == settlement::Material::Glass
        })
        .map(|built| (built.part.at, built.part.size[0] * 0.5))
        .collect();
    let (sealed, open): (Vec<&Part>, Vec<&Part>) = flats
        .iter()
        .map(|built| &built.part)
        // An apron wider than its dome lies out in the weather.
        .partition(|part| {
            domes.iter().any(|&dome| {
                crate::modern_floor::indoors(&[dome], part.at)
                    && part.size[0].max(part.size[2]) * 0.5 <= dome.1 + 0.5
            })
        });
    let mut floors = crate::modern_floor::build(open.into_iter(), profile.climate, tier, height);
    floors = crate::modern_floor::soiled(floors, character.grime);
    floors.extend(crate::modern_floor::roads(
        &plan.routes,
        &plan.junctions,
        profile.climate,
        tier,
        character.grime,
        height,
    ));
    let mut indoor = interior(&domes, &solids, &dwellings, &plan);
    // Exclude hardstanding. Garden beds are produced separately by interior().
    let beds = &indoor.beds;
    indoor.trees.retain(|tree| {
        beds.iter().any(|bed| bed.at == tree.at)
            || !flats.iter().any(|built| {
                let part = &built.part;
                if !matches!(
                    part.material,
                    settlement::Material::Concrete | settlement::Material::Tarmac
                ) {
                    return false;
                }
                let [x, z] = std::array::from_fn(|axis| tree.at[axis] - part.at[axis]);
                let (sin, cos) = part.yaw.sin_cos();
                let dx = x * cos - z * sin;
                let dz = x * sin + z * cos;
                if part.shape == Shape::Disc {
                    (dx / part.size[0]).hypot(dz / part.size[2]) <= 0.5
                } else {
                    dx.abs() <= part.size[0] * 0.5 && dz.abs() <= part.size[2] * 0.5
                }
            })
    });
    if profile.climate == Climate::Airless {
        indoor
            .trees
            .retain(|tree| crate::modern_floor::indoors(&domes, tree.at));
    }
    floors.extend(crate::modern_props::build(
        &indoor.lamps,
        &plan.containers,
        &indoor.fittings,
        &crate::modern_props::flares(&plan.parts, &indoor.fittings, profile.polluted),
        &indoor.trees,
        tier == Tier::Advanced,
        profile.seed,
        height,
    ));
    floors.extend(crate::modern_props::build_dwellings(&dwellings, height));
    // Light on the ground only under the lamps that stand.
    floors.extend(crate::modern_floor::lamplight(
        indoor.lamps.iter().map(|lamp| (lamp.at, lamp.tall)),
        profile.climate,
        tier,
        height,
    ));
    floors = crate::modern_floor::drifted(floors, cover as u8);
    // After the drifting, so what is under a dome stays clean, and each has a
    // floor of its own over the land.
    let swept: Vec<Part> = domes
        .iter()
        .map(|&(at, radius)| Part {
            shape: Shape::Disc,
            material: settlement::Material::Concrete,
            at,
            size: [radius * 2.0, 0.1, radius * 2.0],
            yaw: 0.0,
        })
        .collect();
    floors.extend(crate::modern_floor::build(
        swept.iter().chain(sealed),
        profile.climate,
        tier,
        height,
    ));
    // A bed of planting under each tree, laid over the dome's floor.
    floors.extend(crate::modern_floor::build(
        indoor.beds.iter(),
        profile.climate,
        tier,
        |at| height(at).map(|h| h + 0.18),
    ));
    floors.extend(crate::modern_floor::banks(
        &footings(&solids, &dwellings, &plan, &domes),
        crate::modern_floor::Heaps {
            cover: cover as u8,
            colour: tint,
            domes: &domes,
        },
        profile.climate,
        tier,
        height,
        |[x, y, z]| field.point(x, y, z),
    ));
    // Footpaths and wheel ruts, just over the ground and under every paving.
    floors.extend(crate::modern_tracks::build(
        solids
            .iter()
            .map(|built| &built.part)
            .chain(dwellings.iter().map(|dwelling| &dwelling.part)),
        &plan.routes,
        cover,
        crate::modern_floor::plain_slot(profile.climate, tier),
        |at| surface(at).map(|height| height + 0.03),
        |at| port.as_ref().is_some_and(|port| port.holds(at)),
    ));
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
        || matches!(body.model, 118..=124 | 130 | 132 | 133)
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
    pub fn population_band(&self) -> u8 {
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

    /// Whether Modern draws the settlements. Its domed colonies are planned clear
    /// of a port's raised deck; Classic's plan is as it was. A change plans afresh.
    pub fn set_raised_decks(&mut self, raised: bool) {
        if self.life.raised_decks != raised {
            self.life = PlanetLife {
                raised_decks: raised,
                ..PlanetLife::default()
            };
        }
    }

    /// The ground the parts of the port at `direction` of body `index` hold, in
    /// a settlement's tangent frame there.
    fn port_ground(
        &self,
        index: usize,
        direction: [f64; 3],
        viewer: &crate::model_viewer::ModelViewer,
    ) -> Option<PortGround> {
        let body = &self.bodies[index];
        let (port_index, port, at) = self
            .bodies
            .iter()
            .enumerate()
            .filter(|(_, port)| port.kind == Kind::Starport && port.parent == Some(index))
            .map(|(port_index, port)| {
                let relative: [f64; 3] =
                    std::array::from_fn(|k| (port.position[k] - body.position[k]) as f64);
                (
                    port_index,
                    port,
                    unit(to_local(relative, &body.orientation)),
                )
            })
            .max_by(|a, b| dot(a.2, direction).total_cmp(&dot(b.2, direction)))?;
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
        let across = |vector: [f64; 3]| [dot(vector, east), dot(vector, north)];
        let port_at: [f64; 3] = to_local(
            std::array::from_fn(|k| (port.position[k] - body.position[k]) as f64 / 1000.0),
            &body.orientation,
        );
        let origin = across(port_at);
        // The pads in the port's own frame, metres: the same points the port
        // draws its landing places at, and the bays whose furniture the town lays.
        let mut pads: Vec<[f64; 2]> = Vec::new();
        for bay in 0..=port.bays {
            let Some(pad) = self.precise_pad_point(port_index, bay) else {
                continue;
            };
            let pad_at = to_local(
                std::array::from_fn(|k| (pad[k] - body.position[k]) as f64 / 1000.0),
                &body.orientation,
            );
            let at = across(pad_at);
            let from_port = [at[0] - origin[0], at[1] - origin[1]];
            pads.push(axes.map(|axis| from_port[0] * axis[0] + from_port[1] * axis[1]));
        }
        let character = self.character();
        let landmark = crate::modern_station::earth_landmark(self.system_name(), &port.name);
        let mut excluded = crate::modern_station::dome_holds(viewer, port.model, port.seed);
        excluded.extend(landmark.map(|(_, lot)| crate::modern_station::landmark_hold(lot)));
        let planned = ffe_core::port_plan::plan_around(
            &ffe_core::port_plan::Profile {
                seed: port.seed,
                band: self.population_band(),
                character: &character,
                tier: character.tier(),
                airless: world_climate(body) == Some(Climate::Airless),
                pads: &pads,
            },
            &excluded,
        );
        let authored = crate::modern_station::keeps_authored_skyline(&port.name);
        let mut held = if pads.is_empty() {
            Vec::new()
        } else {
            planned.holds
        };
        if !pads.is_empty() && (authored || port.name == "Sirocco Station") {
            held.extend(crate::modern_station::surface_holds(
                viewer, port.model, port.seed, true, authored,
            ));
        }
        if pads.is_empty() || world_climate(body) == Some(Climate::Airless) {
            let radius = if pads.is_empty() {
                let (radius, _) = crate::modern_station::crater_services(port.seed);
                held.extend(crate::modern_station::crater_dome_holds(
                    viewer, port.model, port.seed, radius,
                ));
                radius
            } else {
                ffe_core::port_plan::site_radius(&held)
            };
            let limit = radius * 1.93;
            held.push([[-limit; 2], [limit; 2]]);
        }
        if let Some((_, lot)) = landmark.filter(|_| pads.is_empty()) {
            held.push(crate::modern_station::landmark_hold(lot));
        }
        if held.is_empty() {
            held.push([[-FIELD_HOLD; 2], [FIELD_HOLD; 2]]);
        }
        // Leave Sirocco's original two-domed view open from the pads. The
        // sealed settlement planner checks the entire rim against this limit.
        let dome_limit = if port.name == "Sirocco Station" {
            pads.iter().map(|pad| pad[1]).reduce(f64::min)
        } else {
            None
        };
        Some(PortGround {
            origin,
            axes,
            held,
            dome_limit,
        })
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
            .and_then(|climate| Profile::new(band, !hubs.is_empty(), climate, body.seed))
            .map(|profile| Profile {
                // The kinds drawn with seas and green land, warm ones too.
                green: crate::modern_world::Kind::from_model(body.model).temperate()
                    && !matches!(profile.climate, Climate::Airless | Climate::Frozen),
                polluted: body.polluted || body.model == 447,
                ..profile
            });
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
        cache: &Arc<VerifiedCache>,
        viewer: Option<&ModelViewer>,
        observer: [f64; 3],
        detail: i32,
    ) -> Vec<Patch> {
        let code = self.entries[self.current].params.code;
        if self.life.system != code {
            self.life = PlanetLife {
                system: code,
                raised_decks: self.life.raised_decks,
                ..PlanetLife::default()
            };
        }
        self.life.pending = false;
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
            // What lies loose on the ground at a place on this world.
            let world = crate::modern_terrain::world_of(body);
            let cover_at = move |direction: [f64; 3]| {
                let ground = world.ground(direction.map(|v| v as f32));
                (ground.cover, ground.colour)
            };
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
            // Set the nearest unplaced ones to be measured and planned.
            let wanted: Vec<usize> = near
                .iter()
                .map(|(k, _)| *k)
                .filter(|&k| matches!(life.sites[k], Site::Wanted))
                .take(most_planning().saturating_sub(planning))
                .collect();
            for k in wanted {
                let settlement = self.life.bodies[&index].settlements[k];
                let port = viewer.filter(|_| settlement.port).and_then(|viewer| {
                    // Only domes: a town's houses are planned between the parts.
                    self.port_ground(index, settlement.direction, viewer)
                });
                let body = self.bodies[index].clone();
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
                let cache = Arc::clone(cache);
                let cover = cover_at(settlement.direction);
                let (send, receive) = mpsc::channel();
                std::thread::spawn(move || {
                    let field = measure(&cache, &body, &settlement, &ports, detail, sea);
                    let site = field.map_or(Site::Failed, |field| {
                        stand(profile, character, settlement, field, port, cover)
                    });
                    let _ = send.send(site);
                });
                if let Some(life) = self.life.bodies.get_mut(&index) {
                    life.sites[k] = Site::Planning(receive);
                }
            }
            let Some(life) = self.life.bodies.get(&index) else {
                continue;
            };
            self.life.pending |= near
                .iter()
                .any(|&(k, _)| matches!(life.sites[k], Site::Wanted | Site::Planning(_)));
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
                    polluted: profile.polluted,
                    cover: cover_at(life.settlements[k].direction).0,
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

/// The ground under `settlement`: its heights, from the same query the drawn
/// ground comes from. `None` when nothing can be built there.
fn measure(
    cache: &VerifiedCache,
    body: &Body,
    settlement: &Settlement,
    ports: &[[f64; 3]],
    detail: i32,
    sea: bool,
) -> Option<Field> {
    let library = Library(cache);
    let tools = SurfaceTools {
        shapes: &library,
        terrain_table: cache.asset("base:terrain/tables")?,
        terrain_maps: cache.asset("base:terrain/maps")?,
        detail,
    };
    let mut surface = RadialSurface::new(body, &tools)?;
    let (east, north) = tangent(settlement.direction);
    let anchor = Anchor {
        model: body.model,
        seed: body.seed,
        up: settlement.direction,
        east,
        north,
    };
    let mut survey = Survey::new(anchor, settlement.extent());
    survey.measure(&mut { usize::MAX }, |direction: [f64; 3]| {
        surface.settled(direction, sea).map(|(radius, land)| {
            let point = direction.map(|v| v * radius);
            let kept = crate::modern_terrain::reclaimed(-1.0, point, ports) > 0.0;
            (radius, land || kept)
        })
    });
    survey.finish()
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
