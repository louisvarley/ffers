//! `enhancement-13` (the fixed laser sight line) and `enhancement-16` (the retrograde
//! marker): two small marks on the flight view.

use super::*;

impl Screen {
    /// `enhancement-13`'s line, from the foot of the view to the reticle.
    pub(super) fn draw_sight_line(&mut self, value: u32) {
        self.line_value((160, 156), (160, 79), value);
    }

    /// `enhancement-16`: the retrograde marker, the direction to point the nose to
    /// brake. It is F1112's own marker (bitmap 98, a ring open at the sides) turned
    /// a quarter, so it is open at the top and bottom, and drawn in white, at the
    /// same offset opposite the velocity. None when the ship is still or the point
    /// is off the view.
    pub(super) fn draw_retrograde_marker(&mut self, state: &Flight, camera: &Camera) {
        let back = state.velocity.map(|component| -component);
        if back.iter().map(|v| v.abs()).sum::<f64>() < 1e-9 {
            return;
        }
        let Some((x, y)) = crate::combat::velocity_marker(camera, back) else {
            return;
        };
        let Some(Some(icon)) = self
            .icons
            .get(crate::combat::VELOCITY_MARKER_BITMAP as usize)
        else {
            return;
        };
        let (width, _) = icon.size();
        let (left, top) = (x - 19, y - 18);
        let mut pixels: Vec<(i32, i32, u32)> = Vec::new();
        for (at, &index) in icon.indices().iter().enumerate() {
            if index == 0 {
                continue;
            }
            // The icon's brightness (its palette index runs up to 15) as a grey,
            // brightest white; its row and column swap for the quarter turn.
            let level = 96 + 159 * u32::from(index.min(15)) / 15;
            let (column, row) = ((at % width) as i32, (at / width) as i32);
            pixels.push((
                left + row,
                top + column,
                (level << 16) | (level << 8) | level,
            ));
        }
        for (px, py, value) in pixels {
            if (0..320).contains(&px) && (0..VIEW_HEIGHT as i32).contains(&py) {
                self.frame[py as usize * 320 + px as usize] = value;
            }
        }
    }
}
