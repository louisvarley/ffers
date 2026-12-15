//! What fills the streets and the air: lamps along the roads, planted trees,
//! hover traffic on circuits of the road network, and drones on their rounds.

use super::geometry::{distance, towards, Point};
use super::{Circuit, DroneKind, Lamp, Patrol, Planner, Road, Tree, Vehicle, VehicleKind};
use crate::planet::{Purpose, Tier};
use crate::settlement::{Class, Climate, Material, Shape};
use std::f64::consts::{FRAC_PI_2, TAU};

/// The spacing of street lamps; the night ground shading lays its pools of
/// light the same distance apart.
pub const LAMP_SPACING: f64 = 36.0;
const MOST_LAMPS: usize = 900;
const MOST_TREES: usize = 1_100;

/// Points every `spacing` metres along a line, from `first`, with the heading.
pub(super) fn along(line: &[Point], first: f64, spacing: f64) -> Vec<(Point, f64)> {
    let mut out = Vec::new();
    let (mut walked, mut next) = (0.0, first);
    for pair in line.windows(2) {
        let length = distance(pair[0], pair[1]);
        let heading = (pair[1][1] - pair[0][1]).atan2(pair[1][0] - pair[0][0]);
        while next < walked + length {
            let share = (next - walked) / length.max(1e-9);
            out.push((
                std::array::from_fn(|k| pair[0][k] + (pair[1][k] - pair[0][k]) * share),
                heading,
            ));
            next += spacing;
        }
        walked += length;
    }
    out
}

/// How far apart the two sides of a sky lane are flown, metres.
const LANE_WIDTH: f64 = 14.0;
/// The points round a ring lane.
const RING_SIDES: usize = 96;
/// The longest length of a spoke lane between two of its points, metres.
const SPOKE_STEP: f64 = 60.0;

/// A lane out along one side of `line` and back along the other, turning round
/// at each end.
fn there_and_back(line: &[Point]) -> Option<Circuit> {
    if line.len() < 2 {
        return None;
    }
    let half = LANE_WIDTH * 0.5;
    let mut points = Vec::new();
    let back: Vec<Point> = line.iter().rev().copied().collect();
    for line in [line, &back[..]] {
        let mut heading = 0.0;
        for i in 0..line.len() {
            let (a, b) = (line[i.saturating_sub(1)], line[(i + 1).min(line.len() - 1)]);
            heading = (b[1] - a[1]).atan2(b[0] - a[0]);
            points.push(towards(line[i], heading - FRAC_PI_2, half));
        }
        let end = line[line.len() - 1];
        for k in 1..6 {
            let turn = std::f64::consts::PI * f64::from(k) / 6.0;
            points.push(towards(end, heading - FRAC_PI_2 + turn, half));
        }
    }
    Circuit::new(points)
}

