//! What the ground allows: where roads and buildings may go, and the easiest
//! line for a main road round water and steep ground.

use super::geometry::{distance, Point, Rect};
use std::collections::{BinaryHeap, HashMap};

/// The ground a settlement is planned on.
pub struct Ground<'a> {
    /// The land's height at a point, or `None` where it is water.
    pub height: &'a dyn Fn(Point) -> Option<f64>,
    /// Whether something else already stands there (a port's own ground).
    pub reserved: &'a dyn Fn(Point) -> bool,
    /// How far from the anchor the ground is known, metres.
    pub extent: f64,
}

impl Ground<'_> {
    pub(super) fn open(&self, at: Point) -> Option<f64> {
        if at[0].hypot(at[1]) > self.extent || (self.reserved)(at) {
            return None;
        }
        (self.height)(at)
    }

    /// Whether a road of `slope` may run from `a` to `b`.
    pub(super) fn passable(&self, a: Point, b: Point, slope: f64) -> bool {
        let middle = [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5];
        let (Some(first), Some(half), Some(last)) = (self.open(a), self.open(middle), self.open(b))
        else {
            return false;
        };
        let run = (distance(a, b) * 0.5).max(1.0);
        (half - first).abs() / run <= slope && (last - half).abs() / run <= slope
    }

    /// Whether a field may be laid over `rect`: dry, free and gently sloping.
    /// Fields lie on the ground as it is, so they need not be flat.
    pub(super) fn arable(&self, rect: &Rect) -> bool {
        let [w, d] = rect.half;
        let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
        for i in -1..=1 {
            for j in -1..=1 {
                let Some(height) = self.open(rect.point(w * f64::from(i), d * f64::from(j))) else {
                    return false;
                };
                low = low.min(height);
                high = high.max(height);
            }
        }
        high - low <= (rect.reach() * 0.14).max(3.0)
    }

    /// Whether `rect` is dry, free and flat enough to build on.
    pub(super) fn level(&self, rect: &Rect) -> bool {
        let corners = rect.corners();
        let [w, d] = rect.half;
        let samples = corners.into_iter().chain([
            rect.centre,
            rect.point(w, 0.0),
            rect.point(-w, 0.0),
            rect.point(0.0, d),
            rect.point(0.0, -d),
        ]);
        let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
        for at in samples {
            let Some(height) = self.open(at) else {
                return false;
            };
            low = low.min(height);
            high = high.max(height);
        }
        // A few metres across a big lot; hardly any across a small one.
        high - low <= (rect.reach() * 0.07).clamp(1.2, 4.0)
    }
}

/// The side of a routing square, metres.
const SQUARE: f64 = 36.0;

#[derive(PartialEq)]
struct Reached {
    cost: f64,
    cell: (i32, i32),
}

impl Eq for Reached {}

impl Ord for Reached {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        other
            .cost
            .total_cmp(&self.cost)
            .then_with(|| other.cell.cmp(&self.cell))
    }
}

