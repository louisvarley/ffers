//! The roads: main roads over the easy ground from the edge to the middle (or to
//! the port), a ring road in bigger places, then side streets that grow from
//! them and follow the contours.

use super::geometry::{distance, towards, Point};
use super::terrain::{resample, route, smooth};
use super::{Planner, Road};
use crate::planet::{Purpose, Tier};
use crate::settlement::Class;
use std::collections::VecDeque;
use std::f64::consts::{FRAC_PI_2, TAU};

/// The length of one piece of road, metres.
const PIECE: f64 = 28.0;
/// The road a building takes up on average, both sides counted, metres.
const ROAD_PER_BUILDING: f64 = 20.0;

impl Planner<'_> {
    fn main_class(&self) -> Road {
        match (self.settlement.class, self.tier) {
            (Class::Outpost | Class::Hamlet, Tier::Frontier) => Road::Track,
            (Class::Outpost | Class::Hamlet | Class::Village, _) => Road::Street,
            _ => Road::Avenue,
        }
    }

    fn street_class(&self) -> Road {
        match (self.settlement.class, self.tier) {
            (Class::Outpost | Class::Hamlet | Class::Village, Tier::Frontier) => Road::Track,
            _ => Road::Street,
        }
    }

    /// The room between side streets.
    pub(super) fn block(&self) -> f64 {
        let base = if self.settlement.port {
            165.0
        } else {
            match self.settlement.class {
                Class::Outpost | Class::Hamlet => 75.0,
                Class::Village => 90.0,
                Class::Town => 110.0,
                Class::City => 140.0,
                Class::Metropolis => 170.0,
            }
        };
        match self.purpose {
            Purpose::Industrial => base * 1.35,
            Purpose::Mining | Purpose::Farming => base * 1.2,
            Purpose::Mixed => base,
        }
    }

    /// Lay a road over the easy ground from `from` towards `goal`, ending where
    /// `arrived` accepts or another road is met. Returns where it ended.
    pub(super) fn pave(
        &mut self,
        class: Road,
        from: Point,
        goal: Point,
        arrived: impl Fn(&Self, Point) -> bool,
    ) -> Option<Point> {
        self.pave_line(class, from, goal, arrived).last().copied()
    }

    /// As `pave`, returning the whole line laid.
    pub(super) fn pave_line(
        &mut self,
        class: Road,
        from: Point,
        goal: Point,
        arrived: impl Fn(&Self, Point) -> bool,
    ) -> Vec<Point> {
        let half = class.width() * 0.5 + 1.0;
        let line = route(
            self.ground,
            from,
            goal,
            class.slope(),
            |at| self.plots.near(at, half),
            |at| arrived(self, at),
        );
        if line.len() < 2 {
            return Vec::new();
        }
        let (ground, plots) = (self.ground, &self.plots);
        // Rounding the corners must not cut across something built: there the
        // road keeps to the way as found.
        let rounded = smooth(&line, PIECE);
        let line = if rounded.windows(2).any(|w| plots.crossed(w[0], w[1], half)) {
            resample(&line, PIECE)
        } else {
            rounded
        };
        self.network.lay(class, &line, |a, b| {
            ground.passable(a, b, class.slope() * 1.4) && !plots.crossed(a, b, half)
        })
    }

    /// A dry, free point `range` or less towards `bearing`.
    fn gate(&self, bearing: f64, range: f64) -> Option<Point> {
        (0..12)
            .map(|k| self.out(bearing, range * (1.0 - f64::from(k) * 0.05)))
            .find(|&at| self.ground.open(at).is_some())
    }

    pub(super) fn main_roads(&mut self) {
        let class = self.main_class();
        let port = self.settlement.port;
        let count = match self.settlement.class {
            Class::Outpost => 1,
            Class::Hamlet | Class::Village => 2,
            Class::Town => 3,
            Class::City => 5,
            Class::Metropolis => 7,
        };
        let count = if port { count.max(5) } else { count };
        let first = self.stream.unit() * TAU;
        let mut gates = Vec::new();
        for k in 0..count {
            let bearing = first + TAU * k as f64 / count as f64 + self.stream.between(-0.22, 0.22);
            // The first two roads of a port are its marked approaches.
            let class = if port && k < 2 && self.tier > Tier::Frontier {
                Road::Approach
            } else {
                class
            };
            let Some(gate) = self.gate(bearing, self.edge(bearing) * 0.94) else {
                continue;
            };
            let centre = self.centre;
            // A port's roads run out from beside its landing field, so every side
            // of it is served even where the ground farther out is too steep.
            let end = if port {
                let inner = (4..60)
                    .map(|step| self.out(bearing, f64::from(step) * 40.0))
                    .find(|&at| self.ground.open(at).is_some());
                inner.and_then(|inner| {
                    self.pave(class, inner, gate, |planner, at| {
                        distance(at, gate) < 40.0
                            || (k >= 2
                                && distance(at, inner) > 200.0
                                && planner.network.clearance(at, 40.0) < 14.0)
                    })
                })
            } else {
                self.pave(class, gate, centre, |planner, at| {
                    distance(at, centre) < 40.0
                        || (k > 0 && planner.network.clearance(at, 40.0) < 14.0)
                })
            };
            if end.is_some() {
                gates.push((bearing, gate));
            }
        }
        // Ring roads tie the spokes of a bigger place together; a port has one
        // round its landing field as well.
        let rings: &[f64] = match (port, self.settlement.class >= Class::Town) {
            (true, _) => &[0.16, 0.5],
            (false, true) => &[0.52],
            (false, false) => &[],
        };
        for &share in rings {
            let turn = self.stream.unit() * TAU;
            const CORNERS: usize = 9;
            let corners: Vec<Option<Point>> = (0..=CORNERS)
                .map(|k| {
                    let bearing = turn + TAU * (k % CORNERS) as f64 / CORNERS as f64;
                    self.gate(bearing, self.edge(bearing) * share)
                })
                .collect();
            let mut at = corners[0];
            for &next in corners.iter().skip(1) {
                let (Some(from), Some(to)) = (at, next) else {
                    at = next;
                    continue;
                };
                let end = self.pave(class.min(Road::Avenue), from, to, |_, point| {
                    distance(point, to) < 40.0
                });
                // Carry on from where it stopped if that was near the corner.
                at = end
                    .filter(|&end| distance(end, to) < distance(from, to))
                    .or(next);
            }
        }
    }

    /// Link pieces of road that stand apart to the largest, where the ground
    /// allows a way between them.
    pub(super) fn link_pieces(&mut self) {
        for _ in 0..4 {
            let pieces = self.network.pieces();
            let Some((main, others)) = pieces.split_first() else {
                return;
            };
            if others.is_empty() {
                return;
            }
            for piece in others.iter().take(12) {
                let mut pairs: Vec<(f64, Point, Point)> = piece
                    .iter()
                    .flat_map(|&a| main.iter().map(move |&b| (distance(a, b), a, b)))
                    .filter(|&(apart, ..)| apart < 900.0)
                    .collect();
                pairs.sort_by(|a, b| a.0.total_cmp(&b.0));
                // The nearest way may be shut: try from a few places along it.
                let mut tried: Vec<Point> = Vec::new();
                for (_, from, to) in pairs {
                    if tried.iter().any(|&at| distance(at, from) < 120.0) {
                        continue;
                    }
                    tried.push(from);
                    let class = self.street_class();
                    let end = self.pave(class, from, to, |_, at| distance(at, to) < 40.0);
                    // Done once it has reached the other side.
                    let reached = end.is_some_and(|end| {
                        self.network.pieces().iter().any(|joined| {
                            joined.iter().any(|&at| distance(at, end) < 1.0)
                                && joined.iter().any(|&at| distance(at, to) < 1.0)
                        })
                    });
                    if reached || tried.len() >= 6 {
                        break;
                    }
                }
            }
        }
    }

    /// A side street from `start` along `heading`, bending with the ground.
    fn walk(&mut self, start: Point, mut heading: f64, length: f64, gap: f64) -> Vec<Point> {
        let mut points = vec![start];
        let slope = self.street_class().slope();
        // High technology flattens and straightens; frontier places wander.
        let (stiff, wander) = match self.tier {
            Tier::Frontier => (1.2, 0.16),
            Tier::Settled => (2.6, 0.07),
            Tier::Advanced => (5.0, 0.03),
        };
        let drift = self.stream.between(-wander, wander);
        let mut at = start;
        let mut walked = 0.0;
        while walked < length {
            let Some(level) = (self.ground.height)(at) else {
                break;
            };
            let best = [0.0, -0.13, 0.13, -0.27, 0.27]
                .into_iter()
                .filter_map(|bend: f64| {
                    let next = towards(at, heading + bend + drift, PIECE);
                    if !self.ground.passable(at, next, slope) {
                        return None;
                    }
                    let rise = ((self.ground.height)(next)? - level).abs();
                    Some((rise * 1.4 + bend.abs() * stiff, bend, next))
                })
                .min_by(|a, b| a.0.total_cmp(&b.0));
            let Some((_, bend, next)) = best else {
                break;
            };
            heading += bend + drift;
            if self.share(next) > 0.97 {
                break;
            }
            points.push(next);
            at = next;
            walked += PIECE;
            // Close beside another street running the same way: end here.
            if walked > gap
                && self
                    .network
                    .parallel_within(next, [heading.cos(), heading.sin()], gap * 0.7)
            {
                break;
            }
        }
        points
    }

    /// Side streets: grown outwards from the main roads and from each other.
    pub(super) fn side_streets(&mut self) {
        let (most, depth) = match self.settlement.class {
            Class::Outpost => (1, 1),
            Class::Hamlet => (5, 1),
            Class::Village => (16, 2),
            Class::Town => (80, 3),
            Class::City => (230, 4),
            Class::Metropolis => (380, 4),
        };
        let block = self.block();
        let gap = block * 0.62;
        let mut seeds: Vec<(f64, Point, f64, u32)> = Vec::new();
        let (routes, _) = self.network.snapshot();
        for route in &routes {
            self.sprouts(&route.points, block, 0, &mut seeds);
        }
        seeds.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut queue: VecDeque<(f64, Point, f64, u32)> = seeds.into();
        let mut laid = 0;
        // No more street than there will be buildings to line it. A port's town
        // is packed round its field and has buildings enough for its grid.
        let wanted = if self.settlement.port {
            f64::INFINITY
        } else {
            self.most_buildings() as f64 * ROAD_PER_BUILDING
        };
        let mut paved = self.network.length();
        let budget = wanted.max(paved + wanted * 0.35);
        while let Some((share, start, heading, level)) = queue.pop_front() {
            if laid >= most || paved >= budget {
                break;
            }
            // Fewer streets towards the edge.
            if self.stream.unit() > 1.05 - 0.55 * share.powf(1.5) {
                continue;
            }
            let probe = towards(start, heading, block * 0.45);
            if self
                .network
                .parallel_within(probe, [heading.cos(), heading.sin()], gap)
            {
                continue;
            }
            let length = block * self.stream.between(1.6, 4.5);
            let points = self.walk(start, heading, length, gap);
            let (ground, plots) = (self.ground, &self.plots);
            let class = self.street_class();
            let line = self.network.lay(class, &points, |a, b| {
                ground.passable(a, b, class.slope()) && !plots.crossed(a, b, class.width() * 0.5)
            });
            if line.len() < 2 {
                continue;
            }
            laid += 1;
            paved += line.windows(2).map(|p| distance(p[0], p[1])).sum::<f64>();
            if level < depth {
                let mut more = Vec::new();
                self.sprouts(&resample(&line, PIECE), block, level + 1, &mut more);
                queue.extend(more);
            }
        }
    }

    /// Where side streets might leave a road: every block, to either side.
    fn sprouts(
        &mut self,
        line: &[Point],
        block: f64,
        level: u32,
        out: &mut Vec<(f64, Point, f64, u32)>,
    ) {
        let mut since = block * self.stream.between(0.4, 0.9);
        for pair in line.windows(2) {
            let length = distance(pair[0], pair[1]);
            since += length;
            if since < block {
                continue;
            }
            since = 0.0;
            let along = (pair[1][1] - pair[0][1]).atan2(pair[1][0] - pair[0][0]);
            for side in [FRAC_PI_2, -FRAC_PI_2] {
                let share = self.share(pair[1]);
                if share < 0.92 {
                    let skew = self.stream.between(-0.12, 0.12);
                    out.push((share, pair[1], along + side + skew, level));
                }
            }
        }
    }
}
