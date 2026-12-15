//! The same precipitation particles fall through the view and can hit the canopy.

use crate::camera::ViewMode;
use crate::model_viewer::Shell;
use crate::modern_weather::{dot, smooth, up, Strike};
use crate::modern_world::pcg;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Precipitation {
    seed: u32,
    strength: f32,
    incoming: [f32; 3],
    tint: [f32; 3],
    snow: bool,
    /// How bright a flake is: by day white, after dark only what the town throws up.
    lit: f32,
    canopy: bool,
    lightning: Option<([f32; 3], [f32; 3], Strike)>,
}

impl Precipitation {
    /// The particle strength at the eye (0..1).
    pub fn strength(&self) -> f32 {
        self.strength
    }

    /// Whether the precipitation falls as snow.
    pub fn snow(&self) -> bool {
        self.snow
    }

    pub(crate) fn shade_clouds(self, climate: &mut ffe_render::Clouds) {
        let strength = smooth(0.0, 0.15, self.strength);
        let (coverage, tint) = if self.snow {
            (0.84, [0.79, 0.80, 0.82])
        } else {
            (0.94, climate.colour.map(|channel| channel * 0.42))
        };
        climate.coverage += (coverage - climate.coverage).max(0.0) * strength;
        for (channel, tint) in climate.colour.iter_mut().zip(tint) {
            *channel += (tint - *channel) * strength;
        }
    }

    pub(crate) fn sample(
        view: ViewMode,
        shell: &Shell,
        climate: &ffe_render::Clouds,
        scale: f32,
        velocity: [f32; 3],
        cover: f32,
        strike: Option<Strike>,
    ) -> Option<Self> {
        let (up, distance) = up(shell);
        let latitude = dot(up, climate.rows[1]).abs();
        let altitude = (distance - shell.radius as f32).max(0.0) * scale / 1000.0;
        let freeze = smooth(climate.snowline - 0.06, climate.snowline + 0.06, latitude);
        let (liquid, frozen, tint) = match shell.model {
            crate::modern3d::POLLUTED_AIR | 447 => (climate.rain, 0.0, [175.0, 207.0, 153.0]),
            123 => (climate.rain, 0.0, [205.0, 214.0, 154.0]),
            124 => (climate.rain, 0.0, [202.0, 192.0, 160.0]),
            127 => (0.0, climate.snow, [175.0, 202.0, 219.0]),
            _ => (
                if climate.snow == 0.0 {
                    climate.rain
                } else {
                    climate.rain * (1.0 - freeze)
                },
                if climate.rain == 0.0 {
                    climate.snow
                } else {
                    climate.snow * freeze
                },
                [175.0, 202.0, 219.0],
            ),
        };
        let snow = frozen > liquid;
        let ceiling = ((shell.outer - shell.radius) as f32 * scale * 0.00016).clamp(600.0, 4_200.0);
        let strength = liquid.max(frozen)
            * smooth(0.24, 0.76, cover).max(climate.storm)
            * (1.0 - smooth(ceiling * 0.65, ceiling, altitude));
        let lightning = strike.filter(|event| event.flash() > 0.035).map(|event| {
            let mut lateral = climate
                .rows
                .into_iter()
                .find(|axis| dot(*axis, up).abs() < 0.85)
                .unwrap_or([1.0, 0.0, 0.0]);
            let height = dot(lateral, up);
            lateral = std::array::from_fn(|k| lateral[k] - height * up[k]);
            let length = dot(lateral, lateral).sqrt().max(0.01);
            let right = lateral.map(|v| v / length);
            let forward = [
                up[1] * right[2] - up[2] * right[1],
                up[2] * right[0] - up[0] * right[2],
                up[0] * right[1] - up[1] * right[0],
            ];
            let angle = pcg(event.key ^ 41) as f32 / u32::MAX as f32 * std::f32::consts::TAU;
            let ground = std::array::from_fn(|k| {
                event.distance * (right[k] * angle.cos() + forward[k] * angle.sin())
                    - up[k] * altitude
            });
            (ground, up, event)
        });
        if strength <= 0.0 && lightning.is_none() {
            return None;
        }
        let sun = shell.light.map(|v| -(v as f32));
        let height = dot(up, sun) / dot(sun, sun).sqrt().max(1.0);
        let lit = 0.5 + 0.5 * smooth(-0.15, 0.2, height);
        let wind = climate.rows[0].map(|v| v * (1.3 + 4.2 * climate.storm));
        let incoming =
            std::array::from_fn(|k| velocity[k] + up[k] * if snow { 1.3 } else { 7.0 } - wind[k]);
        Some(Self {
            seed: climate.seed.to_bits(),
            strength,
            incoming,
            tint,
            snow,
            lit,
            canopy: matches!(view, ViewMode::Front | ViewMode::Rear),
            lightning,
        })
    }

