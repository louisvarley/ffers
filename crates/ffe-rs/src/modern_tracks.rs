//! The marks of use on a settlement's open ground: footpaths from its doors to
//! the street, and the twin ruts of vehicles heading out of town. They are laid
//! a little under the paving, so concrete covers them, and darken or lighten
//! whatever ground lies beneath. Presentation only.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use ffe_core::settlement::{Part, Shape};
use ffe_core::town_plan::Route;
use ffe_render::{MeshVertex, StaticMesh};

use crate::modern_floor::{Chunk, Shown, CHUNK};
use crate::modern_world::pcg;
use crate::modern_zones::Cover;

type Point = [f64; 2];

/// What a track does to the colour of the ground it is worn into.
fn wear(cover: Cover) -> [f32; 3] {
    match cover {
        Cover::Snow => [0.56, 0.64, 0.80],
        Cover::RedDust => [1.55, 1.52, 1.46],
        Cover::Soil => [1.08, 0.74, 0.62],
        Cover::Grit => [0.66, 0.66, 0.66],
        Cover::Sand => [0.76, 0.72, 0.66],
        Cover::Sulphur => [0.74, 0.72, 0.68],
        Cover::Stain => [1.34, 1.28, 1.18],
    }
}

/// The buildings, to keep tracks from running through their walls.
struct Walls {
    /// Middle, half sizes and turn.
    all: Vec<(Point, Point, f64)>,
    squares: HashMap<(i32, i32), Vec<usize>>,
}

const SQUARE: f64 = 48.0;

impl Walls {
    fn new<'a>(parts: impl Iterator<Item = &'a Part>) -> Self {
        let mut walls = Self {
            all: Vec::new(),
            squares: HashMap::new(),
        };
        for part in parts {
            let [width, height, depth] = part.size;
            if height < 1.5 {
                continue;
            }
            let half = [width * 0.5 + 0.4, depth * 0.5 + 0.4];
            let reach = half[0].hypot(half[1]);
            let cell = |v: f64| (v / SQUARE).floor() as i32;
            for i in cell(part.at[0] - reach)..=cell(part.at[0] + reach) {
                for j in cell(part.at[1] - reach)..=cell(part.at[1] + reach) {
                    walls
                        .squares
                        .entry((i, j))
                        .or_default()
                        .push(walls.all.len());
                }
            }
            walls.all.push((part.at, half, part.yaw));
        }
        walls
    }

    /// Whether `at` is inside a building other than number `own`.
    fn hit(&self, at: Point, own: Option<usize>) -> bool {
        let cell = |v: f64| (v / SQUARE).floor() as i32;
        self.squares
            .get(&(cell(at[0]), cell(at[1])))
            .is_some_and(|held| {
                held.iter().any(|&index| {
                    let (middle, half, yaw) = self.all[index];
                    let (sin, cos) = yaw.sin_cos();
                    let [x, z] = [at[0] - middle[0], at[1] - middle[1]];
                    Some(index) != own
                        && (x * cos + z * sin).abs() < half[0]
                        && (z * cos - x * sin).abs() < half[1]
                })
            })
    }
}

/// The strips of one settlement, gathered by square.
#[derive(Default)]
struct Strips(BTreeMap<(i32, i32), Vec<MeshVertex>>);

impl Strips {
    /// A strip `width` metres wide along `line`.
    fn lay(
        &mut self,
        line: &[Point],
        width: f64,
        colour: [f32; 3],
        height: &impl Fn(Point) -> Option<f64>,
    ) {
        if line.len() < 2 {
            return;
        }
        let mut walked = 0.0;
        let mut sides = Vec::with_capacity(line.len());
        for (i, &at) in line.iter().enumerate() {
            if i > 0 {
                walked += (at[0] - line[i - 1][0]).hypot(at[1] - line[i - 1][1]);
            }
            let (a, b) = (line[i.saturating_sub(1)], line[(i + 1).min(line.len() - 1)]);
            let length = (b[0] - a[0]).hypot(b[1] - a[1]).max(1e-6);
            let left = [-(b[1] - a[1]) / length, (b[0] - a[0]) / length];
            sides.push([1.0, -1.0].map(|side: f64| {
                let place = [
                    at[0] + left[0] * side * width * 0.5,
                    at[1] + left[1] * side * width * 0.5,
                ];
                (place, [side as f32, walked as f32])
            }));
        }
        for pair in sides.windows(2) {
            let ([a, b], [c, d]) = (pair[0], pair[1]);
            for triangle in [[a, c, d], [a, d, b]] {
                let heights: Option<Vec<f64>> =
                    triangle.iter().map(|&(place, _)| height(place)).collect();
                let Some(heights) = heights else {
                    continue;
                };
                let middle = triangle[0].0;
                let square = middle.map(|v| (v / CHUNK).floor() as i32);
                let origin = square.map(|v| (f64::from(v) + 0.5) * CHUNK);
                self.0.entry((square[0], square[1])).or_default().extend(
                    triangle
                        .iter()
                        .zip(heights)
                        .map(|(&(place, uv), y)| MeshVertex {
                            position: [
                                (place[0] - origin[0]) as f32,
                                y as f32,
                                (place[1] - origin[1]) as f32,
                            ],
                            normal: [0.0, 1.0, 0.0],
                            colour: [colour[0], colour[1], colour[2], 1.0],
                            landscape: ffe_render::CITY_TRACK,
                            uv,
                            canopy: 0.0,
                            terrain_y: 0.0,
                            relief: [0.0; 3],
                        }),
                );
            }
        }
    }

