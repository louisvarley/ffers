//! `enhancement-12` under the two engines: the map's layout (`view.rs`) is written once
//! and drawn through these. Classic paints the frame's own pixels; Modern keeps them as
//! crisp shapes at the output's resolution, with soft glows round the stars and
//! see-through panels. Text needs nothing: the modern engine already redraws it crisp.

use super::*;

/// How wide the modern map's grid lines are, in original pixels.
const GRID_WIDTH: f32 = 0.3;

/// The centre of an original pixel, in the shapes' coordinates.
fn centre(x: i32, y: i32) -> [f32; 2] {
    [x as f32 + 0.5, y as f32 + 0.5]
}

fn rgb_of(value: u32) -> [u8; 3] {
    [(value >> 16) as u8, (value >> 8) as u8, value as u8]
}

impl Screen {
    /// The map's background is painted: with the modern engine, what follows is drawn
    /// as shapes over it.
    pub(super) fn begin_map_shapes(&mut self) {
        if self.capture {
            self.begin_scene();
            self.world = Some(self.collect_world(false));
            self.clear_modern_readouts();
        }
    }

    /// The modern map's shape list, when it is the engine drawing.
    fn map_shapes(&mut self) -> Option<&mut Vec<HudShape>> {
        if !self.capture {
            return None;
        }
        self.world.as_mut().map(|world| &mut world.hud)
    }

    /// A grid line down or across the whole view.
    pub(super) fn map_grid_line(&mut self, vertical: bool, at: i32, colour: u32) {
        let limit = if vertical { 320 } else { VIEW_HEIGHT as i32 };
        if !(0..limit).contains(&at) {
            return;
        }
        if let Some(shapes) = self.map_shapes() {
            let at = at as f32 + 0.5;
            let ends = if vertical {
                vec![[at, 0.0], [at, VIEW_HEIGHT as f32]]
            } else {
                vec![[0.0, at], [320.0, at]]
            };
            shapes.push(HudShape {
                width: GRID_WIDTH,
                ..HudShape::lines(rgb_of(colour), vec![ends])
            });
        } else if vertical {
            for y in 0..VIEW_HEIGHT {
                self.frame[y * 320 + at as usize] = colour;
            }
        } else {
            let row = at as usize * 320;
            self.frame[row..row + 320].fill(colour);
        }
    }

    /// Darken `x0..x1` by `y0..y1` to `keep` per cent, under text.
    pub(super) fn map_shade(&mut self, x0: usize, y0: usize, x1: usize, y1: usize, keep: u32) {
        if let Some(shapes) = self.map_shapes() {
            let [left, top, right, bottom] = [
                x0.min(320),
                y0.min(VIEW_HEIGHT),
                x1.min(320),
                y1.min(VIEW_HEIGHT),
            ]
            .map(|v| v as f32);
            shapes.push(HudShape::filled(
                [0, 0, 0],
                1.0 - keep.min(100) as f32 / 100.0,
                vec![[left, top], [right, top], [right, bottom], [left, bottom]],
            ));
        } else {
            self.dim_rect(x0, y0, x1, y1, keep);
        }
    }

    /// A tinted instrument panel over the map geometry.
    pub(super) fn map_instrument(&mut self, [left, top, right, bottom]: [usize; 4]) {
        if let Some(shapes) = self.map_shapes() {
            let [left, top, right, bottom] = [left, top, right, bottom].map(|v| v as f32);
            let corners = vec![[left, top], [right, top], [right, bottom], [left, bottom]];
            shapes.push(HudShape::filled([5, 16, 24], 0.94, corners.clone()));
            let mut outline = corners;
            outline.push(outline[0]);
            shapes.push(HudShape {
                width: 0.4,
                ..HudShape::lines([49, 86, 102], vec![outline])
            });
        } else {
            self.dim_rect(left, top, right, bottom, 30);
        }
    }

    pub(super) fn map_line(&mut self, from: (i32, i32), to: (i32, i32), colour: u8) {
        let rgb = self.rgb(colour);
        if let Some(shapes) = self.map_shapes() {
            shapes.push(HudShape::lines(
                rgb,
                vec![vec![centre(from.0, from.1), centre(to.0, to.1)]],
            ));
        } else {
            self.line(from, to, colour);
        }
    }

    /// A ring `size` pixels across.
    pub(super) fn map_ring(&mut self, x: i32, y: i32, size: i32, colour: u8) {
        let rgb = self.rgb(colour);
        if let Some(shapes) = self.map_shapes() {
            shapes.push(HudShape::circle((x, y), (size / 2) as f32, rgb));
        } else {
            self.circle(x, y, size, colour);
        }
    }

    /// A star: a solid dot, with a glow round it in the modern engine when
    /// `glow` is set (the map is not crowded) and the dot is big enough for the
    /// glow to read.
    pub(super) fn map_star(&mut self, x: i32, y: i32, radius: i32, colour: u8, glow: bool) {
        let rgb = self.rgb(colour);
        if let Some(shapes) = self.map_shapes() {
            let radius = radius as f32 + 0.25;
            if glow && radius >= 1.75 {
                for (spread, alpha) in [(2.8, 0.07), (1.8, 0.16)] {
                    shapes.push(HudShape::disc(centre(x, y), radius * spread, rgb, alpha));
                }
            }
            shapes.push(HudShape::disc(centre(x, y), radius, rgb, 1.0));
        } else {
            self.fill_disc(x, y, radius, colour);
        }
    }

    pub(super) fn map_triangle(&mut self, corners: [(i32, i32); 3], value: u32) {
        if let Some(shapes) = self.map_shapes() {
            shapes.push(HudShape::filled(
                rgb_of(value),
                1.0,
                corners.map(|(x, y)| centre(x, y)).to_vec(),
            ));
        } else {
            self.fill_value(&corners, value);
        }
    }

    /// A small solid arrowhead at `tip`, pointing away from `from`.
    pub(super) fn map_arrow_head(
        &mut self,
        from: (i32, i32),
        tip: (i32, i32),
        size: i32,
        colour: u8,
    ) {
        let rgb = self.rgb(colour);
        if let Some(shapes) = self.map_shapes() {
            let (tip, from) = (centre(tip.0, tip.1), centre(from.0, from.1));
            let (dx, dy) = (tip[0] - from[0], tip[1] - from[1]);
            let length = (dx * dx + dy * dy).sqrt();
            if length < 1.0 {
                return;
            }
            let (ux, uy, size) = (dx / length, dy / length, size as f32);
            let back = |across: f32| {
                [
                    tip[0] - ux * size - uy * across,
                    tip[1] - uy * size + ux * across,
                ]
            };
            shapes.push(HudShape::filled(
                rgb,
                1.0,
                vec![tip, back(size * 0.5), back(-size * 0.5)],
            ));
        } else {
            self.arrow_head(from, tip, size, colour);
        }
    }
}
