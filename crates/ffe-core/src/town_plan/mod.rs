//! Planning a settlement of the living planets enhancement (`enhancement-25`) on
//! the ground it stands on, in the order a place grows: main roads that follow
//! the easy ground, side streets that branch from them, landing pads, farms and
//! mines outside, open squares, buildings along the road frontages by district,
//! then yards, lamps, trees, traffic and drones. Every choice comes from the
//! settlement's seed, so the same place on the same ground is always the same.
//! A world with no air, or only ice, gets a sealed colony of domes instead
//! (`domes`), with nothing outside but gas storage, solar panels and pads.

mod blocks;
mod buildings;
mod domes;
mod fittings;
mod geometry;
mod life;
mod network;
mod port;
mod roads;
mod sites;
mod terrain;
#[cfg(test)]
mod tests;

mod motion;

pub use fittings::{Fitting, FittingKind, CABIN_MODELS, HOME_MODELS};
pub use geometry::{Point, Rect};
pub use motion::{Circuit, DroneKind, Patrol, Vehicle, VehicleKind};
pub use network::{Junction, Road, Route};
pub use port::{equip_bay_extras, equip_bays, Bay, REACH as BAY_REACH};
pub use terrain::Ground;

use crate::planet::{Character, Purpose, Tier};
use crate::settlement::{self, Climate, Material, Part, Profile, Settlement, Shape, Stream};
use network::Network;
use std::collections::HashMap;
use std::f64::consts::TAU;

/// A street lamp.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lamp {
    pub at: Point,
    /// The way its arm reaches: towards its road.
    pub yaw: f64,
    /// A tall lamp on a main road.
    pub tall: bool,
}

/// A cargo container, or a stack of them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Container {
    pub at: Point,
    /// The way its length lies.
    pub yaw: f64,
    /// How many are stacked.
    pub stack: u8,
    pub paint: u8,
}

/// A planted tree.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tree {
    pub at: Point,
    pub height: f64,
    pub kind: u8,
}

/// A planned settlement.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    pub purpose: Purpose,
    pub tier: Tier,
    /// Buildings, paving, yards, fields and pads.
    pub parts: Vec<Part>,
    pub routes: Vec<Route>,
    pub junctions: Vec<Junction>,
    pub lamps: Vec<Lamp>,
    pub containers: Vec<Container>,
    /// Tanks, colony buildings, solar arrays and masts.
    pub fittings: Vec<Fitting>,
    pub trees: Vec<Tree>,
    pub circuits: Vec<Circuit>,
    pub vehicles: Vec<Vehicle>,
    pub patrols: Vec<Patrol>,
}

/// The ground used so far, so nothing is built over anything else.
#[derive(Debug, Default)]
struct Plots {
    taken: Vec<Rect>,
    cells: HashMap<(i32, i32), Vec<usize>>,
}

const PLOT_CELL: f64 = 80.0;

impl Plots {
    fn cells(rect: &Rect, room: f64) -> impl Iterator<Item = (i32, i32)> {
        let reach = rect.reach() + room;
        let cell = |v: f64| (v / PLOT_CELL).floor() as i32;
        let [x, z] = rect.centre;
        (cell(x - reach)..=cell(x + reach))
            .flat_map(move |i| (cell(z - reach)..=cell(z + reach)).map(move |j| (i, j)))
    }

    fn free(&self, rect: &Rect, gap: f64) -> bool {
        Self::cells(rect, gap).all(|cell| {
            self.cells
                .get(&cell)
                .is_none_or(|held| held.iter().all(|&i| !self.taken[i].overlaps(rect, gap)))
        })
    }

    fn take(&mut self, rect: Rect) {
        for cell in Self::cells(&rect, 0.0) {
            self.cells.entry(cell).or_default().push(self.taken.len());
        }
        self.taken.push(rect);
    }

    /// Whether a road of `half` width from `a` to `b` would run over anything
    /// built.
    fn crossed(&self, a: Point, b: Point, half: f64) -> bool {
        let probe = Rect {
            centre: [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5],
            half: [geometry::distance(a, b) * 0.5, half],
            yaw: (b[1] - a[1]).atan2(b[0] - a[0]),
        };
        !self.free(&probe, 0.0)
    }

