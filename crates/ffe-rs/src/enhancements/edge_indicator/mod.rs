//! `enhancement-11`, the edge indicator: an arrow at the view's edge toward a target
//! that is out of view. `view.rs` is the [`crate::screen::Screen`] drawing (a child
//! module of `screen`).

/// The triangle's depth (tip to base) and half-width, in pixels. `enhancement-11`
/// draws a small triangle in the target's colour, not the original's long
/// shafted arrow.
pub const EDGE_HEAD: f64 = 12.0;
pub const EDGE_HEAD_HALF_WIDTH: f64 = 7.0;

/// `enhancement-11`'s inset from the view edges, in pixels.
pub const EDGE_MARGIN: i32 = 4;

/// `enhancement-11`: a screen-edge triangle that points at a target outside the
/// flight view: the tip and its two base corners. The corners are fractional;
/// the screen smooths them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EdgeIndicator {
    pub colour: u8,
    pub points: [(f64, f64); 3],
}

impl EdgeIndicator {
    /// The arrow's tip, on the view's inset edge.
    pub fn tip(self) -> (f64, f64) {
        self.points[0]
    }
}

/// `enhancement-11`: the edge arrow for a target at `point` in the view
/// camera's frame (x right, y up, z forward; flight units). `None` with the
/// toggle off, or when the target already projects inside the 320x158 view.
///
/// A target in front is projected with `F1479`'s scale (`160,79` centre, 256
/// per unit of depth). A target behind the eye has no screen point: the arrow
/// uses the camera-space x/y direction, pointing down when it is straight
/// behind. The direction only selects the edge; the arrow sits wholly inside
/// the view, [`EDGE_MARGIN`] from its edges.
pub fn edge_indicator(enabled: bool, point: [f64; 3], colour: u8) -> Option<EdgeIndicator> {
    if !enabled {
        return None;
    }
    let (dx, mut dy) = if point[2] > 1.0e-6 {
        let sx = 160.0 + 256.0 * point[0] / point[2];
        let sy = 79.0 - 256.0 * point[1] / point[2];
        if (0.0..320.0).contains(&sx) && (0.0..158.0).contains(&sy) {
            return None;
        }
        (sx - 160.0, sy - 79.0)
    } else {
        (point[0], -point[1])
    };
    if dx.abs() < 1.0e-6 && dy.abs() < 1.0e-6 {
        // Straight behind the eye: no horizontal side to choose, point down.
        dy = 1.0;
    }
    let limit_x = f64::from(160 - EDGE_MARGIN);
    let limit_y = f64::from(79 - EDGE_MARGIN);
    let scale = (limit_x / dx.abs().max(1.0e-6)).min(limit_y / dy.abs().max(1.0e-6));
    let tip = (160.0 + dx * scale, 79.0 + dy * scale);
    // The unit direction to the target and its perpendicular.
    let length = (dx * dx + dy * dy).sqrt();
    let (ux, uy) = (dx / length, dy / length);
    let (px, py) = (-uy, ux);
    // The triangle: the tip on the edge, and the two base corners behind it.
    let corner =
        |back: f64, side: f64| (tip.0 - ux * back + px * side, tip.1 - uy * back + py * side);
    let mut points = [
        corner(0.0, 0.0),
        corner(EDGE_HEAD, EDGE_HEAD_HALF_WIDTH),
        corner(EDGE_HEAD, -EDGE_HEAD_HALF_WIDTH),
    ];
    // Slide the whole arrow in so no corner leaves the inset view (a target
    // towards a corner of the view turns the wings outwards).
    let margin = f64::from(EDGE_MARGIN) - 1.0;
    let (min_x, max_x, min_y, max_y) = points.iter().fold(
        (f64::MAX, f64::MIN, f64::MAX, f64::MIN),
        |(a, b, c, d), (x, y)| (a.min(*x), b.max(*x), c.min(*y), d.max(*y)),
    );
    let shift_x = (margin - min_x).max(0.0) - (max_x - (320.0 - margin)).max(0.0);
    let shift_y = (margin - min_y).max(0.0) - (max_y - (158.0 - margin)).max(0.0);
    for (x, y) in &mut points {
        *x += shift_x;
        *y += shift_y;
    }
    Some(EdgeIndicator { colour, points })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::targeter::{COMBAT_COLOUR, NAVIGATION_COLOUR};

    #[test]
    fn the_edge_indicator_is_a_no_op_when_off_and_inside_the_view() {
        // enhancement-11 off: no indicator, even for an off-view target.
        assert!(edge_indicator(false, [4.0, 0.0, 1.0], NAVIGATION_COLOUR).is_none());
        // On view: the target is drawn where it is; no edge arrow.
        assert!(edge_indicator(true, [0.0, 0.0, 1.0], NAVIGATION_COLOUR).is_none());
        assert!(edge_indicator(true, [0.2, -0.2, 1.0], COMBAT_COLOUR).is_none());
    }

    #[test]
    fn the_edge_indicator_points_at_the_right_edge() {
        let arrow = edge_indicator(true, [4.0, 0.0, 1.0], COMBAT_COLOUR).unwrap();
        assert_eq!(arrow.colour, COMBAT_COLOUR);
        // Far right, vertically centred: the tip is on the inset right edge and the
        // triangle's base is behind it, to its left.
        let tip = arrow.tip();
        assert!((tip.0 - f64::from(160 + 160 - EDGE_MARGIN)).abs() < 0.5);
        assert!((tip.1 - 79.0).abs() < 1.0);
        // The base corners sit `EDGE_HEAD` back, spread `EDGE_HEAD_HALF_WIDTH` wide.
        assert!((arrow.points[1].0 - (tip.0 - EDGE_HEAD)).abs() < 0.5);
        assert!((arrow.points[2].0 - (tip.0 - EDGE_HEAD)).abs() < 0.5);
        assert!((arrow.points[1].1 - arrow.points[2].1).abs() > 0.0);
        // Above the view: the tip is on the top edge.
        let up = edge_indicator(true, [0.0, 4.0, 1.0], NAVIGATION_COLOUR).unwrap();
        assert!((up.tip().1 - f64::from(EDGE_MARGIN)).abs() < 0.5);
        assert!((up.tip().0 - 160.0).abs() < 1.0);
        // Behind the eye with no side, and towards each view corner, every corner of the
        // triangle stays inside the view.
        for point in [
            [0.0, 0.0, -1.0],
            [9.0, 7.0, 1.0],
            [-9.0, 7.0, 1.0],
            [9.0, -7.0, 1.0],
            [-9.0, -7.0, 1.0],
            [4.0, 0.0, 1.0],
            [0.0, -4.0, 1.0],
        ] {
            let arrow = edge_indicator(true, point, COMBAT_COLOUR).unwrap();
            for (x, y) in arrow.points {
                assert!((0.0..=320.0).contains(&x), "{point:?}: x {x}");
                assert!((0.0..=158.0).contains(&y), "{point:?}: y {y}");
            }
        }
        let behind = edge_indicator(true, [0.0, 0.0, -1.0], COMBAT_COLOUR).unwrap();
        assert!(behind.tip().1 > 79.0);
    }
}
