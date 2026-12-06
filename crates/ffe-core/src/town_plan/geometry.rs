//! Flat geometry for settlement planning: east and north metres.

/// East and north metres.
pub type Point = [f64; 2];

pub(super) fn distance(a: Point, b: Point) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

pub(super) fn towards(from: Point, angle: f64, length: f64) -> Point {
    [
        from[0] + angle.cos() * length,
        from[1] + angle.sin() * length,
    ]
}

/// The distance from `p` to the segment `a b`, and the share along it of the
/// nearest point.
pub(super) fn point_segment(p: Point, a: Point, b: Point) -> (f64, f64) {
    let d = [b[0] - a[0], b[1] - a[1]];
    let length2 = d[0] * d[0] + d[1] * d[1];
    let along = if length2 > 0.0 {
        (((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1]) / length2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (
        distance(p, [a[0] + d[0] * along, a[1] + d[1] * along]),
        along,
    )
}

/// Where `a b` and `c d` cross, as the share along each; their ends count.
pub(super) fn segments_cross(a: Point, b: Point, c: Point, d: Point) -> Option<(f64, f64)> {
    let r = [b[0] - a[0], b[1] - a[1]];
    let s = [d[0] - c[0], d[1] - c[1]];
    let denominator = r[0] * s[1] - r[1] * s[0];
    if denominator.abs() < 1e-9 {
        return None;
    }
    let q = [c[0] - a[0], c[1] - a[1]];
    let t = (q[0] * s[1] - q[1] * s[0]) / denominator;
    let u = (q[0] * r[1] - q[1] * r[0]) / denominator;
    const SLACK: f64 = 1e-6;
    ((-SLACK..=1.0 + SLACK).contains(&t) && (-SLACK..=1.0 + SLACK).contains(&u))
        .then(|| (t.clamp(0.0, 1.0), u.clamp(0.0, 1.0)))
}

/// The angle between two lines (not rays): 0 to a quarter turn.
pub(super) fn angle_between(a: Point, b: Point) -> f64 {
    let lengths = a[0].hypot(a[1]) * b[0].hypot(b[1]);
    if lengths <= 0.0 {
        return 0.0;
    }
    ((a[0] * b[0] + a[1] * b[1]) / lengths)
        .abs()
        .min(1.0)
        .acos()
}

/// A turned rectangle of ground.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub centre: Point,
    /// Half its width (along its own x) and depth.
    pub half: Point,
    /// The turn of its x axis from east towards north, radians.
    pub yaw: f64,
}

impl Rect {
    fn axes(&self) -> [Point; 2] {
        let (sin, cos) = self.yaw.sin_cos();
        [[cos, sin], [-sin, cos]]
    }

    /// The point `x` across and `z` deep from its middle.
    pub fn point(&self, x: f64, z: f64) -> Point {
        let [u, v] = self.axes();
        [
            self.centre[0] + u[0] * x + v[0] * z,
            self.centre[1] + u[1] * x + v[1] * z,
        ]
    }

    pub fn corners(&self) -> [Point; 4] {
        let [w, d] = self.half;
        [
            self.point(-w, -d),
            self.point(w, -d),
            self.point(w, d),
            self.point(-w, d),
        ]
    }

    /// The radius of the circle round it.
    pub fn reach(&self) -> f64 {
        self.half[0].hypot(self.half[1])
    }

    fn local(&self, p: Point) -> Point {
        let [u, v] = self.axes();
        let q = [p[0] - self.centre[0], p[1] - self.centre[1]];
        [q[0] * u[0] + q[1] * u[1], q[0] * v[0] + q[1] * v[1]]
    }

    /// How far `p` is outside the rectangle (0 inside).
    pub fn point_gap(&self, p: Point) -> f64 {
        let at = self.local(p);
        (at[0].abs() - self.half[0])
            .max(0.0)
            .hypot((at[1].abs() - self.half[1]).max(0.0))
    }

    /// How far the segment `a b` passes from the rectangle (0 through it).
    pub fn segment_gap(&self, a: Point, b: Point) -> f64 {
        let corners = self.corners();
        let crosses =
            (0..4).any(|k| segments_cross(a, b, corners[k], corners[(k + 1) % 4]).is_some());
        if crosses {
            return 0.0;
        }
        corners
            .iter()
            .map(|&corner| point_segment(corner, a, b).0)
            .chain([self.point_gap(a), self.point_gap(b)])
            .fold(f64::INFINITY, f64::min)
    }

    /// Whether the two rectangles come within `gap` of each other.
    pub fn overlaps(&self, other: &Rect, gap: f64) -> bool {
        let [mine, theirs] = [self.corners(), other.corners()];
        self.axes().into_iter().chain(other.axes()).all(|axis| {
            let span = |corners: &[Point; 4]| {
                corners
                    .iter()
                    .map(|c| c[0] * axis[0] + c[1] * axis[1])
                    .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), v| {
                        (low.min(v), high.max(v))
                    })
            };
            let (a, b) = (span(&mine), span(&theirs));
            a.0 < b.1 + gap && b.0 < a.1 + gap
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rectangles_and_segments() {
        let a = Rect {
            centre: [0.0, 0.0],
            half: [10.0, 5.0],
            yaw: 0.0,
        };
        let turned = Rect {
            centre: [0.0, 14.0],
            half: [10.0, 5.0],
            yaw: std::f64::consts::FRAC_PI_2,
        };
        assert!(!a.overlaps(&turned, 0.0) || turned.point_gap([0.0, 5.0]) == 0.0);
        assert!(a.overlaps(&turned, 5.0));
        assert_eq!(a.segment_gap([-20.0, 0.0], [20.0, 0.0]), 0.0);
        assert!((a.segment_gap([-20.0, 9.0], [20.0, 9.0]) - 4.0).abs() < 1e-9);
        assert!(segments_cross([0.0, 0.0], [2.0, 2.0], [0.0, 2.0], [2.0, 0.0]).is_some());
        assert!(segments_cross([0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [1.0, 1.0]).is_none());
    }
}