impl PartialOrd for Reached {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// The easiest way from `from` to the first point `arrived` accepts, preferring
/// level ground, round whatever is `blocked`, and heading for `goal`. Empty if
/// there is none.
pub(super) fn route(
    ground: &Ground,
    from: Point,
    goal: Point,
    slope: f64,
    blocked: impl Fn(Point) -> bool,
    arrived: impl Fn(Point) -> bool,
) -> Vec<Point> {
    let place = |cell: (i32, i32)| [f64::from(cell.0) * SQUARE, f64::from(cell.1) * SQUARE];
    let cell = |at: Point| {
        (
            (at[0] / SQUARE).round() as i32,
            (at[1] / SQUARE).round() as i32,
        )
    };
    let start = cell(from);
    let mut best: HashMap<(i32, i32), (f64, (i32, i32))> = HashMap::new();
    let mut heights: HashMap<(i32, i32), Option<f64>> = HashMap::new();
    let mut open = BinaryHeap::new();
    best.insert(start, (0.0, start));
    open.push(Reached {
        cost: 0.0,
        cell: start,
    });
    let limit = ((ground.extent * 2.2 / SQUARE).powi(2) as usize).min(60_000);
    let mut visited = 0;
    while let Some(Reached { cell: here, cost }) = open.pop() {
        visited += 1;
        if visited > limit {
            break;
        }
        let (spent, _) = best[&here];
        if cost > spent + distance(place(here), goal) + 1.0 {
            continue;
        }
        if here != start && arrived(place(here)) {
            let mut out = vec![place(here)];
            let mut at = here;
            while at != start {
                at = best[&at].1;
                out.push(place(at));
            }
            out.reverse();
            if let Some(first) = out.first_mut() {
                *first = from;
            }
            return out;
        }
        let height = |at: (i32, i32), heights: &mut HashMap<(i32, i32), Option<f64>>| {
            *heights
                .entry(at)
                .or_insert_with(|| ground.open(place(at)).filter(|_| !blocked(place(at))))
        };
        let Some(level) = height(here, &mut heights) else {
            continue;
        };
        for step in [
            (1, 0),
            (-1, 0),
            (0, 1),
            (0, -1),
            (1, 1),
            (1, -1),
            (-1, 1),
            (-1, -1),
        ] {
            let next = (here.0 + step.0, here.1 + step.1);
            let Some(there) = height(next, &mut heights) else {
                continue;
            };
            let run = SQUARE * f64::from(step.0 * step.0 + step.1 * step.1).sqrt();
            let rise = (there - level).abs() / run;
            // Steeper ground costs far more; past the limit it is nearly a wall.
            let penalty = 1.0 + 90.0 * rise * rise + if rise > slope { 40.0 } else { 0.0 };
            let total = spent + run * penalty;
            if best.get(&next).is_none_or(|(cost, _)| total < *cost) {
                best.insert(next, (total, here));
                open.push(Reached {
                    cost: total + distance(place(next), goal),
                    cell: next,
                });
            }
        }
    }
    Vec::new()
}

/// A line with its corners rounded, in lengths of about `spacing`.
pub(super) fn smooth(line: &[Point], spacing: f64) -> Vec<Point> {
    if line.len() < 2 {
        return line.to_vec();
    }
    // Drop the points that hardly leave the straight line, so the staircase of
    // the routing squares goes.
    let mut kept = vec![line[0]];
    let mut anchor = 0;
    for end in 2..line.len() {
        let straight = (anchor + 1..end).all(|i| {
            super::geometry::point_segment(line[i], line[anchor], line[end]).0 < SQUARE * 0.75
        });
        if !straight {
            kept.push(line[end - 1]);
            anchor = end - 1;
        }
    }
    kept.push(line[line.len() - 1]);
    // Cut the corners twice.
    for _ in 0..2 {
        let mut cut = vec![kept[0]];
        for pair in kept.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            for share in [0.25, 0.75] {
                cut.push([a[0] + (b[0] - a[0]) * share, a[1] + (b[1] - a[1]) * share]);
            }
        }
        cut.push(kept[kept.len() - 1]);
        kept = cut;
    }
    resample(&kept, spacing)
}

/// The same line with points every `spacing` metres or so.
pub(super) fn resample(line: &[Point], spacing: f64) -> Vec<Point> {
    let total: f64 = line.windows(2).map(|p| distance(p[0], p[1])).sum();
    if total <= 0.0 {
        return line.to_vec();
    }
    let count = (total / spacing).round().max(1.0) as usize;
    let step = total / count as f64;
    let mut out = vec![line[0]];
    let (mut walked, mut next) = (0.0, step);
    for pair in line.windows(2) {
        let length = distance(pair[0], pair[1]);
        while next <= walked + length + 1e-6 && out.len() < count {
            let share = ((next - walked) / length.max(1e-9)).clamp(0.0, 1.0);
            out.push(std::array::from_fn(|k| {
                pair[0][k] + (pair[1][k] - pair[0][k]) * share
            }));
            next += step;
        }
        walked += length;
    }
    out.push(line[line.len() - 1]);
    out
}