    fn chunks(self, slot: u32) -> Vec<Chunk> {
        self.0
            .into_iter()
            .map(|((east, north), vertices)| {
                let mut bounds = [[f32::INFINITY; 3], [f32::NEG_INFINITY; 3]];
                for vertex in &vertices {
                    for k in 0..3 {
                        bounds[0][k] = bounds[0][k].min(vertex.position[k]);
                        bounds[1][k] = bounds[1][k].max(vertex.position[k]);
                    }
                }
                Chunk {
                    middle: [east, north].map(|v| (f64::from(v) + 0.5) * CHUNK),
                    far: 3_000.0,
                    shown: Shown::Always,
                    slot,
                    mesh: Arc::new(StaticMesh { vertices, bounds }),
                }
            })
            .collect()
    }
}

/// A repeatable number from 0 to 1 for a place.
fn chance(at: Point, salt: u32) -> f64 {
    let word = pcg(pcg((at[0] * 4.0) as i32 as u32 ^ salt) ^ (at[1] * 4.0) as i32 as u32);
    f64::from(word >> 8) / 16_777_216.0
}

/// Points along the curve from `a` to `b` pulled towards `by`.
fn curve(a: Point, by: Point, b: Point, step: f64) -> Vec<Point> {
    let length = (by[0] - a[0]).hypot(by[1] - a[1]) + (b[0] - by[0]).hypot(b[1] - by[1]);
    let count = (length / step).ceil().clamp(2.0, 120.0) as usize;
    (0..=count)
        .map(|i| {
            let t = i as f64 / count as f64;
            let (u, v, w) = ((1.0 - t) * (1.0 - t), 2.0 * t * (1.0 - t), t * t);
            std::array::from_fn(|k| a[k] * u + by[k] * v + b[k] * w)
        })
        .collect()
}

/// The cell of the coarse record of where roads run.
fn paved_cell(at: Point) -> (i32, i32) {
    let [i, j] = at.map(|v| (v / 16.0).floor() as i32);
    (i, j)
}

/// The cells with a road through them.
fn paved_cells(routes: &[Route]) -> HashSet<(i32, i32)> {
    let mut cells = HashSet::new();
    for route in routes {
        for pair in route.points.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let count = ((b[0] - a[0]).hypot(b[1] - a[1]) / 8.0).ceil().max(1.0) as usize;
            for i in 0..=count {
                let t = i as f64 / count as f64;
                cells.insert(paved_cell(std::array::from_fn(|k| {
                    a[k] + (b[k] - a[k]) * t
                })));
            }
        }
    }
    cells
}

/// The nearest point of any road to `at`, and that road's half width.
fn nearest_road(routes: &[Route], at: Point) -> Option<(Point, f64, f64)> {
    let mut best: Option<(Point, f64, f64)> = None;
    for route in routes {
        for pair in route.points.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let along = [b[0] - a[0], b[1] - a[1]];
            let length = along[0] * along[0] + along[1] * along[1];
            let t = if length > 0.0 {
                (((at[0] - a[0]) * along[0] + (at[1] - a[1]) * along[1]) / length).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let point = [a[0] + along[0] * t, a[1] + along[1] * t];
            let distance = (point[0] - at[0]).hypot(point[1] - at[1]);
            if best.is_none_or(|(_, _, known)| distance < known) {
                best = Some((point, route.class.width() * 0.5, distance));
            }
        }
    }
    best
}