    pub(crate) fn bolt(self, pixel: f32) -> Option<ffe_render::Batch> {
        let (ground, up, strike) = self.lightning?;
        let flash = strike.flash();
        if flash <= 0.02 {
            return None;
        }
        let mut batch = ffe_render::Batch {
            depth_scale: 1.0,
            ..Default::default()
        };
        let roll = |salt: u32| pcg(strike.key ^ salt) as f32 / u32::MAX as f32 - 0.5;
        // A basis across the sky for the forks.
        let across = {
            let axis = if up[0].abs() < 0.9 {
                [1.0, 0.0, 0.0]
            } else {
                [0.0, 0.0, 1.0]
            };
            let along = dot(axis, up);
            let flat = std::array::from_fn(|k| axis[k] - up[k] * along);
            let length = dot(flat, flat).sqrt().max(0.01);
            flat.map(|v| v / length)
        };
        let side = [
            up[1] * across[2] - up[2] * across[1],
            up[2] * across[0] - up[0] * across[2],
            up[0] * across[1] - up[1] * across[0],
        ];
        // A wide dim halo under a bright core: the channel, then its forks.
        let line = |batch: &mut ffe_render::Batch, a: [f32; 3], b: [f32; 3], fade: f32| {
            let (halo, core) = (0.30 * flash * fade, flash * fade);
            batch.lines.push(ffe_render::Line {
                positions: [a, b],
                colour: [0.55 * halo, 0.72 * halo, halo, halo.min(1.0)],
                width: pixel * (5.0 * fade + 1.0),
            });
            batch.lines.push(ffe_render::Line {
                positions: [a, b],
                colour: [0.92 * core, 0.96 * core, core, core.min(1.0)],
                width: pixel * (1.1 + flash),
            });
        };
        // The channel climbs from the ground into the cloud base, wandering.
        const SEGMENTS: usize = 14;
        const STEP: f32 = 175.0;
        let mut spine = [[0.0_f32; 3]; SEGMENTS + 1];
        spine[0] = ground.map(|v| v * 1_000.0);
        for segment in 1..=SEGMENTS {
            let at: [f32; 3] = std::array::from_fn(|k| {
                let wander = roll(segment as u32 * 71 + k as u32) * 260.0;
                (ground[k] + up[k] * segment as f32 * STEP + wander) * 1_000.0
            });
            line(&mut batch, spine[segment - 1], at, 1.0);
            spine[segment] = at;
        }
        // Forks wander off the channel and die out.
        for fork in 0..3u32 {
            let start = 4 + (roll(400 + fork) * 6.0 + 6.0) as usize;
            let Some(&from) = spine.get(start) else {
                continue;
            };
            let mut at = from;
            let lean = if fork % 2 == 0 { 1.0 } else { -1.0 };
            for step in 1..=4u32 {
                let next: [f32; 3] = std::array::from_fn(|k| {
                    let across_k = side[k] * lean * 90.0
                        + across[k] * roll(700 + fork * 17 + step * 3 + k as u32) * 160.0;
                    at[k] + across_k + up[k] * 120.0
                });
                line(&mut batch, at, next, 1.0 - step as f32 * 0.18);
                at = next;
            }
        }
        Some(batch)
    }

