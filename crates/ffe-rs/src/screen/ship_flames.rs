//! Engine flames on the ship art Modern draws (the game's ships and the intros').
//! The art replaces a ship's shape; its flames stay the original's.

use super::*;
use crate::model_viewer::Plume;

/// The undercarriage word among a model's globals.
const GEAR_GLOBAL: usize = 1;
/// The freighter: three engine faces in the model and no flame of its own.
const FREIGHTER: u32 = 71;
/// One unit of the freighter's art in model units (its `tris.ini` scale).
const FREIGHTER_UNIT: f64 = 32_768.0;
/// The boost flame colours: a hot yellow core with an amber edge.
const BOOST_CORE: [u8; 3] = [255, 246, 170];
const BOOST_EDGE: [u8; 3] = [255, 168, 24];

impl Screen {
    /// A flying ship's frame. Some models fold their engines away for landing and
    /// the art does not, so Modern takes the flames' places from the same model
    /// with its gear up.
    pub(super) fn ship_frame(
        &self,
        scene: &ModelViewer,
        model: u32,
        rows: [[f64; 3]; 3],
        origin: [f64; 3],
        light: [f64; 3],
        inputs: &AnimationInputs,
    ) -> Result<Frame, String> {
        let mut frame = scene.render_scene_with(model, rows, origin, light, inputs)?;
        let burning = |solid: &&mut Solid| solid.flame.is_some();
        if self.capture
            && inputs.globals[GEAR_GLOBAL] != 0
            && frame.solids.iter_mut().flatten().any(|s| burning(&s))
        {
            let mut level = *inputs;
            level.globals[GEAR_GLOBAL] = 0;
            if let Ok(level) = scene.render_scene_with(model, rows, origin, light, &level) {
                let mut places = level
                    .solids
                    .into_iter()
                    .flatten()
                    .filter(|solid| solid.flame.is_some());
                for solid in frame.solids.iter_mut().flatten().filter(burning) {
                    let Some(place) = places.next() else {
                        break;
                    };
                    *solid = place;
                }
            }
        }
        Ok(frame)
    }

    /// Modern lights the game's flame from each of the freighter's engine faces.
    /// Call it straight after the freighter is drawn.
    pub(super) fn freighter_flames(
        &mut self,
        model: u32,
        rows: [[f64; 3]; 3],
        origin: [f64; 3],
        throttle: f64,
        boost: f32,
    ) {
        if !self.capture || model != FREIGHTER || throttle <= 0.0 {
            return;
        }
        let Some(batch) = self.batches.last_mut() else {
            return;
        };
        let at = |p: [f64; 3]| -> [i32; 3] {
            std::array::from_fn(|k| {
                let local: f64 = (0..3).map(|axis| rows[axis][k] * p[axis]).sum();
                (origin[k] + local * FREIGHTER_UNIT) as i32
            })
        };
        let (core, edge) = ([150, 255, 255], [0, 150, 175]);
        let length = 34.0 * throttle.min(1.0);
        for across in [-11.5, 0.0, 11.5] {
            let mut plume = Plume {
                widths: [6.5, 3.0].map(|w| (w * FREIGHTER_UNIT) as i32),
                core,
                edge,
                body: false,
                engine: ffe_render::Engine::new(ffe_render::EngineState::Full)
                    .with_throttle(throttle as f32),
            };
            boost_plume(&mut plume, boost);
            batch.push(Solid {
                views: vec![at([across, 0.0, -86.0]), at([across, 0.0, -86.0 - length])].into(),
                rgb: core,
                texture: None,
                sprite: None,
                path: false,
                outline: None,
                flame: Some(plume),
            });
        }
    }

    /// How lit the boosters are (0 to 1): the player's engine plumes burn
    /// yellower, wider and longer as it comes up.
    pub(super) fn boost_flames(&self, frame: &mut Frame) {
        let level = self.boost.clamp(0.0, 1.0);
        if level <= 0.0 {
            return;
        }
        for plume in frame
            .solids
            .iter_mut()
            .flatten()
            .filter_map(|solid| solid.flame.as_mut())
        {
            boost_plume(plume, level);
        }
    }

    /// A damaged ship's plumes misfire: dimmer and irregular, flickering with
    /// sparks as the damage mounts. Above half the thrusters gone they read as
    /// the damaged state itself.
    pub(super) fn damage_flames(&self, frame: &mut Frame, level: f32) {
        let level = level.clamp(0.0, 1.0);
        if level <= 0.0 {
            return;
        }
        for solid in frame.solids.iter_mut().flatten() {
            let Some(plume) = solid.flame.as_mut() else {
                continue;
            };
            plume.engine = plume.engine.with_damage(level);
            if level > 0.5 && plume.engine.state != ffe_render::EngineState::Boost {
                plume.engine.state = ffe_render::EngineState::Damaged;
            }
        }
    }
}

/// A colour `level` of the way from `from` to `to`.
fn mix_colour(from: [u8; 3], to: [u8; 3], level: f32) -> [u8; 3] {
    std::array::from_fn(|k| {
        (f32::from(from[k]) + (f32::from(to[k]) - f32::from(from[k])) * level).round() as u8
    })
}

/// The boosters' light on one plume at `level` (0 to 1): its colours towards the
/// boost's yellow, and wider as they come up.
fn boost_plume(plume: &mut Plume, level: f32) {
    let level = level.clamp(0.0, 1.0);
    if level <= 0.0 {
        return;
    }
    plume.core = mix_colour(plume.core, BOOST_CORE, level);
    plume.edge = mix_colour(plume.edge, BOOST_EDGE, level);
    plume.widths[0] = (f64::from(plume.widths[0]) * (1.0 + 0.25 * f64::from(level))) as i32;
    plume.widths[1] = (f64::from(plume.widths[1]) * (1.0 + 0.6 * f64::from(level))) as i32;
    let throttle = ffe_render::Engine::fraction(plume.engine.throttle).max(level);
    plume.engine = plume
        .engine
        .with_state(ffe_render::EngineState::Boost)
        .with_throttle(throttle);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plume() -> Plume {
        Plume {
            widths: [40, 20],
            core: [10, 20, 30],
            edge: [40, 50, 60],
            body: false,
            engine: ffe_render::Engine::new(ffe_render::EngineState::Full).with_throttle(0.6),
        }
    }

    #[test]
    fn the_boosters_come_up_by_level_and_never_overshoot() {
        let base = plume();
        let mut dark = base.clone();
        boost_plume(&mut dark, 0.0);
        assert_eq!(dark, base);
        let mut half = base.clone();
        boost_plume(&mut half, 0.5);
        assert_eq!(half.core, mix_colour(base.core, BOOST_CORE, 0.5));
        assert!(half.widths[0] > base.widths[0] && half.widths[0] < 50);
        assert!(half.widths[1] > base.widths[1] && half.widths[1] < 32);
        let mut full = base.clone();
        boost_plume(&mut full, 1.0);
        assert_eq!((full.core, full.edge), (BOOST_CORE, BOOST_EDGE));
        assert_eq!(full.widths, [50, 32]);
        // A level past the ends is the same as the end.
        let mut over = base;
        boost_plume(&mut over, 3.0);
        assert_eq!(over, full);
    }
}