/// Twin ruts along `line`.
fn ruts(
    strips: &mut Strips,
    line: &[Point],
    colour: [f32; 3],
    height: &impl Fn(Point) -> Option<f64>,
) {
    for side in [-1.2, 1.2] {
        let beside: Vec<Point> = (0..line.len())
            .map(|i| {
                let (a, b) = (line[i.saturating_sub(1)], line[(i + 1).min(line.len() - 1)]);
                let length = (b[0] - a[0]).hypot(b[1] - a[1]).max(1e-6);
                [
                    line[i][0] - (b[1] - a[1]) / length * side,
                    line[i][1] + (b[0] - a[0]) / length * side,
                ]
            })
            .collect();
        strips.lay(&beside, 1.5, colour, height);
    }
}

/// A sealed colony has no roads: its crawlers wear loops over the open ground
/// from the door of one dome to the next.
fn between_domes(
    strips: &mut Strips,
    domes: &[(Point, f64)],
    walls: &Walls,
    colour: [f32; 3],
    height: &impl Fn(Point) -> Option<f64>,
    held: &impl Fn(Point) -> bool,
) {
    /// How far past a dome's glass its door stands.
    const DOOR: f64 = 7.0;
    /// The most neighbours each dome has a way to.
    const WAYS: usize = 3;
    let door = |(middle, radius): (Point, f64), toward: Point, turn: f64| -> Point {
        let angle = (toward[1] - middle[1]).atan2(toward[0] - middle[0]) + turn;
        [
            middle[0] + angle.cos() * (radius + DOOR),
            middle[1] + angle.sin() * (radius + DOOR),
        ]
    };
    let apart = |a: Point, b: Point| (a[0] - b[0]).hypot(a[1] - b[1]);
    for (index, &from) in domes.iter().enumerate() {
        let mut near: Vec<usize> = (0..domes.len()).filter(|&other| other != index).collect();
        near.sort_by(|&a, &b| apart(from.0, domes[a].0).total_cmp(&apart(from.0, domes[b].0)));
        let mut made = 0;
        // The nearest are usually joined by a passage a crawler cannot cross,
        // so look a little further.
        for &other in near.iter().take(9) {
            if made >= WAYS {
                break;
            }
            let to = domes[other];
            if apart(from.0, to.0) > 320.0 {
                break;
            }
            for attempt in 0..6u32 {
                let roll = chance(from.0, other as u32 * 31 + attempt);
                let turn = (chance(to.0, attempt + 5) - 0.5) * 1.8;
                let (a, b) = (door(from, to.0, turn), door(to, from.0, -turn));
                let length = apart(a, b).max(1.0);
                let side = [-(b[1] - a[1]) / length, (b[0] - a[0]) / length];
                let bend = (roll - 0.5) * length * 0.9;
                let by = [
                    (a[0] + b[0]) * 0.5 + side[0] * bend,
                    (a[1] + b[1]) * 0.5 + side[1] * bend,
                ];
                let line = curve(a, by, b, 4.0);
                if !line.iter().any(|&p| walls.hit(p, None) || held(p)) {
                    ruts(strips, &line, colour, height);
                    made += 1;
                    break;
                }
            }
        }
    }
}

