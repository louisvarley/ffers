//! What fills the streets and the air: lamps along the roads, planted trees,
//! hover traffic on circuits of the road network, and drones on their rounds.

use super::geometry::{distance, towards, Point};
use super::{Circuit, DroneKind, Lamp, Patrol, Planner, Road, Tree, Vehicle, VehicleKind};
use crate::planet::{Purpose, Tier};
use crate::settlement::{Class, Climate, Material, Shape};
use std::collections::{BinaryHeap, HashMap};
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

/// The road graph: places and what they link to.
struct Graph {
    places: Vec<Point>,
    links: Vec<Vec<(usize, f64)>>,
}

impl Graph {
    fn new(routes: &[super::Route]) -> Self {
        let mut graph = Self {
            places: Vec::new(),
            links: Vec::new(),
        };
        let mut known: HashMap<(i64, i64), usize> = HashMap::new();
        for route in routes {
            let mut last: Option<usize> = None;
            for &at in &route.points {
                let key = ((at[0] * 4.0).round() as i64, (at[1] * 4.0).round() as i64);
                let id = *known.entry(key).or_insert_with(|| {
                    graph.places.push(at);
                    graph.links.push(Vec::new());
                    graph.places.len() - 1
                });
                if let Some(last) = last.filter(|&last| last != id) {
                    let length = distance(graph.places[last], at);
                    graph.links[last].push((id, length));
                    graph.links[id].push((last, length));
                }
                last = Some(id);
            }
        }
        graph
    }

    /// The shortest way between two places.
    fn way(&self, from: usize, to: usize) -> Option<Vec<usize>> {
        let mut best = vec![f64::INFINITY; self.places.len()];
        let mut came = vec![usize::MAX; self.places.len()];
        let mut open = BinaryHeap::new();
        best[from] = 0.0;
        open.push((std::cmp::Reverse(0u64), from));
        while let Some((std::cmp::Reverse(cost), here)) = open.pop() {
            if here == to {
                break;
            }
            if cost > (best[here] * 100.0) as u64 {
                continue;
            }
            for &(next, length) in &self.links[here] {
                let total = best[here] + length;
                if total < best[next] {
                    best[next] = total;
                    came[next] = here;
                    open.push((std::cmp::Reverse((total * 100.0) as u64), next));
                }
            }
        }
        if !best[to].is_finite() {
            return None;
        }
        let mut out = vec![to];
        let mut at = to;
        while at != from {
            at = came[at];
            out.push(at);
        }
        out.reverse();
        Some(out)
    }

    /// Out along the right-hand side and back along the other.
    fn circuit(&self, way: &[usize], lane: f64) -> Option<Circuit> {
        let line: Vec<Point> = way.iter().map(|&i| self.places[i]).collect();
        let offset = |line: &[Point]| -> Vec<Point> {
            (0..line.len())
                .map(|i| {
                    let (a, b) = (line[i.saturating_sub(1)], line[(i + 1).min(line.len() - 1)]);
                    let heading = (b[1] - a[1]).atan2(b[0] - a[0]);
                    towards(line[i], heading - FRAC_PI_2, lane)
                })
                .collect()
        };
        let mut points = offset(&line);
        let back: Vec<Point> = line.iter().rev().copied().collect();
        points.extend(offset(&back));
        Circuit::new(points)
    }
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
        if self.profile.climate != Climate::Temperate {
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

    pub(super) fn traffic(&mut self) {
        let graph = Graph::new(&self.plan.routes);
        if graph.places.len() < 8 {
            return;
        }
        let tech = f64::from(self.character.tech);
        let band = f64::from(self.profile.band);
        let size = match self.settlement.class {
            Class::Outpost => 1.0,
            Class::Hamlet => 3.0,
            Class::Village => 10.0,
            Class::Town => 45.0,
            Class::City => 140.0,
            Class::Metropolis => 260.0,
        };
        let wanted = (size * (0.25 + 0.5 * band / 9.0 + 0.35 * tech)).round() as usize;
        let freight =
            (0.08 + 0.45 * f64::from(self.character.industry.max(self.character.mining))).min(0.5);
        let security = 0.02 + 0.08 * f64::from(self.character.security);
        let count = graph.places.len();
        let mut tries = 0;
        let mut vehicles = 0;
        while vehicles < wanted && tries < 200 && self.plan.circuits.len() < 90 {
            tries += 1;
            let from = self.stream.below(count);
            let to = self.stream.below(count);
            let apart = self.settlement.radius().min(super::PORT_TOWN) * 0.35;
            if distance(graph.places[from], graph.places[to]) < apart {
                continue;
            }
            let Some(way) = graph.way(from, to) else {
                continue;
            };
            let Some(circuit) = graph.circuit(&way, 2.6) else {
                continue;
            };
            let length = circuit.length();
            let id = self.plan.circuits.len() as u32;
            self.plan.circuits.push(circuit);
            // One vehicle every few hundred metres of the round, all at its
            // pace, so they keep their distance.
            let here = ((length / 220.0) as usize)
                .clamp(1, 8)
                .min(wanted - vehicles);
            let pick = self.stream.unit();
            let speed = match self.tier {
                Tier::Frontier => self.stream.between(7.0, 11.0),
                Tier::Settled => self.stream.between(10.0, 15.0),
                Tier::Advanced => self.stream.between(13.0, 21.0),
            };
            // Advanced places have lanes in the air as well.
            let sky = self.tier == Tier::Advanced
                && self.settlement.class >= Class::Town
                && self.stream.unit() < 0.28;
            for k in 0..here {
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
                    offset: length * (k as f64 + self.stream.between(0.0, 0.4)) / here as f64,
                    speed,
                    height: if sky {
                        17.0 + 3.0 * f64::from(id % 3)
                    } else {
                        1.1
                    },
                    kind,
                    paint: self.stream.below(4) as u8,
                });
                vehicles += 1;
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
