//! `enhancement-25`: the hover traffic on the settlements' roads and the drones
//! over them. Nothing is simulated: each has its place from the game clock on
//! the way laid out with the settlement, and only those near the eye are drawn.

use super::*;
use ffe_render::{MeshInstance, StaticMesh};
use std::sync::Arc;

/// How far vehicles and drones are drawn, metres, and the most of each.
const VEHICLE_RANGE: f64 = 1_200.0;
const DRONE_RANGE: f64 = 900.0;
const MOST_VEHICLES: usize = 160;
const MOST_DRONES: usize = 40;
/// Beyond these distances, metres, a machine is drawn with a few triangles.
const FAR_VEHICLE: f64 = 300.0;
const FAR_DRONE: f64 = 220.0;
/// Vehicles ease off and pick up again over this much road, metres.
const EASE: f64 = 150.0;

/// A machine to draw: its distance, mesh, place (metres in its settlement) and
/// the way it faces and pitches.
struct Moving {
    range: f64,
    patch: usize,
    part: (Arc<StaticMesh>, u32),
    at: [f64; 3],
    heading: f64,
    pitch: f64,
}

/// Where a vehicle of mean pace has got to after `distance` metres: slower at
/// some places along the way and quicker between them, never backwards.
fn eased(distance: f64) -> f64 {
    let turn = std::f64::consts::TAU / EASE;
    distance - 0.7 / turn * (distance * turn).sin()
}

impl Screen {
    pub(super) fn queue_traffic(
        &mut self,
        camera: &Camera,
        scale: f64,
        out: &mut Vec<MeshInstance>,
    ) {
        const METRE: f64 = 1.0 / 9.7;
        let time = self.weather_seconds;
        let mut vehicles = Vec::new();
        let mut drones = Vec::new();
        for (index, patch) in self.scenery.iter().enumerate() {
            let [east, up, north] = patch.axes;
            // The sun at or under the horizon here.
            let dark = self
                .sun
                .is_none_or(|sun| (0..3).map(|k| up[k] * sun[k]).sum::<f64>() < 0.08);
            let range = |at: [f64; 3]| {
                let world: [f64; 3] = std::array::from_fn(|k| {
                    patch.origin[k] + (east[k] * at[0] + up[k] * at[1] + north[k] * at[2]) * METRE
                });
                let view = camera.point(world);
                let reach = 8.0 * METRE;
                let seen = view[2] + reach > 2.0
                    && view[0].abs() < view[2] * (160.0 / 256.0) + reach * 2.0
                    && view[1].abs() < view[2] * (79.0 / 256.0) + reach * 2.0;
                seen.then(|| view.iter().map(|v| v * v).sum::<f64>().sqrt() / METRE)
            };
            // The ground under a point, where the levelled ground of a port
            // has moved it.
            let ground = |[x, z]: [f64; 2]| {
                let height = patch.ground.ground([x, z])?;
                Some(self.terrain_streamer.as_ref().map_or(height, |streamer| {
                    streamer.port_height(&patch.ground, x, height, z)
                }))
            };
            // A settlement wholly out of range moves nothing.
            let reach = patch.ground.extent();
            let middle = camera.point(patch.origin);
            if middle.iter().map(|v| v * v).sum::<f64>().sqrt() / METRE > reach + VEHICLE_RANGE {
                continue;
            }
            for vehicle in &patch.plan.vehicles {
                let Some(circuit) = patch.plan.circuits.get(vehicle.circuit as usize) else {
                    continue;
                };
                let along = eased(vehicle.offset + vehicle.speed * time);
                let ([x, z], heading) = circuit.at(along);
                let Some(height) = ground([x, z]) else {
                    continue;
                };
                let at = [x, height + vehicle.height, z];
                let Some(range) = range(at).filter(|&range| range < VEHICLE_RANGE) else {
                    continue;
                };
                let drawn = crate::modern_props::vehicle(
                    vehicle.kind,
                    vehicle.paint,
                    dark,
                    vehicle.height,
                    range > FAR_VEHICLE,
                );
                vehicles.extend(drawn.into_iter().flatten().map(|part| Moving {
                    range,
                    patch: index,
                    part,
                    at,
                    heading,
                    pitch: 0.0,
                }));
            }
            for patrol in &patch.plan.patrols {
                let ([x, above, z], heading, hovering) = patrol.at(time);
                let Some(height) = ground([x, z]) else {
                    continue;
                };
                let at = [x, height + above, z];
                let Some(range) = range(at).filter(|&range| range < DRONE_RANGE) else {
                    continue;
                };
                let Some(part) = crate::modern_props::drone(patrol.kind, range > FAR_DRONE) else {
                    continue;
                };
                drones.push(Moving {
                    range,
                    patch: index,
                    part,
                    at,
                    heading,
                    // Nose down while it travels.
                    pitch: if hovering { 0.0 } else { 0.18 },
                });
            }
        }
        // A vehicle's lamps are a second part at its own range.
        for (list, most) in [
            (&mut vehicles, MOST_VEHICLES * 2),
            (&mut drones, MOST_DRONES),
        ] {
            list.sort_by(|a, b| a.range.total_cmp(&b.range));
            list.truncate(most);
        }
        for moving in vehicles.into_iter().chain(drones) {
            let patch = &self.scenery[moving.patch];
            let [east, up, north] = patch.axes;
            let (sin, cos) = moving.heading.sin_cos();
            let forward: [f64; 3] = std::array::from_fn(|k| east[k] * cos + north[k] * sin);
            let right: [f64; 3] = std::array::from_fn(|k| east[k] * sin - north[k] * cos);
            let (down, level) = moving.pitch.sin_cos();
            let nose: [f64; 3] = std::array::from_fn(|k| forward[k] * level - up[k] * down);
            let top: [f64; 3] = std::array::from_fn(|k| up[k] * level + forward[k] * down);
            let [x, y, z] = moving.at;
            let world: [f64; 3] = std::array::from_fn(|k| {
                patch.origin[k] + (east[k] * x + up[k] * y + north[k] * z) * METRE
            });
            out.push(MeshInstance {
                mesh: moving.part.0,
                rows: [right, top, nose]
                    .map(|axis| camera.direction(axis).map(|v| (v * METRE * scale) as f32)),
                origin: camera.point(world).map(|v| (v * scale) as f32),
                map: moving.part.1,
                landscaping: None,
                opacity: 1.0,
                shadow_only: false,
                woodland: None,
                geology: None,
                relief_weight: 0.0,
                windows: 0,
                indices: None,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn easing_never_runs_a_vehicle_backwards() {
        let mut last = eased(0.0);
        for step in 1..2_000 {
            let now = eased(f64::from(step));
            assert!(now > last, "{step}");
            last = now;
        }
        assert!((eased(EASE * 4.0) - EASE * 4.0).abs() < 1e-9);
    }
}
