//! `enhancement-12`: drawing the flat galaxy map.

use super::*;

impl Screen {
    /// The enhanced (flat) galaxy map: the stars as faction- or danger-coloured
    /// dots, the reach circle, the route with its unflyable legs in red and its
    /// strand warnings, the lines home and to Sol, the system-name labels, the
    /// colour legend, the controls line and the console text, over the cabin.
    pub(super) fn draw_enhanced_galaxy(&mut self, scene: &EnhancedGalaxy) {
        use crate::enhancements::galaxy_map as em;
        // A page (details, picture, economy, people) takes the view as the original's do.
        if let Some(page) = &scene.page {
            self.frame[..320 * VIEW_HEIGHT]
                .copy_from_slice(&self.cabins[self.cabin_index][..320 * VIEW_HEIGHT]);
            self.draw_map_page(page);
            self.text(195, 164, &scene.date, 17);
            return;
        }
        // A dark, slightly blue space (a little lighter toward the bottom) under a grid, in
        // place of the cabin's art, as Elite Dangerous' galaxy map has.
        for y in 0..VIEW_HEIGHT {
            let rise = (y * 12 / VIEW_HEIGHT) as u32;
            let colour = ((2 + rise / 3) << 16) | ((5 + rise / 2) << 8) | (11 + rise);
            self.frame[y * 320..(y + 1) * 320].fill(colour);
        }
        self.begin_map_shapes();
        for line in &scene.grid {
            let colour = if line.major { 0x1a2a46 } else { 0x0d1626 };
            self.map_grid_line(line.vertical, line.at, colour);
        }
        let shadowed = |screen: &mut Self, x: usize, y: usize, value: &str, colour: u8| {
            screen.text(x + 1, y + 1, value, 0);
            screen.text(x, y, value, colour);
        };
        // The controls, packed onto as few lines as fit the view's width.
        let mut hint_lines: Vec<String> = Vec::new();
        for item in &scene.hint {
            match hint_lines.last_mut() {
                Some(line)
                    if self
                        .font
                        .width(&format!("{line}   {item}"))
                        .is_ok_and(|width| width <= 308) =>
                {
                    line.push_str("   ");
                    line.push_str(item);
                }
                _ => hint_lines.push((*item).to_owned()),
            }
        }
        let strip = 14 + 10 * hint_lines.len();
        // Darken the strips the legend, the controls and the notes sit on, so they
        // read over the busiest part of the starfield.
        self.map_shade(0, 0, 320, strip, 45);
        let notes = 1 + usize::from(scene.route_summary.is_some());
        let notes_top = 158 - 10 * notes - 2;
        self.map_shade(0, notes_top, 200, 158, 45);
        const PANEL_W: usize = 118;
        // The panel for the hovered star: where it goes and what it says.
        let panel = (!scene.hover.is_empty() || !scene.hover_footer.is_empty()).then(|| {
            let panel_top = strip + 2;
            const PANEL_BOTTOM: usize = 154;
            let on_left = scene
                .hovered
                .is_some_and(|(x, _, _)| x >= 320 - PANEL_W as i32 - 8);
            let left = if on_left { 4 } else { 320 - PANEL_W - 4 };
            let wrap = |this: &Self, lines: &[(String, u8)]| -> Vec<(String, u8)> {
                let mut rows: Vec<(String, u8)> = Vec::new();
                for (paragraph, colour) in lines {
                    let mut line = String::new();
                    for word in paragraph.split(' ') {
                        let trial = if line.is_empty() {
                            word.to_owned()
                        } else {
                            format!("{line} {word}")
                        };
                        if this
                            .font
                            .width(&trial)
                            .is_ok_and(|width| width > PANEL_W - 6)
                            && !line.is_empty()
                        {
                            rows.push((std::mem::take(&mut line), *colour));
                            line = word.to_owned();
                        } else {
                            line = trial;
                        }
                    }
                    rows.push((line, *colour));
                }
                rows
            };
            let rows = wrap(self, &scene.hover);
            let footer = wrap(self, &scene.hover_footer);
            let layout = em::hover_panel(
                rows.len(),
                footer.len(),
                PANEL_BOTTOM - panel_top,
                scene.hover_seconds,
            );
            (left, panel_top, rows, footer, layout)
        });
        // The part of the view it takes, as (left, top, right, bottom).
        let covered = panel.as_ref().filter(|_| self.capture).map(|panel| {
            let (left, top) = (panel.0 as i32, panel.1 as i32);
            (
                left,
                top,
                left + PANEL_W as i32,
                top + panel.4.height as i32,
            )
        });
        let hidden = move |x: i32, y: i32, width: i32| {
            covered.is_some_and(|(left, top, right, bottom)| {
                x < right && x + width > left && y < bottom && y + 9 > top
            })
        };
        // A name or distance, left out where the modern engine's panel covers it.
        let label_text = |screen: &mut Self, x: usize, y: usize, value: &str, colour: u8| {
            let width = screen.font.width(value).unwrap_or(0) as i32;
            if !hidden(x as i32, y as i32, width) {
                shadowed(screen, x, y, value, colour);
            }
        };
        // The drive's reach circle about the home system.
        self.map_ring(
            scene.home.0,
            scene.home.1,
            scene.range_radius.max(1) * 2,
            em::REACH_COLOUR,
        );
        // The route line from home through each waypoint (red where the leg
        // cannot be flown), and the waypoint rings.
        for (index, pair) in scene.route.windows(2).enumerate() {
            let ok = scene.leg_ok.get(index).copied().unwrap_or(true);
            self.map_line(
                pair[0],
                pair[1],
                if ok {
                    em::ROUTE_COLOUR
                } else {
                    em::THREAT_HIGH
                },
            );
        }
        for (index, point) in scene.route.iter().skip(1).enumerate() {
            let ok = scene.leg_ok.get(index).copied().unwrap_or(true);
            self.map_ring(
                point.0,
                point.1,
                12,
                if ok {
                    em::ROUTE_COLOUR
                } else {
                    em::THREAT_HIGH
                },
            );
        }
        // Warning triangles on waypoints that would strand the player.
        for (x, y) in &scene.warnings {
            let amber = self.palette[0x5f];
            self.map_triangle([(*x, *y - 5), (*x - 4, *y + 3), (*x + 4, *y + 3)], amber);
        }
        // The hovered star gets a thin white ring (it can be clicked), under its dot.
        if let Some((x, y, size)) = scene.hovered {
            self.map_ring(x, y, (size + 14).max(18), 15);
        }
        // Stars: solid dots (a dot's `size` is its radius).
        for (x, y, size, colour) in &scene.dots {
            self.map_star(*x, *y, (*size).max(1), *colour);
        }
        // System-name labels, shadowed for readability.
        for (x, y, name) in &scene.labels {
            if name.is_empty() {
                continue;
            }
            let (x, y) = ((*x + 3).max(0) as usize, (*y - 4).max(0) as usize);
            // Not under the legend and controls, nor the notes in the corner.
            if y < strip || (x < 200 && y + 8 > notes_top) {
                continue;
            }
            let width = self.font.width(name).unwrap_or(0) as i32;
            if hidden(x as i32, y as i32, width) {
                continue;
            }
            self.text(x + 1, y + 1, name, 0);
            self.text(x, y, name, 15);
        }
        // The line from the middle of the view to the player's own system, with
        // an arrowhead at its end, and "You" with the distance when it is off view.
        let (cx, cy) = (160, VIEW_HEIGHT as i32 / 2);
        let pointer = scene.home_pointer;
        // Where the "You" label went when the line home runs off the view, so the
        // Sol label can keep clear of it.
        let mut home_label: Option<(i32, i32, i32)> = None;
        if (pointer.tip.0 - cx).abs() + (pointer.tip.1 - cy).abs() > 10 {
            self.map_line((cx, cy), pointer.tip, em::HOME_COLOUR);
            self.map_arrow_head((cx, cy), pointer.tip, 6, em::HOME_COLOUR);
        }
        if pointer.on_view {
            self.map_ring(scene.home.0, scene.home.1, 14, em::HOME_COLOUR);
            label_text(
                self,
                (scene.home.0 + 8).clamp(0, 300) as usize,
                (scene.home.1 + 4).clamp(0, 148) as usize,
                "You",
                em::HOME_COLOUR,
            );
        } else {
            let label = format!(
                "You {}.{:02} ly",
                pointer.distance / 100,
                pointer.distance % 100
            );
            let width = self.font.width(&label).unwrap_or(0) as i32;
            let (lx, ly) = (
                (pointer.tip.0 - width / 2).clamp(2, 318 - width),
                (pointer.tip.1 + if pointer.tip.1 < cy { 6 } else { -12 }).clamp(2, 148),
            );
            home_label = Some((lx, ly, width));
            label_text(self, lx as usize, ly as usize, &label, em::HOME_COLOUR);
        }
        // The Sol direction pointer (yellow); off view it says how far Sol is from
        // the player's system, as "You" says how far the view has moved.
        let (sx, sy, sol_distance) = scene.sol;
        if (0..320).contains(&sx) && (0..VIEW_HEIGHT as i32).contains(&sy) {
            self.map_ring(sx, sy, 6, 18);
            let (x, y) = (sx.saturating_add(4), sy.saturating_sub(4));
            if !hidden(x, y, self.font.width("Sol").unwrap_or(0) as i32) {
                self.text(x as usize, y as usize, "Sol", 18);
            }
        } else if sx != cx || sy != cy {
            // Off view: the line stops at the same inset edge as the line home.
            let (ex, ey) = em::edge_point((sx, sy));
            self.map_line((cx, cy), (ex, ey), 18);
            self.map_arrow_head((cx, cy), (ex, ey), 6, 18);
            let label = format!("Sol {}.{:02} ly", sol_distance / 100, sol_distance % 100);
            let width = self.font.width(&label).unwrap_or(0) as i32;
            let lx = (ex - width / 2).clamp(2, 318 - width);
            let mut ly = (ey + if ey < cy { 6 } else { -12 }).clamp(2, 148);
            // The two lines can run the same way: stack the labels, not overprint them.
            if let Some((hx, hy, hw)) = home_label {
                if (lx - hx).abs() < hw.max(width) + 2 && (ly - hy).abs() < 10 {
                    ly = if hy >= 14 { hy - 10 } else { hy + 10 };
                }
            }
            label_text(self, lx as usize, ly as usize, &label, 18);
        }
        // enhancement-17: each active contract's destination, a diamond round the star on
        // view, an arrowhead at the edge towards it off view, labelled in amber.
        for mark in &scene.missions {
            let (x, y) = mark.point;
            let colour = em::MISSION_COLOUR;
            if mark.on_view {
                let r = 8;
                for (a, b) in [
                    ((x, y - r), (x + r, y)),
                    ((x + r, y), (x, y + r)),
                    ((x, y + r), (x - r, y)),
                    ((x - r, y), (x, y - r)),
                ] {
                    self.map_line(a, b, colour);
                }
            } else {
                self.map_arrow_head((cx, cy), (x, y), 7, colour);
            }
            let width = self.font.width(&mark.label).unwrap_or(0) as i32;
            let lx = (x - width / 2).clamp(2, 318 - width);
            let ly = (y + if y < cy { 10 } else { -18 }).clamp(strip as i32, 148);
            label_text(self, lx as usize, ly as usize, &mark.label, colour);
        }
        // The colour legend (each name in its colour) and the controls line.
        let mut lx = 6usize;
        for (colour, name) in &scene.legend {
            shadowed(self, lx, 4, name, *colour);
            lx += self.font.width(name).unwrap_or(0) + 8;
        }
        for (row, line) in hint_lines.iter().enumerate() {
            shadowed(self, 6, 14 + 10 * row, line, 15);
        }
        // The left text block, from the bottom up: the sector, then the route summary.
        let mut block: Vec<(&str, u8)> = vec![(scene.sector.as_str(), 15)];
        if let Some((route, colour)) = &scene.route_summary {
            block.push((route, *colour));
        }
        for (row, (line, colour)) in block.into_iter().enumerate() {
            label_text(self, 6, 147 - 10 * row, line, colour);
        }
        // What hovering a star says, in a panel at the right of the view (at the left
        // when the star is over there, so the panel never covers it). The text scrolls
        // smoothly down, a pixel at a time, when it is longer than the panel; what the jump needs stays pinned
        // to the bottom, with a gap above it.
        if let Some((left, panel_top, rows, footer, layout)) = panel {
            self.map_shade(
                left,
                panel_top,
                left + PANEL_W,
                panel_top + layout.height,
                30,
            );
            // The body scrolls a pixel at a time inside its window, clipped top and bottom.
            let window_top = panel_top + 3;
            let window_bottom = window_top + layout.shown * em::HOVER_ROW;
            for (row, (line, colour)) in rows.iter().enumerate() {
                let y = (window_top + em::HOVER_ROW * row) as i32 - layout.scroll as i32;
                let (top, bottom) = (window_top as i32, window_bottom as i32);
                self.text_bytes_rows(left + 4, y + 1, line.as_bytes(), 0, top, bottom);
                self.text_bytes_rows(left + 3, y, line.as_bytes(), *colour, top, bottom);
            }
            if !footer.is_empty() {
                let top = panel_top + layout.height - 3 - em::HOVER_ROW * footer.len();
                for (row, (line, colour)) in footer.iter().enumerate() {
                    shadowed(self, left + 3, top + em::HOVER_ROW * row, line, *colour);
                }
            }
        }
        // The console's date, as the original's map shows it.
        self.text(195, 164, &scene.date, 17);
    }
}