    /// Whether `at` is within `gap` of anything built.
    fn near(&self, at: Point, gap: f64) -> bool {
        let probe = Rect {
            centre: at,
            half: [gap, gap],
            yaw: 0.0,
        };
        !self.free(&probe, 0.0)
    }
}

/// What the planner works with.
struct Planner<'a> {
    profile: &'a Profile,
    character: &'a Character,
    settlement: &'a Settlement,
    ground: &'a Ground<'a>,
    stream: Stream,
    purpose: Purpose,
    tier: Tier,
    /// The middle of the place (the port's origin for a port).
    centre: Point,
    /// The waves laid on its outline: count, phase and share of the radius.
    waves: Vec<(f64, f64, f64)>,
    /// The bearing of the industrial side.
    industry: f64,
    network: Network,
    plots: Plots,
    plan: Plan,
    /// Trees planted inside the blocks, added after the streets' own.
    gardens: Vec<Tree>,
}

impl Planner<'_> {
    /// How far out the town reaches towards `bearing`.
    fn edge(&self, bearing: f64) -> f64 {
        let wave: f64 = self
            .waves
            .iter()
            .map(|(count, phase, share)| share * (count * bearing + phase).sin())
            .sum();
        // A port's town stays compact: dense round the field, countryside beyond.
        let radius = if self.settlement.port {
            self.settlement.radius().min(PORT_TOWN)
        } else {
            self.settlement.radius()
        };
        (radius * (1.0 + wave)).min(self.ground.extent * 0.97)
    }

    /// How far `at` is from the centre, as a share of the town's edge there.
    fn share(&self, at: Point) -> f64 {
        let to = [at[0] - self.centre[0], at[1] - self.centre[1]];
        to[0].hypot(to[1]) / self.edge(to[1].atan2(to[0])).max(1.0)
    }

    /// A point `range` towards `bearing` from the centre.
    fn out(&self, bearing: f64, range: f64) -> Point {
        geometry::towards(self.centre, bearing, range)
    }

    /// Whether `at` is within `reach` of ground something else holds.
    fn beside_reserved(&self, at: Point, reach: f64) -> bool {
        (0..8)
            .any(|k| (self.ground.reserved)(geometry::towards(at, TAU * f64::from(k) / 8.0, reach)))
    }

    fn patch(&mut self, material: settlement::Material, rect: Rect) {
        self.plan.parts.push(Part {
            shape: Shape::Flat,
            material,
            at: rect.centre,
            size: [rect.half[0] * 2.0, 0.2, rect.half[1] * 2.0],
            yaw: rect.yaw,
        });
    }

    /// A place near `wanted` where a rectangle of this size can stand, clear of
    /// roads and everything built.
    fn find_room(&mut self, wanted: Point, half: Point, yaw: f64, search: f64) -> Option<Rect> {
        for ring in 0..=(search / 45.0) as usize {
            let around = if ring == 0 { 1 } else { ring * 7 };
            for k in 0..around {
                let angle = TAU * k as f64 / around as f64;
                let rect = Rect {
                    centre: geometry::towards(wanted, angle, ring as f64 * 45.0),
                    half,
                    yaw,
                };
                if self.ground.level(&rect)
                    && !self.network.touches(&rect, 3.0)
                    && self.plots.free(&rect, 4.0)
                {
                    return Some(rect);
                }
            }
        }
        None
    }

    /// Somewhere level to centre the place, near its anchor.
    fn find_centre(&self) -> Point {
        let radius = self.settlement.radius();
        for ring in 0..12 {
            let range = f64::from(ring) * radius * 0.04;
            for k in 0..(1 + ring * 6) {
                let at = geometry::towards(
                    [0.0, 0.0],
                    TAU * f64::from(k) / f64::from(1 + ring * 6),
                    range,
                );
                let rect = Rect {
                    centre: at,
                    half: [40.0, 40.0],
                    yaw: 0.0,
                };
                if self.ground.level(&rect) {
                    return at;
                }
            }
        }
        [0.0, 0.0]
    }
}

