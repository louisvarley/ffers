//! A surface starport's site plan, in metres, from the system's character.
//!
//! The original's port is a fixed model layout: its buildings are drawn at the
//! sizes the FFED3D meshes happen to have, which makes a terminal kilometres
//! wide beside a 40 m ship. This planner lays out the port instead: the pads the
//! game docks at are fixed, and the buildings are placed round them in a compact
//! site sized by the population band and shaped by the system's character.
//!
//! Nothing here is in the original game, and it draws from no game random
//! number: every choice is a hash of the port's own seed. The renderer stages
//! the lots with its art; the town planner keeps off [`Plan::holds`].

use crate::planet::{Character, Tier};
use crate::settlement::Stream;
use std::f64::consts::TAU;

/// What a lot is for. The renderer chooses art by role.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Role {
    /// The port's own great building: the terminal and its offices.
    Hall,
    /// A terminal annex.
    Wing,
    /// The control tower.
    Tower,
    /// A hangar for ships.
    Hangar,
    /// Freight and storage.
    Warehouse,
    /// An open freight and refuelling yard.
    Freight,
    /// Fuel or process tanks.
    Tank,
    /// A shed or workshop.
    Shed,
    /// A communications mast.
    Comms,
    /// A welcome board or sign.
    Board,
    /// A street or apron lamp.
    Lamp,
    /// A solar array.
    Solar,
    /// The gate towards the town.
    Gate,
    /// A pressurised dome for a sealed climate.
    Dome,
}

/// A building's place in the port's own frame: x east, z north, metres.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lot {
    pub role: Role,
    /// The centre of its base.
    pub at: [f64; 2],
    pub yaw: f64,
    /// The envelope it is drawn inside: width (x), depth (z).
    pub size: [f64; 2],
    pub height: f64,
}

/// What the port is built for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Profile<'a> {
    /// The port's own seed: the same port is always planned the same way.
    pub seed: u32,
    /// The system's population band, 0 to 9.
    pub band: u8,
    pub character: &'a Character,
    pub tier: Tier,
    pub airless: bool,
    /// Docking places in the port's own frame, metres (F650).
    pub pads: &'a [[f64; 2]],
}

/// A planned port.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Plan {
    pub lots: Vec<Lot>,
    /// Ground the port holds, in its own frame: low and high corners of
    /// rectangles along x and z. The town builds nothing there.
    pub holds: Vec<[[f64; 2]; 2]>,
}

/// The apron round a pad, metres from its middle (the drawn pad is 150 x 144).
pub const APRON: [f64; 2] = [75.0, 72.0];
/// How far out a pad's approach lane is kept clear, metres.
const APPROACH: f64 = 350.0;
/// Half the width of that lane.
const LANE: f64 = 80.0;
/// Ground kept round a building beyond its walls, metres.
const YARD: f64 = 10.0;
/// How far from a wanted place a lot may be moved to find room, metres.
const SEARCH: f64 = 500.0;
/// The step between the rings searched, metres.
const STEP: f64 = 40.0;
/// Pads are rounded to this grid so two callers agree despite rounding, metres.
const GRID: f64 = 10.0;

fn towards(at: [f64; 2], bearing: f64, range: f64) -> [f64; 2] {
    [at[0] + bearing.cos() * range, at[1] + bearing.sin() * range]
}

fn length(at: [f64; 2]) -> f64 {
    at[0].hypot(at[1])
}

fn unit(at: [f64; 2]) -> [f64; 2] {
    let length = length(at).max(1.0e-9);
    [at[0] / length, at[1] / length]
}

