//! `enhancement-25`: the traffic in the settlements' sky lanes and the drones
//! over them. Nothing is simulated: each has its place from the game clock on
//! the way laid out with the settlement, and only those near the eye are drawn.

use super::*;
use crate::modern_props::Detail;
use ffe_render::{MeshInstance, StaticMesh};
use std::sync::Arc;

/// How far vehicles and drones are drawn, metres, and the most of each. After
/// dark a vehicle's lamps carry much farther than its body.
const VEHICLE_RANGE: f64 = 1_600.0;
const VEHICLE_LIGHTS: f64 = 3_500.0;
const DRONE_RANGE: f64 = 900.0;
const MOST_VEHICLES: usize = 240;
const MOST_DRONES: usize = 40;
const TURBINE_RANGE: f64 = 4_000.0;
const MOST_ROTORS: usize = 96;
/// A rotor's turn, radians a second: about thirteen turns a minute.
const SPIN: f64 = 1.4;
/// Beyond these distances, metres, a machine is drawn with fewer triangles.
const NEAR_VEHICLE: f64 = 260.0;
const FAR_VEHICLE: f64 = 900.0;
const FAR_DRONE: f64 = 220.0;

/// A machine to draw: its distance, mesh, place (metres in its settlement) and
/// the way it faces, pitches and banks.
struct Moving {
    range: f64,
    patch: usize,
    part: (Arc<StaticMesh>, u32),
    at: [f64; 3],
    heading: f64,
    pitch: f64,
    roll: f64,
}

/// How far a craft leans into its turn: from how much its heading changes over
/// `span` metres of its lane at `speed` metres a second. Positive leans left.
fn bank(before: f64, after: f64, span: f64, speed: f64) -> f64 {
    use std::f64::consts::{PI, TAU};
    let turned = (after - before + PI).rem_euclid(TAU) - PI;
    (turned / span * speed * speed / 9.8)
        .atan()
        .clamp(-0.6, 0.6)
}