/// The farthest a port's streets and buildings reach from it, metres.
const PORT_TOWN: f64 = 2_600.0;

/// Plan a settlement on `ground`.
pub fn plan(
    profile: &Profile,
    character: &Character,
    settlement: &Settlement,
    ground: &Ground,
) -> Plan {
    let purpose = if profile.polluted {
        // Works air: the place lives off its factories and mines.
        Purpose::Industrial
    } else {
        settlement.purpose(character, profile.climate)
    };
    let tier = character.tier();
    let mut stream = Stream::new(settlement.seed, 0x3000);
    let waves = [(2.0, 0.06, 0.13), (3.0, 0.05, 0.10), (6.0, 0.02, 0.06)]
        .iter()
        .map(|&(count, low, high): &(f64, f64, f64)| {
            (
                count + stream.below(2) as f64,
                stream.unit() * TAU,
                stream.between(low, high),
            )
        })
        .collect();
    let industry = stream.unit() * TAU;
    let mut planner = Planner {
        profile,
        character,
        settlement,
        ground,
        stream,
        purpose,
        tier,
        centre: [0.0, 0.0],
        waves,
        industry,
        network: Network::default(),
        plots: Plots::default(),
        gardens: Vec::new(),
        plan: Plan {
            purpose,
            tier,
            parts: Vec::new(),
            routes: Vec::new(),
            junctions: Vec::new(),
            lamps: Vec::new(),
            containers: Vec::new(),
            fittings: Vec::new(),
            trees: Vec::new(),
            circuits: Vec::new(),
            vehicles: Vec::new(),
            patrols: Vec::new(),
        },
    };
    // No air, or only ice: everything lives under domes.
    if planner.under_domes() {
        planner.sealed();
    } else {
        if !settlement.port {
            planner.centre = planner.find_centre();
        }
        planner.main_roads();
        planner.side_streets();
        planner.link_pieces();
        planner.cross_streets();
        planner.landing_pads();
        if planner.profile.polluted {
            planner.habitat_domes();
            planner.polluted_works();
        }
        planner.countryside();
        planner.squares();
        let blocks = planner.blocks();
        planner.buildings();
        planner.fill_blocks(&blocks);
        planner.yards();
        planner.equipment();
    }
    planner.finish()
}

impl Planner<'_> {
    fn under_domes(&self) -> bool {
        matches!(self.profile.climate, Climate::Airless | Climate::Frozen)
    }

    /// A polluted town's homes: a few glass domes standing in the works, each
    /// with houses under it.
    fn habitat_domes(&mut self) {
        let count = 1 + usize::from(self.profile.band) / 3;
        for k in 0..count {
            let bearing = self.industry + std::f64::consts::TAU * (k as f64 + 0.5) / count as f64;
            let wanted = self.out(bearing, self.edge(bearing) * 0.55);
            let diameter = 44.0 + 4.0 * f64::from(self.profile.band);
            let half_apron = diameter * 0.5 + 8.0;
            let Some(rect) = self.find_room(wanted, [half_apron; 2], bearing, 400.0) else {
                continue;
            };
            self.plots.take(rect);
            let at = rect.centre;
            settlement::dome(&mut self.plan.parts, at, diameter);
            for home in 0..4 {
                let angle = bearing + std::f64::consts::TAU * home as f64 / 4.0;
                self.plan.parts.push(Part {
                    shape: Shape::Block,
                    material: Material::Wall(home as u8),
                    at: geometry::towards(at, angle, diameter * 0.22),
                    size: [9.0, 5.0, 7.0],
                    yaw: angle,
                });
            }
        }
    }

    fn finish(mut self) -> Plan {
        self.wind_farms();
        self.lamps();
        self.trees();
        self.plan.trees.append(&mut self.gardens);
        let (routes, junctions) = std::mem::take(&mut self.network).finish();
        self.plan.routes = routes;
        self.plan.junctions = junctions;
        self.gateways();
        self.traffic();
        // A drone's rounds would take it through the glass.
        if !self.under_domes() {
            self.drones();
        }
        self.plan
    }
}
