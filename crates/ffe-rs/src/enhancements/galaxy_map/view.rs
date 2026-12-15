//! `enhancement-12`: drawing the flat galaxy map.

use super::*;

impl Screen {
    /// The enhanced (flat) galaxy map: the stars as faction- or danger-coloured
    /// dots, the reach circle, the route with its unflyable legs in red and its
    /// strand warnings, the lines home and to Sol, the system-name labels, the
    /// colour legend, the controls line and the console text, over the cabin.
    pub(super) fn draw_enhanced_galaxy(&mut self, scene: &EnhancedGalaxy) {
        use crate::enhancements::galaxy_map as em;
        use crate::glass_dash::{ProjectionText, ProjectionTextSize};
        self.clear_modern_readouts();
        // A page (details, picture, economy, people) takes the view as the original's do.
        if let Some(page) = &scene.page {
            self.draw_instrument_backdrop();
            self.draw_map_page(page);
            self.text(195, 164, &scene.date, 17);
            return;
        }
        // A dark space (a little lighter toward the bottom) under a grid, in place of the
        // cabin's art, as Elite Dangerous' galaxy map has: slightly blue in Classic, and the
        // colour of Modern's space there.
        for y in 0..VIEW_HEIGHT {
            let rise = (y * 12 / VIEW_HEIGHT) as u32;
            let colour = if self.modern_console {
                0x07121d + (rise / 2) * 0x010101
            } else if self.capture {
                let grey = 3 + rise / 4;
                (grey << 16) | (grey << 8) | (grey + 1)
            } else {
                ((2 + rise / 3) << 16) | ((5 + rise / 2) << 8) | (11 + rise)
            };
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
        let modern = self.modern_console;
        let ink = |screen: &mut Self, x, baseline, value: &str, colour, size, rows| {
            screen.text_layer.projection.push(ProjectionText {
                content: value.to_owned(),
                x,
                baseline,
                rows,
                size,
                colour,
            });
        };
        let instrument_text = |screen: &mut Self, x, y, value: &str, rgb| {
            ink(
                screen,
                x,
                y,
                value,
                rgb,
                ProjectionTextSize::Body,
                0..VIEW_HEIGHT as i32,
            );
        };
        let text_width = |screen: &Self, value: &str| {
            if modern {
                ProjectionTextSize::Body.logical_width(value)
            } else {
                screen.font.width(value).unwrap_or(0)
            }
        };
        const ICE: u32 = 0x7fd4ff;
        const MUTED: u32 = 0x8ec3d7;
        const PAPER: u32 = 0xd8f7ff;
        let row_height = if modern { 6 } else { em::HOVER_ROW };
        // The controls, packed onto as few lines as fit the view's width.
        let mut hint_lines: Vec<String> = Vec::new();
        for item in scene.hint.iter().filter(|_| !modern) {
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
        let strip = if modern {
            27
        } else {
            14 + 10 * hint_lines.len()
        };
        let notes_top = if modern {
            146 - row_height * usize::from(scene.route_summary.is_some())
        } else {
            146 - 10 * usize::from(scene.route_summary.is_some())
        };
        let notes_right = if modern { 316 } else { 200 };
        if !modern {
            self.map_shade(0, 0, 320, strip, 45);
            self.map_shade(0, notes_top, notes_right, 158, 45);
        }
        let panel_w = if modern { 144 } else { 118 };
        // The panel for the hovered star: where it goes and what it says.
        let panel = (!scene.hover.is_empty() || !scene.hover_footer.is_empty()).then(|| {
            let panel_top = strip + 2;
            let panel_bottom = if modern { notes_top - 2 } else { 154 };
            let on_left = scene
                .hovered
                .is_some_and(|(x, _, _)| x >= 320 - panel_w as i32 - 8);
            let left = if on_left { 4 } else { 320 - panel_w - 4 };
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
                        if text_width(this, &trial) > panel_w - 6 && !line.is_empty() {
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
            let fixed_rows = if modern { scene.hover.len().min(2) } else { 0 };
            let header = wrap(self, &scene.hover[..fixed_rows]);
            let ports = scene
                .hover_ports
                .as_ref()
                .filter(|_| modern)
                .map_or_else(Vec::new, |readout| wrap(self, &[(readout.clone(), 15)]));
            let header_height =
                (header.len() + ports.len()) * row_height + if modern { 3 } else { 0 };
            let header = header
                .into_iter()
                .enumerate()
                .map(|(row, (line, colour))| {
                    let rgb = if row == 0 {
                        ICE
                    } else {
                        self.palette[usize::from(colour)]
                    };
                    (line, rgb)
                })
                .chain(ports.into_iter().map(|(line, _)| (line, ICE)))
                .collect::<Vec<_>>();
            let rows = wrap(self, &scene.hover[fixed_rows..]);
            let footer = wrap(self, &scene.hover_footer);
            let layout = em::hover_panel_at_row_height(
                rows.len(),
                footer.len(),
                (panel_bottom - panel_top).saturating_sub(header_height),
                scene.hover_seconds,
                row_height,
            );
            (left, panel_top, header, header_height, rows, footer, layout)
        });
        // The part of the view it takes, as (left, top, right, bottom).
        let covered = panel.as_ref().filter(|_| self.capture).map(
            |&(left, top, _, header_height, _, _, layout)| {
                (
                    left as i32,
                    top as i32,
                    (left + panel_w) as i32,
                    (top + header_height + layout.height) as i32,
                )
            },
        );
        let hidden = move |x: i32, y: i32, width: i32| {
            covered.is_some_and(|(left, top, right, bottom)| {
                x < right && x + width > left && y < bottom && y + 9 > top
            })
        };
        // A name or distance, left out where the modern engine's panel covers it.
        let label_text = |screen: &mut Self, x: usize, y: usize, value: &str, colour: u8| {
            let width = text_width(screen, value) as i32;
            if !hidden(x as i32, y as i32, width)
                && (!modern || ((strip..notes_top).contains(&y) && y + 8 <= notes_top))
            {
                if modern {
                    let rgb = if colour == 15 {
                        PAPER
                    } else {
                        screen.palette[usize::from(colour)]
                    };
                    instrument_text(screen, x, y as i32 + 4, value, rgb);
                } else {
                    shadowed(screen, x, y, value, colour);
                }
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
            self.map_star(*x, *y, (*size).max(1), *colour, scene.star_glow);
        }
        // System-name labels, shadowed for readability.
        for (x, y, name) in &scene.labels {
            if name.is_empty() {
                continue;
            }
            let (x, y) = ((*x + 3).max(0) as usize, (*y - 4).max(0) as usize);
            // Not under the legend and controls, nor the notes in the corner.
            if y < strip || (x < notes_right && y + 8 > notes_top) {
                continue;
            }
            label_text(self, x, y, name, 15);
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
            let width = text_width(self, &label) as i32;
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
            if modern {
                label_text(self, x as usize, y as usize, "Sol", 18);
            } else if !hidden(x, y, self.font.width("Sol").unwrap_or(0) as i32) {
                self.text(x as usize, y as usize, "Sol", 18);
            }
        } else if sx != cx || sy != cy {
            // Off view: the line stops at the same inset edge as the line home.
            let (ex, ey) = em::edge_point((sx, sy));
            self.map_line((cx, cy), (ex, ey), 18);
            self.map_arrow_head((cx, cy), (ex, ey), 6, 18);
            let label = format!("Sol {}.{:02} ly", sol_distance / 100, sol_distance % 100);
            let width = text_width(self, &label) as i32;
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
            let width = text_width(self, &mark.label) as i32;
            let lx = (x - width / 2).clamp(2, 318 - width);
            let ly = (y + if y < cy { 10 } else { -18 }).clamp(strip as i32, 148);
            label_text(self, lx as usize, ly as usize, &mark.label, colour);
        }
        if modern {
            self.map_instrument([4, 3, 316, strip]);
            self.map_instrument([4, notes_top, notes_right, 156]);
            ink(
                self,
                9,
                9,
                "GALAXY ROUTE PLANNER",
                ICE,
                ProjectionTextSize::Caption,
                0..strip as i32,
            );
            instrument_text(
                self,
                9,
                16,
                "Click: Toggle waypoint    I: System map    H: Jump",
                MUTED,
            );
            instrument_text(
                self,
                9,
                22,
                "Arrows / Right drag: Pan    Wheel: Zoom    Home: Recenter",
                MUTED,
            );
        }
        // On Modern the faction key shares the title row.
        let mut lx = if modern { 79 } else { 6 };
        for (colour, name) in &scene.legend {
            if modern {
                self.map_star(lx as i32, 8, 1, *colour, false);
                instrument_text(self, lx + 4, 9, name, MUTED);
                lx += 4;
            } else {
                shadowed(self, lx, 4, name, *colour);
            }
            lx += text_width(self, name) + 8;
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
            if modern {
                let rgb = if row == 0 {
                    MUTED
                } else {
                    self.palette[usize::from(colour)]
                };
                instrument_text(self, 9, (152 - row_height * row) as i32, line, rgb);
            } else {
                label_text(self, 6, 147 - 10 * row, line, colour);
            }
        }
        // What hovering a star says, in a panel at the right of the view (at the left
        // when the star is over there, so the panel never covers it). The text scrolls
        // smoothly down, a pixel at a time, when it is longer than the panel; what the jump needs stays pinned
        // to the bottom, with a gap above it.
        if let Some((left, panel_top, header, header_height, rows, footer, layout)) = panel {
            let bottom = panel_top + header_height + layout.height;
            if modern {
                self.map_instrument([left, panel_top, left + panel_w, bottom]);
                for (row, (line, rgb)) in header.iter().enumerate() {
                    instrument_text(
                        self,
                        left + 3,
                        (panel_top + 6 + row_height * row) as i32,
                        line,
                        *rgb,
                    );
                }
            } else {
                self.map_shade(left, panel_top, left + panel_w, bottom, 30);
            }
            // The body scrolls a pixel at a time inside its window, clipped top and bottom.
            let window_top = panel_top + header_height + 3;
            let window_bottom = window_top + layout.shown * row_height;
            for (row, (line, colour)) in rows.iter().enumerate() {
                let y = (window_top + row_height * row) as i32 - layout.scroll as i32;
                let (top, bottom) = (window_top as i32, window_bottom as i32);
                if modern {
                    if y + row_height as i32 > top && y < bottom {
                        let rgb = if *colour == 15 {
                            PAPER
                        } else {
                            self.palette[usize::from(*colour)]
                        };
                        ink(
                            self,
                            left + 3,
                            y + 4,
                            line,
                            rgb,
                            ProjectionTextSize::Body,
                            top..bottom,
                        );
                    }
                } else {
                    self.text_bytes_rows(left + 4, y + 1, line.as_bytes(), 0, top, bottom);
                    self.text_bytes_rows(left + 3, y, line.as_bytes(), *colour, top, bottom);
                }
            }
            if !footer.is_empty() {
                let top = bottom - 3 - row_height * footer.len();
                for (row, (line, colour)) in footer.iter().enumerate() {
                    let y = top + row_height * row;
                    if modern {
                        instrument_text(
                            self,
                            left + 3,
                            y as i32 + 4,
                            line,
                            self.palette[usize::from(*colour)],
                        );
                    } else {
                        shadowed(self, left + 3, y, line, *colour);
                    }
                }
            }
        }
        // The console's date, as the original's map shows it.
        if modern {
            ink(
                self,
                195,
                169,
                &scene.date,
                MUTED,
                ProjectionTextSize::Body,
                158..200,
            );
        } else {
            self.text(195, 164, &scene.date, 17);
        }
    }
}
