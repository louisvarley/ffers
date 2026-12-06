//! The works and colony equipment stood about a settlement: storage tanks in
//! industrial lots and mine yards, and the habitats, hangars, solar arrays and
//! masts of frontier places. The domes of sealed worlds are in `domes`.

use super::geometry::{Point, Rect};
use super::Planner;
use crate::planet::{Purpose, Tier};
use crate::settlement::{Class, Material};
use std::f64::consts::{FRAC_PI_2, TAU};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FittingKind {
    SphereTank,
    UprightTank,
    LongTank,
    /// A short lying tank on blocks.
    BulkTank,
    /// A storage tank the size of a house.
    LargeTank,
    /// A tall chemical works tank.
    ProcessTank,
    /// Oil drums on a pallet.
    Drums,
    Habitat,
    Hangar,
    Dome,
    BioZone,
    Solar,
    RadarMast,
    CommsMast,
    Dish,
    Generator,
    /// A works: a factory hall with its ducts and a stack.
    Factory,
    /// A tenement tower of the poorer, grimier cities.
    Slum,
    /// A house of a settled place; its paint says which of the models.
    Home,
    /// A house for the frontier; its paint says which of the models.
    Cabin,
    /// A pair of tall towers the approach road of a port runs between.
    Gateway,
}

/// How many models of each kind of house there are (`Fitting::paint` picks).
pub const HOME_MODELS: u8 = 10;
pub const CABIN_MODELS: u8 = 4;

impl FittingKind {
    pub const ALL: [FittingKind; 21] = [
        FittingKind::SphereTank,
        FittingKind::UprightTank,
        FittingKind::LongTank,
        FittingKind::BulkTank,
        FittingKind::LargeTank,
        FittingKind::ProcessTank,
        FittingKind::Drums,
        FittingKind::Habitat,
        FittingKind::Hangar,
        FittingKind::Dome,
        FittingKind::BioZone,
        FittingKind::Solar,
        FittingKind::RadarMast,
        FittingKind::CommsMast,
        FittingKind::Dish,
        FittingKind::Generator,
        FittingKind::Factory,
        FittingKind::Slum,
        FittingKind::Home,
        FittingKind::Cabin,
        FittingKind::Gateway,
    ];

    /// Its width across, height and depth, metres.
    pub fn size(self) -> [f64; 3] {
        match self {
            FittingKind::SphereTank => [6.8, 7.3, 6.8],
            FittingKind::UprightTank => [2.5, 8.1, 2.2],
            FittingKind::LongTank => [2.1, 2.6, 10.5],
            FittingKind::BulkTank => [2.4, 2.7, 5.8],
            FittingKind::LargeTank => [15.7, 15.3, 14.2],
            FittingKind::ProcessTank => [10.0, 14.2, 9.0],
            FittingKind::Drums => [1.25, 1.0, 1.25],
            FittingKind::Habitat => [8.4, 9.0, 11.3],
            FittingKind::Hangar => [11.2, 7.1, 17.4],
            FittingKind::Dome => [16.8, 8.8, 24.0],
            FittingKind::BioZone => [49.9, 7.7, 14.8],
            FittingKind::Solar => [5.0, 3.7, 4.2],
            FittingKind::RadarMast => [4.4, 21.2, 3.2],
            FittingKind::CommsMast => [4.4, 21.0, 3.1],
            FittingKind::Dish => [4.7, 6.3, 3.8],
            FittingKind::Generator => [11.1, 8.7, 7.8],
            FittingKind::Factory => [34.0, 29.7, 33.2],
            FittingKind::Slum => [24.0, 24.0, 24.0],
            FittingKind::Home => [14.0, 9.7, 14.4],
            FittingKind::Cabin => [13.0, 7.6, 11.1],
            FittingKind::Gateway => [33.8, 28.2, 4.6],
        }
    }
}

/// One piece of equipment standing on the ground.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fitting {
    pub at: Point,
    /// The turn of its width from east towards north, radians.
    pub yaw: f64,
    pub kind: FittingKind,
    /// Which of its paints, where it comes in several.
    pub paint: u8,
}

/// The gap left between tanks standing together, metres.
const TANK_GAP: f64 = 1.2;

/// How far from the road's middle the gateway's feet stand, metres.
const GATEWAY_FEET: f64 = 14.0;
/// The room each foot of a gateway takes, metres.
const GATEWAY_FOOT_ROOM: f64 = 6.0;
/// The nearest a gateway stands to a junction or the end of its road, metres.
const GATEWAY_CLEAR: f64 = 35.0;

