//! A sealed colony, for a world with no air or only ice: glass domes of mixed
//! sizes joined by pressurised passages, with houses under some and works and
//! storage under others. Outside there are only gas tanks, solar arrays and
//! landing pads: no roads, and nothing that needs air.

use super::geometry::{distance, point_segment, segments_cross, towards, Point, Rect};
use super::{Container, Fitting, FittingKind, Planner};
use crate::settlement::{self, Class, Material, Part, Shape, DOME_RISE};
use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, TAU};

/// The least clear ground between two domes' walls, metres.
const APART: f64 = 8.0;
/// Domes whose walls are within this may be joined a second way.
const NEAR_ENOUGH: f64 = 45.0;
/// The width of a passage between domes, metres.
const PASSAGE: f64 = 9.0;
/// The most solar panels in the fields round a sealed colony.
const MOST_PANELS: usize = 240;

struct Colony {
    /// Each dome's middle and width.
    domes: Vec<(Point, f64)>,
    /// The pairs joined by a passage.
    joined: Vec<(usize, usize)>,
}

impl Colony {
    /// The ends of the passage between two domes' walls.
    fn passage(&self, from: Point, wide: f64, to: usize) -> (Point, Point) {
        let (end, other) = self.domes[to];
        let bearing = (end[1] - from[1]).atan2(end[0] - from[0]);
        (
            towards(from, bearing, wide * 0.5),
            towards(end, bearing, -other * 0.5),
        )
    }

    /// Whether a passage from `a` to `b` stays clear of every dome but those
    /// it joins, and of every other passage.
    fn clear(&self, a: Point, b: Point, ends: [usize; 2]) -> bool {
        let domes = self.domes.iter().enumerate().all(|(index, &(at, wide))| {
            ends.contains(&index) || point_segment(at, a, b).0 > wide * 0.5 + PASSAGE
        });
        domes
            && self.joined.iter().all(|&(i, j)| {
                if ends.contains(&i) || ends.contains(&j) {
                    return true;
                }
                let (c, d) = self.passage(self.domes[i].0, self.domes[i].1, j);
                segments_cross(a, b, c, d).is_none()
            })
    }
}

