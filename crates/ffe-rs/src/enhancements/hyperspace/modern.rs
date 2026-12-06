//! `enhancement-15` under the modern engine: the same moments as the Classic picture
//! ([`streaks::moment`]), drawn at the output's resolution. The view that was showing is
//! the departure's 3-D scene, held while space closes over it; the streaks are fine lines,
//! the tunnel's light soft glows and the black hole crisp discs over them.

use super::*;
use crate::enhancements::hyperspace::streaks::{self, Segment};
use crate::modern3d::{ViewGlow, ViewLine, ViewOverlay, World};

/// The view's middle, in original pixels.
const MIDDLE: [f32; 2] = [160.0, 79.0];
/// Black hole discs: enough that its edge shows no steps.
const HOLE_STEPS: usize = 10;

/// A line across the whole view, wider than it is high: a colour over everything.
fn veil(colour: [f32; 3], cover: f32) -> ViewLine {
    ViewLine {
        from: [-40.0, MIDDLE[1]],
        to: [360.0, MIDDLE[1]],
        width: 220.0,
        colour: [colour[0], colour[1], colour[2], cover.clamp(0.0, 1.0)],
    }
}

/// The field as lines: each streak in three pieces, fading towards its tail.
fn streak_lines(travelled: f64, trail: f64, scale: f32, lines: &mut Vec<ViewLine>) {
    const PIECES: [(f64, f64); 3] = [(0.15, 0.5), (0.5, 0.8), (0.8, 1.0)];
    for Segment { tail, head, light } in streaks::field(320, VIEW_HEIGHT, travelled, trail, scale) {
        let strength = light.into_iter().fold(0.0f32, f32::max);
        if strength < 0.03 {
            continue;
        }
        let colour = light.map(|c| c / strength.max(1.0e-6));
        let at = |along: f64| {
            [
                (tail[0] + (head[0] - tail[0]) * along) as f32,
                (tail[1] + (head[1] - tail[1]) * along) as f32,
            ]
        };
        let outside = |p: [f32; 2], q: [f32; 2]| {
            (p[0] < 0.0 && q[0] < 0.0)
                || (p[0] > 320.0 && q[0] > 320.0)
                || (p[1] < 0.0 && q[1] < 0.0)
                || (p[1] > VIEW_HEIGHT as f32 && q[1] > VIEW_HEIGHT as f32)
        };
        let width = 0.25 + 0.45 * strength.min(1.0);
        for (from, to) in PIECES {
            let (a, b) = (at(from), at(to));
            if outside(a, b) {
                continue;
            }
            let fade = (to * to) as f32;
            lines.push(ViewLine {
                from: a,
                to: b,
                width,
                colour: [
                    colour[0],
                    colour[1],
                    colour[2],
                    (strength * fade * 1.2).min(1.0),
                ],
            });
        }
    }
}

/// An ellipse that is round on the 4:3 picture (original pixels are 1.2 times as tall as
/// they are wide).
fn round(radius: f32) -> Vec<[f32; 2]> {
    (0..48)
        .map(|k| {
            let angle = k as f32 / 48.0 * std::f32::consts::TAU;
            [
                MIDDLE[0] + radius * angle.cos(),
                MIDDLE[1] + radius * angle.sin() / 1.2,
            ]
        })
        .collect()
}

/// The black hole: discs one inside the next, together as dark as the Classic picture is at
/// each radius.
fn black_hole(hole: f64, rush: f32) -> Vec<HudShape> {
    if hole <= 0.5 {
        return Vec::new();
    }
    let (inner, outer) = (hole * 0.55, hole * 1.65);
    let mut lit = 1.0f32;
    (1..=HOLE_STEPS)
        .map(|step| {
            let s = step as f64 / HOLE_STEPS as f64;
            let radius = outer - (outer - inner) * s;
            let open = 1.0 - s as f32;
            let open = open * open * (3.0 - 2.0 * open);
            let wanted = (1.0 - rush * (1.0 - open)).max(0.0);
            let alpha = (1.0 - wanted / lit.max(1.0e-3)).clamp(0.0, 1.0);
            lit = wanted;
            HudShape::filled([0, 0, 0], alpha, round(radius as f32))
        })
        .collect()
}

impl Screen {
    /// Before a frame replaces the last one's world: a transit keeps the flight scene it
    /// left from, and drops it when it is over.
    pub(super) fn keep_departure_scene(&mut self) {
        if !self.capture || self.hyperspace_streaks.is_none() {
            self.departure_scene = None;
            self.in_modern_jump = false;
            return;
        }
        if std::mem::replace(&mut self.in_modern_jump, true) {
            return;
        }
        // Only a flight view has a sky or objects; a map or a menu is nothing to leave.
        self.departure_scene = self
            .world
            .take()
            .filter(|world| world.sky.is_some() || !world.batches.is_empty())
            .map(|mut world| {
                world.hud.clear();
                world.crisp.clear();
                world.dust.clear();
                world.precipitation = None;
                world.overlay = ViewOverlay::default();
                Box::new(world)
            });
    }

