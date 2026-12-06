//! Radial optical profiles for the original game's ring systems.

use crate::modern_terrain::OrbitalBody;
use ffe_render::{ColourMap, FaceTexture, RingShadow, Triangle};
use std::sync::OnceLock;

#[derive(Clone, Copy)]
enum Profile {
    Dust,
    Narrow,
    Icy,
}

impl Profile {
    fn map(self) -> ColourMap {
        static MAPS: OnceLock<[ColourMap; 3]> = OnceLock::new();
        MAPS.get_or_init(|| [Self::Dust, Self::Narrow, Self::Icy].map(Self::build))[self as usize]
            .clone()
    }

    fn build(self) -> ColourMap {
        let width = ffe_render::MAP_SIZE;
        let mut rgba = Vec::with_capacity(width as usize * 4);
        for texel in 0..width {
            let mut sum = [0.0; 4];
            for sample in 0..8 {
                let radius =
                    1.0 + 2.0 * (texel as f32 + (sample as f32 + 0.5) / 8.0) / width as f32;
                let (colour, opacity) = self.sample(radius);
                for k in 0..3 {
                    sum[k] += colour[k] * opacity;
                }
                sum[3] += opacity;
            }
            let opacity = sum[3];
            rgba.extend(
                sum[..3]
                    .iter()
                    .map(|channel| (255.0 * channel / opacity.max(0.0001)).round() as u8),
            );
            rgba.push((255.0 * opacity / 8.0).round() as u8);
        }
        ColourMap {
            id: (16 << 40) + self as u64,
            width,
            height: 1,
            rgba: rgba.into(),
        }
    }

    fn sample(self, radius: f32) -> ([f32; 3], f32) {
        let in_band = |low, high| (low..high).contains(&radius);
        let ice = [0.88, 0.84, 0.77];
        let dust = [0.71, 0.60, 0.49];
        let strands = 0.75
            + 0.13 * (radius * 468.0).sin()
            + 0.08 * (radius * 1073.0).sin()
            + 0.04 * (radius * 1780.0).sin();
        match self {
            Self::Dust => (
                dust,
                match radius {
                    r if (1.71..1.81).contains(&r) => 0.49 * strands,
                    r if (1.50..2.94).contains(&r) => 0.055 * strands,
                    _ => 0.0,
                },
            ),
            Self::Narrow => {
                // Continue the fine-banded sheets to the two outer ringlets,
                // with wider divisions near the outside of the system.
                let (brightness, opacity) = match radius {
                    _ if in_band(1.49, 1.58) => (0.75, 0.63),
                    _ if in_band(1.59, 1.72) => (0.96, 0.94),
                    _ if in_band(1.72, 1.80) => (0.82, 0.86),
                    _ if in_band(1.82, 1.91) => (0.91, 0.92),
                    _ if in_band(1.92, 2.07) => (0.79, 0.80),
                    _ if in_band(2.08, 2.24) => (0.90, 0.87),
                    _ if in_band(2.26, 2.41) => (0.77, 0.77),
                    _ if in_band(2.42, 2.51) => (0.85, 0.81),
                    _ if in_band(2.54, 2.67) => (0.92, 0.88),
                    _ if in_band(2.69, 2.75) => (0.76, 0.71),
                    _ if in_band(2.77, 2.83) => (0.88, 0.81),
                    _ => (0.0, 0.0),
                };
                let grain = 0.83 + 0.10 * (radius * 219.0).sin() + 0.07 * (radius * 608.0).sin();
                ([brightness * grain; 3], opacity * (0.66 + 0.34 * strands))
            }
            Self::Icy => {
                // Saturn's main ring boundaries in equatorial radii. Fine
                // banding is procedural and the narrow F ring is emphasised.
                let (colour, opacity) = match radius {
                    _ if in_band(1.110, 1.236) => (dust, 0.04),
                    _ if in_band(1.239, 1.526) => (dust, 0.27),
                    _ if in_band(1.526, 1.950) => (ice, 0.89),
                    _ if in_band(1.976, 1.983) => (ice, 0.17),
                    _ if in_band(2.214, 2.219) || in_band(2.265, 2.266) => (ice, 0.015),
                    _ if in_band(2.030, 2.270) => (ice.map(|c| c * 0.92), 0.64),
                    _ if in_band(2.316, 2.327) => (ice, 0.48),
                    _ if in_band(2.754, 2.874) => (dust, 0.045),
                    _ => (ice, 0.0),
                };
                (colour, opacity * strands)
            }
        }
    }
}

pub(crate) fn draw(
    body: OrbitalBody,
    model: u32,
    stellar_tint: [f32; 3],
    maps: &mut Vec<ColourMap>,
) -> Option<([Triangle; 2], RingShadow)> {
    let [x, z] = body.ring_axes?;
    let x = x.map(|v| v as f32);
    let z = z.map(|v| v as f32);
    let normal: [f32; 3] =
        std::array::from_fn(|k| x[(k + 1) % 3] * z[(k + 2) % 3] - x[(k + 2) % 3] * z[(k + 1) % 3]);
    let dot = |a: [f32; 3], b: [f32; 3]| a.into_iter().zip(b).map(|(a, b)| a * b).sum::<f32>();
    let length = dot(normal, normal).sqrt();
    if length < 0.5 {
        return None;
    }
    let normal = normal.map(|v| v / length);
    let profile = match ((body.seed >> 14) & 3, model) {
        (_, 135) | (2, _) => Profile::Narrow,
        (1, _) => Profile::Dust,
        _ => Profile::Icy,
    };
    let map = profile.map();
    let layer = maps
        .iter()
        .position(|other| other.id == map.id)
        .unwrap_or_else(|| {
            maps.push(map);
            maps.len() - 1
        }) as u32;
    let light = 0.56 + 0.44 * dot(normal, body.light).abs().sqrt();
    // Keep bright ring material bright while borrowing the planet's hue.
    let peak = f32::from(body.colour.into_iter().max().unwrap_or(1)).max(1.0);
    let [r, g, b] = std::array::from_fn(|k| {
        let tint = 0.60 + 0.40 * f32::from(body.colour[k]) / peak;
        stellar_tint[k] * tint * light
    });
    let corners = [[-3.0, -3.0], [3.0, -3.0], [3.0, 3.0], [-3.0, 3.0]];
    let faces = [[0, 1, 2], [0, 2, 3]].map(|indices| {
        let uv = indices.map(|index| corners[index]);
        let points = uv.map(|[u, v]| std::array::from_fn(|k| u * x[k] + v * z[k]));
        Triangle {
            positions: points.map(|point| {
                std::array::from_fn(|k| (body.centre[k] + body.radius * f64::from(point[k])) as f32)
            }),
            colours: [[r, g, b, 1.0]; 3],
            texture: Some(FaceTexture::planet_ring(
                uv,
                layer,
                points.map(|point| dot(point, body.light)),
            )),
            fire: None,
            normals: Some([normal; 3]),
        }
    });
    Some((
        faces,
        RingShadow {
            normal,
            profile: layer,
        },
    ))
}