impl Planner<'_> {
    /// Whether a dome this wide can stand at `at`: on dry, free, fairly flat
    /// ground, clear of the other domes.
    fn dome_fits(&self, colony: &Colony, at: Point, wide: f64) -> bool {
        let radius = wide * 0.5;
        if colony
            .domes
            .iter()
            .any(|&(other, size)| distance(at, other) < radius + size * 0.5 + APART)
        {
            return false;
        }
        let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
        let rim = (0..8).map(|k| towards(at, TAU * f64::from(k) / 8.0, radius + 3.0));
        for point in rim.chain([at]) {
            let Some(height) = self.ground.open(point) else {
                return false;
            };
            low = low.min(height);
            high = high.max(height);
        }
        high - low <= (wide * 0.05).max(3.0)
    }

    /// Choose the domes: the first near the middle, each further one beside one
    /// already there and joined to it.
    fn lay_domes(&mut self) -> Colony {
        let class = self.settlement.class;
        let band = f64::from(self.profile.band);
        let base = match class {
            Class::Outpost => 4.0,
            Class::Hamlet => 7.0,
            Class::Village => 11.0,
            Class::Town => 19.0,
            Class::City => 32.0,
            Class::Metropolis => 46.0,
        };
        let mut wanted = (base * (0.25 + 0.12 * band)).round().max(3.0) as usize;
        if self.settlement.port {
            wanted = wanted.max(26);
        }
        let reach = self.edge(0.0).max(260.0);
        let turn = self.stream.unit() * TAU;
        let mut colony = Colony {
            domes: Vec::new(),
            joined: Vec::new(),
        };
        // The first, searching outward from the middle past whatever holds it.
        let size = self.stream.between(90.0, 120.0);
        'first: for ring in 0..60 {
            let range = f64::from(ring) * 25.0;
            for k in 0..(1 + ring * 4) {
                let at = towards(
                    self.centre,
                    turn + TAU * f64::from(k) / f64::from(1 + ring * 4),
                    range,
                );
                if self.dome_fits(&colony, at, size) {
                    colony.domes.push((at, size));
                    break 'first;
                }
            }
        }
        if colony.domes.is_empty() {
            return colony;
        }
        let mut tries = 0;
        while colony.domes.len() < wanted && tries < wanted * 60 {
            tries += 1;
            // Mostly from the newer domes, so the colony spreads in arms.
            let count = colony.domes.len();
            let parent = if self.stream.unit() < 0.5 {
                count - 1 - self.stream.below(count.min(4))
            } else {
                self.stream.below(count)
            };
            let (from, wide) = colony.domes[parent];
            let roll = self.stream.unit();
            let size = if roll < 0.16 {
                self.stream.between(88.0, 130.0)
            } else if roll < 0.6 {
                self.stream.between(54.0, 80.0)
            } else {
                self.stream.between(32.0, 46.0)
            };
            let bearing = turn + FRAC_PI_4 * self.stream.below(8) as f64;
            let gap = self.stream.between(10.0, 24.0);
            let at = towards(from, bearing, (wide + size) * 0.5 + gap);
            if distance(at, self.centre) > reach || !self.dome_fits(&colony, at, size) {
                continue;
            }
            let (a, b) = colony.passage(at, size, parent);
            let middle = [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5];
            if self.ground.open(middle).is_none() || !colony.clear(a, b, [parent, count]) {
                continue;
            }
            colony.domes.push((at, size));
            colony.joined.push((parent, count));
        }
        // A second way between some neighbours.
        for i in 0..colony.domes.len() {
            for j in i + 1..colony.domes.len() {
                let ((a, wide), (b, other)) = (colony.domes[i], colony.domes[j]);
                if distance(a, b) - (wide + other) * 0.5 > NEAR_ENOUGH
                    || colony.joined.contains(&(i, j))
                    || self.stream.unit() > 0.4
                {
                    continue;
                }
                let (from, to) = colony.passage(a, wide, j);
                if colony.clear(from, to, [i, j]) {
                    colony.joined.push((i, j));
                }
            }
        }
        colony
    }

    /// The domes and passages of a sealed colony, what is in them and what
    /// stands outside.
    pub(super) fn sealed(&mut self) {
        let colony = self.lay_domes();
        if colony.domes.is_empty() {
            return;
        }
        // How much of the colony is works, by what it does.
        let works = f64::from(self.character.mining.max(self.character.industry));
        let share = (0.18 + 0.45 * works).clamp(0.18, 0.65);
        let mut industrial = Vec::with_capacity(colony.domes.len());
        for index in 0..colony.domes.len() {
            // The first is for living; the second for work, so every colony of
            // any size has both.
            industrial.push(index == 1 || (index > 1 && self.stream.unit() < share));
        }
        for (&(at, wide), &works) in colony.domes.iter().zip(&industrial) {
            settlement::dome(&mut self.plan.parts, at, wide);
            self.plots.take(Rect {
                centre: at,
                half: [wide * 0.5 + 2.0; 2],
                yaw: 0.0,
            });
            if works {
                self.works_inside(at, wide);
            } else {
                self.homes_inside(at, wide);
            }
        }
        for &(i, j) in &colony.joined {
            let (from, wide) = colony.domes[i];
            let (a, b) = colony.passage(from, wide, j);
            let bearing = (b[1] - a[1]).atan2(b[0] - a[0]);
            let length = distance(a, b);
            let part = Part {
                shape: Shape::Tube,
                material: Material::Metal,
                at: [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5],
                // A little into each wall.
                size: [length + 5.0, 5.5, PASSAGE],
                yaw: bearing,
            };
            self.plots.take(Rect {
                centre: part.at,
                half: [length * 0.5, PASSAGE * 0.5],
                yaw: bearing,
            });
            self.plan.parts.push(part);
        }
        self.outside(&colony);
    }

    /// Whether something this size, standing on `rect`, is under the glass of
    /// the dome at `at`.
    fn under_glass(at: Point, wide: f64, rect: &Rect, height: f64) -> bool {
        let far = rect
            .corners()
            .iter()
            .map(|&corner| distance(at, corner))
            .fold(0.0, f64::max);
        let radius = wide * 0.5;
        far < radius * 0.93
            && height < wide * DOME_RISE * (1.0 - (far / radius).powi(2)).sqrt() - 0.5
    }

    /// Houses and habitat modules on a grid under the glass.
    fn homes_inside(&mut self, at: Point, wide: f64) {
        let band = f64::from(self.profile.band);
        let lot = (wide / 6.0).clamp(11.0, 18.0);
        let turn = FRAC_PI_4 * self.stream.below(8) as f64;
        let grid = Rect {
            centre: at,
            half: [wide * 0.5; 2],
            yaw: turn,
        };
        let across = (wide * 0.5 / lot).ceil() as i32;
        let mut built = 0;
        for a in -across..=across {
            for b in -across..=across {
                if self.stream.unit() > 0.7 + 0.03 * band {
                    continue;
                }
                let centre = grid.point(f64::from(a) * lot, f64::from(b) * lot);
                let [x, height, z] = FittingKind::Habitat.size();
                let habitat = Rect {
                    centre,
                    half: [x * 0.5, z * 0.5],
                    yaw: turn,
                };
                if lot >= z + 1.0
                    && self.stream.unit() < 0.2
                    && Self::under_glass(at, wide, &habitat, height)
                {
                    self.plan.fittings.push(Fitting {
                        at: centre,
                        yaw: turn,
                        kind: FittingKind::Habitat,
                        paint: 0,
                    });
                    built += 1;
                    continue;
                }
                let house = Rect {
                    centre,
                    half: [
                        lot * self.stream.between(0.33, 0.42),
                        lot * self.stream.between(0.28, 0.36),
                    ],
                    yaw: turn + FRAC_PI_2 * self.stream.below(4) as f64,
                };
                // Mostly pitched-roof houses; a taller flat block here and
                // there in the busier colonies.
                let block = self.stream.unit() < 0.04 + 0.02 * band;
                let tall = if block {
                    self.stream.between(9.0, 11.0 + 1.5 * band)
                } else {
                    self.stream.between(5.0, 8.0)
                };
                // As tall as the glass above it allows.
                let height = [tall, 6.0, 4.5]
                    .into_iter()
                    .find(|&h| h <= tall && Self::under_glass(at, wide, &house, h));
                if let Some(height) = height {
                    let roof = self.stream.below(4) as u8;
                    let (shape, material) = if block && height > 8.0 {
                        (Shape::Block, Material::Metal)
                    } else {
                        (Shape::Gable, Material::Roof(roof))
                    };
                    self.house(house, height, shape, material);
                    built += 1;
                }
            }
        }
        if built == 0 {
            let house = Rect {
                centre: at,
                half: [wide * 0.14, wide * 0.11],
                yaw: turn,
            };
            self.house(house, 5.0, Shape::Gable, Material::Roof(0));
        }
    }

    fn house(&mut self, rect: Rect, height: f64, shape: Shape, material: Material) {
        self.plan.parts.push(Part {
            shape,
            material,
            at: rect.centre,
            size: [rect.half[0] * 2.0, height, rect.half[1] * 2.0],
            yaw: rect.yaw,
        });
    }

    /// Tanks, stacked containers, drums and plant on a working floor.
    fn works_inside(&mut self, at: Point, wide: f64) {
        use FittingKind as Kind;
        self.plan.parts.push(Part {
            shape: Shape::Disc,
            material: Material::Tarmac,
            at,
            size: [wide * 0.92, 0.12, wide * 0.92],
            yaw: 0.0,
        });
        let turn = FRAC_PI_4 * self.stream.below(8) as f64;
        let mut used: Vec<Rect> = Vec::new();
        let grid = Rect {
            centre: at,
            half: [wide * 0.5; 2],
            yaw: turn,
        };
        // The biggest thing the dome holds, in its middle.
        for kind in [Kind::LargeTank, Kind::ProcessTank, Kind::Generator] {
            let [x, height, z] = kind.size();
            let rect = Rect {
                centre: at,
                half: [x * 0.5, z * 0.5],
                yaw: turn,
            };
            if self.stream.unit() < 0.6 && Self::under_glass(at, wide, &rect, height) {
                self.tank_rows(rect, kind);
                used.push(rect);
                break;
            }
        }
        const CELL: f64 = 13.0;
        let across = (wide * 0.5 / CELL).ceil() as i32;
        for a in -across..=across {
            for b in -across..=across {
                if self.stream.unit() < 0.25 {
                    continue;
                }
                let centre = grid.point(f64::from(a) * CELL, f64::from(b) * CELL);
                let choice = self.stream.below(6);
                let (half, height) = match choice {
                    0 => ([4.2, 3.8], 8.1),
                    1 => ([3.6, 5.3], 2.6),
                    2 => ([3.6, 3.0], 2.7),
                    3 => ([3.2, 4.0], 5.6),
                    4 => ([2.2, 2.2], 1.0),
                    _ => ([3.5, 3.5], 7.3),
                };
                let rect = Rect {
                    centre,
                    half,
                    yaw: turn,
                };
                if !Self::under_glass(at, wide, &rect, height)
                    || used.iter().any(|other| rect.overlaps(other, 1.0))
                {
                    continue;
                }
                used.push(rect);
                let paint = self.stream.below(4) as u8;
                match choice {
                    0 => self.tank_rows(rect, Kind::UprightTank),
                    1 => self.tank_rows(rect, Kind::LongTank),
                    2 => self.tank_rows(rect, Kind::BulkTank),
                    // Containers two abreast, their length down the cell.
                    3 => {
                        for x in [-1.6, 1.6] {
                            let stack = 1 + self.stream.below(2) as u8;
                            self.plan.containers.push(Container {
                                at: rect.point(x, 0.0),
                                yaw: turn + FRAC_PI_2,
                                stack,
                                paint,
                            });
                        }
                    }
                    4 => self.tank_rows(rect, Kind::Drums),
                    _ => self.tank_rows(rect, Kind::SphereTank),
                }
            }
        }
        if used.is_empty() {
            let rect = Rect {
                centre: at,
                half: [4.0; 2],
                yaw: turn,
            };
            self.tank_rows(rect, Kind::UprightTank);
        }
    }

    /// Gas tanks, solar arrays and landing pads around the domes.
    fn outside(&mut self, colony: &Colony) {
        use FittingKind as Kind;
        let centre = self.centre;
        let reach = colony
            .domes
            .iter()
            .map(|&(at, wide)| distance(centre, at) + wide * 0.5)
            .fold(0.0, f64::max);
        let class = self.settlement.class;
        let size = match class {
            Class::Outpost | Class::Hamlet => 1,
            Class::Village | Class::Town => 2,
            Class::City | Class::Metropolis => 3,
        } + usize::from(self.settlement.port);
        let around = |planner: &mut Self| {
            let bearing = planner.stream.unit() * TAU;
            // Beside a dome on that side where there is one, else the edge.
            let range = reach * planner.stream.between(0.45, 1.1);
            (towards(centre, bearing, range), bearing + FRAC_PI_2)
        };
        let farms = [
            (Kind::SphereTank, [8.0, 8.0]),
            (Kind::LongTank, [5.0, 6.0]),
            (Kind::UprightTank, [4.0, 4.0]),
        ];
        for k in 0..size * 2 {
            let (kind, half) = farms[k % farms.len()];
            let (wanted, yaw) = around(self);
            let Some(rect) = self.find_room(wanted, [half[0] + 1.5, half[1] + 1.5], yaw, 400.0)
            else {
                continue;
            };
            self.patch(Material::Concrete, rect);
            self.plots.take(rect);
            self.tank_rows(Rect { half, ..rect }, kind);
        }
        // With no air to dim it the sun is the cheapest power there is: great
        // fields of panels, of both designs turn about.
        let mut panels = 0;
        for k in 0..size + 4 {
            if panels >= MOST_PANELS {
                break;
            }
            let (wanted, _) = around(self);
            let columns = 5 + self.stream.below(4);
            let rows = 3 + self.stream.below(3);
            let kind = if k % 2 == 0 {
                Kind::Solar
            } else {
                Kind::SolarLong
            };
            panels += self.solar_farm(wanted, columns, rows, kind);
        }
        // A port has pads of its own.
        if self.settlement.port {
            return;
        }
        let side: f64 = match class {
            Class::Outpost | Class::Hamlet => 34.0,
            Class::Village => 44.0,
            _ => 60.0,
        };
        for k in 0..size {
            let bearing = self.stream.unit() * TAU;
            let wanted = towards(centre, bearing, reach + side);
            let Some(apron) = self.find_room(wanted, [side * 0.85; 2], bearing, side * 5.0) else {
                continue;
            };
            self.patch(Material::Tarmac, apron);
            self.landing_zones(apron, k * 2);
            self.plots.take(apron);
        }
    }
}