    fn incidence(self, x: f32, y: f32) -> f32 {
        let normal = [(x - 0.5) * 1.1, 0.72 - y, 1.0];
        dot(self.incoming, normal).max(0.0) / dot(normal, normal).sqrt()
    }

    pub(crate) fn draw(self, pixels: &mut [u32], width: usize, height: usize, time: f32) {
        self.draw_layer(pixels, width, height, time, None);
    }

    pub(crate) fn draw_layer(
        self,
        pixels: &mut [u32],
        width: usize,
        height: usize,
        time: f32,
        layer: Option<(&[u32], usize)>,
    ) {
        if self.strength <= 0.0 || width == 0 || height == 0 {
            return;
        }
        let paint = |pixels: &mut [u32], x: usize, y: usize, colour: [f32; 3], alpha: f32| {
            if alpha <= 0.0 || x >= width || y >= height {
                return;
            }
            if let Some((mask, rows)) = layer {
                let logical_width = crate::indexed::LOGICAL_WIDTH;
                let index = (y * rows / height) * logical_width + x * logical_width / width;
                if mask[index] & crate::display::WORLD_MASK_BIT == 0 {
                    return;
                }
            }
            let rgb = (colour[0] as u32) << 16 | (colour[1] as u32) << 8 | colour[2] as u32;
            let pixel = &mut pixels[y * width + x];
            let original_alpha = if layer.is_none() {
                *pixel & 0xff00_0000
            } else {
                0
            };
            *pixel =
                crate::display::layer_mix(*pixel, rgb, (alpha * 65536.0) as u32, layer.is_some())
                    | original_alpha;
        };
        let rate = if self.snow { 650.0 } else { 310.0 };
        let approach = if self.snow { 2.4 } else { 0.22 };
        let life = 0.42;
        let newest = ((time + approach) * rate).floor() as u32;
        let screen = [width as f32, height as f32];
        let unit = height as f32 / 480.0;
        let speed = dot(self.incoming, self.incoming).sqrt().max(2.0);
        for slot in newest.saturating_sub(((approach + life) * rate).ceil() as u32)..=newest {
            let key = self.seed ^ slot.wrapping_mul(0x9e37_79b9);
            let random = |salt| pcg(key ^ salt) as f32 / u32::MAX as f32;
            if random(6) >= self.strength {
                continue;
            }
            let age = time - (slot as f32 + random(1)) / rate;
            let (x, y) = (random(2), random(3));
            if (-approach..0.0).contains(&age) {
                // Perspective makes the tracks diverge as the particles approach the eye.
                let flow = [
                    (self.incoming[2] * (x - 0.5) - self.incoming[0] * 0.75) / speed,
                    (self.incoming[2] * (y - 0.5) + self.incoming[1] * 0.75) / speed,
                ];
                let depth = -age / approach;
                let travel = if self.snow { 0.095 } else { 0.34 };
                let head = [
                    (x - flow[0] * depth * travel) * screen[0],
                    (y - flow[1] * depth * travel) * screen[1],
                ];
                let fade = smooth(1.0, 0.55, depth);
                if self.snow {
                    // Flakes sway as they fall; most are small, a few drift by
                    // close and large.
                    let sway = unit * (3.0 + 9.0 * (1.0 - depth));
                    let flake = [
                        head[0] + (age * 2.6 + random(7) * 6.3).sin() * sway,
                        head[1] + (age * 1.7 + random(8) * 6.3).sin() * sway * 0.35,
                    ];
                    let radius =
                        ((0.9 + 2.2 * random(5).powi(3)) * (1.5 - 0.8 * depth) * unit).max(0.8);
                    for py in
                        (flake[1] - radius).max(0.0) as usize..(flake[1] + radius + 1.0) as usize
                    {
                        for px in (flake[0] - radius).max(0.0) as usize
                            ..(flake[0] + radius + 1.0) as usize
                        {
                            let distance =
                                (px as f32 + 0.5 - flake[0]).hypot(py as f32 + 0.5 - flake[1]);
                            paint(
                                pixels,
                                px,
                                py,
                                [222.0, 234.0, 245.0].map(|c| c * self.lit),
                                0.9 * fade * (1.0 - distance / (radius + 0.5)).clamp(0.0, 1.0),
                            );
                        }
                    }
                } else {
                    let length = unit * (8.0 + 18.0 * random(5)) * (1.0 - depth * 0.68);
                    let steps = length.ceil().max(1.0) as usize;
                    for step in 0..steps {
                        let t = step as f32 / steps as f32;
                        let px = head[0] - flow[0] * length * t;
                        let py = head[1] - flow[1] * length * t;
                        if px >= 0.0 && py >= 0.0 {
                            paint(
                                pixels,
                                px as usize,
                                py as usize,
                                self.tint,
                                fade * (0.25 - 0.19 * t),
                            );
                        }
                    }
                }
                continue;
            }
            // Falling rain can spatter either window, with more impacts on the windward side.
            if self.snow
                || !self.canopy
                || !(0.0..life).contains(&age)
                || random(4) >= (self.incidence(x, y) / 19.0).clamp(0.15, 1.0)
            {
                continue;
            }
            let t = age / life;
            let centre = [x * screen[0], y * screen[1]];
            let radius = ((1.5 + 3.5 * t.sqrt()) * (0.65 + random(5) * 0.75) * unit).max(0.9);
            let extent = (radius * 1.7).ceil();
            let opacity = (1.0 - t).powi(2);
            for py in (centre[1] - extent).max(0.0) as usize
                ..((centre[1] + extent).ceil() as usize).min(height)
            {
                for px in (centre[0] - extent).max(0.0) as usize
                    ..((centre[0] + extent).ceil() as usize).min(width)
                {
                    let dx = (px as f32 + 0.5 - centre[0]) / radius;
                    let dy = (py as f32 + 0.5 - centre[1]) / radius;
                    let distance = (dx * dx + 1.35 * dy * dy).sqrt();
                    let rim = (1.0 - (distance - 0.84).abs() * 4.6).max(0.0);
                    let glint = rim * (0.12 + 0.25 * (-dy).max(0.0));
                    let centre_tint = (1.0 - distance).max(0.0) * 0.13;
                    paint(pixels, px, py, self.tint, (glint + centre_tint) * opacity);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_weather_cycles_and_respects_ice_worlds() {
        use crate::modern3d::WeatherOverride;

        let natural =
            crate::modern3d::weather(129, None, 42, None, 0.12, 0.0, [[0.0; 3]; 3]).unwrap();
        let mut mode = WeatherOverride::default();
        for (expected, values) in [
            (WeatherOverride::Clear, (0.0, 0.0, 0.0)),
            (WeatherOverride::Rain, (0.93, 0.0, 1.0)),
            (WeatherOverride::Storm, (0.94, 1.0, 1.0)),
            (WeatherOverride::Snow, (0.93, 0.0, 0.0)),
            (WeatherOverride::Fog, (0.70, 0.0, 0.0)),
            (WeatherOverride::Polluted, (0.78, 0.0, 0.0)),
            (WeatherOverride::PollutedStorm, (0.97, 1.0, 1.0)),
            (
                WeatherOverride::Auto,
                (natural.coverage, natural.storm, natural.rain),
            ),
        ] {
            mode.cycle();
            assert_eq!(mode, expected);
            let mut clouds = natural;
            mode.apply(&mut clouds, 129);
            assert_eq!((clouds.coverage, clouds.storm, clouds.rain), values);
        }
        let mut ice = natural;
        WeatherOverride::Storm.apply(&mut ice, 127);
        assert_eq!((ice.storm, ice.rain, ice.snow), (0.0, 0.0, 1.0));
    }

    #[test]
    fn rain_hits_only_the_exposed_view() {
        let shell = Shell {
            model: 129,
            centre: [0, -1_000_000, 0],
            radius: 999_500,
            outer: 1_020_000,
            rgb: [0; 3],
            light: [0; 3],
        };
        let mut weather = crate::modern3d::weather(
            129,
            Some(9),
            42,
            Some(290),
            0.12,
            0.0,
            [[1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]],
        )
        .unwrap();
        weather.storm = 0.0;
        weather.rain = 1.0;
        let rain = |view, speed| {
            Precipitation::sample(view, &shell, &weather, 1000.0, [0.0, 0.0, speed], 1.0, None)
        };
        assert!(!rain(ViewMode::External, 60.0).unwrap().canopy);
        assert!(!rain(ViewMode::TopTurret, 60.0).unwrap().canopy);
        let dry = vec![0u32; 320 * 158];
        let mut front = dry.clone();
        rain(ViewMode::Front, 60.0)
            .unwrap()
            .draw(&mut front, 320, 158, 2.0);
        assert_ne!(front, dry);
        let mut external = dry.clone();
        rain(ViewMode::External, 60.0)
            .unwrap()
            .draw(&mut external, 320, 158, 2.0);
        assert_ne!(front, external, "the canopy adds the impacts");
        assert_ne!(external, dry, "the same falling drops are visible outside");
        let mut rear = dry.clone();
        rain(ViewMode::Rear, -60.0)
            .unwrap()
            .draw(&mut rear, 320, 158, 2.0);
        let mut rear_without_splashes = dry.clone();
        rain(ViewMode::External, -60.0)
            .unwrap()
            .draw(&mut rear_without_splashes, 320, 158, 2.0);
        assert_ne!(
            rear, rear_without_splashes,
            "rain spatter reaches the rear window"
        );
        weather.storm = 1.0;
        weather.rain = 0.0;
        weather.snow = 0.0;
        assert!(Precipitation::sample(
            ViewMode::Front,
            &shell,
            &weather,
            1000.0,
            [0.0; 3],
            1.0,
            None
        )
        .is_none());

        for model in [123, 124] {
            let alien = (0..120)
                .filter_map(|hour| {
                    crate::modern3d::weather(
                        model,
                        None,
                        42,
                        Some(180),
                        0.12,
                        f64::from(hour) * 3600.0,
                        weather.rows,
                    )
                })
                .find(|weather| weather.rain > 0.1)
                .expect("this atmosphere can produce showers");
            let shell = Shell { model, ..shell };
            let splash =
                Precipitation::sample(ViewMode::Front, &shell, &alien, 1000.0, [0.0; 3], 1.0, None)
                    .expect("alien liquid hits the glass");
            assert_ne!(splash.tint, [175.0, 202.0, 219.0]);
        }
    }

    #[test]
    fn polluted_weather_keeps_its_mist_during_acid_storms() {
        let shell = Shell {
            model: crate::modern3d::POLLUTED_AIR,
            centre: [0, -1_000_000, 0],
            radius: 999_500,
            outer: 1_020_000,
            rgb: [0; 3],
            light: [0; 3],
        };
        let rows = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let mut saw_dry = false;
        let mut saw_storm = false;
        for step in 0..720 {
            let weather =
                crate::modern3d::weather(447, None, 42, None, 0.12, f64::from(step) * 300.0, rows)
                    .unwrap();
            assert!(weather.mist >= 0.9);
            let fall = Precipitation::sample(
                ViewMode::Front,
                &shell,
                &weather,
                1000.0,
                [0.0; 3],
                0.0,
                None,
            );
            if weather.storm > 0.0 {
                let rain = fall.expect("acid rain even between cloud patches");
                assert!(rain.strength() > 0.9 && !rain.snow());
                assert!(rain.tint[1] > rain.tint[0] && rain.tint[0] > rain.tint[2]);
                saw_storm = true;
            } else {
                assert!(fall.is_none());
                saw_dry = true;
            }
        }
        assert!(saw_dry && saw_storm);
    }

    #[test]
    fn weather_cycles_through_precipitation_strengths_and_shades_the_clouds() {
        let mut shell = Shell {
            model: 129,
            centre: [0, -1_000_000, 0],
            radius: 999_500,
            outer: 1_020_000,
            rgb: [0; 3],
            light: [0; 3],
        };
        let rows = [[1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, -1.0, 0.0]];
        for (model, snow) in [(129, false), (127, true)] {
            shell.model = model;
            let mut counts = [0; 4];
            let mut storms = 0;
            for step in 0..720 {
                let mut climate = crate::modern3d::weather(
                    model,
                    Some(9),
                    42,
                    Some(290),
                    0.12,
                    f64::from(step) * 300.0,
                    rows,
                )
                .unwrap();
                // Sample under the front. A separate check exercises storms in
                // a gap in the cloud field, even at the snowy pole.
                if climate.storm > 0.0 {
                    let mut polar = climate;
                    polar.rows[1] = [0.0, 1.0, 0.0];
                    let storm = Precipitation::sample(
                        ViewMode::Front,
                        &shell,
                        &polar,
                        1000.0,
                        [0.0; 3],
                        0.0,
                        None,
                    )
                    .expect("every thunderstorm rains");
                    assert!(!storm.snow());
                    storms += 1;
                }
                if let Some(fall) = Precipitation::sample(
                    ViewMode::Front,
                    &shell,
                    &climate,
                    1000.0,
                    [0.0; 3],
                    1.0,
                    None,
                ) {
                    if fall.snow() != snow {
                        continue;
                    }
                    counts[if fall.strength() < 0.3 {
                        1
                    } else if fall.strength() < 0.7 {
                        2
                    } else {
                        3
                    }] += 1;
                    if fall.strength() > 0.7 {
                        fall.shade_clouds(&mut climate);
                        assert!(climate.coverage >= if snow { 0.84 } else { 0.94 });
                        assert!(climate.colour.iter().all(|&c| if snow {
                            (0.78..0.83).contains(&c)
                        } else {
                            c < 0.5
                        }));
                    }
                } else {
                    counts[0] += 1;
                }
            }
            assert!(counts.iter().all(|&count| count > 0), "{model}: {counts:?}");
            assert_eq!(storms > 0, !snow);
        }
    }

    #[test]
    fn a_bolt_climbs_from_the_ground_into_the_clouds_and_forks() {
        let strike = Strike {
            key: 7,
            age: 0.01,
            distance: 900.0,
        };
        let weather = Precipitation {
            seed: 1,
            strength: 0.0,
            incoming: [0.0, 0.0, 1.0],
            tint: [175.0, 202.0, 219.0],
            snow: false,
            lit: 1.0,
            canopy: true,
            lightning: Some(([0.0, -1_000.0, 0.0], [0.0, 1.0, 0.0], strike)),
        };
        let batch = weather.bolt(1.0).expect("the flash draws a bolt");
        let heights = || {
            batch
                .lines
                .iter()
                .flat_map(|line| line.positions)
                .map(|point| point[1])
        };
        let low = heights().fold(f32::MAX, f32::min);
        let high = heights().fold(f32::MIN, f32::max);
        // From the ground a kilometre below the eye to well into the clouds.
        assert!(low <= -1_000_000.0, "{low}");
        assert!(high >= 1_000_000.0, "{high}");
        // The channel is fourteen segments, two lines each; the forks add more.
        assert!(batch.lines.len() > 2 * 14, "{}", batch.lines.len());
        // Once the flash has gone, no bolt is drawn.
        let late = Precipitation {
            lightning: Some((
                [0.0, -1_000.0, 0.0],
                [0.0, 1.0, 0.0],
                Strike { age: 0.5, ..strike },
            )),
            ..weather
        };
        assert!(late.bolt(1.0).is_none());
    }
}
