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
    canopy: bool,
    lightning: Option<([f32; 3], [f32; 3], Strike)>,
}

impl Precipitation {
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
            123 => (climate.rain, 0.0, [205.0, 214.0, 154.0]),
            124 => (climate.rain, 0.0, [202.0, 192.0, 160.0]),
            127 => (0.0, climate.snow, [175.0, 202.0, 219.0]),
            _ => (
                climate.rain * (1.0 - freeze),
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
            * smooth(0.24, 0.76, cover)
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
        let wind = climate.rows[0].map(|v| v * (1.3 + 4.2 * climate.storm));
        let incoming =
            std::array::from_fn(|k| velocity[k] + up[k] * if snow { 1.3 } else { 7.0 } - wind[k]);
        Some(Self {
            seed: climate.seed.to_bits(),
            strength,
            incoming,
            tint,
            snow,
            canopy: !matches!(
                view,
                ViewMode::External | ViewMode::Combat | ViewMode::Missile
            ),
            lightning,
        })
    }

    pub(crate) fn bolt(self, pixel: f32) -> Option<ffe_render::Batch> {
        let (ground, up, strike) = self.lightning?;
        let flash = strike.flash();
        let mut batch = ffe_render::Batch {
            depth_scale: 1.0,
            ..Default::default()
        };
        let mut point = ground.map(|v| v * 1_000.0);
        for segment in 1..=10 {
            let next = std::array::from_fn(|k| {
                let noise =
                    pcg(strike.key ^ (segment * 71 + k as u32)) as f32 / u32::MAX as f32 - 0.5;
                (ground[k] + up[k] * segment as f32 * 150.0 + noise * 135.0) * 1_000.0
            });
            batch.lines.push(ffe_render::Line {
                positions: [point, next],
                colour: [0.76 * flash, 0.87 * flash, flash, flash.min(1.0)],
                width: pixel * (1.2 + flash),
            });
            point = next;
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
        let rate = if self.snow { 130.0 } else { 310.0 };
        let approach = if self.snow { 1.35 } else { 0.22 };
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
                    let flake = [
                        head[0] + (age * 5.0 + random(5) * 6.0).sin() * unit * 3.0,
                        head[1],
                    ];
                    let radius = ((0.75 + 1.1 * random(5)) * unit).max(0.75);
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
                                [222.0, 234.0, 245.0],
                                0.65 * fade * (1.0 - distance / (radius + 0.5)).clamp(0.0, 1.0),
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
            // Only drops travelling into the canopy survive as a splash at that drop's endpoint.
            if self.snow
                || !self.canopy
                || !(0.0..life).contains(&age)
                || random(4) >= (self.incidence(x, y) / 19.0).min(1.0)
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
        assert_eq!((ice.storm, ice.rain, ice.snow), (1.0, 0.0, 1.0));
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
        assert!(rain(ViewMode::TopTurret, 60.0).is_some());
        assert!(rain(ViewMode::Rear, -60.0).is_some());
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
        assert_ne!(rear, dry, "rear view still sees airborne drops");
        assert_eq!(
            rain(ViewMode::Rear, -60.0).unwrap().incidence(0.5, 0.5),
            0.0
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
}
