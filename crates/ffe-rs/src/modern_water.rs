//! Presentation-only water state from the system's current orbital positions.

use crate::navigation::{Body, Kind};
use crate::original_flight::UNITS_PER_FLIGHT_UNIT;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WaterView {
    pub tide: f32,
    pub gravity: f32,
    pub moon: [f64; 3],
    pub moonlight: f32,
}

impl Default for WaterView {
    fn default() -> Self {
        Self {
            tide: 0.0,
            gravity: 9.81,
            moon: [0.0; 3],
            moonlight: 0.0,
        }
    }
}

pub fn at(bodies: &[Body], eye: [f64; 3], rate: f64) -> Option<WaterView> {
    let eye = eye.map(|v| v * UNITS_PER_FLIGHT_UNIT);
    let dot = |a: [f64; 3], b: [f64; 3]| a.into_iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
    let delta = |a: [f64; 3], b: [f64; 3]| std::array::from_fn(|k| a[k] - b[k]);
    let unit = |v: [f64; 3]| {
        let distance = dot(v, v).sqrt();
        (distance > 0.0).then(|| (v.map(|c| c / distance), distance))
    };
    let (index, planet, up, altitude) = bodies
        .iter()
        .enumerate()
        .filter(|(_, body)| matches!(body.kind, Kind::Planet | Kind::Moon) && body.inner_radius > 0)
        .filter_map(|(index, body)| {
            let (up, distance) = unit(delta(eye, body.position.map(|v| v as f64)))?;
            let altitude = (distance - body.inner_radius as f64).abs();
            Some((index, body, up, altitude))
        })
        .min_by(|a, b| a.3.total_cmp(&b.3))?;
    if altitude > 300_000_000.0_f64.max((planet.radius - planet.inner_radius) as f64) {
        return None;
    }
    let mass = |body: &Body| {
        let ffp = ffe_core::ffp::Ffp::from_dword(body.mass);
        f64::from(ffp.mantissa) * 2.0_f64.powi(i32::from(ffp.exponent) - 15)
    };
    let planet_mass = mass(planet);
    let radius = planet.inner_radius as f64;
    let centre = planet.position.map(|v| v as f64);
    let sun = bodies
        .iter()
        .find(|body| body.kind == Kind::Star)
        .map(|body| body.position.map(|v| v as f64));
    let gravity = crate::navigation::local_gravity(planet.mass, [planet.inner_radius, 0, 0]);
    let gravity = gravity[0].abs() * crate::original_flight::MM_PER_SECOND / 1000.0;
    let mut view = WaterView {
        gravity: gravity as f32,
        ..WaterView::default()
    };
    let mut tide = 0.0;
    for (other_index, body) in bodies.iter().enumerate() {
        let satellite =
            body.parent == Some(index) && matches!(body.kind, Kind::Planet | Kind::Moon);
        let parent =
            planet.parent == Some(other_index) && matches!(body.kind, Kind::Planet | Kind::Moon);
        if !satellite && !parent && body.kind != Kind::Star {
            continue;
        }
        let position = body.position.map(|v| v as f64);
        let Some((direction, distance)) = unit(delta(position, centre)) else {
            continue;
        };
        if planet_mass > 0.0 && distance > radius {
            tide += crate::modern_world::equilibrium_tide(
                radius / 1000.0,
                mass(body) / planet_mass,
                distance / radius,
                dot(up, direction),
            );
        }
        if !satellite && !parent {
            continue;
        }
        let Some((to_sun, _)) = sun.and_then(|sun| unit(delta(sun, position))) else {
            continue;
        };
        let Some((to_moon, distance)) = unit(delta(position, eye)) else {
            continue;
        };
        let phase = (1.0 - dot(to_sun, direction)) * 0.5;
        let angular_area = (body.inner_radius.max(0) as f64 / distance / 0.0045).powi(2);
        let light = (phase * angular_area * dot(up, to_moon).clamp(0.0, 1.0).sqrt()) as f32;
        if light > view.moonlight {
            view.moon = to_moon;
            view.moonlight = light;
        }
    }
    view.tide = tide.clamp(-2.0, 2.0) as f32 * crate::modern_world::visibility(43_200.0, rate);
    view.moonlight = view.moonlight.min(1.0);
    Some(view)
}
