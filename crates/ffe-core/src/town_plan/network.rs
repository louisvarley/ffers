//! The road network of a settlement: roads are added a length at a time, and a
//! length that would cross or run into another road ends there in a junction, so
//! no two roads cross without one.

use super::geometry::{angle_between, distance, point_segment, segments_cross, Point, Rect};
use std::collections::{BTreeMap, HashMap};

/// The kinds of road, the lesser first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Road {
    /// A dirt or gravel track in the country.
    Track,
    /// An ordinary street.
    Street,
    /// A wide main road.
    Avenue,
    /// The marked approach to a spaceport.
    Approach,
}

impl Road {
    /// Its width in metres, kerb to kerb.
    pub fn width(self) -> f64 {
        match self {
            Road::Track => 4.5,
            // Two 3.5 m lanes.
            Road::Street => 7.0,
            Road::Avenue => 12.0,
            Road::Approach => 14.0,
        }
    }

    /// The steepest ground it is laid on, rise over run.
    pub fn slope(self) -> f64 {
        match self {
            Road::Track => 0.22,
            Road::Street => 0.14,
            Road::Avenue => 0.11,
            Road::Approach => 0.09,
        }
    }
}

/// One road: a line of points, east and north metres. Where another road meets
/// it, both have the same point.
#[derive(Debug, Clone, PartialEq)]
pub struct Route {
    pub class: Road,
    pub points: Vec<Point>,
}

/// Where roads meet.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Junction {
    pub at: Point,
    /// The widest of the roads that meet there.
    pub class: Road,
}

/// What lies in the way of a length of road.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Way {
    Free,
    /// It ends on another road, at this point of its segment.
    Join {
        at: Point,
        segment: usize,
        along: f64,
    },
    /// It would run alongside another road too closely: stop short.
    Crowded,
}

#[derive(Debug, Clone, Copy)]
struct Segment {
    a: Point,
    b: Point,
    route: usize,
    /// The segment's place along its route.
    index: usize,
}

const CELL: f64 = 48.0;
/// The shortest road worth keeping, metres.
const SHORTEST: f64 = 40.0;

#[derive(Debug, Default)]
pub(super) struct Network {
    routes: Vec<Route>,
    segments: Vec<Segment>,
    cells: HashMap<(i32, i32), Vec<usize>>,
    junctions: Vec<Junction>,
    /// Points to put into a route where another joined it: route, segment index,
    /// share along it, point.
    splits: Vec<(usize, usize, f64, Point)>,
}

fn cells_of(low: Point, high: Point) -> impl Iterator<Item = (i32, i32)> {
    let cell = |v: f64| (v / CELL).floor() as i32;
    (cell(low[0])..=cell(high[0]))
        .flat_map(move |i| (cell(low[1])..=cell(high[1])).map(move |j| (i, j)))
}

fn bounds(a: Point, b: Point, room: f64) -> (Point, Point) {
    (
        [a[0].min(b[0]) - room, a[1].min(b[1]) - room],
        [a[0].max(b[0]) + room, a[1].max(b[1]) + room],
    )
}

