//! Modern's glass domes, for starports and colonies alike: a shallow geodesic cap
//! of small triangular panes on a metal ring. The renderer draws each pane's
//! struts, reflections and sun glint (`FaceTexture::dome_glass`). A picture only.

use ffe_render::{Batch, FaceTexture, Triangle};

type V = [f32; 3];

/// The angle from the top at which the cap meets its ring: short of a full
/// half, so the rim stands on the ring at a slope.
const RIM: f32 = 1.36;
/// The most rings of panes from the top to the rim (6 n² panes).
const MOST: u32 = 14;

pub(crate) struct Dome {
    /// The middle of the footing, in view space.
    pub centre: V,
    /// Half-width, height and half-depth, as view-space vectors.
    pub axes: [V; 3],
    /// Rings of panes a dome of this size wants (see [`rings_for`]).
    pub rings: u32,
    /// 0 at night to 1 by day.
    pub daylight: f32,
    /// Towards the star, in view space.
    pub sun: Option<V>,
}

/// Panes keep about one size, so a wider dome has more of them.
pub(crate) fn rings_for(radius_metres: f32) -> u32 {
    ((radius_metres / 5.0).round() as u32).clamp(6, MOST)
}

fn add(a: V, b: V) -> V {
    std::array::from_fn(|k| a[k] + b[k])
}
fn sub(a: V, b: V) -> V {
    std::array::from_fn(|k| a[k] - b[k])
}
fn dot(a: V, b: V) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V, b: V) -> V {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn unit(a: V) -> V {
    let length = dot(a, a).sqrt().max(1.0e-9);
    a.map(|v| v / length)
}

/// The panes as corners in the dome's own units (x and z across -1..1, y up
/// 0..1): ring `k` from the top has `6k` points, so the triangles stay even.
fn cap(rings: u32) -> Vec<[V; 3]> {
    let point = |ring: u32, at: u32| -> V {
        if ring == 0 {
            return [0.0, 1.0, 0.0];
        }
        let down = RIM * ring as f32 / rings as f32;
        let round = std::f32::consts::TAU * (at % (6 * ring)) as f32 / (6 * ring) as f32;
        let out = down.sin() / RIM.sin();
        [
            out * round.cos(),
            (down.cos() - RIM.cos()) / (1.0 - RIM.cos()),
            out * round.sin(),
        ]
    };
    let mut faces = Vec::with_capacity((6 * rings * rings) as usize);
    for ring in 1..=rings {
        for sector in 0..6 {
            for j in 0..ring {
                let [a, b] = [0, 1].map(|n| point(ring, sector * ring + j + n));
                let inner = sector * (ring - 1) + j;
                let c = point(ring - 1, inner);
                faces.push([a, b, c]);
                if j + 1 < ring {
                    faces.push([c, b, point(ring - 1, inner + 1)]);
                }
            }
        }
    }
    faces
}

pub(crate) fn draw(dome: &Dome, batch: &mut Batch) {
    let [across, up, deep] = dome.axes;
    let place = |p: V| -> V {
        std::array::from_fn(|k| dome.centre[k] + across[k] * p[0] + up[k] * p[1] + deep[k] * p[2])
    };
    let day = dome.daylight.clamp(0.0, 1.0);
    let night = 1.0 - day;
    // Far off, fewer panes: finer ones would only shimmer.
    let radius = dot(across, across).sqrt();
    let projected = 256.0 * radius / dot(dome.centre, dome.centre).sqrt().max(radius);
    let rings = dome.rings.min((projected / 3.0) as u32).clamp(4, MOST);
    let upward = unit(up);
    // The light from inside, which the shader puts behind the glass after dark.
    let glow = [1.0, 0.68, 0.34].map(|v: f32| v * night);
    for (pane, face) in cap(rings).into_iter().enumerate() {
        let positions = face.map(place);
        let [a, b, c] = positions;
        let middle: V = std::array::from_fn(|k| (a[k] + b[k] + c[k]) / 3.0);
        let mut normal = cross(sub(b, a), sub(c, a));
        if dot(normal, sub(middle, dome.centre)) < 0.0 {
            normal = normal.map(|v| -v);
        }
        if dot(normal, middle) >= 0.0 {
            continue;
        }
        let seed = (pane % 997) as u16;
        batch.translucent_faces.push(Triangle {
            positions,
            colours: [[glow[0], glow[1], glow[2], day]; 3],
            texture: Some(FaceTexture::dome_glass(
                [[1.0, 0.0], [0.0, 1.0], [0.0, 0.0]],
                seed,
            )),
            fire: None,
            normals: Some([upward; 3]),
        });
    }
    ring(dome, 6 * rings, &place, batch);
}

/// The metal ring the glass stands on, with a row of lamps.
fn ring(dome: &Dome, sides: u32, place: &impl Fn(V) -> V, batch: &mut Batch) {
    let day = dome.daylight.clamp(0.0, 1.0);
    let night = 1.0 - day;
    let mut band = |corners: [V; 4], outward: V, base: V| {
        let centre: V = std::array::from_fn(|k| corners.iter().map(|c| c[k]).sum::<f32>() * 0.25);
        let normal = unit(outward);
        if dot(normal, centre) >= 0.0 {
            return;
        }
        let sun = dome.sun.map_or(0.0, |sun| dot(normal, sun).max(0.0));
        let light = 0.10 + day * (0.28 + 0.75 * sun);
        let colour = [base[0] * light, base[1] * light, base[2] * light, 1.0];
        for [i, j, k] in [[0, 1, 2], [0, 2, 3]] {
            batch.triangles.push(Triangle {
                positions: [corners[i], corners[j], corners[k]],
                colours: [colour; 3],
                texture: None,
                fire: None,
                normals: None,
            });
        }
    };
    const METAL: V = [0.46, 0.43, 0.39];
    const DARK: V = [0.20, 0.19, 0.18];
    let at = |side: u32, out: f32, height: f32| -> V {
        let round = std::f32::consts::TAU * side as f32 / sides as f32;
        place([out * round.cos(), height, out * round.sin()])
    };
    let mut lamps = Vec::new();
    for side in 0..sides {
        let next = side + 1;
        let outward = sub(at(side, 1.0, 0.0), dome.centre);
        let outward = add(outward, sub(at(next, 1.0, 0.0), dome.centre));
        // The wall, a darker step under it and the lip on top.
        for (out, low, high, base) in [(1.035, -0.035, 0.040, METAL), (1.055, -0.09, -0.035, DARK)]
        {
            band(
                [
                    at(side, out, low),
                    at(next, out, low),
                    at(next, out, high),
                    at(side, out, high),
                ],
                outward,
                base,
            );
        }
        band(
            [
                at(side, 1.035, 0.040),
                at(next, 1.035, 0.040),
                at(next, 0.995, 0.012),
                at(side, 0.995, 0.012),
            ],
            dome.axes[1],
            METAL,
        );
        if side % 3 == 0 && dot(unit(outward), at(side, 1.04, 0.0)) < 0.0 {
            let along = |t: f32, height: f32| -> V {
                let (a, b) = (at(side, 1.04, height), at(next, 1.04, height));
                std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t)
            };
            lamps.push([
                along(0.35, -0.012),
                along(0.65, -0.012),
                along(0.65, 0.012),
                along(0.35, 0.012),
            ]);
        }
    }
    let power = 0.35 + 1.9 * night;
    for corners in lamps {
        for [i, j, k] in [[0, 1, 2], [0, 2, 3]] {
            batch.translucent_faces.push(Triangle {
                positions: [corners[i], corners[j], corners[k]],
                colours: [[power, 0.62 * power, 0.22 * power, 1.0]; 3],
                texture: Some(FaceTexture::window_light()),
                fire: None,
                normals: None,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_panes_cover_the_cap_evenly_from_the_top_to_the_rim() {
        for rings in [4, 9, 14] {
            let faces = cap(rings);
            assert_eq!(faces.len(), (6 * rings * rings) as usize);
            let corners = faces.iter().flatten();
            assert!(corners.clone().all(|p| (-1.0e-5..=1.00001).contains(&p[1])));
            assert!(corners.clone().any(|p| p[1] > 0.9999));
            let rim = corners.filter(|p| p[1] < 1.0e-5);
            assert!(rim
                .map(|p| p[0].hypot(p[2]))
                .all(|r| (r - 1.0).abs() < 1.0e-4));
        }
    }

    #[test]
    fn a_wider_dome_has_more_panes_and_only_those_facing_the_eye_are_drawn() {
        assert!(rings_for(65.0) > rings_for(16.0));
        let mut batch = Batch::default();
        draw(
            &Dome {
                centre: [0.0, -3.0, 10.0],
                axes: [[2.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 2.0]],
                rings: 10,
                daylight: 1.0,
                sun: None,
            },
            &mut batch,
        );
        let glass = batch
            .translucent_faces
            .iter()
            .filter(|face| face.normals.is_some())
            .count();
        assert!(glass > 200 && glass < 600, "{glass}");
        assert!(!batch.triangles.is_empty());
    }
}