/// The tracks of a settlement. `parts` are its buildings, `height` the ground
/// they are worn into (`None` over water) and `held` ground kept clear of them.
pub fn build<'a>(
    parts: impl Iterator<Item = &'a Part>,
    routes: &[Route],
    cover: Cover,
    slot: u32,
    height: impl Fn(Point) -> Option<f64>,
    held: impl Fn(Point) -> bool,
) -> Vec<Chunk> {
    let parts: Vec<&Part> = parts.collect();
    let walls = Walls::new(parts.iter().copied());
    let mut strips = Strips::default();
    let colour = wear(cover);
    if routes.is_empty() {
        let domes: Vec<(Point, f64)> = parts
            .iter()
            .filter(|part| part.shape == Shape::Dome)
            .map(|part| (part.at, part.size[0] * 0.5))
            .collect();
        between_domes(&mut strips, &domes, &walls, colour, &height, &held);
    }

    // A path from each building to its street.
    for (index, &(middle, half, _)) in walls.all.iter().enumerate() {
        if half[0].max(half[1]) > 30.0 {
            continue;
        }
        let Some((road, road_half, distance)) = nearest_road(routes, middle) else {
            break;
        };
        let wall = half[0].min(half[1]);
        let open = distance - road_half - wall;
        if !(1.5..=36.0).contains(&open) {
            continue;
        }
        let toward = [
            (road[0] - middle[0]) / distance,
            (road[1] - middle[1]) / distance,
        ];
        let from: Point = std::array::from_fn(|k| middle[k] + toward[k] * wall);
        let to: Point = std::array::from_fn(|k| road[k] - toward[k] * road_half);
        let bend = (chance(middle, 7) - 0.5) * open * 0.45;
        let by = [
            (from[0] + to[0]) * 0.5 - toward[1] * bend,
            (from[1] + to[1]) * 0.5 + toward[0] * bend,
        ];
        let line = curve(from, by, to, 2.5);
        if line.iter().any(|&p| walls.hit(p, Some(index)) || held(p)) {
            continue;
        }
        strips.lay(&line, 1.7, colour, &height);
    }

    // Ruts leaving the outermost roads for the open country, and looping
    // between them.
    const WAYS: u32 = 13;
    let ends: Vec<Point> = (0..WAYS)
        .filter_map(|way| {
            let angle = std::f64::consts::TAU * f64::from(way) / f64::from(WAYS) + 0.2;
            let (sin, cos) = angle.sin_cos();
            routes
                .iter()
                .flat_map(|route| route.points.iter().copied())
                .max_by(|a, b| (a[0] * cos + a[1] * sin).total_cmp(&(b[0] * cos + b[1] * sin)))
        })
        .collect();
    for (way, &start) in ends.iter().enumerate() {
        let way = way as u32;
        let angle = std::f64::consts::TAU * f64::from(way) / f64::from(WAYS) + 0.2;
        let mut heading = angle + (chance(start, way) - 0.5) * 1.1;
        let mut at = start;
        let mut line = vec![at];
        let steps = 20 + (chance(start, way ^ 31) * 45.0) as u32;
        for step in 0..steps {
            heading += (chance(start, way * 977 + step / 4) - 0.5) * 0.22;
            at = [at[0] + heading.cos() * 8.0, at[1] + heading.sin() * 8.0];
            if walls.hit(at, None) || held(at) || height(at).is_none() {
                break;
            }
            line.push(at);
        }
        ruts(&mut strips, &line, colour, &height);
        let next = ends[(way as usize + 1) % ends.len()];
        if way % 3 == 0 && next != start {
            let middle = [(start[0] + next[0]) * 0.5, (start[1] + next[1]) * 0.5];
            let out = 1.0 + 0.45 * chance(start, 3);
            let line = curve(start, [middle[0] * out, middle[1] * out], next, 7.0);
            if !line.iter().any(|&p| walls.hit(p, None) || held(p)) {
                ruts(&mut strips, &line, colour, &height);
            }
        }
    }
    // Ways across the open ground, from the roads out into the empty plots.
    let points: Vec<Point> = routes
        .iter()
        .flat_map(|route| route.points.iter().copied())
        .collect();
    let paved = paved_cells(routes);
    let wanted = (points.len() / 4).clamp(24, 1_200);
    let mut cuts = 0;
    for attempt in 0..wanted as u32 * 12 {
        if cuts >= wanted || points.is_empty() {
            break;
        }
        let from = points[pcg(attempt ^ 0x51ed) as usize % points.len()];
        let heading = chance(from, attempt) * std::f64::consts::TAU;
        let length = 60.0 + 260.0 * chance(from, attempt ^ 0x77);
        let to = [
            from[0] + heading.cos() * length,
            from[1] + heading.sin() * length,
        ];
        let bend = (chance(from, attempt ^ 0x1234) - 0.5) * length * 0.7;
        let by = [
            (from[0] + to[0]) * 0.5 - heading.sin() * bend,
            (from[1] + to[1]) * 0.5 + heading.cos() * bend,
        ];
        let line = curve(from, by, to, 7.0);
        // A way that runs along a road the whole time is no way of its own.
        let open = line
            .iter()
            .filter(|&&p| !paved.contains(&paved_cell(p)))
            .count();
        if open * 2 < line.len()
            || line
                .iter()
                .any(|&p| walls.hit(p, None) || held(p) || height(p).is_none())
        {
            continue;
        }
        ruts(&mut strips, &line, colour, &height);
        cuts += 1;
    }
    strips.chunks(slot)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ffe_core::settlement::{Material, Shape};
    use ffe_core::town_plan::Road;

    #[test]
    fn a_house_gets_a_path_to_its_street() {
        let house = Part {
            shape: Shape::Block,
            material: Material::Asphalt,
            at: [0.0, 20.0],
            size: [8.0, 5.0, 8.0],
            yaw: 0.0,
        };
        let road = Route {
            class: Road::Street,
            points: vec![[-50.0, 0.0], [50.0, 0.0]],
        };
        let chunks = build(
            [house].iter(),
            std::slice::from_ref(&road),
            Cover::Snow,
            0,
            |_| Some(0.0),
            |_| false,
        );
        let vertices: Vec<_> = chunks.iter().flat_map(|c| &c.mesh.vertices).collect();
        assert!(!vertices.is_empty());
        assert!(vertices
            .iter()
            .all(|v| v.landscape == ffe_render::CITY_TRACK));
    }
}
