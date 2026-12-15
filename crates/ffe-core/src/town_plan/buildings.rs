//! Buildings: placed on plots along the road frontages, set back from the road
//! and turned to it, never over a road or each other, only on level dry ground,
//! with what is built by district and thinning towards the edge.

use super::geometry::{distance, Point, Rect};
use super::{Planner, Road};
use crate::planet::{Purpose, Tier};
use crate::settlement::{Class, Material, Part, Shape};
use std::f64::consts::{FRAC_PI_2, PI, TAU};

/// What a part of a town is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum District {
    Core,
    Commercial,
    Residential,
    Industrial,
    /// Warehouses beside a port.
    Freight,
}

/// A building to place: its shape, width along the road, depth, height and the
/// room in front of it.
struct Lot {
    shape: Shape,
    material: Material,
    width: f64,
    depth: f64,
    height: f64,
    setback: f64,
}

impl Planner<'_> {
    /// The most buildings a place of this size holds.
    pub(super) fn most_buildings(&self) -> usize {
        let base = match self.settlement.class {
            Class::Outpost => 12,
            Class::Hamlet => 36,
            Class::Village => 130,
            Class::Town => 620,
            Class::City => 1_700,
            Class::Metropolis => 2_900,
        };
        let band = 0.6 + 0.4 * f64::from(self.profile.band) / 9.0;
        let base = if self.settlement.port {
            (base.max(1_700) as f64 * band) as usize
        } else {
            (base as f64 * band) as usize
        };
        match self.purpose {
            Purpose::Mixed => base,
            Purpose::Industrial => base * 2 / 3,
            Purpose::Farming | Purpose::Mining => base / 2,
        }
    }

    /// How likely a plot `share` of the way out is built on.
    fn fill(&self, share: f64) -> f64 {
        let base = 0.97 - 0.68 * share.clamp(0.0, 1.0).powf(1.4);
        let purpose = match self.purpose {
            Purpose::Mixed => 1.0,
            Purpose::Industrial => 0.85,
            Purpose::Farming => 0.72,
            Purpose::Mining => 0.62,
        };
        let tier = if self.tier == Tier::Frontier {
            0.75
        } else {
            1.0
        };
        let band = 0.7 + 0.3 * f64::from(self.profile.band) / 9.0;
        base * purpose * tier * band
    }

    pub(super) fn district(&mut self, at: Point, class: Road) -> District {
        let share = self.share(at);
        let to = [at[0] - self.centre[0], at[1] - self.centre[1]];
        let off = (to[1].atan2(to[0]) - self.industry + PI).rem_euclid(TAU) - PI;
        let (wide, inner) = match self.purpose {
            Purpose::Industrial => (2.1, 0.15),
            Purpose::Mining => (1.4, 0.35),
            _ => (0.35 + 0.7 * f64::from(self.character.industry), 0.42),
        };
        if self.settlement.port && at[0].hypot(at[1]) < 700.0 && self.beside_reserved(at, 120.0) {
            District::Freight
        } else if self.profile.polluted || (off.abs() < wide && share > inner) {
            District::Industrial
        } else if !self.settlement.port && self.settlement.class >= Class::Town && share < 0.28 {
            District::Core
        } else if class >= Road::Avenue && share < 0.65 {
            District::Commercial
        } else {
            District::Residential
        }
    }

    /// The twisty spires were too tall; keep them as the exception at a
    /// smaller scale.
    const SPIRE_SCALE: f64 = 0.6;
    const SPIRE_LIMIT: f64 = 40.0;

    fn lot(&mut self, district: District, share: f64) -> Lot {
        let tech = f64::from(self.character.tech);
        let band = self.profile.band;
        let class = self.settlement.class;
        let frontier = self.tier == Tier::Frontier;
        let port = self.settlement.port;
        // A town's walls keep to the tones of its means: earth and ochre on the
        // frontier, white and slate where there is money and technology, grey
        // and steel blue where there is neither.
        let tone = {
            let raw = (self.settlement.seed >> 8) as u8 & 7;
            let tones: &[u8] = match self.tier {
                Tier::Frontier => &[1, 2, 6, 0],
                Tier::Settled => &[],
                Tier::Advanced if self.character.wealth >= 0.45 => &[4, 3, 7, 4],
                Tier::Advanced => &[5, 7, 3, 5],
            };
            tones
                .get(usize::from(raw) % tones.len().max(1))
                .copied()
                .unwrap_or(raw)
        };
        let wall = Material::Wall((tone + self.stream.below(3) as u8) & 7);
        let roof = Material::Roof((tone + self.stream.below(4) as u8) & 7);
        // Nothing round a port stands tall: ships fly in over it.
        let ceiling = if port { 26.0 } else { 62.0 };
        let s = &mut self.stream;
        let mut lot = match district {
            District::Core if class >= Class::City && !frontier && s.unit() < 0.2 + 0.55 * tech => {
                let width = s.between(22.0, 38.0);
                let shape = match s.below(5) {
                    0 => Shape::Round,
                    // The owner wants the twisty spires back on the skyline.
                    1 => Shape::Spire,
                    _ => Shape::Tower,
                };
                let height = s.between(26.0, 34.0 + 30.0 * tech * (1.0 - share));
                Lot {
                    shape,
                    material: if s.below(3) == 0 {
                        Material::Glass
                    } else {
                        wall
                    },
                    width,
                    depth: width * s.between(0.7, 1.0),
                    // They were oversized before; the spire stays the tallest
                    // silhouette but at a smaller scale.
                    height: if shape == Shape::Spire {
                        (height * Self::SPIRE_SCALE).min(Self::SPIRE_LIMIT)
                    } else {
                        height
                    },
                    setback: 5.0,
                }
            }
            District::Core | District::Commercial => Lot {
                shape: Shape::Block,
                material: wall,
                width: s.between(18.0, 34.0),
                depth: s.between(13.0, 24.0),
                height: if frontier {
                    s.between(6.0, 10.0)
                } else {
                    s.between(10.0, 16.0 + 14.0 * tech)
                },
                setback: 3.5,
            },
            District::Residential => {
                let dense = class >= Class::City && band >= 6 && !frontier;
                if dense && s.unit() < 0.55 - 0.4 * share {
                    Lot {
                        shape: Shape::Block,
                        material: wall,
                        width: s.between(24.0, 40.0),
                        depth: s.between(13.0, 18.0),
                        height: s.between(13.0, 18.0 + 3.0 * f64::from(band)),
                        setback: 6.0,
                    }
                } else {
                    let gable = s.unit() < if frontier { 0.5 } else { 0.7 };
                    Lot {
                        shape: if gable { Shape::Gable } else { Shape::Block },
                        material: if gable { roof } else { wall },
                        // A detached house takes about 10 m by 10 m.
                        width: s.between(9.0, 11.5),
                        depth: s.between(9.0, 11.0),
                        height: s.between(4.5, 7.5),
                        setback: s.between(3.0, 6.0),
                    }
                }
            }
            District::Industrial => {
                if s.unit() < 0.14 {
                    let width = s.between(9.0, 36.0);
                    Lot {
                        shape: Shape::Silo,
                        material: Material::Metal,
                        width,
                        depth: width,
                        height: s.between(13.0, 28.0),
                        setback: 9.0,
                    }
                } else {
                    Lot {
                        shape: Shape::Block,
                        material: Material::Metal,
                        width: s.between(30.0, 68.0),
                        depth: s.between(20.0, 42.0),
                        height: s.between(7.0, 14.0),
                        setback: 11.0,
                    }
                }
            }
            District::Freight => Lot {
                shape: Shape::Block,
                material: Material::Metal,
                width: s.between(24.0, 46.0),
                depth: s.between(18.0, 30.0),
                height: s.between(7.0, 12.0),
                setback: 9.0,
            },
        };
        lot.height = lot.height.min(ceiling);
        lot
    }

    pub(super) fn buildings(&mut self) {
        let (mut routes, _) = self.network.snapshot();
        // The middle first, so a limit thins the edge and not one side.
        routes.sort_by(|a, b| {
            let middle = |points: &[Point]| self.share(points[points.len() / 2]);
            middle(&a.points).total_cmp(&middle(&b.points))
        });
        let most = self.most_buildings();
        let mut built = 0;
        for route in &routes {
            if route.class == Road::Track && self.settlement.class > Class::Village {
                continue;
            }
            for side in [1.0, -1.0] {
                built += self.frontage(&route.points, route.class, side, most - built.min(most));
            }
            if built >= most {
                break;
            }
        }
    }

    /// Build along one side of a road; returns how many went up.
    fn frontage(&mut self, line: &[Point], class: Road, side: f64, most: usize) -> usize {
        let lengths: Vec<f64> = line.windows(2).map(|p| distance(p[0], p[1])).collect();
        let total: f64 = lengths.iter().sum();
        let place = |walked: f64| -> (Point, f64) {
            let mut left = walked;
            for (i, &length) in lengths.iter().enumerate() {
                if left <= length || i + 1 == lengths.len() {
                    let (a, b) = (line[i], line[i + 1]);
                    let share = (left / length.max(1e-9)).clamp(0.0, 1.0);
                    return (
                        [a[0] + (b[0] - a[0]) * share, a[1] + (b[1] - a[1]) * share],
                        (b[1] - a[1]).atan2(b[0] - a[0]),
                    );
                }
                left -= length;
            }
            (line[0], 0.0)
        };
        let mut walked = self.stream.between(2.0, 12.0);
        let mut built = 0;
        while walked < total && built < most {
            let (near, _) = place(walked);
            let district = self.district(near, class);
            let share = self.share(near);
            let lot = self.lot(district, share);
            let (at, along) = place(walked + lot.width * 0.5);
            let out = class.width() * 0.5 + lot.setback + lot.depth * 0.5;
            let normal = along + FRAC_PI_2 * side;
            let rect = Rect {
                centre: super::geometry::towards(at, normal, out),
                half: [lot.width * 0.5, lot.depth * 0.5],
                yaw: along,
            };
            let spread = self.share(rect.centre);
            let wanted = spread < 1.0 && self.stream.unit() < self.fill(spread);
            if wanted
                && self.ground.level(&rect)
                && self.plots.free(&rect, 3.0)
                && !self.network.touches(&rect, 1.5)
            {
                self.raise(rect, lot, district);
                built += 1;
                walked += rect.half[0] * 2.0 + self.stream.between(3.0, 9.0);
            } else if wanted {
                walked += 7.0;
            } else {
                walked += lot.width + 6.0;
            }
        }
        built
    }

    fn raise(&mut self, rect: Rect, lot: Lot, district: District) {
        self.plots.take(rect);
        // A works' round lot is a stand of storage tanks.
        if lot.shape == Shape::Silo && district == District::Industrial {
            self.tank_farm(rect);
            return;
        }
        self.plan.parts.push(Part {
            shape: lot.shape,
            material: lot.material,
            at: rect.centre,
            size: [rect.half[0] * 2.0, lot.height, rect.half[1] * 2.0],
            yaw: rect.yaw,
        });
        // Works and warehouses keep containers in their yards.
        let stores = match district {
            District::Freight => 0.55,
            District::Industrial => 0.22 + 0.3 * f64::from(self.character.mining),
            _ => 0.0,
        };
        if lot.shape == Shape::Block && self.stream.unit() < stores {
            self.stockyard(rect);
        }
    }

    /// A few containers beside a shed, where there is room.
    fn stockyard(&mut self, shed: Rect) {
        let end = if self.stream.unit() < 0.5 { -1.0 } else { 1.0 };
        let paint = self.stream.below(4) as u8;
        let count = 2 + self.stream.below(4);
        // Some yards hold lying tanks or oil drums in place of boxes.
        let roll = self.stream.unit();
        let tanks = roll < 0.3;
        let drums = (0.3..0.42).contains(&roll);
        let wide = if tanks { 5.6 } else { 4.0 };
        let yard = Rect {
            centre: shed.point(end * (shed.half[0] + wide + 4.0), 0.0),
            half: [wide, count as f64 * 1.8 + 1.0],
            yaw: shed.yaw,
        };
        if !self.ground.level(&yard)
            || !self.plots.free(&yard, 0.5)
            || self.network.touches(&yard, 1.0)
        {
            return;
        }
        if tanks {
            self.plots.take(yard);
            self.patch(Material::Tarmac, yard);
            // Each lies across the yard, side by side down it.
            for k in 0..count {
                let z = -yard.half[1] + 2.8 + 3.5 * k as f64;
                self.plan.fittings.push(super::Fitting {
                    at: yard.point(0.0, z),
                    yaw: yard.yaw + FRAC_PI_2,
                    kind: super::FittingKind::LongTank,
                    paint,
                });
            }
            return;
        }
        if drums {
            self.plots.take(yard);
            self.patch(Material::Tarmac, yard);
            // Pallets two abreast, in mixed colours.
            for row in 0..count * 2 {
                for x in [-1.0, 1.0] {
                    let z = -yard.half[1] + 1.6 + 1.7 * row as f64;
                    let paint = self.stream.below(4) as u8;
                    if z < yard.half[1] - 0.8 && self.stream.unit() < 0.45 {
                        self.plan.fittings.push(super::Fitting {
                            at: yard.point(x, z),
                            yaw: yard.yaw,
                            kind: super::FittingKind::Drums,
                            paint,
                        });
                    }
                }
            }
            return;
        }
        for k in 0..count {
            let z = -yard.half[1] + 2.8 + 3.5 * k as f64;
            let at = yard.point(0.0, z);
            let stack = 1 + self.stream.below(2) as u8;
            self.plan.containers.push(super::Container {
                at,
                yaw: shed.yaw,
                stack,
                paint,
            });
        }
        self.plots.take(yard);
    }

    /// Paving under the denser places' buildings and aprons under the works.
    pub(super) fn yards(&mut self) {
        if self.settlement.class < Class::Town && !self.settlement.port {
            return;
        }
        let yards: Vec<Part> = self
            .plan
            .parts
            .iter()
            .filter(|part| {
                matches!(
                    part.shape,
                    Shape::Block | Shape::Tower | Shape::Spire | Shape::Round
                ) && part.size[1] >= 3.0
            })
            .map(|part| Part {
                shape: Shape::Flat,
                material: if part.material == Material::Metal {
                    Material::Tarmac
                } else {
                    Material::Concrete
                },
                at: part.at,
                size: [part.size[0] + 5.0, 0.2, part.size[2] + 5.0],
                yaw: part.yaw,
            })
            .collect();
        self.plan.parts.extend(yards);
    }
}
