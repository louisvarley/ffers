//! `enhancement-15`: drawing the charge, the jump and the arrival.

use super::*;
use crate::enhancements::hyperspace::streaks;

impl Screen {
    /// The jump itself: the streaks, then the countdown to the arrival.
    pub(super) fn draw_hyperspace_transit(&mut self, elapsed: f64, whole: f64) {
        if self.capture {
            self.draw_modern_jump(elapsed, whole);
        } else {
            streaks::draw(
                &mut self.frame[..320 * VIEW_HEIGHT],
                320,
                VIEW_HEIGHT,
                elapsed,
                whole,
                self.sky,
                self.last_view.as_deref(),
            );
        }
        // Up to speed, the seconds to the arrival count down in red.
        let profile = streaks::Profile::new(whole);
        if elapsed >= profile.accelerate {
            self.draw_jump_readout("ARRIVAL IN", Some(whole - elapsed));
        } else {
            self.draw_jump_readout("JUMP INITIATED", None);
        }
    }

    /// Keep this frame's view for the next departure, then streak the new system's view
    /// in after a jump.
    pub(super) fn draw_hyperspace_arrival(&mut self) {
        if self.capture {
            // The modern engine keeps the departure's scene instead of its pixels.
            if let Some((since, whole)) = self.hyperspace_arrival.take() {
                self.draw_modern_arrival(since, whole);
            }
            return;
        }
        let view_rows = &self.frame[..320 * VIEW_HEIGHT];
        match self.last_view.as_mut() {
            Some(last) => last.copy_from_slice(view_rows),
            None => self.last_view = Some(view_rows.to_vec()),
        }
        if let Some((since, whole)) = self.hyperspace_arrival.take() {
            streaks::arrive(
                &mut self.frame[..320 * VIEW_HEIGHT],
                320,
                VIEW_HEIGHT,
                since,
                whole,
                self.surface_sky.unwrap_or(self.sky),
            );
        }
    }

    /// The drive charging after H: the label over its countdown.
    pub(super) fn draw_hyperspace_charge(&mut self, dying: bool) {
        if let Some(left) = self.hyperspace_charge.take().filter(|_| !dying) {
            // The drive charges while the ship is still turning; the label says which.
            let label = match (self.hyperspace_aligning, self.hyperspace_target.take()) {
                (true, Some(name)) => format!("ALIGNING TO {name}"),
                (true, None) => "ALIGNING".to_owned(),
                (false, _) => "CHARGING".to_owned(),
            };
            self.draw_jump_readout(&label, Some(left));
        }
    }

    /// Show the jump status on the glass monitor, or a timed readout below the gunsight.
    fn draw_jump_readout(&mut self, label: &str, seconds: Option<f64>) {
        let countdown = seconds.map(streaks::countdown_text);
        if let Some(glass) = self
            .modern_dashboard
            .as_mut()
            .and_then(|dashboard| dashboard.glass.as_mut())
        {
            glass.hyperspace = Some(crate::glass_dash::HyperspaceReadout {
                label: label.to_owned(),
                countdown,
            });
            return;
        }
        let Some(text) = countdown else { return };
        /// The label's top row; the digits' is a line below.
        const TOP: i32 = 126;
        const LINE: i32 = 10;
        if self.capture {
            // As text, so the modern engine redraws it crisp over its shapes.
            for (line, y) in [(label, TOP), (text.as_str(), TOP + LINE)] {
                let left = 160 - self.text_width(line) as i32 / 2;
                self.text(
                    left.max(0) as usize,
                    y as usize,
                    line,
                    crate::targeter::COMBAT_COLOUR,
                );
            }
            return;
        }
        let mut ink = Vec::new();
        for (line, y) in [(label, TOP), (text.as_str(), TOP + LINE)] {
            let mut cursor = 160 - self.text_width(line) as i32 / 2;
            for code in line.bytes() {
                if let Some(glyph) = self.font.glyph(code) {
                    ink.extend(
                        glyph
                            .pixels()
                            .map(|(col, row)| (cursor + col as i32, y + row as i32)),
                    );
                    cursor += glyph.advance as i32;
                }
            }
        }
        streaks::draw_ink(&mut self.frame[..320 * VIEW_HEIGHT], 320, VIEW_HEIGHT, &ink);
    }
}
