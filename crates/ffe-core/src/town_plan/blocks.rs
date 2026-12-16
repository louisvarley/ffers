//! Blocks and lots: cross streets close a town's side streets into blocks, the
//! ground each block's roads enclose is divided into lots behind its street
//! frontages, and each lot is given what its district would have there: gardens
//! and sheds, courts and annexes, works yards, or, for a few whole blocks, a
//! park.

use super::buildings::District;
use super::geometry::{angle_between, distance, towards, Point, Rect};
use super::{FittingKind, Planner, Road, Tree};
use crate::planet::Tier;
use crate::settlement::{Class, Climate, Material, Part, Shape};
use std::collections::{HashMap, HashSet};
use std::f64::consts::{FRAC_PI_2, TAU};

/// The ground a block may enclose and still be one, square metres.
const SMALLEST_BLOCK: f64 = 1_500.0;
const LARGEST_BLOCK: f64 = 120_000.0;
/// The largest block laid out as a park, square metres.
const LARGEST_PARK: f64 = 22_000.0;
/// The share of the blocks that could be parks which are.
const PARKS: f64 = 0.1;
/// The most trees planted inside blocks.
const MOST_GARDEN_TREES: usize = 700;
/// The shortest half side a lot is worth keeping, metres.
const SMALLEST_LOT: f64 = 3.5;

/// A piece of ground the roads enclose.
pub(super) struct Block {
    corners: Vec<Point>,
    middle: Point,
    /// The way its streets mostly run.
    yaw: f64,
    park: bool,
}

/// The area of a loop of points, positive anticlockwise.
fn area(corners: &[Point]) -> f64 {
    let next = corners.iter().cycle().skip(1);
    corners
        .iter()
        .zip(next)
        .map(|(a, b)| a[0] * b[1] - b[0] * a[1])
        .sum::<f64>()
        * 0.5
}

fn inside(corners: &[Point], at: Point) -> bool {
    let next = corners.iter().cycle().skip(1);
    let crossings = corners
        .iter()
        .zip(next)
        .filter(|(a, b)| {
            (a[1] > at[1]) != (b[1] > at[1])
                && at[0] < a[0] + (at[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0])
        })
        .count();
    crossings % 2 == 1
}

/// The loops of road with nothing but ground inside, anticlockwise. `lines` must
/// share their points where they meet.
pub(super) fn enclosed<'a>(lines: impl Iterator<Item = &'a [Point]>) -> Vec<Vec<Point>> {
    let mut points: Vec<Point> = Vec::new();
    let mut cells: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    let mut links: Vec<Vec<usize>> = Vec::new();
    for line in lines {
        let mut last: Option<usize> = None;
        for &at in line {
            let cell = [at[0].floor() as i64, at[1].floor() as i64];
            let known = (-1..=1)
                .flat_map(|i| (-1..=1).map(move |j| (cell[0] + i, cell[1] + j)))
                .filter_map(|key| cells.get(&key))
                .flatten()
                .copied()
                .find(|&id| distance(points[id], at) < 0.5);
            let id = known.unwrap_or_else(|| {
                points.push(at);
                links.push(Vec::new());
                cells
                    .entry((cell[0], cell[1]))
                    .or_default()
                    .push(points.len() - 1);
                points.len() - 1
            });
            if let Some(from) = last.filter(|&from| from != id) {
                if !links[from].contains(&id) {
                    links[from].push(id);
                    links[id].push(from);
                }
            }
            last = Some(id);
        }
    }
    // A road that ends nowhere bounds no block.
    let mut ends: Vec<usize> = (0..points.len()).filter(|&i| links[i].len() == 1).collect();
    while let Some(end) = ends.pop() {
        let Some(&other) = links[end].first() else {
            continue;
        };
        links[end].clear();
        links[other].retain(|&i| i != end);
        if links[other].len() == 1 {
            ends.push(other);
        }
    }
    for (near, &from) in links.iter_mut().zip(&points) {
        let bearing = |id: usize| (points[id][1] - from[1]).atan2(points[id][0] - from[0]);
        near.sort_by(|&a, &b| bearing(a).total_cmp(&bearing(b)));
    }
    let mut walked: HashSet<(usize, usize)> = HashSet::new();
    let mut faces = Vec::new();
    for start in 0..points.len() {
        for &first in &links[start] {
            let (mut a, mut b) = (start, first);
            let mut face = Vec::new();
            // Always the next road round to the left, until back at the start.
            while walked.insert((a, b)) {
                face.push(points[a]);
                let Some(back) = links[b].iter().position(|&i| i == a) else {
                    break;
                };
                (a, b) = (b, links[b][(back + links[b].len() - 1) % links[b].len()]);
            }
            if face.len() > 2 && area(&face) > 0.0 {
                faces.push(face);
            }
        }
    }
    faces
}

