//! Priority-flood drainage for the Modern river and lake preview.

use std::cmp::{Ordering, Reverse};
use std::collections::BinaryHeap;

pub(crate) struct Node {
    pub height: f32,
    pub runoff: f32,
    pub outlet: bool,
}

pub(crate) struct Edge {
    pub a: usize,
    pub b: usize,
    pub length: f32,
    /// A cut edge of the sampled patch drains freely and cannot create a lake.
    pub boundary: bool,
}

pub(crate) struct Drainage {
    pub level: Vec<f32>,
    pub downstream: Vec<Option<usize>>,
    pub flow: Vec<f32>,
}

#[derive(Clone, Copy)]
struct Level(f32, usize);

impl Ord for Level {
    fn cmp(&self, other: &Self) -> Ordering {
        self.0.total_cmp(&other.0).then(self.1.cmp(&other.1))
    }
}

impl PartialOrd for Level {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Level {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Level {}

pub(crate) fn solve(nodes: &[Node], edges: &[Edge]) -> Drainage {
    let mut neighbors = vec![Vec::new(); nodes.len()];
    let mut exits: Vec<_> = nodes.iter().map(|node| node.outlet).collect();
    for &Edge {
        a,
        b,
        length,
        boundary,
    } in edges
    {
        neighbors[a].push((b, length));
        neighbors[b].push((a, length));
        if boundary {
            exits[a] = true;
            exits[b] = true;
        }
    }

    let mut level: Vec<_> = nodes.iter().map(|node| node.height).collect();
    let mut visited = exits.clone();
    let mut parent = vec![None; nodes.len()];
    let mut rank = vec![0; nodes.len()];
    let mut heap: BinaryHeap<_> = exits
        .iter()
        .enumerate()
        .filter(|&(_, exit)| *exit)
        .map(|(i, _)| Reverse(Level(level[i], i)))
        .collect();
    let mut next_rank = 1;
    while let Some(Reverse(Level(height, i))) = heap.pop() {
        rank[i] = next_rank;
        next_rank += 1;
        for &(next, _) in &neighbors[i] {
            if visited[next] {
                continue;
            }
            visited[next] = true;
            parent[next] = Some(i);
            level[next] = level[next].max(height);
            heap.push(Reverse(Level(level[next], next)));
        }
    }

    let mut downstream = parent;
    for (i, node) in nodes.iter().enumerate() {
        if node.outlet {
            continue;
        }
        let steepest = neighbors[i]
            .iter()
            .filter_map(|&(next, length)| {
                let slope = (level[i] - level[next]) / length.max(1.0);
                (slope > 0.0001 && length < 6000.0).then_some((slope, next))
            })
            .max_by(|a, b| a.0.total_cmp(&b.0).then(b.1.cmp(&a.1)));
        if let Some((_, next)) = steepest {
            downstream[i] = Some(next);
        }
    }
    let mut order: Vec<_> = (0..nodes.len()).collect();
    order.sort_unstable_by(|&a, &b| level[b].total_cmp(&level[a]).then(rank[b].cmp(&rank[a])));
    let mut flow: Vec<_> = nodes.iter().map(|node| node.runoff).collect();
    for i in order {
        if let Some(next) = downstream[i] {
            flow[next] += flow[i];
        }
    }
    Drainage {
        level,
        downstream,
        flow,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_basin_fills_to_the_lowest_saddle_and_routes_over_it() {
        let nodes = [0.0, 4.0, 1.0, 7.0, 0.0].map(|height| Node {
            height,
            runoff: 1.0,
            outlet: height == 0.0,
        });
        let mut edges = [0, 1, 2, 3].map(|a| Edge {
            a,
            b: a + 1,
            length: 10.0,
            boundary: false,
        });
        let result = solve(&nodes, &edges);
        assert_eq!(result.level, [0.0, 4.0, 4.0, 7.0, 0.0]);
        assert_eq!(result.downstream[2], Some(1));
        assert_eq!(result.downstream[1], Some(0));
        assert!(result.flow[0] >= 3.0);
        assert_eq!(result.flow[0] + result.flow[4], 5.0);
        edges[2].boundary = true;
        assert_eq!(solve(&nodes, &edges).level[2], 1.0);
    }
}
