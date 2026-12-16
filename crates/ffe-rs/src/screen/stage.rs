//! What the flight view draws, built one way for the game and the intros.
//!
//! A scripted scene fills in a [`Stage`] and draws it with [`Screen::draw_staged`]:
//! the same bodies, ships, beams and effects the game gives the view, so what
//! Modern or Classic does with them in flight it does in an intro too. The view is
//! left exactly as it was, whatever the stage set.
//!
//! The planets, stations and sunlight are built here from the navigator's bodies
//! for the game and the intros alike.

use super::*;
use crate::navigation::{Body, Kind, Navigator};
use crate::original_flight::UNITS_PER_FLIGHT_UNIT;

/// The unit direction from `from` (flight units) toward the system's star.
pub fn sun_toward(bodies: &[Body], from: [f64; 3]) -> Option<[f64; 3]> {
    let star = bodies.iter().find(|body| body.kind == Kind::Star)?;
    let toward: [f64; 3] =
        std::array::from_fn(|k| star.position[k] as f64 / UNITS_PER_FLIGHT_UNIT - from[k]);
    let length = toward.iter().map(|v| v * v).sum::<f64>().sqrt().max(1.0);
    Some(toward.map(|v| v / length))
}

impl Disc {
    /// A star, planet or moon as the view draws it. `landed` takes the outer
    /// radius the landing contact uses (see `surface_radius`).
    pub fn from_body(body: &Body, landed: bool) -> Self {
        let length = body
            .position
            .iter()
            .map(|v| (*v as f64).powi(2))
            .sum::<f64>()
            .sqrt()
            .max(1.0);
        Self {
            system_type: Some(body.system_type),
            polluted: body.polluted,
            centre: body.position.map(|v| v as f64 / UNITS_PER_FLIGHT_UNIT),
            radius: crate::navigation::surface_radius(body, landed),
            // The original's light vector points from the star toward the
            // observer (`scene_light`); the star is at the origin.
            light: body.position.map(|v| v as f64 / length),
            colours: match body.kind {
                Kind::Star => (17, 17),
                Kind::Planet => (12, 4),
                _ => (10, 3),
            },
            star: body.kind == Kind::Star,
            temperature: u16::try_from(body.temperature)
                .ok()
                .filter(|t| *t > 0 && (body.kind != Kind::Star || *t >= 1000)),
            model: Some((body.model, body.seed)),
            orientation: body.orientation,
        }
    }

    /// Every body of the system that is drawn as a disc.
    pub fn all(bodies: &[Body], landed: bool) -> Vec<Self> {
        bodies
            .iter()
            .filter(|b| matches!(b.kind, Kind::Star | Kind::Planet | Kind::Moon))
            .map(|b| Self::from_body(b, landed))
            .collect()
    }
}

impl SystemStation {
    /// The system's stations and starports at `tics`, with their doors and pads.
    pub fn all(nav: &Navigator, tics: u32) -> Vec<Self> {
        nav.bodies
            .iter()
            .enumerate()
            .filter(|(_, b)| matches!(b.kind, Kind::Station | Kind::Starport))
            .map(|(index, b)| Self {
                model: b.model,
                centre: b.position.map(|v| v as f64 / UNITS_PER_FLIGHT_UNIT),
                orientation: b.orientation,
                speed: b.spin,
                door: nav.door(index),
                tics,
                seed: b.seed,
                surface: (b.kind == Kind::Starport).then(|| SurfacePort {
                    pads: std::array::from_fn(|bay| {
                        (bay as u16 <= b.bays)
                            .then(|| nav.precise_pad_point(index, bay as u16))
                            .flatten()
                    }),
                }),
            })
            .collect()
    }
}

impl SystemEffect {
    /// A ship's explosion (F942), `age` seconds after it went up.
    pub fn explosion(centre: [f64; 3], axes: [[f64; 3]; 3], age: f64) -> Self {
        use ffe_core::effects::{EXPLOSION_MODEL, EXPLOSION_SIZE, TICS_PER_SECOND};
        Self {
            model: EXPLOSION_MODEL,
            centre,
            axes,
            // F708 counts the timer down a quarter tic at a time.
            timer: (65_535.0 - age * TICS_PER_SECOND / 4.0).max(0.0) as u16,
            size: EXPLOSION_SIZE,
            exit: false,
            scale: None,
        }
    }
}

