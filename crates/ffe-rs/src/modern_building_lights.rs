//! Model-local lighting for outdoor starport buildings.

use ffe_convert::xfile::Model;
use ffe_render::{Batch, ColourMap, FaceTexture, LocalLight, Sprite, Triangle};

type Point = [f32; 3];

#[derive(Default)]
pub struct BuildingLights {
    windows: Vec<Window>,
    entrance: Option<[Point; 2]>,
    roof: Option<Point>,
    ground: f32,
    window_area: f32,
}

struct Window {
    corners: [Point; 4],
    normal: Point,
}

fn dot(a: Point, b: Point) -> f32 {
    a.into_iter().zip(b).map(|(a, b)| a * b).sum()
}

fn sub(a: Point, b: Point) -> Point {
    std::array::from_fn(|k| a[k] - b[k])
}

fn cross(a: Point, b: Point) -> Point {
    std::array::from_fn(|k| a[(k + 1) % 3] * b[(k + 2) % 3] - a[(k + 2) % 3] * b[(k + 1) % 3])
}

fn random(mut key: u32) -> f32 {
    key ^= key >> 16;
    key = key.wrapping_mul(0x7feb352d);
    key ^= key >> 15;
    key = key.wrapping_mul(0x846ca68b);
    key ^= key >> 16;
    (key >> 8) as f32 / 16_777_216.0
}

/// Keep existing lit strips and holes in the diffuse artwork.
fn preserve_skin(skin: &ColourMap, uv: [f32; 2]) -> bool {
    let x = (uv[0].rem_euclid(1.0) * skin.width as f32) as usize;
    let y = (uv[1].rem_euclid(1.0) * skin.height as f32) as usize;
    let pixel = (y * skin.width as usize + x) * 4;
    skin.rgba.get(pixel..pixel + 4).is_some_and(|pixel| {
        pixel[3] < 248
            || (pixel[0].min(pixel[1]) > 143
                && pixel[0].min(pixel[1]).saturating_sub(pixel[2]) > 32)
    })
}

fn beacon_flash(time: f32, phase_offset: f32) -> f32 {
    let phase = (time / 1.8 + phase_offset).rem_euclid(1.0);
    (1.0 - (phase - 0.12).abs() / 0.12).clamp(0.0, 1.0).powi(2)
}

impl BuildingLights {
    /// A pair of exterior fixtures at an entrance, in model-local metres.
    #[allow(dead_code)] // No building places these yet.
    pub(crate) fn entrance(positions: [Point; 2]) -> Self {
        Self {
            entrance: Some(positions),
            ..Self::default()
        }
    }

