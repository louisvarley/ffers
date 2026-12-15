//! Local weather sampled from the same planet-fixed cloud field as the sky.

use crate::model_viewer::Shell;
use crate::modern_world::pcg;

pub(crate) fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a.into_iter().zip(b).map(|(a, b)| a * b).sum()
}

pub(crate) fn up(shell: &Shell) -> ([f32; 3], f32) {
    let centre = shell.centre.map(|v| v as f32);
    let distance = dot(centre, centre).sqrt();
    (centre.map(|v| -v / distance.max(1.0)), distance)
}

pub(crate) fn smooth(low: f32, high: f32, value: f32) -> f32 {
    let t = ((value - low) / (high - low)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn noise(point: [f32; 3]) -> f32 {
    let floor = point.map(f32::floor);
    let cell = floor.map(|v| v as i32);
    let weight: [f32; 3] = std::array::from_fn(|k| smooth(0.0, 1.0, point[k] - floor[k]));
    let mut value = 0.0;
    for corner in 0..8 {
        let [x, y, z] = std::array::from_fn(|k| (cell[k] + ((corner >> k) & 1)) as u32);
        let blend: f32 = (0..3)
            .map(|k| {
                if corner & (1 << k) != 0 {
                    weight[k]
                } else {
                    1.0 - weight[k]
                }
            })
            .product();
        value += blend * (pcg(x ^ pcg(y ^ pcg(z))) as f32 / u32::MAX as f32);
    }
    value
}

/// Match cloud_amount in the atmosphere shader so showers occur under the visible fronts.
pub(crate) fn cloud_cover(clouds: &ffe_render::Clouds, up: [f32; 3]) -> f32 {
    if clouds.coverage <= 0.0 {
        return 0.0;
    }
    let [x, y, z] = clouds.rows.map(|axis| dot(axis, up));
    let (sin, cos) = clouds.phase.sin_cos();
    let drift = [cos, 0.28 * sin, sin];
    let (wind_sin, wind_cos) = (y * 1.3 + 0.36 * (y * 12.0 + clouds.phase).sin()).sin_cos();
    let flow = [x * wind_cos - z * wind_sin, y, z * wind_cos + x * wind_sin];
    let q: [f32; 3] = std::array::from_fn(|k| flow[k] * 15.0 + clouds.seed + drift[k]);
    let cover = 0.52 * noise(q.map(|v| v * 0.43))
        + 0.27 * noise(std::array::from_fn(|k| q[k] * 2.0 - drift[k]))
        + 0.14 * noise(q.map(|v| v * 6.3))
        + 0.07 * noise(std::array::from_fn(|k| q[k] * 18.0 + drift[k]));
    let threshold = 0.80 - clouds.coverage * 0.58;
    smooth(threshold, threshold + 0.17, cover).max(smooth(0.81, 0.93, clouds.coverage) * 0.88)
}

pub(crate) fn fog_density(weather: &ffe_render::Clouds) -> f32 {
    1.0 + weather.mist * 2.6 + weather.storm * 0.28
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Strike {
    pub key: u32,
    pub age: f32,
    pub distance: f32,
}

impl Strike {
    pub fn flash(&self) -> f32 {
        let pulse = |start: f32, strength: f32| {
            let age = self.age - start;
            if age >= 0.0 {
                strength * (-age / 0.047).exp()
            } else {
                0.0
            }
        };
        pulse(0.0, 0.86) + pulse(0.13, 0.48)
    }

    pub fn thunder(&self) -> Option<(u32, u8)> {
        let since_arrival = self.age - self.distance / 343.0;
        (0.0..0.65).contains(&since_arrival).then(|| {
            // Closer thunder is much louder; even a strike kilometres off is
            // heard, and none is ever silent.
            let level = (110.0 / (1.0 + self.distance / 2_500.0)).clamp(8.0, 100.0) as u8;
            (self.key, level)
        })
    }
}

pub(crate) fn strike(
    clouds: &ffe_render::Clouds,
    seconds: f64,
    cover: f32,
    polluted: bool,
) -> Option<Strike> {
    let intensity = clouds.storm * cover;
    if intensity < 0.35 {
        return None;
    }
    let period = if polluted { 7.0 } else { 18.0 };
    let slot = (seconds / period).floor() as u64;
    for slot in [slot, slot.saturating_sub(1)] {
        let key = pcg(clouds.seed.to_bits() ^ slot as u32);
        let random = |salt| pcg(key ^ salt) as f32 / u32::MAX as f32;
        if random(0) > intensity {
            continue;
        }
        let (jitter, near, spread) = if polluted {
            (2.5, 300.0, 1_400.0)
        } else {
            (8.0, 500.0, 2_400.0)
        };
        let age = (seconds - slot as f64 * period - f64::from(random(1) * jitter + 0.4)) as f32;
        let distance = near + random(2) * spread;
        if (0.0..distance / 343.0 + 0.65).contains(&age) {
            return Some(Strike { key, age, distance });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thunder_follows_the_flash_by_the_strikes_travel_time() {
        let mut strike = Strike {
            key: 12,
            age: 0.01,
            distance: 1_029.0,
        };
        assert!(strike.flash() > 0.5);
        assert!(strike.thunder().is_none());
        strike.age = 2.99;
        assert!(strike.thunder().is_none());
        strike.age = 3.01;
        assert_eq!(strike.thunder().unwrap().0, strike.key);
        assert!(strike.flash() < 0.001);
        strike.age = 3.66;
        assert!(strike.thunder().is_none());
    }

    #[test]
    fn closer_thunder_is_louder() {
        let at = |distance: f32| Strike {
            key: 1,
            age: distance / 343.0 + 0.01,
            distance,
        };
        let near = at(400.0).thunder().expect("near thunder").1;
        let far = at(2_800.0).thunder().expect("far thunder").1;
        assert!(near > far, "{near} against {far}");
        assert!(far > 0, "a strike kilometres off is still heard");
    }
}