fn dot(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

/// The distance from `at` to the segment `a`-`b`.
fn to_segment(at: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let edge = [b[0] - a[0], b[1] - a[1]];
    let along = dot([at[0] - a[0], at[1] - a[1]], edge) / dot(edge, edge).max(1.0e-9);
    let on = [
        a[0] + edge[0] * along.clamp(0.0, 1.0),
        a[1] + edge[1] * along.clamp(0.0, 1.0),
    ];
    (at[0] - on[0]).hypot(at[1] - on[1])
}

/// What is already taken: round things and lanes.
#[derive(Default)]
struct Reserved {
    discs: Vec<([f64; 2], f64)>,
    lanes: Vec<([f64; 2], [f64; 2], f64)>,
    buildings: Vec<[[f64; 2]; 2]>,
}

impl Reserved {
    fn free(&self, at: [f64; 2], radius: f64) -> bool {
        self.discs
            .iter()
            .all(|&(other, reach)| (at[0] - other[0]).hypot(at[1] - other[1]) > reach + radius)
            && self
                .lanes
                .iter()
                .all(|&(a, b, half)| to_segment(at, a, b) > half + radius)
            && self.buildings.iter().all(|[low, high]| {
                let distance =
                    |axis: usize| (low[axis] - at[axis]).max(at[axis] - high[axis]).max(0.0);
                distance(0).hypot(distance(1)) > radius
            })
    }

    fn disc(&mut self, at: [f64; 2], radius: f64) {
        self.discs.push((at, radius));
    }
}

/// Where a lot of this reach can stand near `wanted`, clear of everything.
fn find_room(reserved: &Reserved, wanted: [f64; 2], radius: f64) -> Option<[f64; 2]> {
    for ring in 0..=(SEARCH / STEP) as usize {
        let count = if ring == 0 { 1 } else { ring * 6 };
        for k in 0..count {
            let at = towards(wanted, TAU * k as f64 / count as f64, ring as f64 * STEP);
            if reserved.free(at, radius) {
                return Some(at);
            }
        }
    }
    None
}

fn rect(at: [f64; 2], half: [f64; 2]) -> [[f64; 2]; 2] {
    [
        [at[0] - half[0], at[1] - half[1]],
        [at[0] + half[0], at[1] + half[1]],
    ]
}

/// Put a lot down near `wanted` if there is room, and hold its ground.
fn place(
    plan: &mut Plan,
    reserved: &mut Reserved,
    role: Role,
    wanted: [f64; 2],
    size: [f64; 2],
    height: f64,
    yaw: f64,
) -> bool {
    let radius = size[0].hypot(size[1]) * 0.5 + 6.0;
    let Some(at) = find_room(reserved, wanted, radius) else {
        return false;
    };
    reserved.disc(at, radius);
    plan.lots.push(Lot {
        role,
        at,
        yaw,
        size,
        height,
    });
    let (sin, cos) = yaw.sin_cos();
    let [x, z] = size.map(|span| span * 0.5);
    plan.holds.push(rect(
        at,
        [
            (x * cos.abs() + z * sin.abs()).max(x) + YARD,
            (x * sin.abs() + z * cos.abs()).max(z) + YARD,
        ],
    ));
    true
}

/// How big a port a band builds: one multiplier on its lots, about 0.7 to 1.25.
fn port_scale(band: u8) -> f64 {
    0.7 + 0.06 * f64::from(band.min(9))
}

/// The mean bearing away from the pads, when they lie mostly to one side.
fn away_from(pads: &[[f64; 2]]) -> Option<f64> {
    let sum = pads.iter().fold([0.0; 2], |sum, &pad| {
        let away = unit(pad);
        [sum[0] + away[0], sum[1] + away[1]]
    });
    let length = length(sum);
    (length > 0.3 * pads.len() as f64).then(|| (-sum[1]).atan2(-sum[0]))
}

/// Connect each pad to the closest earlier pad or to the terminal.
pub fn service_links(pads: &[[f64; 2]], hub: Option<[f64; 2]>) -> Vec<(Option<usize>, usize)> {
    let pads: Vec<_> = pads
        .iter()
        .map(|pad| pad.map(|v| (v / GRID).round() * GRID))
        .collect();
    pads.iter()
        .enumerate()
        .filter_map(|(index, &pad)| {
            let distance = |at: [f64; 2]| (at[0] - pad[0]).hypot(at[1] - pad[1]);
            hub.into_iter()
                .map(|at| (None, at))
                .chain(
                    pads[..index]
                        .iter()
                        .copied()
                        .enumerate()
                        .map(|(i, at)| (Some(i), at)),
                )
                .min_by(|&(_, a), &(_, b)| distance(a).total_cmp(&distance(b)))
                .map(|(parent, _)| (parent, index))
        })
        .collect()
}

/// Distance to the farthest reserved corner in the port frame.
pub fn site_radius(holds: &[[[f64; 2]; 2]]) -> f64 {
    holds
        .iter()
        .map(|[low, high]| {
            low[0]
                .abs()
                .max(high[0].abs())
                .hypot(low[1].abs().max(high[1].abs()))
        })
        .fold(0.0, f64::max)
}

/// Plan the port.
pub fn plan(profile: &Profile) -> Plan {
    plan_around(profile, &[])
}

/// Plan around buildings retained from the world's original port.
pub fn plan_around(profile: &Profile, buildings: &[[[f64; 2]; 2]]) -> Plan {
    let mut stream = Stream::new(profile.seed, 0x5000);
    let band = profile.band.min(9);
    let scale = port_scale(band);
    let pads: Vec<[f64; 2]> = profile
        .pads
        .iter()
        .map(|pad| pad.map(|v| (v / GRID).round() * GRID))
        .collect();
    let pad_reach = pads.iter().map(|&pad| length(pad)).fold(0.0, f64::max);
    let inner = pad_reach + APRON[0] + 40.0;

    let mut plan = Plan {
        holds: buildings.to_vec(),
        ..Plan::default()
    };
    let mut reserved = Reserved {
        buildings: buildings.to_vec(),
        ..Reserved::default()
    };
    for &pad in &pads {
        // Pads are rounded to `GRID`; the margin covers the rounding.
        reserved.disc(pad, APRON[0] + 20.0 + GRID);
        let outward = if length(pad) > 1.0 {
            unit(pad)
        } else {
            [1.0, 0.0]
        };
        let far = towards(pad, outward[1].atan2(outward[0]), APPROACH);
        reserved.lanes.push((pad, far, LANE + GRID));
        plan.holds
            .push(rect(pad, [APRON[0] + YARD, APRON[1] + YARD]));
        let lane = [
            [pad[0].min(far[0]) - LANE, pad[1].min(far[1]) - LANE],
            [pad[0].max(far[0]) + LANE, pad[1].max(far[1]) + LANE],
        ];
        plan.holds.push(lane);
    }

    // The hall faces the pads from the far side of the field.
    let away = away_from(&pads).unwrap_or_else(|| stream.unit() * TAU);
    let (hall_size, hall_height): ([f64; 2], f64) = match (profile.airless, profile.tier) {
        (true, _) => ([52.0, 34.0], 12.0),
        (_, Tier::Frontier) => ([70.0, 45.0], 15.0),
        (_, Tier::Settled) => ([110.0, 60.0], 24.0),
        (_, Tier::Advanced) => ([175.0, 90.0], 42.0),
    };
    let pad_centre = std::array::from_fn(|axis| {
        pads.iter().map(|pad| pad[axis]).sum::<f64>() / pads.len().max(1) as f64
    });
    let hall_wanted = towards(
        pad_centre,
        away,
        APRON[1] + hall_size[1] * scale * 0.5 + 40.0,
    );
    let hall = place(
        &mut plan,
        &mut reserved,
        Role::Hall,
        hall_wanted,
        hall_size.map(|v| v * scale),
        hall_height,
        away + std::f64::consts::FRAC_PI_2,
    );
    let hub = hall.then(|| plan.lots.last().expect("hall was placed").at);
    let hall_at = hub.unwrap_or(hall_wanted);
    for (parent, index) in service_links(&pads, hub) {
        let from = parent.map_or_else(|| hub.expect("terminal link"), |i| pads[i]);
        let to = pads[index];
        const SERVICE_CLEARANCE: f64 = 20.0;
        reserved.lanes.push((from, to, SERVICE_CLEARANCE));
        plan.holds.push([
            std::array::from_fn(|k| from[k].min(to[k]) - SERVICE_CLEARANCE),
            std::array::from_fn(|k| from[k].max(to[k]) + SERVICE_CLEARANCE),
        ]);
    }
    if profile.airless {
        place(
            &mut plan,
            &mut reserved,
            Role::Tower,
            towards(hall_at, away - std::f64::consts::FRAC_PI_2, 65.0),
            [18.0, 18.0],
            34.0,
            away,
        );
        place(
            &mut plan,
            &mut reserved,
            Role::Hangar,
            towards(hall_at, away + std::f64::consts::FRAC_PI_2, 80.0),
            [45.0, 36.0],
            14.0,
            away,
        );
        return plan;
    }

    // The tower stands beside it, on the side that leaves the pads in view.
    let side = if stream.unit() < 0.5 { -1.0 } else { 1.0 };
    let beside = |offset: f64| towards(hall_at, away + std::f64::consts::FRAC_PI_2 * side, offset);
    place(
        &mut plan,
        &mut reserved,
        Role::Tower,
        beside(hall_size[0] * 0.5 + 40.0),
        [30.0 * scale, 30.0 * scale],
        50.0 + 5.0 * f64::from(band),
        away,
    );
    for k in 0..(band / 3) {
        let angle = away + TAU * (k as f64 + 1.0) / 4.0;
        place(
            &mut plan,
            &mut reserved,
            Role::Wing,
            towards(hall_at, angle, hall_size[0] * 0.7 + 50.0),
            [40.0 * scale, 30.0 * scale],
            12.0 + f64::from(band),
            angle,
        );
    }

    // Service buildings share one yard with access to the terminal and pads.
    let industry = away - std::f64::consts::FRAC_PI_2 * side;
    let yard = towards(hall_at, industry, hall_size[0] * scale * 0.5 + 105.0);
    let freight_size: [f64; 2] = if profile.character.industry > 0.5 || band >= 5 {
        [86.0, 58.0]
    } else {
        [54.0, 38.0]
    };
    let freight = place(
        &mut plan,
        &mut reserved,
        Role::Freight,
        yard,
        freight_size,
        5.0,
        industry,
    );
    let freight_at = if freight {
        plan.lots.last().expect("freight yard was placed").at
    } else {
        yard
    };
    for k in 0..(1 + band / 3).min(3) {
        let distance = freight_size[0] * 0.5 + 45.0 + f64::from(k) * 65.0;
        let wanted = towards(freight_at, away + f64::from(k) * side * 0.23, distance);
        let width = stream.between(40.0, 62.0) * scale;
        let depth = stream.between(32.0, 48.0) * scale;
        place(
            &mut plan,
            &mut reserved,
            Role::Hangar,
            wanted,
            [width, depth],
            stream.between(12.0, 19.0),
            away + std::f64::consts::FRAC_PI_2,
        );
    }

    let goods = 1 + band / 2;
    for k in 0..goods {
        let wanted = towards(
            [0.0, 0.0],
            industry + stream.between(-0.5, 0.5),
            inner + 120.0 + f64::from(k) * 90.0 * scale,
        );
        place(
            &mut plan,
            &mut reserved,
            Role::Warehouse,
            wanted,
            [60.0 * scale, 35.0 * scale],
            14.0 + 1.2 * f64::from(band),
            industry,
        );
    }
    for k in 0..(2 + band / 2) {
        let wanted = towards(
            [0.0, 0.0],
            industry + stream.between(-0.8, 0.8),
            inner + 150.0 + f64::from(k) * 45.0,
        );
        place(
            &mut plan,
            &mut reserved,
            Role::Tank,
            wanted,
            [12.0 * scale, 12.0 * scale],
            10.0 + 1.5 * f64::from(band),
            stream.unit() * TAU,
        );
    }

    // Sheds and workshops round the edge.
    for k in 0..(3 + band) {
        let bearing = stream.unit() * TAU;
        let wanted = towards([0.0, 0.0], bearing, inner + 220.0 + f64::from(k) * 18.0);
        place(
            &mut plan,
            &mut reserved,
            Role::Shed,
            wanted,
            [22.0 * scale, 16.0 * scale],
            7.0 + 0.5 * f64::from(band),
            bearing,
        );
    }

    // A mast, a gate out towards the town, and boards by the pads.
    place(
        &mut plan,
        &mut reserved,
        Role::Comms,
        beside(-(hall_size[0] * 0.5 + 60.0)),
        [8.0, 8.0],
        60.0 + 4.0 * f64::from(band),
        away,
    );
    place(
        &mut plan,
        &mut reserved,
        Role::Gate,
        towards([0.0, 0.0], away + std::f64::consts::PI, inner + 150.0),
        [25.0 * scale, 8.0],
        10.0,
        away,
    );
    for k in 0..(1 + band / 4) {
        let bearing = away + TAU * (k as f64 + 0.5) / 3.0;
        place(
            &mut plan,
            &mut reserved,
            Role::Board,
            towards(hall_at, bearing, hall_size[0] * 0.8),
            [10.0, 3.0],
            8.0,
            bearing,
        );
    }

    // Lamps along the ways through the site.
    let lamps = 6 + band * 2;
    for _ in 0..lamps {
        let bearing = stream.unit() * TAU;
        let wanted = towards(
            [0.0, 0.0],
            bearing,
            inner - 40.0 + stream.between(-20.0, 60.0),
        );
        place(
            &mut plan,
            &mut reserved,
            Role::Lamp,
            wanted,
            [2.0, 2.0],
            6.0,
            0.0,
        );
    }

    // Advanced places light their outskirts with solar arrays.
    if profile.tier == Tier::Advanced {
        for k in 0..(1 + band / 3) {
            let bearing = stream.unit() * TAU;
            let wanted = towards([0.0, 0.0], bearing, inner + 260.0 + f64::from(k) * 30.0);
            place(
                &mut plan,
                &mut reserved,
                Role::Solar,
                wanted,
                [50.0 * scale, 20.0 * scale],
                4.0,
                bearing,
            );
        }
    }

    plan
}

#[cfg(test)]
mod tests {
    use super::*;

    fn character() -> &'static Character {
        static CHARACTER: std::sync::OnceLock<Character> = std::sync::OnceLock::new();
        CHARACTER.get_or_init(Character::default)
    }

    fn profile<'a>(band: u8, seed: u32, pads: &'a [[f64; 2]]) -> Profile<'a> {
        Profile {
            seed,
            band,
            character: character(),
            tier: Tier::Settled,
            airless: false,
            pads,
        }
    }

    fn hope_pads() -> [[f64; 2]; 2] {
        [[126.0, 204.0], [141.0, -205.0]]
    }

    #[test]
    fn a_plan_is_the_same_every_time() {
        let pads = hope_pads();
        let first = plan(&profile(4, 0x1234, &pads));
        let second = plan(&profile(4, 0x1234, &pads));
        assert_eq!(first, second);
        assert!(!first.lots.is_empty());
    }

    #[test]
    fn nothing_is_built_on_a_pad_or_its_approach() {
        let pads = hope_pads();
        let planned = plan(&profile(4, 0x1234, &pads));
        for lot in &planned.lots {
            for &pad in &pads {
                let apart = (lot.at[0] - pad[0]).hypot(lot.at[1] - pad[1]);
                assert!(
                    apart > APRON[0] + lot.size[0].hypot(lot.size[1]) * 0.5,
                    "{lot:?} is on pad {pad:?}"
                );
                let outward = unit(pad);
                let far = towards(pad, outward[1].atan2(outward[0]), APPROACH);
                assert!(
                    to_segment(lot.at, pad, far) > LANE + lot.size[0].hypot(lot.size[1]) * 0.5,
                    "{lot:?} is in the approach of {pad:?}"
                );
            }
        }
    }

    #[test]
    fn port_variants_hold_rotated_buildings_and_keep_the_docking_field_clear() {
        let pads = hope_pads();
        for (tier, airless, band) in [
            (Tier::Frontier, false, 1),
            (Tier::Settled, false, 4),
            (Tier::Advanced, false, 9),
            (Tier::Advanced, true, 9),
        ] {
            let profile = Profile {
                tier,
                airless,
                ..profile(band, 0xa5f0, &pads)
            };
            let plan = plan(&profile);
            assert!(plan.lots.iter().any(|lot| lot.role == Role::Hall));
            assert!(plan.lots.iter().any(|lot| lot.role == Role::Tower));
            let radius = site_radius(&plan.holds);
            for lot in &plan.lots {
                let (sin, cos) = lot.yaw.sin_cos();
                for [x, z] in [[-1., -1.], [-1., 1.], [1., -1.], [1., 1.]] {
                    let x = x * lot.size[0] * 0.5;
                    let z = z * lot.size[1] * 0.5;
                    let corner = [lot.at[0] + x * cos + z * sin, lot.at[1] - x * sin + z * cos];
                    assert!(length(corner) <= radius);
                    assert!(plan.holds.iter().any(|[low, high]| {
                        (0..2).all(|axis| {
                            low[axis] + YARD <= corner[axis] + 1e-9
                                && corner[axis] - 1e-9 <= high[axis] - YARD
                        })
                    }));
                }
                for pad in pads {
                    assert!(
                        length([lot.at[0] - pad[0], lot.at[1] - pad[1]])
                            > APRON[0] + lot.size[0].hypot(lot.size[1]) * 0.5,
                        "{lot:?} overlaps {pad:?}",
                    );
                }
            }
        }
    }

    #[test]
    fn authored_domes_and_planned_lots_keep_their_clearance() {
        let pads = hope_pads();
        let dome = [[-260.0, -90.0], [-100.0, 90.0]];
        let planned = plan_around(&profile(6, 0x1234, &pads), &[dome]);
        assert!(planned.holds.contains(&dome));
        let reach = |lot: &Lot| lot.size[0].hypot(lot.size[1]) * 0.5;
        for (index, lot) in planned.lots.iter().enumerate() {
            let clamped = std::array::from_fn::<_, 2, _>(|axis| {
                lot.at[axis] - lot.at[axis].clamp(dome[0][axis], dome[1][axis])
            });
            assert!(length(clamped) > reach(lot) + 6.0);
            for other in &planned.lots[..index] {
                let distance = length([lot.at[0] - other.at[0], lot.at[1] - other.at[1]]);
                assert!(distance > reach(lot) + reach(other) + 12.0);
            }
        }
    }

    #[test]
    fn a_port_stays_compact() {
        let pads = hope_pads();
        for band in [0, 4, 9] {
            let planned = plan(&profile(band, 0x1234, &pads));
            let [low, high] = planned.holds.iter().fold(
                [[f64::INFINITY; 2], [f64::NEG_INFINITY; 2]],
                |[low, high], rect| {
                    [
                        [low[0].min(rect[0][0]), low[1].min(rect[0][1])],
                        [high[0].max(rect[1][0]), high[1].max(rect[1][1])],
                    ]
                },
            );
            // A city port reaches about a kilometre either side of its pads.
            assert!(high[0] - low[0] < 2_500.0, "{band}: {low:?} {high:?}");
            assert!(high[1] - low[1] < 2_500.0, "{band}: {low:?} {high:?}");
        }
    }

    #[test]
    fn a_bigger_population_builds_more() {
        let pads = hope_pads();
        let small = plan(&profile(1, 0x1234, &pads)).lots.len();
        let large = plan(&profile(9, 0x1234, &pads)).lots.len();
        assert!(large > small, "{small} then {large}");
    }

    #[test]
    fn different_ports_differ() {
        let pads = hope_pads();
        assert_ne!(
            plan(&profile(5, 1, &pads)).lots,
            plan(&profile(5, 2, &pads)).lots
        );
    }

    #[test]
    fn every_hold_contains_the_lot_it_is_for() {
        let pads = hope_pads();
        let planned = plan(&profile(6, 7, &pads));
        for lot in &planned.lots {
            let half = [lot.size[0] * 0.5, lot.size[1] * 0.5];
            assert!(planned.holds.iter().any(|[low, high]| {
                low[0] <= lot.at[0] - half[0]
                    && low[1] <= lot.at[1] - half[1]
                    && high[0] >= lot.at[0] + half[0]
                    && high[1] >= lot.at[1] + half[1]
            }));
        }
    }
}