impl Planner<'_> {
    /// Whether this place is laid out in blocks.
    fn in_blocks(&self) -> bool {
        self.settlement.port || self.settlement.class >= Class::Town
    }

    /// Streets from one side street across to the next.
    pub(super) fn cross_streets(&mut self) {
        if !self.in_blocks() {
            return;
        }
        let block = self.block();
        let (mut routes, _) = self.network.snapshot();
        routes.retain(|route| route.class == Road::Street);
        routes.sort_by(|a, b| {
            let middle = |points: &[Point]| self.share(points[points.len() / 2]);
            middle(&a.points).total_cmp(&middle(&b.points))
        });
        let mut budget = self.network.length() * 0.45;
        for route in &routes {
            for (at, heading) in super::life::along(&route.points, block * 0.45, block * 0.7) {
                for side in [FRAC_PI_2, -FRAC_PI_2] {
                    if budget <= 0.0 {
                        return;
                    }
                    if self.share(at) < 0.85 {
                        budget -= self.cross_street(at, heading + side, block);
                    }
                }
            }
        }
    }

    /// One street from `from` towards `bearing`, laid only if it reaches another
    /// road squarely. Returns its length.
    fn cross_street(&mut self, from: Point, bearing: f64, block: f64) -> f64 {
        let way = [bearing.cos(), bearing.sin()];
        // Not beside a street already going that way.
        if self
            .network
            .parallel_within(towards(from, bearing, 26.0), way, block * 0.45)
        {
            return 0.0;
        }
        let class = Road::Street;
        let mut walked = 0.0;
        let mut at = from;
        loop {
            walked += 12.0;
            if walked > block * 1.5 {
                return 0.0;
            }
            let next = towards(from, bearing, walked);
            if !self.ground.passable(at, next, class.slope())
                || self.plots.crossed(at, next, class.width() * 0.5)
            {
                return 0.0;
            }
            at = next;
            if walked > 40.0 && self.network.clearance(at, 40.0) < 12.0 {
                break;
            }
        }
        let Some((met, along, end)) = self.network.met(at, 40.0) else {
            return 0.0;
        };
        if met == Road::Approach || angle_between(way, along) < 0.8 {
            return 0.0;
        }
        let length = distance(from, end);
        let pieces = (length / 28.0).ceil().max(1.0) as usize;
        let line: Vec<Point> = (0..=pieces)
            .map(|k| {
                let share = k as f64 / pieces as f64;
                std::array::from_fn(|i| from[i] + (end[i] - from[i]) * share)
            })
            .collect();
        let (ground, plots) = (self.ground, &self.plots);
        let laid = self.network.lay(class, &line, |a, b| {
            ground.passable(a, b, class.slope()) && !plots.crossed(a, b, class.width() * 0.5)
        });
        if laid.len() < 2 {
            0.0
        } else {
            length
        }
    }

    /// The blocks the roads laid so far enclose; a few are set aside as parks,
    /// their ground held so that nothing is built there.
    pub(super) fn blocks(&mut self) -> Vec<Block> {
        if !self.in_blocks() {
            return Vec::new();
        }
        let lines = self.network.joined();
        let faces = enclosed(lines.iter().map(|route| &route.points[..]));
        let green = self.profile.climate == Climate::Temperate;
        let mut blocks = Vec::new();
        for corners in faces {
            let size = area(&corners);
            if !(SMALLEST_BLOCK..=LARGEST_BLOCK).contains(&size) {
                continue;
            }
            // The way its sides run, a quarter turn counting as no turn.
            let (mut x, mut y) = (0.0, 0.0);
            let next = corners.iter().cycle().skip(1);
            for (a, b) in corners.iter().zip(next) {
                let angle = (b[1] - a[1]).atan2(b[0] - a[0]) * 4.0;
                let length = distance(*a, *b);
                x += angle.cos() * length;
                y += angle.sin() * length;
            }
            let yaw = y.atan2(x) / 4.0;
            let middle = corners
                .iter()
                .fold([0.0, 0.0], |sum, at| [sum[0] + at[0], sum[1] + at[1]]);
            let middle = middle.map(|v| v / corners.len() as f64);
            let district = self.district(middle, Road::Street);
            let park = green
                && size <= LARGEST_PARK
                && self.share(middle) < 0.8
                && matches!(district, District::Core | District::Residential)
                && self.stream.unit() < PARKS;
            let block = Block {
                corners,
                middle,
                yaw,
                park,
            };
            if park {
                for lot in self.lots(&block, 14.0) {
                    if let Some(lot) = self.fit_lot(&block, lot, 2.5) {
                        self.plots.take(lot);
                    }
                }
            }
            blocks.push(block);
        }
        // The middle first, so a limit thins the edge and not one side.
        blocks.sort_by(|a, b| self.share(a.middle).total_cmp(&self.share(b.middle)));
        blocks
    }

    /// A block's ground cut across its longer side, again and again, until no
    /// piece is longer than `most`.
    fn lots(&mut self, block: &Block, most: f64) -> Vec<Rect> {
        let frame = Rect {
            centre: [0.0, 0.0],
            half: [0.0, 0.0],
            yaw: block.yaw,
        };
        let (sin, cos) = block.yaw.sin_cos();
        let (mut low, mut high) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
        for at in &block.corners {
            let own = [at[0] * cos + at[1] * sin, at[1] * cos - at[0] * sin];
            for k in 0..2 {
                low[k] = low[k].min(own[k]);
                high[k] = high[k].max(own[k]);
            }
        }
        let mut waiting = vec![(low, high)];
        let mut out = Vec::new();
        while let Some((low, high)) = waiting.pop() {
            let size = [high[0] - low[0], high[1] - low[1]];
            let long = usize::from(size[1] > size[0]);
            if size[long] <= most {
                out.push(Rect {
                    centre: frame.point((low[0] + high[0]) * 0.5, (low[1] + high[1]) * 0.5),
                    half: [size[0] * 0.5, size[1] * 0.5],
                    yaw: block.yaw,
                });
                continue;
            }
            let cut = low[long] + size[long] * self.stream.between(0.4, 0.6);
            let (mut first, mut second) = (high, low);
            first[long] = cut;
            second[long] = cut;
            waiting.push((low, first));
            waiting.push((second, high));
        }
        out
    }

    /// `lot`, or as much of it as lies inside the block on free level ground,
    /// `room` clear of the roads.
    fn fit_lot(&self, block: &Block, lot: Rect, room: f64) -> Option<Rect> {
        [1.0, 0.72, 0.5].into_iter().find_map(|share: f64| {
            let rect = Rect {
                half: [lot.half[0] * share - 0.6, lot.half[1] * share - 0.6],
                ..lot
            };
            (rect.half[0].min(rect.half[1]) >= SMALLEST_LOT
                && inside(&block.corners, rect.centre)
                && rect.corners().iter().all(|&at| inside(&block.corners, at))
                && !self.network.touches(&rect, room)
                && self.plots.free(&rect, 1.2)
                && self.ground.level(&rect))
            .then_some(rect)
        })
    }

    /// Fill the ground left inside each block, once the frontages are built.
    pub(super) fn fill_blocks(&mut self, blocks: &[Block]) {
        // Parks first, so the gardens cannot use up their trees.
        for block in blocks.iter().filter(|block| block.park) {
            self.park(block);
        }
        // Buildings among the lots, and the small sheds beside them.
        let mut left = self.most_buildings() / 4;
        let mut sheds = self.most_buildings() / 3;
        for block in blocks.iter().filter(|block| !block.park) {
            let district = self.district(block.middle, Road::Street);
            let most = match district {
                District::Residential => 24.0,
                District::Core | District::Commercial => 34.0,
                District::Industrial | District::Freight => 48.0,
            };
            for lot in self.lots(block, most) {
                let Some(lot) = self.fit_lot(block, lot, 2.0) else {
                    continue;
                };
                let share = self.share(lot.centre);
                // The edge of the town leaves more of its ground open.
                if share > 1.0 || self.stream.unit() > 1.0 - 0.5 * share * share {
                    continue;
                }
                match district {
                    District::Residential => self.back_garden(lot, &mut left, &mut sheds),
                    District::Core | District::Commercial => self.court(lot, &mut left),
                    District::Industrial | District::Freight => self.works_yard(lot, &mut left),
                }
                self.plots.take(lot);
            }
        }
    }

    /// A small building in one corner of a lot, if it fits and any are left.
    fn outbuilding(
        &mut self,
        lot: Rect,
        left: &mut usize,
        shape: Shape,
        material: Material,
        size: [f64; 3],
    ) -> bool {
        let half = [size[0] * 0.5, size[2] * 0.5];
        if *left == 0 || half[0] > lot.half[0] || half[1] > lot.half[1] {
            return false;
        }
        let side = |stream: &mut crate::settlement::Stream| {
            if stream.unit() < 0.5 {
                -1.0
            } else {
                1.0
            }
        };
        let (x, z) = (side(&mut self.stream), side(&mut self.stream));
        *left -= 1;
        self.plan.parts.push(Part {
            shape,
            material,
            at: lot.point(x * (lot.half[0] - half[0]), z * (lot.half[1] - half[1])),
            size,
            yaw: lot.yaw,
        });
        true
    }

    fn garden_tree(&mut self, at: Point, height: [f64; 2]) {
        if self.profile.climate != Climate::Temperate || self.gardens.len() >= MOST_GARDEN_TREES {
            return;
        }
        let height = self.stream.between(height[0], height[1]);
        let kind = self.stream.below(3) as u8;
        self.gardens.push(Tree { at, height, kind });
    }

    /// A garden behind a house: sometimes a cottage or a shed, and a tree.
    fn back_garden(&mut self, lot: Rect, left: &mut usize, sheds: &mut usize) {
        let roll = self.stream.unit();
        // Few of these: each is drawn as a whole bought house.
        if roll < 0.07 {
            let roof = Material::Roof(self.stream.below(8) as u8);
            let size = [
                self.stream.between(8.0, 10.0),
                self.stream.between(4.0, 6.0),
                self.stream.between(8.0, 10.0),
            ];
            self.outbuilding(lot, left, Shape::Gable, roof, size);
            return;
        }
        if roll < 0.5 {
            let size = [
                self.stream.between(3.5, 6.5),
                self.stream.between(2.4, 3.2),
                self.stream.between(3.0, 5.5),
            ];
            self.outbuilding(lot, sheds, Shape::Block, Material::Metal, size);
        }
        if self.stream.unit() < 0.6 {
            let [w, d] = lot.half;
            let x = self.stream.between(-0.6, 0.6) * w;
            let z = self.stream.between(-0.2, 0.2) * d;
            self.garden_tree(lot.point(x, z), [3.5, 7.0]);
        }
    }

    /// The ground behind shops and offices: an annex, parking, or a paved court.
    fn court(&mut self, lot: Rect, left: &mut usize) {
        let roll = self.stream.unit();
        if roll < 0.45 {
            self.patch(Material::Concrete, lot);
            let wall = Material::Wall(self.stream.below(8) as u8);
            let low = if self.tier == Tier::Frontier {
                // Tall enough not to be taken for a house.
                [9.2, 10.0]
            } else {
                [9.5, 15.0]
            };
            let size = [
                (lot.half[0] * 2.0 - 3.0).min(self.stream.between(12.0, 22.0)),
                self.stream.between(low[0], low[1]),
                (lot.half[1] * 2.0 - 3.0).min(self.stream.between(10.0, 15.0)),
            ];
            if size[0] >= 7.0 && size[2] >= 6.0 {
                self.outbuilding(lot, left, Shape::Block, wall, size);
            }
        } else if roll < 0.75 {
            self.patch(Material::Tarmac, lot);
        } else {
            self.patch(Material::Concrete, lot);
            let [w, d] = lot.half;
            for (x, z) in [(-0.6, -0.6), (0.6, 0.6)] {
                self.garden_tree(lot.point(x * w, z * d), [4.0, 7.0]);
            }
        }
    }

    /// A yard among the works: a shed, containers, tanks or bare hard ground.
    fn works_yard(&mut self, lot: Rect, left: &mut usize) {
        let roll = self.stream.unit();
        self.patch(Material::Tarmac, lot);
        if roll < 0.35 {
            let size = [
                (lot.half[0] * 2.0 - 4.0).min(self.stream.between(14.0, 30.0)),
                self.stream.between(5.0, 9.0),
                (lot.half[1] * 2.0 - 4.0).min(self.stream.between(10.0, 22.0)),
            ];
            if size[0] >= 7.0 && size[2] >= 6.0 {
                self.outbuilding(lot, left, Shape::Block, Material::Metal, size);
            }
        } else if roll < 0.62 {
            // Rows of containers down the lot.
            let [w, d] = lot.half;
            let paint = self.stream.below(4) as u8;
            let mut x = -w + 2.5;
            while x < w - 2.0 {
                let mut z = -d + 4.0;
                while z < d - 3.5 {
                    if self.stream.unit() < 0.2 {
                        self.container(lot.point(x, z), lot.yaw, paint);
                    }
                    z += 8.0;
                }
                x += 5.5;
            }
        } else if roll < 0.72 {
            let kinds = [
                FittingKind::UprightTank,
                FittingKind::LongTank,
                FittingKind::BulkTank,
                FittingKind::SphereTank,
            ];
            let kind = kinds[self.stream.below(kinds.len())];
            let [wide, _, deep] = kind.size();
            // A pair of them at most: whole fields of tanks are the tank farms'.
            let stand = Rect {
                half: [
                    lot.half[0].min(wide + 1.0),
                    lot.half[1].min(deep * 0.5 + 0.5),
                ],
                ..lot
            };
            if wide <= stand.half[0] * 2.0 && deep <= stand.half[1] * 2.0 {
                self.tank_rows(stand, kind);
            }
        }
    }

    /// Paths across a park and trees about it.
    fn park(&mut self, block: &Block) {
        let middle = block.middle;
        if !inside(&block.corners, middle) {
            return;
        }
        for turn in [0.0, FRAC_PI_2] {
            let bearing = block.yaw + turn;
            let reach = |sign: f64| {
                let mut range = 0.0;
                while range < 200.0 {
                    let at = towards(middle, bearing, sign * (range + 4.0));
                    if !inside(&block.corners, at) || self.network.clearance(at, 12.0) < 2.5 {
                        break;
                    }
                    range += 4.0;
                }
                range
            };
            let (ahead, behind) = (reach(1.0), reach(-1.0));
            if ahead + behind < 16.0 {
                continue;
            }
            self.patch(
                Material::Concrete,
                Rect {
                    centre: towards(middle, bearing, (ahead - behind) * 0.5),
                    half: [(ahead + behind) * 0.5, 1.6],
                    yaw: bearing,
                },
            );
        }
        for lot in self.lots(block, 13.0) {
            let at = towards(
                lot.centre,
                self.stream.unit() * TAU,
                self.stream.between(0.0, 3.0),
            );
            let off_path = {
                let (sin, cos) = block.yaw.sin_cos();
                let to = [at[0] - middle[0], at[1] - middle[1]];
                let own = [to[0] * cos + to[1] * sin, to[1] * cos - to[0] * sin];
                own[0].abs().min(own[1].abs()) > 4.0
            };
            if off_path
                && inside(&block.corners, at)
                && self.network.clearance(at, 12.0) > 3.0
                && self.ground.open(at).is_some()
                && self.stream.unit() < 0.7
            {
                self.garden_tree(at, [5.0, 10.0]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roads_that_close_a_loop_enclose_a_block_and_dead_ends_do_not() {
        // Two squares side by side, and a road trailing off from a corner.
        let lines: [Vec<Point>; 4] = [
            vec![
                [0.0, 0.0],
                [100.0, 0.0],
                [200.0, 0.0],
                [200.0, 100.0],
                [100.0, 100.0],
                [0.0, 100.0],
                [0.0, 0.0],
            ],
            vec![[100.0, 0.0], [100.0, 100.0]],
            vec![[200.0, 100.0], [260.0, 160.0]],
            vec![[500.0, 0.0], [600.0, 0.0]],
        ];
        let blocks = enclosed(lines.iter().map(Vec::as_slice));
        assert_eq!(blocks.len(), 2, "{blocks:?}");
        for block in &blocks {
            assert!((area(block) - 10_000.0).abs() < 1e-6, "{block:?}");
        }
        assert!(inside(&blocks[0], [50.0, 50.0]) != inside(&blocks[1], [50.0, 50.0]));
    }
}
