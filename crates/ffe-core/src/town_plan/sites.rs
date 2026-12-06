//! The places a settlement is built round: landing pads, farms and their
//! tracks, mines with their containers, and open squares.

use super::geometry::{distance, towards, Point, Rect};
use super::{Container, FittingKind, Planner, Road, Tree};
use crate::planet::{Purpose, Tier};
use crate::settlement::{Class, Climate, Material, Part, Shape};
use std::f64::consts::{FRAC_PI_2, TAU};

impl Planner<'_> {
    fn solid(&mut self, shape: Shape, material: Material, rect: Rect, height: f64) {
        self.plan.parts.push(Part {
            shape,
            material,
            at: rect.centre,
            size: [rect.half[0] * 2.0, height, rect.half[1] * 2.0],
            yaw: rect.yaw,
        });
        self.plots.take(rect);
    }

    /// A road from a site to the nearest road of the town.
    fn connect(&mut self, class: Road, from: Point) -> bool {
        let centre = self.centre;
        // A sealed colony has no streets: the road runs up to its domes.
        let streets = self.network.length() > 0.0;
        self.pave(class, from, centre, |planner, at| {
            if streets {
                planner.network.clearance(at, 40.0) < 14.0 || planner.beside_reserved(at, 40.0)
            } else {
                // Well in from where it started, beside a dome: not
                // merely beside the yard it leaves.
                distance(at, centre) < distance(from, centre) - 220.0
                    && planner.plots.near(at, 40.0)
            }
        })
        .is_some()
    }

    pub(super) fn landing_pads(&mut self) {
        let count = match self.settlement.class {
            Class::Outpost | Class::Hamlet | Class::Village => 1,
            Class::Town => 2,
            Class::City => 3,
            Class::Metropolis => 5,
        } + usize::from(self.profile.band >= 7);
        // A port has pads of its own.
        if self.settlement.port {
            return;
        }
        let side = match self.settlement.class {
            Class::Outpost | Class::Hamlet => 34.0,
            Class::Village => 44.0,
            _ => 60.0,
        };
        let start = self.stream.unit() * TAU;
        for k in 0..count {
            let bearing = start + TAU * k as f64 / count as f64 + self.stream.between(-0.3, 0.3);
            let wanted = self.out(bearing, self.edge(bearing) * 0.98 + side);
            let Some(apron) = self.find_room(wanted, [side * 0.85; 2], bearing, side * 5.0) else {
                continue;
            };
            self.patch(Material::Tarmac, apron);
            self.patch(
                Material::Pad,
                Rect {
                    half: [side * 0.5; 2],
                    ..apron
                },
            );
            self.plots.take(apron);
            // The road in leaves from the side facing the town.
            let to = [
                self.centre[0] - apron.centre[0],
                self.centre[1] - apron.centre[1],
            ];
            let gate = towards(apron.centre, to[1].atan2(to[0]), side * 0.85 + 8.0);
            let class = if self.tier == Tier::Frontier {
                Road::Track
            } else {
                Road::Street
            };
            self.connect(class, gate);
        }
    }

    /// What lies outside the town: farmland on worlds that grow things, mines
    /// where the economy digs.
    pub(super) fn countryside(&mut self) {
        let farmable = matches!(self.profile.climate, Climate::Temperate | Climate::Hot);
        let class = self.settlement.class;
        let farms = match self.purpose {
            Purpose::Farming => 5,
            _ if !farmable || self.character.agriculture < 0.3 => 0,
            _ if class <= Class::Town => 2,
            _ => 3,
        };
        // A farming place on a world with no outdoor soil grows under glass.
        if farmable {
            self.farms(farms);
        } else if self.purpose == Purpose::Farming
            || (self.character.agriculture > 0.4 && class >= Class::Town)
        {
            self.greenhouses();
        }
        let mines = match self.purpose {
            Purpose::Mining => 2,
            _ if self.character.mining > 0.45 && class >= Class::Village => 1,
            _ => 0,
        };
        for _ in 0..mines {
            self.mine();
        }
    }

    /// Tracks out into the country with fields along them.
    fn farms(&mut self, tracks: usize) {
        if tracks == 0 {
            return;
        }
        // Farming places work a second row of fields behind the first.
        let rows = if self.purpose == Purpose::Farming {
            2
        } else {
            1
        };
        let start = self.stream.unit() * TAU;
        for k in 0..tracks {
            let bearing = start + TAU * k as f64 / tracks as f64 + self.stream.between(-0.25, 0.25);
            let edge = self.edge(bearing);
            let far = (edge * 2.4).min(self.ground.extent * 0.93);
            let swing = self.stream.between(-0.2, 0.2);
            let to = self.out(bearing + swing, far);
            // The track leaves from a road of the town.
            let Some(from) = self.network.nearest(self.out(bearing, edge * 0.8)) else {
                return;
            };
            if self.ground.open(to).is_none() {
                continue;
            }
            // Out from the town, ending at the far end or on another road.
            let line = self.pave_line(Road::Track, from, to, |_, at| distance(at, to) < 40.0);
            for side in [-1.0, 1.0] {
                self.field_strip(&line, side, rows);
            }
        }
    }

    /// Fields end to end along one side of a track.
    fn field_strip(&mut self, line: &[Point], side: f64, rows: usize) {
        let lengths: Vec<f64> = line.windows(2).map(|p| distance(p[0], p[1])).collect();
        let total: f64 = lengths.iter().sum();
        let mut walked = self.stream.between(20.0, 80.0);
        while walked < total {
            let half = self.stream.between(45.0, 90.0);
            let middle = (walked + half).min(total);
            // Where the track is, and the way it runs, that far along.
            let mut left = middle;
            let mut place = None;
            for (pair, &length) in line.windows(2).zip(&lengths) {
                if left <= length {
                    let share = left / length.max(1e-9);
                    let (a, b) = (pair[0], pair[1]);
                    place = Some((
                        [a[0] + (b[0] - a[0]) * share, a[1] + (b[1] - a[1]) * share],
                        (b[1] - a[1]).atan2(b[0] - a[0]),
                    ));
                    break;
                }
                left -= length;
            }
            let Some((road, along)) = place else {
                break;
            };
            let mut offset = 14.0;
            let mut planted = false;
            for row in 0..rows {
                let depth = self.stream.between(35.0, 75.0);
                let centre = towards(road, along + FRAC_PI_2 * side, offset + depth);
                if self.field(centre, [half, depth], along) {
                    planted = true;
                    if row == 0 && self.stream.unit() < 0.16 {
                        self.farmstead(towards(road, along - FRAC_PI_2 * side, 40.0), along);
                    }
                }
                offset += depth * 2.0 + 8.0;
            }
            walked += if planted { half * 2.0 + 8.0 } else { 40.0 };
        }
    }

    /// One field, if the ground there can be farmed.
    fn field(&mut self, centre: Point, half: Point, yaw: f64) -> bool {
        // Advanced farms water in circles.
        let circle = self.tier == Tier::Advanced && self.stream.unit() < 0.4;
        let half = if circle {
            [half[0].min(half[1]).max(40.0); 2]
        } else {
            half
        };
        let rect = Rect { centre, half, yaw };
        if self.share(centre) < 1.02
            || !self.ground.arable(&rect)
            || self.network.touches(&rect, 2.0)
            || !self.plots.free(&rect, 2.0)
        {
            return false;
        }
        let crop = self.stream.below(4) as u8;
        self.plan.parts.push(Part {
            shape: if circle { Shape::Disc } else { Shape::Flat },
            material: Material::Field(crop),
            at: centre,
            size: [half[0] * 2.0, 0.3, half[1] * 2.0],
            yaw,
        });
        self.plots.take(rect);
        true
    }

    fn farmstead(&mut self, wanted: Point, yaw: f64) {
        let Some(yard) = self.find_room(wanted, [24.0, 20.0], yaw, 90.0) else {
            return;
        };
        self.patch(Material::Tarmac, yard);
        let barn = Rect {
            centre: yard.point(-8.0, 3.0),
            half: [11.0, 7.0],
            yaw,
        };
        let height = self.stream.between(6.0, 9.0);
        let roof = Material::Roof(self.stream.below(4) as u8);
        self.solid(Shape::Gable, roof, barn, height);
        for k in 0..1 + self.stream.below(2) {
            let silo = Rect {
                centre: yard.point(10.0 + k as f64 * 9.0, -6.0),
                half: [3.8, 3.8],
                yaw,
            };
            let height = self.stream.between(10.0, 17.0);
            self.solid(Shape::Silo, Material::Metal, silo, height);
        }
        if self.profile.climate == Climate::Temperate {
            for k in 0..5 {
                self.plan.trees.push(Tree {
                    at: yard.point(-20.0 + 9.0 * f64::from(k), 17.0),
                    height: self.stream.between(5.0, 9.0),
                    kind: 0,
                });
            }
        }
        self.plots.take(yard);
    }

    /// Glass houses for food where nothing grows outside.
    fn greenhouses(&mut self) {
        let bearing = self.stream.unit() * TAU;
        let wanted = self.out(bearing, self.edge(bearing) * 1.12);
        let Some(yard) = self.find_room(wanted, [75.0, 55.0], bearing, 400.0) else {
            return;
        };
        self.patch(Material::Concrete, yard);
        for k in 0..6 {
            let house = Rect {
                centre: yard.point(-60.0 + 24.0 * f64::from(k), 0.0),
                half: [9.0, 45.0],
                yaw: bearing,
            };
            self.solid(Shape::Gable, Material::Glass, house, 6.0);
        }
        self.plots.take(yard);
        self.connect(Road::Track, yard.point(0.0, -62.0));
    }

    /// A mine's works: processing sheds, tanks, a head frame and stacked
    /// containers on a yard, with a road to the town.
    pub(super) fn mine(&mut self) {
        // Flat ground for a whole works can be scarce: look round the
        // industrial side first, then farther about, for a smaller yard.
        let mut found = None;
        for attempt in 0..10 {
            let spread = 1.2 + 0.25 * f64::from(attempt);
            let bearing = self.industry + self.stream.between(-spread, spread);
            let edge = self.edge(bearing);
            let range = (edge * self.stream.between(1.12, 1.6)).min(self.ground.extent * 0.88);
            let wanted = self.out(bearing, range);
            let shrink = 1.0 - 0.05 * f64::from(attempt);
            let half = [
                (self.stream.between(65.0, 105.0) * shrink).max(48.0),
                (self.stream.between(45.0, 70.0) * shrink).max(34.0),
            ];
            let yaw = bearing + FRAC_PI_2;
            if let Some(yard) = self.find_room(wanted, half, yaw, 350.0) {
                found = Some((yard, half, yaw));
                break;
            }
        }
        let Some((yard, half, yaw)) = found else {
            return;
        };
        self.patch(Material::Tarmac, yard);
        let [w, d] = half;
        // Sheds and tanks along the far side.
        let room = ((w * 2.0 - 40.0) / 38.0).max(1.0) as usize;
        let sheds = (2 + self.stream.below(2)).min(room);
        for k in 0..sheds {
            let shed = Rect {
                centre: yard.point(-w + 24.0 + 38.0 * k as f64, d - 16.0),
                half: [16.0, 11.0],
                yaw,
            };
            let height = self.stream.between(9.0, 17.0);
            self.solid(Shape::Block, Material::Metal, shed, height);
        }
        let kinds = [
            FittingKind::SphereTank,
            FittingKind::ProcessTank,
            FittingKind::LongTank,
        ];
        for (k, kind) in kinds.into_iter().enumerate() {
            let tank = Rect {
                centre: yard.point(w - 12.0, d - 14.0 - 17.0 * k as f64),
                half: [6.5, 6.5],
                yaw,
            };
            self.tank_rows(tank, kind);
            self.plots.take(tank);
        }
        let head = Rect {
            centre: yard.point(-w + 12.0, -d + 14.0),
            half: [3.5, 3.5],
            yaw,
        };
        let height = self.stream.between(24.0, 36.0);
        self.solid(Shape::Spire, Material::Metal, head, height);
        // Rows of containers across the middle.
        let paint = self.stream.below(4) as u8;
        for row in 0..2 {
            let mut x = -w + 30.0;
            while x < w - 28.0 {
                if self.stream.unit() < 0.7 {
                    let own = paint + self.stream.below(2) as u8;
                    self.container(yard.point(x, -d + 14.0 + 11.0 * f64::from(row)), yaw, own);
                }
                x += 7.5;
            }
        }
        self.plots.take(yard);
        // A haul road across open airless ground is a graded track.
        let class = if self.tier == Tier::Frontier || self.profile.climate == Climate::Airless {
            Road::Track
        } else {
            Road::Street
        };
        // The gate stands clear of the yard, so the way out starts on
        // open ground.
        self.connect(class, yard.point(0.0, -d - 30.0));
    }

    /// A container lengthways across `yaw`'s x axis, stacked up to three high.
    pub(super) fn container(&mut self, at: Point, yaw: f64, paint: u8) {
        let stack = 1 + self.stream.below(3) as u8;
        self.plan.containers.push(Container {
            at,
            yaw: yaw + FRAC_PI_2,
            stack,
            paint: paint % 4,
        });
    }

    /// Open squares near the middle of the bigger places, planted round.
    pub(super) fn squares(&mut self) {
        let count = match self.settlement.class {
            _ if self.settlement.port => 0,
            Class::Outpost | Class::Hamlet => 0,
            Class::Village | Class::Town => 1,
            Class::City => 2,
            Class::Metropolis => 4,
        };
        for _ in 0..count {
            let bearing = self.stream.unit() * TAU;
            let range = self.settlement.radius() * self.stream.between(0.05, 0.3);
            let wanted = self.out(bearing, range);
            let half = [
                self.stream.between(22.0, 38.0),
                self.stream.between(18.0, 32.0),
            ];
            let yaw = self.stream.unit() * TAU;
            let Some(square) = self.find_room(wanted, half, yaw, 200.0) else {
                continue;
            };
            self.patch(Material::Concrete, square);
            self.plots.take(square);
            if self.profile.climate == Climate::Temperate {
                let [w, d] = half;
                for k in 0..8 {
                    let x = -w + 5.0 + (w * 2.0 - 10.0) * f64::from(k % 4) / 3.0;
                    let z = if k < 4 { -d + 5.0 } else { d - 5.0 };
                    self.plan.trees.push(Tree {
                        at: square.point(x, z),
                        height: self.stream.between(6.0, 10.0),
                        kind: (k % 2) as u8,
                    });
                }
            }
        }
    }
}
