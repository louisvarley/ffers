//! Regional runoff on a fixed cube grid. Its samples and paths belong to the
//! planet and have no dependency on the visible terrain's subdivision.

use super::{difference, length, Face, Point, RadialSurface, TileId};
use crate::modern_hydrology::{self, Edge, Node};
use crate::navigation::{Body, Library};
use ffe_content::VerifiedCache;
use ffe_core::surface::SurfaceTools;
use std::collections::{HashMap, HashSet};
use std::sync::{mpsc, Arc};

const CELLS: u32 = 32;
const SIDE: usize = CELLS as usize + 1;
const MAX_REGIONS: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewRiver {
    pub mapped: bool,
    pub points: [[f32; 3]; 2],
    pub width: f32,
    pub along: [f32; 2],
    pub speed: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct River {
    pub points: [Point; 2],
    pub width: f32,
    pub along: [f32; 2],
    pub speed: f32,
}

pub(super) struct DrainageStream {
    jobs: mpsc::SyncSender<TileId>,
    completed: mpsc::Receiver<(TileId, Vec<River>)>,
    pending: HashSet<TileId>,
    regions: HashMap<TileId, Vec<River>>,
    level: u8,
}

impl DrainageStream {
    pub fn new(cache: Arc<VerifiedCache>, body: Body, detail: i32) -> std::io::Result<Self> {
        let radius = body.inner_radius as f64 / 1000.0;
        let level = (2.0 * radius / 12_000.0).log2().round().clamp(0.0, 16.0) as u8;
        let (jobs, queue) = mpsc::sync_channel(2);
        let (results, completed) = mpsc::channel();
        std::thread::Builder::new()
            .name("modern-drainage".into())
            .spawn(move || {
                let library = Library(&cache);
                let Some((terrain_table, terrain_maps)) = cache
                    .asset("base:terrain/tables")
                    .zip(cache.asset("base:terrain/maps"))
                else {
                    return;
                };
                let tools = SurfaceTools {
                    shapes: &library,
                    terrain_table,
                    terrain_maps,
                    detail,
                };
                let Some(mut sampler) = RadialSurface::new(&body, &tools) else {
                    return;
                };
                let seed = (body.seed.wrapping_mul(0x9e37_79b9) >> 16) as f32 / 1024.0;
                for id in queue {
                    let rivers =
                        region(id, radius, seed, |ray| sampler.sample(ray)).unwrap_or_default();
                    if results.send((id, rivers)).is_err() {
                        break;
                    }
                }
            })?;
        Ok(Self {
            jobs,
            completed,
            pending: HashSet::new(),
            regions: HashMap::new(),
            level,
        })
    }

    pub fn visible(&mut self, eye: Point) -> impl Iterator<Item = &River> {
        let (face, u, v) = Face::project(eye);
        let width = 1_u32 << self.level;
        let cell =
            |coordinate: f64| (((coordinate + 1.0) * 0.5 * f64::from(width)) as u32).min(width - 1);
        let centre = TileId {
            face,
            level: self.level,
            x: cell(u),
            y: cell(v),
        };
        let wanted = [centre]
            .into_iter()
            .chain(centre.edge_neighbours())
            .collect::<Vec<_>>();
        for (id, rivers) in self.completed.try_iter() {
            self.pending.remove(&id);
            self.regions.insert(id, rivers);
        }
        if self.regions.len() > MAX_REGIONS {
            self.regions.retain(|id, _| wanted.contains(id));
        }
        for &id in &wanted {
            if self.pending.len() < 2
                && !self.pending.contains(&id)
                && !self.regions.contains_key(&id)
                && self.jobs.try_send(id).is_ok()
            {
                self.pending.insert(id);
            }
        }
        let regions = &self.regions;
        wanted
            .into_iter()
            .filter_map(move |id| regions.get(&id))
            .flatten()
    }
}

fn region(
    id: TileId,
    reference: f64,
    seed: f32,
    mut sample: impl FnMut(Point) -> Option<(f64, Option<f32>)>,
) -> Option<Vec<River>> {
    let mut points = Vec::with_capacity(SIDE * SIDE);
    let mut nodes = Vec::with_capacity(SIDE * SIDE);
    let mut edges = Vec::new();
    for row in 0..=CELLS {
        for col in 0..=CELLS {
            let ray = id.grid_direction(CELLS, col, row)?;
            let (radius, shoreline) = sample(ray)?;
            let point = ray.map(|v| v * radius);
            let index = points.len();
            let mut area = 1.0;
            for prev in [
                col.checked_sub(1).map(|_| index - 1),
                row.checked_sub(1).map(|_| index - SIDE),
            ]
            .into_iter()
            .flatten()
            {
                let length = length(difference(point, points[prev]));
                area *= length;
                edges.push(Edge {
                    a: index,
                    b: prev,
                    length: length as f32,
                    boundary: false,
                });
            }
            if row > 0 {
                for offset in [-1, 1] {
                    let adjacent = col as i32 + offset;
                    if (0..=CELLS as i32).contains(&adjacent) {
                        let prev = (row as usize - 1) * SIDE + adjacent as usize;
                        edges.push(Edge {
                            a: index,
                            b: prev,
                            length: length(difference(point, points[prev])) as f32,
                            boundary: false,
                        });
                    }
                }
            }
            let wet = crate::modern3d::land_cover(ray.map(|v| v as f32), seed).1;
            nodes.push(Node {
                height: (radius - reference) as f32,
                runoff: (wet - 0.38).max(0.0) * area as f32,
                outlet: row == 0
                    || col == 0
                    || row == CELLS
                    || col == CELLS
                    || shoreline.is_some_and(|height| height <= 0.0),
            });
            points.push(point);
        }
    }
    let drainage = modern_hydrology::solve(&nodes, &edges);
    // Uniform rainfall on a planar slope produces parallel runoff paths
    // through every grid column. Draw channels only downstream of an actual
    // confluence with two substantial contributing branches.
    let mut tributaries = vec![0u8; nodes.len()];
    for (index, target) in drainage.downstream.iter().enumerate() {
        if let Some(target) = target.filter(|_| drainage.flow[index] >= 220_000.0) {
            tributaries[target] = tributaries[target].saturating_add(1);
        }
    }
    let mut channel = vec![false; nodes.len()];
    for (index, &incoming) in tributaries.iter().enumerate() {
        if incoming < 2 {
            continue;
        }
        let mut next = Some(index);
        while let Some(node) = next {
            if std::mem::replace(&mut channel[node], true) {
                break;
            }
            next = drainage.downstream[node];
        }
    }
    let mut paths: Vec<_> = drainage
        .downstream
        .iter()
        .enumerate()
        .filter_map(|(a, b)| {
            let b = (*b)?;
            // Leave the cut boundary open and avoid drawing river ribbons on
            // flooded flats. Neighbouring regional catchments are independent.
            (channel[a]
                && drainage.flow[a] >= 600_000.0
                && !nodes[a].outlet
                && !nodes[b].outlet
                && nodes[a].height > nodes[b].height
                && drainage.level[a] - nodes[a].height < 0.7)
                .then_some((a, b))
        })
        .collect();
    paths.sort_unstable_by(|&(a, _), &(b, _)| {
        drainage.flow[b]
            .total_cmp(&drainage.flow[a])
            .then(a.cmp(&b))
    });
    let mut distance_to_outlet = vec![0.0; nodes.len()];
    // The downstream graph is acyclic, including the links across filled pits.
    // Memoize its distances so adjoining ribbons agree on their flow coordinate.
    let mut measured = vec![false; nodes.len()];
    let mut upstream = Vec::new();
    for start in 0..nodes.len() {
        let mut next = Some(start);
        while let Some(index) = next.filter(|&index| !measured[index]) {
            upstream.push(index);
            next = drainage.downstream[index];
        }
        while let Some(index) = upstream.pop() {
            if let Some(target) = drainage.downstream[index] {
                distance_to_outlet[index] = distance_to_outlet[target]
                    + length(difference(points[index], points[target])) as f32;
            }
            measured[index] = true;
        }
    }
    let mut rivers = Vec::new();
    for (a, b) in paths.into_iter().take(128) {
        let from = points[a];
        let delta = difference(points[b], from);
        let span = length(delta);
        let steps = (span / 40.0).ceil().clamp(1.0, 24.0) as u32;
        let width = (drainage.flow[a].sqrt() * 0.004).clamp(2.0, 12.0);
        let depth = (0.12 * width).clamp(0.25, 1.4);
        let side: Point = std::array::from_fn(|k| {
            from[(k + 1) % 3] * delta[(k + 2) % 3] - from[(k + 2) % 3] * delta[(k + 1) % 3]
        });
        let side_length = length(side).max(1.0);
        let bend = (span * 0.06).min(24.0)
            * if crate::modern_world::pcg((a ^ b) as u32) & 1 == 0 {
                -1.0
            } else {
                1.0
            };
        let mut previous = Some(from);
        for step in 1..=steps {
            let fraction = f64::from(step) / f64::from(steps);
            let lateral = (std::f64::consts::PI * fraction).sin() * bend;
            let point: Point = std::array::from_fn(|k| {
                from[k] + fraction * delta[k] + lateral * side[k] / side_length
            });
            let radius = length(point);
            let ray = point.map(|v| v / radius);
            let next = if step == steps {
                Some(points[b])
            } else {
                sample(ray).and_then(|(ground, shore)| {
                    shore
                        .is_none_or(|height| height > 0.0)
                        .then(|| ray.map(|v| v * ground))
                })
            };
            if let (Some(from), Some(to)) = (previous, next) {
                let slope = ((length(from) - length(to)) / length(difference(from, to)).max(0.1))
                    .clamp(0.0, 1.0) as f32;
                let speed = (depth.powf(2.0 / 3.0) * slope.sqrt() / 0.06).clamp(0.35, 12.0);
                let along = [step - 1, step].map(|step| {
                    let t = step as f32 / steps as f32;
                    -distance_to_outlet[a] * (1.0 - t) - distance_to_outlet[b] * t
                });
                rivers.push(River {
                    points: [from, to],
                    width,
                    along,
                    speed,
                });
            }
            previous = next;
        }
    }
    Some(rivers)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_region_rebuilds_the_same_downhill_channels() {
        let id = TileId {
            face: Face::PositiveZ,
            level: 10,
            x: 511,
            y: 511,
        };
        let radius = 6_000_000.0;
        let seed = (0..100)
            .map(|seed| seed as f32)
            .max_by(|a, b| {
                let wet = |seed| crate::modern3d::land_cover([0.0, 0.0, 1.0], seed).1;
                wet(*a).total_cmp(&wet(*b))
            })
            .unwrap();
        let sample = |ray: Point| {
            Some((
                radius + 100_000.0 * ray[1] + 90_000.0 * (ray[0] + 0.0009).abs(),
                Some(1.0),
            ))
        };
        let first = region(id, radius, seed, sample).unwrap();
        assert!(!first.is_empty());
        assert!(first.iter().all(|river| {
            river.along[0] < river.along[1] && (0.35..=12.0).contains(&river.speed)
        }));
        assert!(first
            .iter()
            .all(|river| length(river.points[0]) >= length(river.points[1])));
        let _ = region(id.edge_neighbours()[0], radius, seed, sample).unwrap();
        assert_eq!(first, region(id, radius, seed, sample).unwrap());
        let sheet = |ray: Point| Some((radius + 100_000.0 * ray[1], Some(1.0)));
        assert!(region(id, radius, seed, sheet).unwrap().is_empty());
    }
}
