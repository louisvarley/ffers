//! `enhancement-17`: drawing the tracker on the flight view.

use super::*;

impl Screen {
    /// `enhancement-17`: the tracker's lines centred between the shields/hull text
    /// (left) and the target's readouts (from x 235), green or red when overdue; a
    /// line too wide for the gap loses its end.
    pub(super) fn draw_mission_tracker(&mut self, lines: &[String; 2], overdue: bool) {
        const LEFT: i32 = 74;
        const RIGHT: i32 = 232;
        let colour = if overdue { 16 } else { 17 };
        for (row, line) in lines.iter().enumerate() {
            let mut text = line.clone();
            while text.len() > 1
                && self
                    .font
                    .width(&text)
                    .is_ok_and(|width| width as i32 > RIGHT - LEFT)
            {
                text.pop();
                while text.ends_with(' ') || text.ends_with(',') {
                    text.pop();
                }
            }
            let width = self.font.width(&text).unwrap_or(0) as i32;
            let x = (LEFT + RIGHT - width) / 2;
            self.shadow_text(x, 1 + 10 * row as i32, &text, colour);
        }
    }
}