impl Screen {
    pub(super) fn queue_traffic(
        &mut self,
        camera: &Camera,
        scale: f64,
        distant: &[bool],
        out: &mut Vec<MeshInstance>,
    ) {
        const METRE: f64 = 1.0 / 9.7;
        let time = self.weather_seconds;
        let mut vehicles = Vec::new();
        let mut drones = Vec::new();
        let mut rotors = Vec::new();
        for (index, patch) in self.scenery.iter().enumerate() {
            if distant[index] {
                continue;
            }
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
            let seen_to = if dark { VEHICLE_LIGHTS } else { VEHICLE_RANGE };
            if middle.iter().map(|v| v * v).sum::<f64>().sqrt() / METRE > reach + seen_to {
                continue;
            }
            for vehicle in &patch.plan.vehicles {
                let Some(circuit) = patch.plan.circuits.get(vehicle.circuit as usize) else {
                    continue;
                };
                let along = vehicle.offset + vehicle.speed * time;
                let ([x, z], heading) = circuit.at(along);
                // Over water or past the measured ground, the anchor's height.
                let height = ground([x, z]).unwrap_or(0.0);
                let at = [x, height + vehicle.height, z];
                let Some(range) = range(at).filter(|&range| range < seen_to) else {
                    continue;
                };
                let detail = if range < NEAR_VEHICLE {
                    Detail::Near
                } else if range < FAR_VEHICLE {
                    Detail::Middle
                } else {
                    Detail::Far
                };
                let roll = bank(
                    circuit.at(along - 25.0).1,
                    circuit.at(along + 25.0).1,
                    50.0,
                    vehicle.speed,
                );
                let drawn = crate::modern_props::vehicle(vehicle.kind, vehicle.paint, dark, detail);
                vehicles.extend(drawn.into_iter().flatten().map(|part| Moving {
                    range,
                    patch: index,
                    part,
                    at,
                    heading,
                    pitch: 0.0,
                    roll,
                }));
            }
            for turbine in &patch.plan.fittings {
                if turbine.kind != ffe_core::town_plan::FittingKind::WindTurbine {
                    continue;
                }
                let Some(height) = ground(turbine.at) else {
                    continue;
                };
                // The way the rotor faces: the model's front.
                let heading = turbine.yaw + std::f64::consts::FRAC_PI_2;
                let (sin, cos) = heading.sin_cos();
                let [x, z] = turbine.at;
                let ahead = crate::modern_props::TURBINE_REACH;
                let at = [
                    x + cos * ahead,
                    height - 0.2 + crate::modern_props::TURBINE_HUB,
                    z + sin * ahead,
                ];
                let world: [f64; 3] = std::array::from_fn(|k| {
                    patch.origin[k] + (east[k] * at[0] + up[k] * at[1] + north[k] * at[2]) * METRE
                });
                let view = camera.point(world);
                // The whole sweep of the blades, not the hub alone.
                let reach = 30.0 * METRE;
                let far = view.iter().map(|v| v * v).sum::<f64>().sqrt() / METRE;
                if far > TURBINE_RANGE
                    || view[2] + reach <= 2.0
                    || view[0].abs() > view[2] * (160.0 / 256.0) + reach * 2.0
                    || view[1].abs() > view[2] * (79.0 / 256.0) + reach * 2.0
                {
                    continue;
                }
                let Some(part) = crate::modern_props::rotor() else {
                    continue;
                };
                rotors.push(Moving {
                    range: far,
                    patch: index,
                    part,
                    at,
                    heading,
                    pitch: 0.0,
                    // Each starts where it stood, so a farm does not turn in step.
                    roll: (time * SPIN + (x * 0.071 + z * 0.043)) % std::f64::consts::TAU,
                });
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
                    roll: 0.0,
                });
            }
        }
        // A vehicle's lamps are a second part at its own range.
        for (list, most) in [
            (&mut vehicles, MOST_VEHICLES * 2),
            (&mut drones, MOST_DRONES),
            (&mut rotors, MOST_ROTORS),
        ] {
            list.sort_by(|a, b| a.range.total_cmp(&b.range));
            list.truncate(most);
        }
        for moving in vehicles.into_iter().chain(drones).chain(rotors) {
            let patch = &self.scenery[moving.patch];
            let [east, up, north] = patch.axes;
            let (sin, cos) = moving.heading.sin_cos();
            let forward: [f64; 3] = std::array::from_fn(|k| east[k] * cos + north[k] * sin);
            let right: [f64; 3] = std::array::from_fn(|k| east[k] * sin - north[k] * cos);
            let (down, level) = moving.pitch.sin_cos();
            let nose: [f64; 3] = std::array::from_fn(|k| forward[k] * level - up[k] * down);
            let top: [f64; 3] = std::array::from_fn(|k| up[k] * level + forward[k] * down);
            let (lean, upright) = moving.roll.sin_cos();
            let (right, top): ([f64; 3], [f64; 3]) = (
                std::array::from_fn(|k| right[k] * upright + top[k] * lean),
                std::array::from_fn(|k| top[k] * upright - right[k] * lean),
            );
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

/// How far smoke is drawn, metres, and the most plumes at once.
const SMOKE_RANGE: f64 = 900.0;
const MOST_PLUMES: usize = 12;
/// Puffs to a plume, how long one takes to climb, seconds, and how high, metres.
const PUFFS: usize = 18;
const PUFF_LIFE: f64 = 30.0;
const PLUME_RISE: f64 = 75.0;
/// How far a flare's fire is drawn, metres.
const FLARE_RANGE: f64 = 2500.0;
/// Balls of burning gas up a flare's flame, soot puffs in its column, how long
/// one of those takes to climb, seconds, and how high it goes, metres.
const FLAME_BALLS: usize = 4;
const SOOT_PUFFS: usize = 12;
const SOOT_LIFE: f64 = 18.0;
const SOOT_RISE: f64 = 62.0;
/// The most flares whose fire and soot are drawn as volumes at once.
const MOST_FLARE_FIRES: usize = 6;

impl Screen {
    /// The smoke over each works' stacks and the fire and soot of each
    /// refinery's flare: puffs that climb, drift on the wind, swell and thin
    /// out, placed from the game clock only, so nothing is kept.
    pub(super) fn queue_smoke(
        &mut self,
        camera: &Camera,
        scale: f64,
        distant: &[bool],
        out: &mut Vec<crate::modern3d::GlassShell>,
        volumes: &mut Vec<ffe_render::Volume>,
    ) {
        const METRE: f64 = 1.0 / 9.7;
        let time = self.weather_seconds;
        // A length in metres, as the volumes see it.
        let metre = |metres: f64| (metres * METRE * scale) as f32;
        // Each stack plume with how thick it is.
        let mut plumes: Vec<(f64, usize, [f64; 3], bool, f64)> = Vec::new();
        // Flares' fire and soot, by distance, until the cap below picks the nearest.
        let mut flare_fires: Vec<(f64, Vec<ffe_render::Volume>)> = Vec::new();
        for (index, patch) in self.scenery.iter().enumerate() {
            if distant[index] {
                continue;
            }
            let [east, up, north] = patch.axes;
            let reach = patch.ground.extent();
            let middle = camera.point(patch.origin);
            if middle.iter().map(|v| v * v).sum::<f64>().sqrt() / METRE > reach + FLARE_RANGE {
                continue;
            }
            // What lights the fire and its soot: towards the sun, and the
            // settlement's own up, in the view.
            let sun = self
                .sun
                .map(|sun| camera.direction(sun).map(|c| c as f32))
                .unwrap_or([0.0, 1.0, 0.0]);
            let upright = camera.direction(up).map(|c| c as f32);
            // The sky above and the ground below, for the smoke's lighting.
            let daylight = self.sun.map_or(0.6, |sun| {
                (0..3).map(|k| up[k] * sun[k]).sum::<f64>().clamp(0.0, 1.0)
            });
            let sky_light = [
                (0.05 + 0.38 * daylight) as f32,
                (0.055 + 0.41 * daylight) as f32,
                (0.07 + 0.48 * daylight) as f32,
            ];
            let ground_light = [
                (0.025 + 0.11 * daylight) as f32,
                (0.022 + 0.09 * daylight) as f32,
                (0.018 + 0.07 * daylight) as f32,
            ];
            // The refineries' flares: a hot tongue at the burner, the gas it
            // boils into, and the soot that climbs away from it.
            for (number, spot) in
                crate::modern_props::flares(&patch.plan.parts, &patch.plan.fittings, patch.polluted)
                    .into_iter()
                    .enumerate()
            {
                let Some(ground) = patch.ground.ground(spot) else {
                    continue;
                };
                let height = self.terrain_streamer.as_ref().map_or(ground, |streamer| {
                    streamer.port_height(&patch.ground, spot[0], ground, spot[1])
                });
                let head = height + crate::modern_props::FLARE_HEIGHT - 0.15;
                let world = |x: f64, y: f64, z: f64| -> [f64; 3] {
                    std::array::from_fn(|k| {
                        patch.origin[k] + (east[k] * x + up[k] * y + north[k] * z) * METRE
                    })
                };
                let at_view =
                    |p: [f64; 3]| -> [f32; 3] { camera.point(p).map(|v| (v * scale) as f32) };
                let view = camera.point(world(spot[0], head, spot[1]));
                let range = view.iter().map(|v| v * v).sum::<f64>().sqrt() / METRE;
                if view[2] < -10.0 * METRE || range > FLARE_RANGE {
                    continue;
                }
                // The flame licks up and down, and leans with the wind.
                let beat = time * 7.0 + number as f64 * 2.4;
                let tall = 6.5 + 1.3 * beat.sin() + 0.8 * (beat * 2.3).sin();
                let lean = 1.6 + 0.5 * (beat * 0.6).sin();
                let tip = camera.point(world(spot[0] + lean, head + tall, spot[1] + lean * 0.6));
                let centre = view.map(|v| (v * scale) as f32);
                // A narrow, white-hot tongue inside the fire.
                let wide = (1.8 * METRE * scale) as f32;
                out.push(crate::modern3d::GlassShell {
                    centre,
                    axes: [
                        [wide, 0.0, 0.0],
                        std::array::from_fn(|k| (tip[k] * scale) as f32 - centre[k]),
                        [0.0; 3],
                    ],
                    rings: 0,
                    smoke: None,
                    flare: true,
                });
                if range >= SMOKE_RANGE {
                    continue;
                }
                let seed = (spot[0] * 12.7 + spot[1] * 5.3 + number as f64 * 2.9)
                    .abs()
                    .fract();
                let phase = seed * std::f64::consts::TAU;
                let mut fire = Vec::with_capacity(FLAME_BALLS + SOOT_PUFFS + 1);
                // Burning gas: hottest and widest at the burner, cooling and
                // tearing apart as it climbs.
                for k in 0..FLAME_BALLS {
                    let t = k as f64 / (FLAME_BALLS - 1) as f64;
                    let flicker = (time * (6.0 + k as f64 * 0.9) + phase + k as f64 * 2.1).sin();
                    let climb = 0.8 + 4.4 * t + 0.45 * flicker;
                    let sway = lean * t * 0.7 + 0.3 * (time * 2.3 + k as f64 * 1.7 + phase).sin();
                    let mut ball = ffe_render::Volume {
                        kind: ffe_render::VolumeKind::Fire,
                        centre: at_view(world(spot[0] + sway, head + climb, spot[1] + sway * 0.6)),
                        radius: metre((2.1 - 0.8 * t) * (0.9 + 0.1 * flicker)),
                        axis: sun,
                        up: upright,
                        colour: [0.15, 0.10, 0.07],
                        params: [
                            (0.22 + 0.75 * t + 0.1 * flicker) as f32,
                            (seed * 97.0 + k as f64 * 13.0) as f32,
                            ((1.0 - 0.7 * t) * (0.92 + 0.08 * flicker)) as f32,
                            (0.9 - 0.45 * t) as f32,
                        ],
                        quality: 0.75,
                        ..Default::default()
                    };
                    ball.lit_by([1.0, 0.92, 0.8], sky_light, ground_light);
                    fire.push(ball);
                }
                // The light the flame throws at its foot.
                fire.push(ffe_render::Volume {
                    kind: ffe_render::VolumeKind::Glow,
                    centre: at_view(world(spot[0], head + 0.5, spot[1])),
                    radius: metre(2.6),
                    axis: [0.0; 3],
                    up: upright,
                    colour: [1.0, 0.5, 0.16],
                    params: [
                        0.0,
                        0.0,
                        (0.9 + 0.25 * (time * 9.0 + phase).sin()) as f32,
                        0.0,
                    ],
                    ..Default::default()
                });
                // The soot: a column leaving the flame's tip, swelling,
                // bending on the wind and thinning until it is gone.
                let (wind_sin, wind_cos) = (0.9 + 0.35 * (number as f64 * 1.7).sin()).sin_cos();
                for k in 0..SOOT_PUFFS {
                    let age = (time / SOOT_LIFE + k as f64 / SOOT_PUFFS as f64 + seed).fract();
                    let drift = age * 24.0;
                    let wander = 1.8 * (age * 9.0 + k as f64 * 2.3 + phase).sin();
                    let at = world(
                        spot[0] + wind_cos * drift + wander,
                        head + 5.2 + age * SOOT_RISE,
                        spot[1] + wind_sin * drift + wander * 0.5,
                    );
                    let billow = 0.85 + 0.3 * (k as f64 * 1.9 + phase).sin().abs();
                    // Warm where it leaves the fire, grey as the air takes it.
                    let warm = (1.0 - age * 6.0).max(0.0);
                    let grey = 0.10 + 0.16 * age;
                    let mut soot = ffe_render::Volume {
                        kind: ffe_render::VolumeKind::Puff,
                        centre: at_view(at),
                        radius: metre((1.3 + 8.5 * age) * billow),
                        axis: sun,
                        up: upright,
                        colour: [
                            (grey + 0.22 * warm) as f32,
                            (grey * 0.94 + 0.08 * warm) as f32,
                            (grey * 0.9 + 0.02 * warm) as f32,
                        ],
                        params: [
                            (age * SOOT_LIFE) as f32,
                            (seed * 61.0 + k as f64 * 7.0) as f32,
                            0.0,
                            (0.4 * (age * 8.0).min(1.0) * (1.0 - age).powf(1.25)) as f32,
                        ],
                        quality: 0.5,
                        ..Default::default()
                    };
                    soot.lit_by([1.0, 0.92, 0.8], sky_light, ground_light);
                    // The fire lights the soot it leaves, until the air does.
                    let glow = warm as f32;
                    soot.light_colour = std::array::from_fn(|k| {
                        soot.light_colour[k] * (1.0 - glow) + [1.0, 0.42, 0.1][k] * glow
                    });
                    fire.push(soot);
                }
                // Far to near, so each layer lies over the ones behind it.
                fire.sort_by(|a, b| b.centre[2].total_cmp(&a.centre[2]));
                flare_fires.push((range, fire));
            }
            for item in &patch.plan.fittings {
                for stack in crate::modern_props::stacks(item) {
                    let Some(ground) = patch.ground.ground([stack[0], stack[2]]) else {
                        continue;
                    };
                    let height = self.terrain_streamer.as_ref().map_or(ground, |streamer| {
                        streamer.port_height(&patch.ground, stack[0], ground, stack[2])
                    });
                    let at = [stack[0], height + stack[1] - 0.15, stack[2]];
                    let world: [f64; 3] = std::array::from_fn(|k| {
                        patch.origin[k]
                            + (east[k] * at[0] + up[k] * at[1] + north[k] * at[2]) * METRE
                    });
                    let view = camera.point(world);
                    let range = view.iter().map(|v| v * v).sum::<f64>().sqrt() / METRE;
                    if view[2] > -PLUME_RISE * METRE && range < SMOKE_RANGE {
                        // A works of a poor or grimy place smokes dark.
                        plumes.push((range, index, at, item.paint % 3 != 0, 1.0));
                    }
                }
            }
        }
        plumes.sort_by(|a, b| a.0.total_cmp(&b.0));
        plumes.truncate(MOST_PLUMES);
        for (plume, (range, index, base, dark, thick)) in plumes.into_iter().enumerate() {
            let patch = &self.scenery[index];
            let [east, up, north] = patch.axes;
            // One wind to a settlement, a little different at each plume.
            let wind = 0.9 + 0.35 * (plume as f64 * 1.7).sin();
            let (wind_sin, wind_cos) = wind.sin_cos();
            let colour = if dark {
                [0.12, 0.11, 0.11]
            } else {
                [0.88, 0.88, 0.86]
            };
            // Far off, fewer and larger puffs.
            let far = range > 450.0;
            let puffs = if far { PUFFS / 2 } else { PUFFS };
            for k in 0..puffs {
                let age =
                    (time / PUFF_LIFE + k as f64 / puffs as f64 + plume as f64 * 0.137).fract();
                let drift = age * PLUME_RISE * 0.6;
                let at = [
                    base[0] + wind_cos * drift + 1.2 * (age * 9.0 + plume as f64).sin(),
                    base[1] + age * PLUME_RISE,
                    base[2] + wind_sin * drift,
                ];
                // Swells as it climbs; thin at birth and thinner at its end.
                let size = (3.2 + 9.5 * age) * (0.5 + 0.5 * thick) * if far { 1.7 } else { 1.0 };
                let alpha = (0.95 * thick * (1.0 - age).powf(0.9) * (age * 10.0).min(1.0)) as f32;
                let [x, y, z] = at;
                let world: [f64; 3] = std::array::from_fn(|j| {
                    patch.origin[j] + (east[j] * x + up[j] * y + north[j] * z) * METRE
                });
                let radius = |axis: [f64; 3], stretch: f64| -> [f32; 3] {
                    camera
                        .direction(axis)
                        .map(|v| (v * size * stretch * METRE * scale) as f32)
                };
                let turn = age * 2.2 + plume as f64;
                let (sin, cos) = turn.sin_cos();
                let side: [f64; 3] = std::array::from_fn(|j| east[j] * cos + north[j] * sin);
                let deep: [f64; 3] = std::array::from_fn(|j| north[j] * cos - east[j] * sin);
                out.push(crate::modern3d::GlassShell {
                    centre: camera.point(world).map(|v| (v * scale) as f32),
                    axes: [radius(side, 1.0), radius(up, 0.85), radius(deep, 1.0)],
                    rings: 0,
                    smoke: Some([colour[0], colour[1], colour[2], alpha]),
                    flare: false,
                });
            }
        }
        // The nearest flares' fire and soot, farthest first so each layer
        // lies over the ones behind it.
        flare_fires.sort_by(|a, b| a.0.total_cmp(&b.0));
        flare_fires.truncate(MOST_FLARE_FIRES);
        let mut fire: Vec<ffe_render::Volume> =
            flare_fires.into_iter().flat_map(|(_, fire)| fire).collect();
        fire.sort_by(|a, b| b.centre[2].total_cmp(&a.centre[2]));
        volumes.extend(fire);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_craft_leans_into_its_turn_and_flies_level_when_straight() {
        assert_eq!(bank(1.0, 1.0, 50.0, 30.0), 0.0);
        assert!(bank(0.0, 0.2, 50.0, 30.0) > 0.0);
        // Through north-west the heading wraps; the turn is still a small one.
        assert!(bank(3.1, -3.1, 50.0, 30.0).abs() < 0.6);
        assert!(bank(-3.1, 3.1, 50.0, 30.0) < 0.0);
    }
}