impl Planner<'_> {
    /// A gateway over each spaceport approach road of a place with towns' worth of
    /// technology, a way along the road where it runs straight and nothing stands
    /// by its feet. The roads are laid by now; it draws nothing from the random
    /// stream, so what is placed after it is as it was.
    pub(super) fn gateways(&mut self) {
        if self.tier == Tier::Frontier || self.under_domes() {
            return;
        }
        for route in self.plan.routes.clone() {
            if route.class != super::Road::Approach {
                continue;
            }
            // Places along the road, ten metres apart, from the middle outwards.
            let places = super::life::along(&route.points, GATEWAY_CLEAR, 10.0);
            let total: f64 = route
                .points
                .windows(2)
                .map(|pair| super::geometry::distance(pair[0], pair[1]))
                .sum();
            let mut order: Vec<usize> = (2..places.len().saturating_sub(2)).collect();
            order.sort_by(|&a, &b| {
                let far = |k: usize| (k as f64 * 10.0 + GATEWAY_CLEAR - total * 0.5).abs();
                far(a).total_cmp(&far(b))
            });
            for k in order {
                let (at, heading) = places[k];
                // Straight for twenty metres either way, and clear of any junction.
                let straight = [k - 2, k + 2]
                    .iter()
                    .all(|&n| (places[n].1 - heading).sin().abs() < 0.05);
                if !straight
                    || self
                        .plan
                        .junctions
                        .iter()
                        .any(|junction| super::geometry::distance(junction.at, at) < GATEWAY_CLEAR)
                {
                    continue;
                }
                let across = heading + FRAC_PI_2;
                let feet = [-GATEWAY_FEET, GATEWAY_FEET]
                    .map(|side| super::geometry::towards(at, across, side));
                if feet
                    .iter()
                    .any(|&foot| self.ground.open(foot).is_none() || self.plots.near(foot, 3.0))
                {
                    continue;
                }
                // Nothing already planted stands where a foot comes down.
                let clear = |at: Point| {
                    feet.iter()
                        .all(|&foot| super::geometry::distance(at, foot) > GATEWAY_FOOT_ROOM)
                };
                self.plan.lamps.retain(|lamp| clear(lamp.at));
                self.plan.trees.retain(|tree| clear(tree.at));
                self.plan.fittings.push(Fitting {
                    at,
                    yaw: across,
                    kind: FittingKind::Gateway,
                    paint: 0,
                });
                break;
            }
        }
    }

    /// As many of `kind` as fill `rect`, up to three each way, in one paint.
    pub(super) fn tank_rows(&mut self, rect: Rect, kind: FittingKind) {
        let [wide, _, deep] = kind.size();
        let count = |half: f64, size: f64| {
            (((half * 2.0 + TANK_GAP) / (size + TANK_GAP)) as usize).clamp(1, 3)
        };
        let across = count(rect.half[0], wide);
        let along = count(rect.half[1], deep);
        let paint = self.stream.below(4) as u8;
        let place =
            |k: usize, of: usize, size: f64| (k as f64 - (of - 1) as f64 * 0.5) * (size + TANK_GAP);
        for i in 0..across {
            for j in 0..along {
                self.plan.fittings.push(Fitting {
                    at: rect.point(place(i, across, wide), place(j, along, deep)),
                    yaw: rect.yaw,
                    kind,
                    paint,
                });
            }
        }
    }

    /// An industrial lot of storage tanks on a tarmac floor.
    pub(super) fn tank_farm(&mut self, rect: Rect) {
        use FittingKind as Kind;
        self.patch(Material::Tarmac, rect);
        // Any kind of tank the lot has room for.
        let room: Vec<Kind> = [
            Kind::UprightTank,
            Kind::SphereTank,
            Kind::LongTank,
            Kind::BulkTank,
            Kind::ProcessTank,
            Kind::LargeTank,
        ]
        .into_iter()
        .filter(|kind| {
            let [wide, _, deep] = kind.size();
            wide <= rect.half[0] * 2.0 && deep <= rect.half[1] * 2.0
        })
        .collect();
        if !room.is_empty() {
            let kind = room[self.stream.below(room.len())];
            self.tank_rows(rect, kind);
        }
    }

    /// Stand one piece near `wanted` where it has room; returns whether it did.
    fn fit_near(&mut self, kind: FittingKind, wanted: Point, yaw: f64, search: f64) -> bool {
        self.fit_near_of(kind, wanted, yaw, search, 4)
    }

    /// As `fit_near`, in one of `paints` paints or models.
    fn fit_near_of(
        &mut self,
        kind: FittingKind,
        wanted: Point,
        yaw: f64,
        search: f64,
        paints: u8,
    ) -> bool {
        let [wide, _, deep] = kind.size();
        let half = [wide * 0.5 + 1.5, deep * 0.5 + 1.5];
        let Some(rect) = self.find_room(wanted, half, yaw, search) else {
            return false;
        };
        self.patch(Material::Concrete, rect);
        self.plots.take(rect);
        let paint = self.stream.below(usize::from(paints)) as u8;
        self.plan.fittings.push(Fitting {
            at: rect.centre,
            yaw,
            kind,
            paint,
        });
        true
    }

    /// A spot on the outskirts, and the way a thing there faces.
    fn outskirt(&mut self) -> (Point, f64) {
        let bearing = self.stream.unit() * TAU;
        let range =
            (self.edge(bearing) * self.stream.between(1.0, 1.3)).min(self.ground.extent * 0.85);
        (self.out(bearing, range), bearing + FRAC_PI_2)
    }

    /// An array of solar panels in rows near `wanted`.
    pub(super) fn solar_farm(&mut self, wanted: Point, yaw: f64, columns: usize, rows: usize) {
        let [wide, _, deep] = FittingKind::Solar.size();
        let half = [
            columns as f64 * (wide + 2.0) * 0.5,
            rows as f64 * (deep + 3.0) * 0.5,
        ];
        let Some(field) = self.find_room(wanted, half, yaw, 400.0) else {
            return;
        };
        self.plots.take(field);
        for i in 0..columns {
            for j in 0..rows {
                self.plan.fittings.push(Fitting {
                    at: field.point(
                        -half[0] + (wide + 2.0) * (i as f64 + 0.5),
                        -half[1] + (deep + 3.0) * (j as f64 + 0.5),
                    ),
                    yaw,
                    kind: FittingKind::Solar,
                    paint: 0,
                });
            }
        }
    }

    /// The equipment a place with air needs by its world and standing: a whole
    /// outpost's worth on the frontier, a mast elsewhere.
    pub(super) fn equipment(&mut self) {
        use FittingKind as Kind;
        let class = self.settlement.class;
        let size: usize = match class {
            Class::Outpost | Class::Hamlet => 1,
            Class::Village | Class::Town => 2,
            Class::City | Class::Metropolis => 3,
        };
        let industrial = matches!(self.purpose, Purpose::Industrial | Purpose::Mining);
        let mut wanted: Vec<(Kind, usize)> = Vec::new();
        let mut solar = None;
        if self.tier == Tier::Frontier {
            wanted.extend([
                (Kind::Habitat, size),
                (Kind::Hangar, 1),
                (Kind::Generator, 1),
                (Kind::BulkTank, size),
                (Kind::CommsMast, 1),
                (Kind::Dish, usize::from(size > 1)),
            ]);
            solar = Some(2 + size);
        } else if class >= Class::Village {
            let works = if industrial { size } else { 0 };
            wanted.extend([
                (Kind::LargeTank, works),
                (Kind::ProcessTank, works.min(1)),
                (Kind::SphereTank, works.min(1)),
                (Kind::RadarMast, 1),
                (Kind::CommsMast, usize::from(size > 2)),
                (Kind::Hangar, usize::from(self.settlement.port)),
                (Kind::Generator, usize::from(industrial)),
            ]);
        }
        for (kind, count) in wanted {
            for _ in 0..count {
                let (at, yaw) = self.outskirt();
                self.fit_near(kind, at, yaw, 400.0);
            }
        }
        if let Some(columns) = solar {
            let (at, yaw) = self.outskirt();
            self.solar_farm(at, yaw, columns, 2);
        }
        self.works_and_homes(class, industrial);
    }

    /// The bought factories, tenements and houses, stood about the outskirts
    /// last, so that what is placed above them is as it was.
    fn works_and_homes(&mut self, class: Class, industrial: bool) {
        use FittingKind as Kind;
        let character = self.character;
        let mut wanted: Vec<(Kind, usize, u8)> = Vec::new();
        let works = industrial || (class >= Class::City && character.industry >= 0.3);
        if self.tier != Tier::Frontier && class >= Class::Village && works {
            wanted.push((Kind::Factory, if class >= Class::City { 2 } else { 1 }, 1));
        }
        // The poorer, grimier big places have tenements.
        let rundown = character.grime + (1.0 - character.wealth) > 0.9;
        if class >= Class::Town && rundown && !self.settlement.port {
            let count = match class {
                Class::Town => 1,
                Class::City => 2,
                _ => 3,
            };
            wanted.push((Kind::Slum, count, 1));
        }
        if self.tier == Tier::Frontier {
            let count = if class >= Class::Village { 4 } else { 2 };
            wanted.push((Kind::Cabin, count, CABIN_MODELS));
        } else if self.purpose != Purpose::Mining {
            let count = match class {
                Class::Outpost => 0,
                Class::Hamlet => 2,
                Class::Village => 4,
                Class::Town => 6,
                Class::City | Class::Metropolis => 8,
            };
            wanted.push((Kind::Home, count, HOME_MODELS));
        }
        for (kind, count, models) in wanted {
            for _ in 0..count {
                let (at, yaw) = self.outskirt();
                self.fit_near_of(kind, at, yaw, 400.0, models);
            }
        }
    }
}