impl Planner<'_> {
    pub(super) fn lamps(&mut self) {
        let radius = self.settlement.radius();
        let mut lamps = Vec::new();
        let (routes, _) = self.network.snapshot();
        for route in &routes {
            let main = route.class >= Road::Avenue;
            let lit = match route.class {
                Road::Track => false,
                Road::Street => self.tier > Tier::Frontier,
                Road::Avenue | Road::Approach => true,
            };
            if !lit {
                continue;
            }
            let aside = route.class.width() * 0.5 + 1.2;
            // Posts stand beside the pools the road surface shows.
            for (k, (at, heading)) in along(&route.points, LAMP_SPACING, LAMP_SPACING)
                .into_iter()
                .enumerate()
            {
                // A frontier place lights only its middle.
                if self.tier == Tier::Frontier && distance(at, self.centre) > radius * 0.35 {
                    continue;
                }
                let side = if main && k % 2 == 1 { -1.0 } else { 1.0 };
                let place = towards(at, heading + FRAC_PI_2 * side, aside);
                // Not in another road's way, nor against a wall.
                let crowded = self.network.clearance(place, 2.0) < 0.9;
                if crowded || self.ground.open(place).is_none() || self.plots.near(place, 0.5) {
                    continue;
                }
                lamps.push(Lamp {
                    at: place,
                    yaw: heading - FRAC_PI_2 * side,
                    tall: main,
                });
            }
        }
        // The middle keeps its lamps if there are too many.
        let centre = self.centre;
        lamps.sort_by(|a, b| distance(a.at, centre).total_cmp(&distance(b.at, centre)));
        lamps.truncate(MOST_LAMPS);
        self.plan.lamps = lamps;
    }

    /// Avenue trees and garden trees, on worlds where trees grow outside.
    pub(super) fn trees(&mut self) {
        if self.profile.polluted || self.profile.climate != Climate::Temperate {
            self.plan.trees.clear();
            return;
        }
        let wealth = f64::from(self.character.wealth);
        let (routes, _) = self.network.snapshot();
        for route in &routes {
            if route.class == Road::Track {
                continue;
            }
            let avenue = route.class >= Road::Avenue;
            let planted = if avenue { 0.85 } else { 0.25 + 0.4 * wealth };
            let aside = route.class.width() * 0.5 + 3.0;
            for (at, heading) in along(&route.points, 9.0, 18.0) {
                if self.plan.trees.len() >= MOST_TREES {
                    break;
                }
                if self.share(at) > 0.9 {
                    continue;
                }
                for side in [1.0, -1.0] {
                    if self.stream.unit() > planted {
                        continue;
                    }
                    let place = towards(at, heading + FRAC_PI_2 * side, aside);
                    let crowded = self.network.clearance(place, 3.0) < 2.2;
                    if !crowded && self.ground.open(place).is_some() && !self.plots.near(place, 2.0)
                    {
                        self.plan.trees.push(Tree {
                            at: place,
                            height: self.stream.between(5.0, 9.5),
                            kind: u8::from(!avenue) + self.stream.below(2) as u8,
                        });
                    }
                }
            }
        }
    }

    /// Whether a lane may pass over `at`: clear of what a port holds, whose
    /// towers stand far higher than the lanes.
    fn airway(&self, at: Point) -> bool {
        [
            [0.0, 0.0],
            [24.0, 0.0],
            [-24.0, 0.0],
            [0.0, 24.0],
            [0.0, -24.0],
        ]
        .iter()
        .all(|d| !(self.ground.reserved)([at[0] + d[0], at[1] + d[1]]))
    }

    /// The distances from the middle of a ring lane at about `share` of the way
    /// to the edge, bent outwards or inwards round what stands in its way.
    fn ring(&self, share: f64) -> Vec<f64> {
        let mut ranges: Vec<f64> = (0..RING_SIDES)
            .map(|i| {
                let bearing = TAU * i as f64 / RING_SIDES as f64;
                let wanted = self.edge(bearing) * share;
                (0..40)
                    .flat_map(|k| {
                        let off = f64::from(k) * 30.0;
                        [wanted + off, wanted - off]
                    })
                    .find(|&range| range > 60.0 && self.airway(self.out(bearing, range)))
                    .unwrap_or(wanted)
            })
            .collect();
        // Eased, so no lane has a kink in it.
        for _ in 0..2 {
            ranges = (0..RING_SIDES)
                .map(|i| {
                    let at = |k: usize| ranges[(i + k) % RING_SIDES];
                    (at(RING_SIDES - 1) + 2.0 * at(0) + at(1)) * 0.25
                })
                .collect();
        }
        ranges
    }

    /// A spoke lane's line towards `bearing`: the first clear run outwards.
    fn spoke(&self, bearing: f64) -> Vec<Point> {
        let reach = self.edge(bearing) * 0.92;
        let mut line = Vec::new();
        let mut range = reach * 0.12;
        while range <= reach {
            let at = self.out(bearing, range);
            if self.airway(at) {
                line.push(at);
            } else if line.len() > 4 {
                break;
            } else {
                line.clear();
            }
            range += SPOKE_STEP;
        }
        line
    }

    /// The air traffic: vehicles fly rings round the settlement and spokes out
    /// from its middle, above the roofs. The streets below carry none.
    pub(super) fn traffic(&mut self) {
        if self.plan.routes.is_empty() {
            return;
        }
        let class = self.settlement.class;
        let tallest = self
            .plan
            .parts
            .iter()
            .map(|part| part.size[1])
            .fold(0.0, f64::max);
        let low = (tallest + 18.0).max(45.0);
        // Each lane with its height: opposite ways and crossing lanes are
        // flown at different ones.
        let mut lanes: Vec<(Circuit, f64)> = Vec::new();
        let rings: &[f64] = match class {
            Class::Outpost | Class::Hamlet => &[],
            Class::Village | Class::Town => &[0.45],
            Class::City | Class::Metropolis => &[0.42, 0.74],
        };
        for &share in rings {
            let ranges = self.ring(share);
            for (side, height) in [(-1.0, low), (1.0, low + 12.0)] {
                let mut points: Vec<Point> = ranges
                    .iter()
                    .enumerate()
                    .map(|(i, range)| {
                        let bearing = TAU * i as f64 / RING_SIDES as f64;
                        self.out(bearing, range + side * LANE_WIDTH * 0.5)
                    })
                    .collect();
                if side > 0.0 {
                    points.reverse();
                }
                lanes.extend(Circuit::new(points).map(|circuit| (circuit, height)));
            }
        }
        let spokes = match class {
            Class::Outpost | Class::Hamlet => 1,
            Class::Village => 2,
            Class::Town => 3,
            Class::City => 4,
            Class::Metropolis => 6,
        };
        let phase = self.stream.unit() * TAU;
        for k in 0..spokes {
            let line = self.spoke(phase + TAU * k as f64 / spokes as f64);
            lanes.extend(there_and_back(&line).map(|circuit| (circuit, low + 26.0)));
        }
        let total: f64 = lanes.iter().map(|(circuit, _)| circuit.length()).sum();
        if total <= 0.0 {
            return;
        }
        let tech = f64::from(self.character.tech);
        let band = f64::from(self.profile.band);
        let size = match class {
            Class::Outpost => 1.0,
            Class::Hamlet => 3.0,
            Class::Village => 10.0,
            Class::Town => 45.0,
            Class::City => 140.0,
            Class::Metropolis => 260.0,
        };
        let wanted = size * (0.25 + 0.5 * band / 9.0 + 0.35 * tech);
        let freight =
            (0.08 + 0.45 * f64::from(self.character.industry.max(self.character.mining))).min(0.5);
        let security = 0.02 + 0.08 * f64::from(self.character.security);
        for (circuit, height) in lanes {
            let length = circuit.length();
            let id = self.plan.circuits.len() as u32;
            self.plan.circuits.push(circuit);
            // Its share of the traffic, no closer than a craft every 90 m, all
            // at one pace so they keep their distance.
            let here = ((wanted * length / total).round() as usize).min((length / 90.0) as usize);
            let speed = match self.tier {
                Tier::Frontier => self.stream.between(18.0, 24.0),
                Tier::Settled => self.stream.between(24.0, 34.0),
                Tier::Advanced => self.stream.between(32.0, 46.0),
            };
            for k in 0..here.max(1) {
                let pick = self.stream.unit();
                let kind = if pick < security {
                    VehicleKind::Security
                } else if pick < security + freight {
                    VehicleKind::Freight
                } else if self.purpose == Purpose::Farming && self.stream.unit() < 0.4 {
                    VehicleKind::Utility
                } else if self.stream.unit() < 0.18 {
                    VehicleKind::Van
                } else {
                    VehicleKind::Car
                };
                self.plan.vehicles.push(Vehicle {
                    circuit: id,
                    offset: length * (k as f64 + self.stream.between(0.0, 0.4))
                        / here.max(1) as f64,
                    speed,
                    height,
                    kind,
                    paint: self.stream.below(4) as u8,
                });
            }
        }
    }

    pub(super) fn drones(&mut self) {
        let tech = f64::from(self.character.tech);
        if self.tier == Tier::Frontier && !self.settlement.port {
            return;
        }
        let security = f64::from(self.character.security);
        let class = self.settlement.class;
        // Security patrols round a port's works or the middle of a town.
        let patrols = if self.settlement.port {
            2 + (security * tech * 5.0).round() as usize
        } else if class >= Class::City {
            (security * tech * 4.0).round() as usize
        } else if class >= Class::Town {
            usize::from(security * tech > 0.3)
        } else {
            0
        };
        // A port's patrols keep to the edge of its landing field.
        let inner = if self.settlement.port { 0.2 } else { 0.35 };
        for k in 0..patrols {
            let start = TAU * k as f64 / patrols.max(1) as f64 + self.stream.unit();
            let height = self.stream.between(22.0, 48.0);
            let stops = (0..4)
                .map(|i| {
                    let bearing = start + 0.34 * f64::from(i);
                    let range = self.edge(bearing) * (inner + self.stream.between(-0.08, 0.18));
                    let at = self.out(bearing, range);
                    [at[0], height + self.stream.between(-6.0, 6.0), at[1]]
                })
                .collect();
            self.plan.patrols.push(Patrol {
                kind: DroneKind::Security,
                stops,
                speed: self.stream.between(9.0, 16.0),
                dwell: self.stream.between(3.0, 7.0),
                offset: self.stream.between(0.0, 300.0),
            });
        }
        // Farm drones work up and down their fields; survey drones circle the
        // works; couriers run between roofs.
        let fields: Vec<(Point, [f64; 3], f64)> = self
            .plan
            .parts
            .iter()
            .filter(|part| matches!(part.material, Material::Field(_)))
            .map(|part| (part.at, part.size, part.yaw))
            .collect();
        let farm_drones = if self.tier == Tier::Advanced { 6 } else { 3 };
        for (at, size, yaw) in fields.iter().step_by((fields.len() / farm_drones).max(1)) {
            let rect = super::Rect {
                centre: *at,
                half: [size[0] * 0.42, size[2] * 0.42],
                yaw: *yaw,
            };
            let stops = (0..6)
                .map(|i| {
                    let x = if matches!(i % 4, 0 | 3) { -1.0 } else { 1.0 };
                    let z = -1.0 + 0.4 * f64::from(i);
                    let p = rect.point(x * rect.half[0], z * rect.half[1]);
                    [p[0], 5.0, p[1]]
                })
                .collect();
            self.plan.patrols.push(Patrol {
                kind: DroneKind::Farm,
                stops,
                speed: 6.0,
                dwell: 0.8,
                offset: self.stream.between(0.0, 200.0),
            });
        }
        let works: Vec<Point> = self.plan.containers.iter().map(|c| c.at).collect();
        for at in works.iter().step_by((works.len() / 3).max(1)).take(3) {
            let stops = (0..4)
                .map(|i| {
                    let p = towards(*at, TAU * f64::from(i) / 4.0, 28.0);
                    [p[0], 11.0 + 3.0 * f64::from(i % 2), p[1]]
                })
                .collect();
            self.plan.patrols.push(Patrol {
                kind: DroneKind::Survey,
                stops,
                speed: 5.0,
                dwell: 3.0,
                offset: self.stream.between(0.0, 100.0),
            });
        }
        if self.tier == Tier::Advanced && class >= Class::Town {
            let roofs: Vec<(Point, f64)> = self
                .plan
                .parts
                .iter()
                .filter(|part| part.shape == Shape::Block && part.size[1] > 8.0)
                .map(|part| (part.at, part.size[1]))
                .collect();
            let couriers = if class >= Class::City { 7 } else { 3 };
            if roofs.len() > 4 {
                for _ in 0..couriers {
                    let stops = (0..3)
                        .map(|_| {
                            let (at, height) = roofs[self.stream.below(roofs.len())];
                            [at[0], height + 7.0, at[1]]
                        })
                        .collect();
                    self.plan.patrols.push(Patrol {
                        kind: DroneKind::Courier,
                        stops,
                        speed: self.stream.between(10.0, 15.0),
                        dwell: 4.0,
                        offset: self.stream.between(0.0, 300.0),
                    });
                }
            }
        }
    }
}