    /// Layout is cached in metres along the model axes. The exterior model's Y
    /// axis is vertical, as it is for the landing pad and landscaping.
    pub fn new(
        mesh: &Model,
        scale: Point,
        offset: Point,
        skin: Option<&ColourMap>,
        authored_windows: bool,
    ) -> Self {
        let metres =
            |point: Point| std::array::from_fn(|k| (point[k] * scale[k] + offset[k]) * 10.0);
        let mut low = [f32::INFINITY; 3];
        let mut high = [f32::NEG_INFINITY; 3];
        for p in mesh
            .triangles
            .iter()
            .flat_map(|face| face.positions)
            .map(metres)
        {
            for k in 0..3 {
                low[k] = low[k].min(p[k]);
                high[k] = high[k].max(p[k]);
            }
        }
        let ground = low[1];
        let span = sub(high, low);
        let column_step = (span[0].max(span[2]) / 20.0).clamp(5.2, 15.0);
        let floor_step = (span[1] / 28.0).clamp(4.2, 15.0);
        let centre = std::array::from_fn(|k| (low[k] + high[k]) * 0.5);
        let mut layout = Self {
            ground,
            window_area: column_step * 0.316 * floor_step * 0.28,
            ..Self::default()
        };
        for face in &mesh.triangles {
            if face
                .material
                .and_then(|i| mesh.materials.get(i))
                .is_some_and(|m| m.colour[3] < 0.98)
            {
                continue;
            }
            let points = face.positions.map(metres);
            for mut p in points {
                if p[1] - ground >= 24.0 && layout.roof.is_none_or(|r| p[1] + 0.9 > r[1]) {
                    p[1] += 0.9;
                    layout.roof = Some(p);
                }
            }
            if authored_windows {
                continue;
            }
            let [a, b, c] = points;
            let normal = cross(sub(b, a), sub(c, a));
            let length = dot(normal, normal).sqrt();
            if length < 24.0 || normal[1].abs() > 0.18 * length {
                continue;
            }
            let side = if dot(normal, sub(a, centre)) < 0.0 {
                -1.0
            } else {
                1.0
            };
            let normal = normal.map(|n| n * side / length);
            let tangent = [normal[2], 0.0, -normal[0]];
            let tangent = tangent.map(|t| t / dot(tangent, tangent).sqrt());
            let columns = points.map(|p| dot(p, tangent));
            let heights = points.map(|p| p[1]);
            let u = [columns[1] - columns[0], heights[1] - heights[0]];
            let v = [columns[2] - columns[0], heights[2] - heights[0]];
            let area = u[0] * v[1] - u[1] * v[0];
            let weights = |x: f32, y: f32| {
                let x = x - columns[0];
                let y = y - heights[0];
                let b = (x * v[1] - y * v[0]) / area;
                let c = (u[0] * y - u[1] * x) / area;
                [1.0 - b - c, b, c]
            };
            let start_column =
                (columns.into_iter().fold(f32::INFINITY, f32::min) / column_step).ceil() as i32;
            let end_column = (columns.into_iter().fold(f32::NEG_INFINITY, f32::max) / column_step)
                .floor() as i32;
            let low = heights.into_iter().fold(f32::INFINITY, f32::min);
            let start_floor = ((low - ground).max(2.2) / floor_step).ceil() as i32;
            let end_floor = ((heights.into_iter().fold(f32::NEG_INFINITY, f32::max) - ground)
                / floor_step)
                .floor() as i32;
            for floor in start_floor..=end_floor.min(start_floor.saturating_add(120)) {
                for column in start_column..=end_column.min(start_column.saturating_add(160)) {
                    let x = column as f32 * column_step;
                    let y = ground + floor as f32 * floor_step;
                    let corners =
                        [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)].map(|(dx, dy)| {
                            weights(x + dx * column_step * 0.158, y + dy * floor_step * 0.14)
                        });
                    if corners.iter().flatten().any(|&w| w < -0.001) {
                        continue;
                    }
                    if skin.zip(face.uvs).is_some_and(|(skin, uvs)| {
                        let w = weights(x, y);
                        preserve_skin(
                            skin,
                            std::array::from_fn(|k| (0..3).map(|i| w[i] * uvs[i][k]).sum()),
                        )
                    }) {
                        continue;
                    }
                    layout.windows.push(Window {
                        corners: corners.map(|w| {
                            std::array::from_fn(|k| (0..3).map(|i| w[i] * points[i][k]).sum())
                        }),
                        normal,
                    });
                }
            }
        }
        let stride = layout.windows.len().div_ceil(384);
        if stride > 1 {
            layout.windows = layout.windows.into_iter().step_by(stride).collect();
        }
        layout
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &self,
        batch: &mut Batch,
        lamps: &mut Vec<LocalLight>,
        origin: Point,
        rows: [Point; 3],
        seed: u32,
        night: f32,
        time: f32,
    ) {
        let rotate =
            |p: Point| std::array::from_fn(|k| (0..3).map(|i| p[i] * rows[i][k]).sum::<f32>());
        let point = |p: Point| {
            let v = rotate(p);
            std::array::from_fn(|k| origin[k] + v[k] * 1000.0)
        };
        if let Some(entrance) = self.entrance {
            let colour = [1.75, 1.35, 0.94].map(|channel| channel * (0.19 + 0.81 * night));
            for position in entrance.map(point) {
                let distance = dot(position, position).sqrt();
                if distance < 150_000.0 && night > 0.0 {
                    lamps.push(LocalLight {
                        position,
                        radius: 28_000.0,
                        colour: colour.map(|channel| channel * night),
                        direction: Some(rotate([0.0, -1.0, 0.0])),
                    });
                }
                if position[2] >= 64.0 && distance < 4_000_000.0 {
                    let size = (190_000.0 / distance).clamp(0.8, 5.0);
                    batch.sprites.push(Sprite {
                        position,
                        size,
                        colour,
                        halo_size: size * 2.2,
                        halo: colour.map(|channel| channel * night * 0.28),
                        depth_test_at_source: true,
                        ..Sprite::default()
                    });
                }
            }
            return;
        }
        if let Some(roof) = self.roof {
            let position = point(roof);
            let distance = dot(position, position).sqrt();
            let flash = beacon_flash(time, random(seed));
            let strength = flash * (0.50 + 0.95 * night) * (1.0 - distance / 7_500_000.0);
            if position[2] >= 64.0 && strength >= 0.015 {
                let size = (2.0 + 900_000.0 / distance).clamp(2.0, 5.0);
                batch.sprites.push(Sprite {
                    position,
                    size,
                    colour: [2.9, 0.09, 0.04].map(|c| c * strength),
                    halo_size: size * 4.5,
                    halo: [0.65, 0.017, 0.01].map(|c| c * strength),
                    depth_test_at_source: true,
                    ..Sprite::default()
                });
            }
        }
        let distance_squared = dot(origin, origin);
        if night <= 0.0 || distance_squared > 4_000_000.0_f32.powi(2) {
            return;
        }
        let spill = distance_squared < 900_000.0_f32.powi(2);
        let aperture = self.window_area.sqrt();
        let mut facades: [Option<(f32, LocalLight)>; 4] = [None; 4];
        for (i, window) in self.windows.iter().enumerate() {
            let key = seed ^ (i as u32).wrapping_mul(0x9e3779b9);
            let threshold = 0.14 + 1.26 * random(key);
            let power = ((night - threshold) * 3.7).clamp(0.0, 1.0);
            if power <= 0.0 {
                continue;
            }
            let warm = random(key ^ 0xe3732333);
            let colour = [1.35 - 0.36 * warm, 0.77 + 0.11 * warm, 0.36 + 0.56 * warm];
            let normal = rotate(window.normal);
            let centre =
                std::array::from_fn(|k| (window.corners[0][k] + window.corners[2][k]) * 0.5);
            let floor = centre[1] - self.ground;
            if spill && floor < 28.0 {
                let axis = if window.normal[0].abs() > window.normal[2].abs() {
                    0
                } else {
                    2
                };
                let face = axis + usize::from(window.normal[axis] > 0.0);
                let score = power / (floor + 5.0);
                if facades[face].is_none_or(|(previous, _)| score > previous) {
                    let position = point(centre);
                    facades[face] = Some((
                        score,
                        LocalLight {
                            position: std::array::from_fn(|k| position[k] + normal[k] * 400.0),
                            radius: (19_000.0 + aperture * 9_000.0).min(60_000.0),
                            colour: colour.map(|c| c * power * (0.6 + aperture * 0.55)),
                            direction: Some(normal),
                        },
                    ));
                }
            }
            let mut corners = window.corners.map(point);
            let [x, y, z] = corners[0];
            if z < 64.0 || x.abs() > 0.72 * z || y.abs() > 0.6 * z {
                continue;
            }
            let facing = dot(normal, corners[0]);
            if facing.abs() < z * 0.10 {
                continue;
            }
            for corner in &mut corners {
                for k in 0..3 {
                    corner[k] -= normal[k] * facing.signum() * 40.0;
                }
            }
            let [r, g, b] = colour;
            for triangle in [[0, 1, 2], [0, 2, 3]] {
                batch.translucent_faces.push(Triangle {
                    positions: triangle.map(|j| corners[j]),
                    colours: [[r, g, b, power]; 3],
                    texture: Some(FaceTexture::window_light()),
                    fire: None,
                    normals: None,
                });
            }
        }
        lamps.extend(facades.into_iter().flatten().map(|(_, light)| light));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lights_stay_on_the_mesh_and_only_windows_follow_daylight() {
        let mesh = ffe_convert::xfile::read(
            b"xof 0303txt 0032
Mesh Building {
    4; 0;0;0;, 3;0;0;, 3;4;0;, 0;4;0;;
    1; 4;0,1,2,3;;
}",
        )
        .unwrap();
        let layout = BuildingLights::new(&mesh, [1.0; 3], [0.0; 3], None, false);
        assert!(!layout.windows.is_empty());
        assert!((layout.roof.unwrap()[1] - 40.9).abs() < 0.01);
        for window in &layout.windows {
            assert!(window
                .corners
                .iter()
                .all(|&[x, y, z]| (0.0..=30.0).contains(&x)
                    && (0.0..=40.0).contains(&y)
                    && z == 0.0));
        }
        let rows = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let origin = [0.0, 0.0, 100_000.0];
        let peak = 0.12 * 1.8;
        let mut day = Batch::default();
        let mut night = Batch::default();
        let mut lamps = Vec::new();
        layout.draw(&mut day, &mut lamps, origin, rows, 0, 0.0, peak);
        assert!(lamps.is_empty());
        layout.draw(&mut night, &mut lamps, origin, rows, 0, 1.0, peak);
        assert!(lamps.iter().any(|lamp| lamp.direction.is_some()));
        assert!(day.translucent_faces.is_empty());
        assert!(!night.translucent_faces.is_empty());
        assert_eq!(day.sprites[0].position, night.sprites[0].position);
        assert!(night.sprites[0].colour[0] > day.sprites[0].colour[0]);
        assert_eq!(beacon_flash(0.9, 0.0), 0.0);
        assert!((beacon_flash(peak + 1.8, 0.0) - 1.0).abs() < 0.001);
        let authored = BuildingLights::new(&mesh, [1.0; 3], [0.0; 3], None, true);
        assert!(authored.windows.is_empty());
        assert_eq!(authored.roof, layout.roof);
    }
}