impl Network {
    /// The segments in the squares round a length from `a` to `b`.
    fn near(&self, a: Point, b: Point, room: f64) -> Vec<usize> {
        let (low, high) = bounds(a, b, room);
        let mut out: Vec<usize> = cells_of(low, high)
            .filter_map(|cell| self.cells.get(&cell))
            .flatten()
            .copied()
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// How a length of road from `from` to `to` meets the others. `origin` is
    /// where the road being laid started: the roads met there are no obstacle
    /// until it has left them.
    pub(super) fn check(&self, class: Road, origin: Point, from: Point, to: Point) -> Way {
        let snap = class.width() * 0.5 + 12.0;
        let heading = [to[0] - from[0], to[1] - from[1]];
        let leaving = distance(origin, to) < snap * 2.6;
        let mut cross: Option<(f64, usize, f64)> = None;
        let mut close: Option<(f64, usize, f64)> = None;
        for id in self.near(from, to, snap + Road::Approach.width()) {
            let segment = self.segments[id];
            if leaving && point_segment(origin, segment.a, segment.b).0 < 1.0 {
                continue;
            }
            if let Some((t, u)) = segments_cross(from, to, segment.a, segment.b) {
                if cross.is_none_or(|(best, ..)| t < best) {
                    cross = Some((t, id, u));
                }
                continue;
            }
            let (gap, along) = point_segment(to, segment.a, segment.b);
            let reach = snap
                + (self.routes[segment.route].class.width() - Road::Street.width()).max(0.0) * 0.5;
            if gap < reach && close.is_none_or(|(best, ..)| gap < best) {
                close = Some((gap, id, along));
            }
        }
        let target = cross
            .map(|(_, id, u)| (id, u))
            .or_else(|| close.map(|(_, id, u)| (id, u)));
        let Some((id, mut along)) = target else {
            return Way::Free;
        };
        let segment = self.segments[id];
        let other = [segment.b[0] - segment.a[0], segment.b[1] - segment.a[1]];
        if angle_between(heading, other) < 0.44 {
            return Way::Crowded;
        }
        // A join near a segment's end goes to the end itself.
        let length = distance(segment.a, segment.b);
        if along * length < 9.0 {
            along = 0.0;
        } else if (1.0 - along) * length < 9.0 {
            along = 1.0;
        }
        let at: Point = if along == 0.0 {
            segment.a
        } else if along == 1.0 {
            segment.b
        } else {
            std::array::from_fn(|k| segment.a[k] + other[k] * along)
        };
        // Moving the end onto the road must not cross a third one.
        let blocked = self.near(from, at, 0.0).into_iter().any(|third| {
            let third = self.segments[third];
            if point_segment(at, third.a, third.b).0 < 0.5
                || point_segment(from, third.a, third.b).0 < 0.5
            {
                return false;
            }
            segments_cross(from, at, third.a, third.b).is_some()
        });
        if blocked {
            Way::Crowded
        } else {
            Way::Join {
                at,
                segment: id,
                along,
            }
        }
    }

    /// Lay a road along `points`, as far as `usable` allows and until it meets
    /// another. Returns the points laid; empty if too little could be.
    pub(super) fn lay(
        &mut self,
        class: Road,
        points: &[Point],
        usable: impl Fn(Point, Point) -> bool,
    ) -> Vec<Point> {
        let Some(&origin) = points.first() else {
            return Vec::new();
        };
        let mut laid = vec![origin];
        let mut join = None;
        for &to in &points[1..] {
            let from = *laid.last().unwrap_or(&origin);
            if distance(from, to) < 1.0 {
                continue;
            }
            // It may not run back over itself.
            let looped = laid.len() > 2
                && laid[..laid.len() - 1]
                    .windows(2)
                    .any(|pair| segments_cross(from, to, pair[0], pair[1]).is_some());
            if looped || !usable(from, to) {
                break;
            }
            match self.check(class, origin, from, to) {
                Way::Free => laid.push(to),
                Way::Join { at, segment, along } => {
                    if distance(from, at) > 1.0 {
                        laid.push(at);
                    } else if let Some(last) = laid.last_mut() {
                        *last = at;
                    }
                    join = Some((segment, along, at));
                    break;
                }
                Way::Crowded => break,
            }
        }
        let length: f64 = laid.windows(2).map(|p| distance(p[0], p[1])).sum();
        // A short length is kept only if it links two roads.
        if laid.len() < 2 || (length < SHORTEST && join.is_none()) {
            return Vec::new();
        }
        self.commit(class, laid.clone(), join);
        laid
    }

    fn commit(&mut self, class: Road, laid: Vec<Point>, join: Option<(usize, f64, Point)>) {
        let route = self.routes.len();
        // Where it starts on another road, that road gets the point too.
        let start = laid[0];
        let under = self
            .near(start, start, 1.0)
            .into_iter()
            .find(|&id| point_segment(start, self.segments[id].a, self.segments[id].b).0 < 0.05);
        if let Some(id) = under {
            let segment = self.segments[id];
            let (_, along) = point_segment(start, segment.a, segment.b);
            self.meet(segment, along, start, class);
        }
        if let Some((id, along, at)) = join {
            let segment = self.segments[id];
            self.meet(segment, along, at, class);
        }
        for (index, pair) in laid.windows(2).enumerate() {
            let id = self.segments.len();
            self.segments.push(Segment {
                a: pair[0],
                b: pair[1],
                route,
                index,
            });
            let (low, high) = bounds(pair[0], pair[1], 0.0);
            for cell in cells_of(low, high) {
                self.cells.entry(cell).or_default().push(id);
            }
        }
        self.routes.push(Route {
            class,
            points: laid,
        });
    }

    fn meet(&mut self, segment: Segment, along: f64, at: Point, class: Road) {
        let class = class.max(self.routes[segment.route].class);
        if along > 0.0 && along < 1.0 {
            self.splits.push((segment.route, segment.index, along, at));
        }
        match self
            .junctions
            .iter_mut()
            .find(|junction| distance(junction.at, at) < 0.5)
        {
            Some(junction) => junction.class = junction.class.max(class),
            None => self.junctions.push(Junction { at, class }),
        }
    }

    /// The roads in their joined pieces, as the points of each; the piece with
    /// the most road first.
    pub(super) fn pieces(&self) -> Vec<Vec<Point>> {
        fn root(group: &mut [usize], mut i: usize) -> usize {
            while group[i] != i {
                group[i] = group[group[i]];
                i = group[i];
            }
            i
        }
        let mut group: Vec<usize> = (0..self.routes.len()).collect();
        for (i, route) in self.routes.iter().enumerate() {
            for &at in &route.points {
                for id in self.near(at, at, 1.0) {
                    let segment = self.segments[id];
                    if segment.route != i && point_segment(at, segment.a, segment.b).0 < 0.6 {
                        let (a, b) = (root(&mut group, i), root(&mut group, segment.route));
                        group[a] = b;
                    }
                }
            }
        }
        let mut pieces: BTreeMap<usize, Vec<Point>> = BTreeMap::new();
        for (i, route) in self.routes.iter().enumerate() {
            let piece = pieces.entry(root(&mut group, i)).or_default();
            piece.extend(&route.points);
        }
        let mut pieces: Vec<Vec<Point>> = pieces.into_values().collect();
        pieces.sort_by_key(|piece| std::cmp::Reverse(piece.len()));
        pieces
    }

    /// The length of all the road laid so far, metres.
    pub(super) fn length(&self) -> f64 {
        self.segments.iter().map(|s| distance(s.a, s.b)).sum()
    }

    /// The point on a road nearest `at`.
    pub(super) fn nearest(&self, at: Point) -> Option<Point> {
        self.routes
            .iter()
            .flat_map(|route| route.points.iter().copied())
            .min_by(|a, b| distance(*a, at).total_cmp(&distance(*b, at)))
    }

    /// The nearest road's distance from `at`, less half its width.
    pub(super) fn clearance(&self, at: Point, room: f64) -> f64 {
        self.near(at, at, room + Road::Approach.width())
            .into_iter()
            .map(|id| {
                let segment = self.segments[id];
                point_segment(at, segment.a, segment.b).0
                    - self.routes[segment.route].class.width() * 0.5
            })
            .fold(f64::INFINITY, f64::min)
    }

    /// Whether a road running along `heading` through `at` would have another
    /// nearly parallel to it within `gap` metres.
    pub(super) fn parallel_within(&self, at: Point, heading: Point, gap: f64) -> bool {
        self.near(at, at, gap).into_iter().any(|id| {
            let segment = self.segments[id];
            let other = [segment.b[0] - segment.a[0], segment.b[1] - segment.a[1]];
            point_segment(at, segment.a, segment.b).0 < gap && angle_between(heading, other) < 0.5
        })
    }

    /// Whether any road comes within its half width and `room` of `rect`.
    pub(super) fn touches(&self, rect: &Rect, room: f64) -> bool {
        let reach = rect.reach() + room + Road::Approach.width();
        self.near(rect.centre, rect.centre, reach)
            .into_iter()
            .any(|id| {
                let segment = self.segments[id];
                rect.segment_gap(segment.a, segment.b)
                    < self.routes[segment.route].class.width() * 0.5 + room
            })
    }

    /// The roads so far, as laid.
    pub(super) fn snapshot(&self) -> (Vec<Route>, &[Junction]) {
        (self.routes.clone(), &self.junctions)
    }

    /// The road nearest `at` within `reach`: its class, the way it runs there
    /// and the point of it nearest.
    pub(super) fn met(&self, at: Point, reach: f64) -> Option<(Road, Point, Point)> {
        self.near(at, at, reach)
            .into_iter()
            .map(|id| {
                let segment = self.segments[id];
                let (gap, along) = point_segment(at, segment.a, segment.b);
                (gap, along, segment)
            })
            .filter(|(gap, ..)| *gap < reach)
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, along, segment)| {
                let way = [segment.b[0] - segment.a[0], segment.b[1] - segment.a[1]];
                let near = std::array::from_fn(|k| segment.a[k] + way[k] * along);
                (self.routes[segment.route].class, way, near)
            })
    }

    /// The roads so far, with every meeting point in both.
    pub(super) fn joined(&self) -> Vec<Route> {
        let mut routes = self.routes.clone();
        let mut splits = self.splits.clone();
        splits.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.total_cmp(&b.2)));
        // From the far end of each route, so earlier places stay where they are.
        for &(route, index, _, at) in splits.iter().rev() {
            let points = &mut routes[route].points;
            if points.iter().all(|p| distance(*p, at) > 0.5) {
                points.insert(index + 1, at);
            }
        }
        routes
    }

    /// The roads, with every meeting point in both, and the junctions.
    pub(super) fn finish(self) -> (Vec<Route>, Vec<Junction>) {
        (self.joined(), self.junctions)
    }
}
