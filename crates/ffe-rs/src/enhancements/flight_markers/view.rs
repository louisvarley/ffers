//! `enhancement-13` (the fixed laser sight line) and `enhancement-16` (the
//! retrograde marker): two small marks on the flight view.

use super::*;

/// The fixed sight line: the foot of the view to the reticle.
const SIGHT_LINE: ((i32, i32), (i32, i32)) = ((160, 156), (160, 79));

impl Screen {
    /// `enhancement-13`'s line, from the foot of the view to the reticle.
    pub(super) fn draw_sight_line(&mut self, value: u32) {
        let (from, to) = SIGHT_LINE;
        self.line_value(from, to, value);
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
        let Some((at, icon)) = Self::velocity_marker_at(&self.icons, camera, back) else {
            return;
        };
        let before = self.crisp_start();
        let (width, _) = icon.size();
        for (index, &level) in icon.indices().iter().enumerate() {
            if level == 0 {
                continue;
            }
            // The icon's brightness (its palette index runs up to 15) as a grey,
            // brightest white; its row and column swap for the quarter turn.
            let shade = 96 + 159 * u32::from(level.min(15)) / 15;
            let (column, row) = ((index % width) as i32, (index / width) as i32);
            let (x, y) = (at.0 + row, at.1 + column);
            if (0..320).contains(&x) && (0..VIEW_HEIGHT as i32).contains(&y) {
                self.frame[y as usize * 320 + x as usize] = (shade << 16) | (shade << 8) | shade;
            }
        }
        // Modern draws it smooth, like the velocity marker. The same shape serves:
        // the quarter turn swaps rows and columns, which the shape is symmetric in.
        self.crisp_end(before, || {
            HudShape::velocity_marker([at.0 as f32, at.1 as f32], [255; 3], [181; 3]).to_vec()
        });
    }
}