    /// The jump itself, `elapsed` of `whole` real seconds in.
    pub(super) fn draw_modern_jump(&mut self, elapsed: f64, whole: f64) {
        let moment = streaks::moment(elapsed, whole, self.sky, self.departure_scene.is_some());
        let unit = |colour: [f32; 3]| colour.map(|c| (c / 255.0).clamp(0.0, 1.0));
        // Space brightens with the speed.
        let space = unit(std::array::from_fn(|c| {
            moment.space[c] + (moment.bright[c] - moment.space[c]) * moment.rush * moment.scale
        }));
        let mut world = match self.departure_scene.as_deref() {
            Some(departure) if moment.keep > 0.001 => {
                let mut world: World = departure.clone();
                self.frame[..320 * VIEW_HEIGHT]
                    .copy_from_slice(&world.snapshot[..320 * VIEW_HEIGHT]);
                world.snapshot.copy_from_slice(&self.frame);
                world.overlay.lines.push(veil(space, 1.0 - moment.keep));
                world
            }
            _ => {
                let [r, g, b] = space.map(|c| (c * 255.0).round() as u32);
                self.frame[..320 * VIEW_HEIGHT].fill(r << 16 | g << 8 | b);
                self.begin_scene();
                self.collect_world(false)
            }
        };
        let sky_stars = world.sky.as_ref().is_some_and(|sky| sky.stars);
        if sky_stars && moment.rush > 0.0 {
            world.overlay.star_motion = Some([1.0 + 0.28 * moment.rush, 0.04 * moment.rush.sqrt()]);
        }
        streak_lines(
            moment.travelled,
            moment.trail,
            moment.scale * if sky_stars { 1.0 - moment.keep } else { 1.0 },
            &mut world.overlay.lines,
        );
        // The tunnel's light: pink to the left and a turning ring of cloud round the hole.
        let lift = moment.lift;
        if lift > 0.0 {
            let pink = 0.2 * lift;
            world.overlay.glows.push(ViewGlow {
                at: [-20.0, VIEW_HEIGHT as f32 * 0.2],
                radius: 230.0,
                colour: [pink, pink * 0.45, pink * 0.5],
            });
            let ring = moment.hole as f32 * 1.9 + 6.0;
            let reach = moment.hole as f32 + 8.0;
            let turn = moment.t as f32 * 0.9;
            for k in 0..18 {
                let angle = k as f32 / 18.0 * std::f32::consts::TAU;
                let cloud = 0.55
                    + 0.25 * (3.0 * angle + turn).sin()
                    + 0.2 * (7.0 * angle - 1.9 * turn).sin();
                let light = 0.1 * lift * cloud.max(0.0);
                world.overlay.glows.push(ViewGlow {
                    at: [
                        MIDDLE[0] + ring * angle.cos(),
                        MIDDLE[1] + ring * angle.sin() / 1.2,
                    ],
                    radius: reach * 1.3,
                    colour: [light * 0.55, light * 0.6, light * 0.68],
                });
            }
        }
        if moment.flash > 0.0 {
            world
                .overlay
                .lines
                .push(veil([1.0; 3], streaks::flash_cover(moment.flash)));
        }
        world.hud = black_hole(moment.hole, moment.rush * (1.0 - moment.keep));
        self.world = Some(world);
    }

    /// After the jump: the new system comes out of space's colour as the field thins and
    /// the flash clears.
    pub(super) fn draw_modern_arrival(&mut self, since: f64, whole: f64) {
        let space = self.surface_sky.unwrap_or(self.sky);
        let (Some(arrival), Some(world)) = (streaks::arrival(since, whole), self.world.as_mut())
        else {
            return;
        };
        let space =
            [(space >> 16) as u8, (space >> 8) as u8, space as u8].map(|c| f32::from(c) / 255.0);
        let sky_stars = world.sky.as_ref().is_some_and(|sky| sky.stars);
        let keep = if sky_stars {
            let left = arrival.left as f32;
            world.overlay.star_motion = Some([1.0 - 0.22 * left, 0.04 * left]);
            1.0 - left
        } else {
            arrival.keep
        };
        let lines = &mut world.overlay.lines;
        lines.push(veil(space, 1.0 - keep));
        streak_lines(
            arrival.travelled,
            arrival.trail,
            if sky_stars {
                0.55 * (1.0 - keep)
            } else {
                arrival.scale
            },
            lines,
        );
        if arrival.flash > 0.0 {
            lines.push(veil([1.0; 3], streaks::flash_cover(arrival.flash)));
        }
    }
}