/// How a scripted ship stands: its engines' throttle and its undercarriage
/// (0 raised, 0xffff down). The game's other ships show neither.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Rig {
    pub thrust: f64,
    pub gear: u16,
}

/// One scripted frame's contents, in place of the game's.
#[derive(Default)]
pub(super) struct Stage {
    pub discs: Vec<Disc>,
    pub stations: Vec<SystemStation>,
    pub ships: Vec<SystemShip>,
    /// The [`Rig`]s of the first of `ships`, in the same order.
    pub rigs: Vec<Rig>,
    pub beams: Vec<ShipBeam>,
    pub effects: Vec<SystemEffect>,
    pub scenery: Vec<crate::navigation::Patch>,
    pub sun: Option<[f64; 3]>,
    /// The body, seed and point whose ground is fetched ahead.
    pub terrain_approach: Option<(u32, u32, [f64; 3])>,
    pub director: Option<elite_ii::Director>,
    pub sky_turn: Option<[[f32; 3]; 3]>,
    pub dust: bool,
    /// Hold Modern's weather clear, where it would hide what the scene shows.
    pub clear_weather: bool,
    /// The lettering of the game's own intro, at this moment of it, over the scene.
    pub emblem: Option<u32>,
}

/// What [`Stage::exchange`] swaps besides the lists.
struct Held {
    showcase: bool,
    weather: crate::modern3d::WeatherOverride,
}

impl Stage {
    /// Swap the stage's contents with the view's. Twice puts both back.
    fn exchange(&mut self, screen: &mut Screen, held: &mut Held) {
        use std::mem::swap;
        swap(&mut self.discs, &mut screen.discs);
        swap(&mut self.stations, &mut screen.stations);
        swap(&mut self.ships, &mut screen.ships);
        swap(&mut self.rigs, &mut screen.ship_rigs);
        swap(&mut self.beams, &mut screen.ship_beams);
        swap(&mut self.effects, &mut screen.effects);
        swap(&mut self.scenery, &mut screen.scenery);
        swap(&mut self.sun, &mut screen.sun);
        swap(&mut self.terrain_approach, &mut screen.terrain_approach);
        swap(&mut self.director, &mut screen.director);
        swap(&mut self.sky_turn, &mut screen.sky_turn);
        swap(&mut self.dust, &mut screen.dust_visible);
        swap(&mut self.emblem, &mut screen.emblem);
        swap(&mut held.showcase, &mut screen.showcase);
        swap(&mut held.weather, &mut screen.weather_override);
    }
}

impl Screen {
    /// Draw a scripted scene through the flight view, seen from `state`, and
    /// leave the view's own contents as they were.
    pub(super) fn draw_staged(
        &mut self,
        mut stage: Stage,
        state: &Flight,
        viewer: Option<&ModelViewer>,
    ) {
        let mut held = Held {
            showcase: true,
            weather: if stage.clear_weather {
                crate::modern3d::WeatherOverride::Clear
            } else {
                self.weather_override
            },
        };
        stage.exchange(self, &mut held);
        self.draw(state, ViewState::default(), viewer, true, "");
        stage.exchange(self, &mut held);
    }

    /// The game's own frames stand on the measured ground: end a stand-in ground
    /// that a scripted scene left behind.
    pub(super) fn end_staged_ground(&mut self) {
        if !self.showcase {
            if let Some(streamer) = &mut self.terrain_streamer {
                streamer.set_staged(None);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_explosion_counts_down_from_full_as_it_ages() {
        let level = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let fresh = SystemEffect::explosion([0.0; 3], level, 0.0);
        let older = SystemEffect::explosion([0.0; 3], level, 2.0);
        assert_eq!(fresh.timer, u16::MAX);
        assert!(older.timer < fresh.timer);
        assert_eq!(SystemEffect::explosion([0.0; 3], level, 1e9).timer, 0);
    }
}
