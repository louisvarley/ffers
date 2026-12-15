//! Scalable title outlines, tessellated and extruded for the Modern intro.
use super::{fill_outline, normal, planet_dot, Solid};
use ffe_render::{Batch, Image, Projection, Scene, Triangle};
use std::sync::OnceLock;

#[derive(Default)]
struct Outline {
    contours: Vec<Vec<[f32; 2]>>,
}

impl Outline {
    fn push(&mut self, point: [f32; 2]) {
        if let Some(contour) = self.contours.last_mut() {
            if contour.last() != Some(&point) {
                contour.push(point);
            }
        }
    }

    fn last(&self) -> [f32; 2] {
        self.contours
            .last()
            .and_then(|c| c.last())
            .copied()
            .unwrap_or_default()
    }
}

impl ttf_parser::OutlineBuilder for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        self.contours.push(vec![[x, y]]);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.push([x, y]);
    }

    fn quad_to(&mut self, x: f32, y: f32, end_x: f32, end_y: f32) {
        let start = self.last();
        for i in 1..=16 {
            let t = i as f32 / 16.0;
            let u = 1.0 - t;
            self.push(std::array::from_fn(|k| {
                u * u * start[k] + 2.0 * u * t * [x, y][k] + t * t * [end_x, end_y][k]
            }));
        }
    }

    fn curve_to(&mut self, x: f32, y: f32, x2: f32, y2: f32, end_x: f32, end_y: f32) {
        let start = self.last();
        for i in 1..=20 {
            let t = i as f32 / 20.0;
            let u = 1.0 - t;
            self.push(std::array::from_fn(|k| {
                u.powi(3) * start[k]
                    + 3.0 * u * u * t * [x, y][k]
                    + 3.0 * u * t * t * [x2, y2][k]
                    + t.powi(3) * [end_x, end_y][k]
            }));
        }
    }

    fn close(&mut self) {}
}

type Mesh = Vec<([[f32; 3]; 3], f32)>;

fn make_mesh(text: &str, paths: &[&str], arc: bool) -> Option<Mesh> {
    let bytes = paths.iter().find_map(|path| {
        let local = path.strip_prefix("C:/Windows/").and_then(|suffix| {
            std::env::var_os("WINDIR").map(|dir| std::path::PathBuf::from(dir).join(suffix))
        });
        local
            .and_then(|file| std::fs::read(file).ok())
            .or_else(|| std::fs::read(path).ok())
    });
    let font = ttf_parser::Face::parse(
        bytes
            .as_deref()
            .unwrap_or(epaint_default_fonts::UBUNTU_LIGHT),
        0,
    )
    .ok()?;
    let tracking = f32::from(font.units_per_em()) * if arc { 0.045 } else { 0.018 };
    let mut glyphs = Vec::new();
    let mut width = 0.0f32;
    let mut low = f32::INFINITY;
    let mut high = f32::NEG_INFINITY;
    for ch in text.chars() {
        let id = font.glyph_index(ch)?;
        let mut outline = Outline::default();
        if let Some(bounds) = font.outline_glyph(id, &mut outline) {
            low = low.min(f32::from(bounds.y_min));
            high = high.max(f32::from(bounds.y_max));
            glyphs.push((width, outline));
        }
        width += f32::from(font.glyph_hor_advance(id)?) + tracking;
    }
    let mut mesh = Vec::new();
    for (left, outline) in glyphs {
        let mut views = Vec::new();
        let mut loops = Vec::new();
        for mut contour in outline.contours {
            if contour.len() > 1 && contour.first() == contour.last() {
                contour.pop();
            }
            if contour.len() < 3 {
                continue;
            }
            loops.push(contour.len());
            views.extend(contour.into_iter().map(|p| {
                [
                    ((left + p[0]) * 16.0).round() as i32,
                    (p[1] * 16.0).round() as i32,
                    100,
                ]
            }));
        }
        let x = left / width - 0.5;
        let edge = (2.0 * x).abs();
        let place = |p: [i32; 3], z| {
            let x = p[0] as f32 / 16.0 / width - 0.5;
            let y = (p[1] as f32 / 16.0 - low) / (high - low) - 0.5;
            let y = if arc {
                y * (1.0 - 0.30 * edge.powi(2)) + 0.025 * edge
            } else {
                y
            };
            [x, y, z]
        };
        for (points, _) in fill_outline(&views, &loops) {
            mesh.push((points.map(|p| place(p, 0.0)), 0.86));
            mesh.push((points.map(|p| place(p, 1.0)), 0.25));
        }
        let mut offset = 0;
        for count in loops {
            let ring = &views[offset..offset + count];
            offset += count;
            for (&a, &b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
                let (af, bf, ab, bb) = (place(a, 0.0), place(b, 0.0), place(a, 1.0), place(b, 1.0));
                let dx = (bf[0] - af[0]) * width;
                let dy = (bf[1] - af[1]) * (high - low);
                let shade = 0.26 + 0.27 * dx.abs() / dx.hypot(dy).max(0.01);
                mesh.push(([af, bf, bb], shade));
                mesh.push(([af, bb, ab], shade));
            }
        }
    }
    Some(mesh)
}

fn triangles(mesh: &Mesh, place: impl Fn([f32; 3]) -> [f32; 3]) -> Vec<Triangle> {
    mesh.iter()
        .map(|&(corners, shade)| Triangle {
            positions: corners.map(&place),
            colours: corners.map(|[_, y, depth]| {
                let shade = if depth == 0.0 && shade == 0.86 {
                    shade + 0.16 * y
                } else {
                    shade
                };
                [shade * 0.93, shade * 0.97, shade, 1.0]
            }),
            texture: None,
            fire: None,
            normals: None,
        })
        .collect()
}

pub(super) fn banner_scene([width, height]: [usize; 2]) -> Scene {
    static MESH: OnceLock<Option<Mesh>> = OnceLock::new();
    let mesh = MESH.get_or_init(|| {
        make_mesh(
            "FIRST ENCOUNTERS",
            &[
                "C:/Windows/Fonts/impact.ttf",
                "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
                "/System/Library/Fonts/Supplemental/Impact.ttf",
            ],
            true,
        )
    });
    Scene {
        width: width as u32,
        height: height as u32,
        background: Some(Image {
            width: 1,
            height: 1,
            pixels: vec![0x05070b],
        }),
        projection: Projection {
            x_scale: 2000.0 / 320.0,
            y_scale: 2000.0 / 42.0,
            near: 64.0,
            y_offset: 0.0,
        },
        batches: vec![Batch {
            triangles: mesh.as_ref().map_or_else(Vec::new, |mesh| {
                triangles(mesh, |[x, y, depth]| {
                    [
                        x * 306.0 + depth * 1.3,
                        y * 34.0 - depth * 1.2,
                        1000.0 + depth * 10.0,
                    ]
                })
            }),
            ..Batch::default()
        }],
        water: Default::default(),
        shadow_sun: None,
        local_lights: Vec::new(),
        secondary_stars: Vec::new(),
        surface_shadow: None,
        bloom: 0.0,
        time: 0.0,
        sky: None,
        supersample: 1.5,
        maps: Vec::new(),
        palettes: Vec::new(),
        colour_maps: Vec::new(),
    }
}

pub(super) fn animated_credit(model: u32, solids: &[Solid]) -> Option<Vec<Triangle>> {
    static PRESENTS: OnceLock<Option<Mesh>> = OnceLock::new();
    static DAVID: OnceLock<Option<Mesh>> = OnceLock::new();
    let (cache, text) = match model {
        362 => (&PRESENTS, "PRESENTS"),
        363 => (&DAVID, "DAVID BRABEN’S"),
        _ => return None,
    };
    let mesh = cache
        .get_or_init(|| {
            make_mesh(
                text,
                &[
                    "C:/Windows/Fonts/times.ttf",
                    "/usr/share/fonts/truetype/liberation2/LiberationSerif-Regular.ttf",
                    "/System/Library/Fonts/Supplemental/Times New Roman.ttf",
                ],
                false,
            )
        })
        .as_ref()?;
    let (origin, mut axis) = solids
        .iter()
        .filter(|s| s.views.len() >= 3)
        .find_map(|solid| {
            Some((
                solid.views.first()?.map(|v| v as f32),
                normal(&solid.views)?,
            ))
        })?;
    if planet_dot(origin, axis) < 0.0 {
        axis = axis.map(|v| -v);
    }
    let length = axis[0].hypot(axis[2]);
    if length < 0.01 {
        return None;
    }
    let right = [axis[2] / length, 0.0, -axis[0] / length];
    let up = [
        axis[1] * right[2],
        axis[2] * right[0] - axis[0] * right[2],
        -axis[1] * right[0],
    ];
    let mut low = [f32::INFINITY; 2];
    let mut high = [f32::NEG_INFINITY; 2];
    for p in solids
        .iter()
        .filter(|s| s.views.len() >= 3)
        .flat_map(|s| &s.views)
    {
        let p = p.map(|v| v as f32);
        for (i, direction) in [right, up].into_iter().enumerate() {
            let x = planet_dot(p, direction);
            low[i] = low[i].min(x);
            high[i] = high[i].max(x);
        }
    }
    let distance = planet_dot(origin, axis);
    // About two output pixels at the standard 4x window size, even when
    // the title tips almost edge-on. Use a matte face and a recessed edge.
    let thickness = origin[2].max(64.0) * (0.52 / 256.0);
    let mut title = triangles(mesh, |[x, y, depth]| {
        let across = (low[0] + high[0]) * 0.5 + x * (high[0] - low[0]);
        let vertical = (low[1] + high[1]) * 0.5 + y * (high[1] - low[1]);
        std::array::from_fn(|i| {
            right[i] * across + up[i] * vertical + axis[i] * (distance + depth * thickness)
        })
    });
    for (triangle, (_, shade)) in title.iter_mut().zip(mesh) {
        triangle.colours = [if *shade == 0.86 {
            [0.79, 0.80, 0.81, 1.0]
        } else {
            [0.23, 0.24, 0.25, 1.0]
        }; 3];
    }
    Some(title)
}

/// The parts of `triangles` at or above the ground under a building standing at `origin` with
/// `up` its upward axis. The bought and FFED3D buildings reach below their footing, which a
/// depth-tested ground hides; the Elite II intro paints its buildings over the ground, where the
/// buried walls would show and the building seem to hover over its own shadow.
pub(super) fn above_ground(
    triangles: Vec<Triangle>,
    origin: [f32; 3],
    up: [f32; 3],
) -> Vec<Triangle> {
    // The staged ground lies this far under the footing, in the intro's millimetres.
    const SUNK: f32 = 400.0;
    let length = up.iter().map(|v| v * v).sum::<f32>().sqrt();
    if length <= 0.0 {
        return triangles;
    }
    let up = up.map(|v| v / length);
    let height = |p: [f32; 3]| (0..3).map(|k| (p[k] - origin[k]) * up[k]).sum::<f32>() + SUNK;
    let mut out = Vec::with_capacity(triangles.len());
    for triangle in triangles {
        let heights = triangle.positions.map(height);
        if heights.iter().all(|&h| h >= 0.0) {
            out.push(triangle);
            continue;
        }
        // The corners kept, as weights of the three there were.
        let mut kept: Vec<[f32; 3]> = Vec::with_capacity(4);
        for a in 0..3 {
            let b = (a + 1) % 3;
            let corner: [f32; 3] = std::array::from_fn(|k| f32::from(u8::from(k == a)));
            if heights[a] >= 0.0 {
                kept.push(corner);
            }
            if (heights[a] >= 0.0) != (heights[b] >= 0.0) {
                let t = heights[a] / (heights[a] - heights[b]);
                kept.push(std::array::from_fn(|k| {
                    corner[k] * (1.0 - t) + f32::from(u8::from(k == b)) * t
                }));
            }
        }
        for i in 1..kept.len().saturating_sub(1) {
            out.push(part(&triangle, [kept[0], kept[i], kept[i + 1]]));
        }
    }
    out
}

/// The triangle with its corners at these weights of `whole`'s.
fn part(whole: &Triangle, weights: [[f32; 3]; 3]) -> Triangle {
    fn mix<const N: usize>(values: [[f32; N]; 3], w: [f32; 3]) -> [f32; N] {
        std::array::from_fn(|k| (0..3).map(|i| values[i][k] * w[i]).sum())
    }
    let one = |values: [f32; 3], w: [f32; 3]| (0..3).map(|i| values[i] * w[i]).sum::<f32>();
    let mut out = *whole;
    out.positions = weights.map(|w| mix(whole.positions, w));
    out.colours = weights.map(|w| mix(whole.colours, w));
    out.fire = whole.fire.map(|fire| weights.map(|w| mix(fire, w)));
    out.normals = whole
        .normals
        .map(|normals| weights.map(|w| mix(normals, w)));
    if let (Some(texture), Some(old)) = (out.texture.as_mut(), whole.texture.as_ref()) {
        texture.uvs = weights.map(|w| mix(old.uvs, w));
        texture.field = weights.map(|w| one(old.field, w));
        texture.terrain_z = weights.map(|w| one(old.terrain_z, w));
    }
    out
}

#[cfg(test)]
mod ground_tests {
    use super::*;

    #[test]
    fn a_wall_is_cut_off_at_the_ground() {
        // A wall from 4 m below its footing to 4 m above it, as two triangles.
        let at = |x: f32, y: f32| [x, y, 20_000.0];
        let wall: Vec<Triangle> = [
            [
                at(0.0, -4_000.0),
                at(9_000.0, -4_000.0),
                at(9_000.0, 4_000.0),
            ],
            [at(0.0, -4_000.0), at(9_000.0, 4_000.0), at(0.0, 4_000.0)],
        ]
        .into_iter()
        .map(|positions| Triangle {
            positions,
            colours: [[1.0; 4]; 3],
            texture: None,
            fire: None,
            normals: None,
        })
        .collect();
        let cut = above_ground(wall, [0.0, 0.0, 20_000.0], [0.0, 2.0, 0.0]);
        let area: f32 = cut
            .iter()
            .map(|t| {
                let [a, b, c] = t.positions;
                ((b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1])).abs() / 2.0
            })
            .sum();
        assert!(cut.iter().flat_map(|t| t.positions).all(|p| p[1] >= -400.1));
        assert!((area - 9_000.0 * 4_400.0).abs() < 100.0, "{area}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_banner_has_untextured_faces_at_multiple_depths() {
        let scene = banner_scene([640, 84]);
        let triangles = &scene.batches[0].triangles;
        assert!(triangles.len() > 100);
        assert!(triangles.iter().all(|face| face.texture.is_none()));
        assert!(triangles.iter().any(|face| {
            face.positions.iter().any(|p| p[2] > 1000.0)
                && face.positions.iter().any(|p| p[2] == 1000.0)
        }));
    }
}

#[cfg(test)]
#[test]
#[ignore = "Local-only: needs the content cache (FFE_INTRO_CACHE)"]
fn serif_credits_replace_the_original_glyph_quads_with_geometry() {
    let data = std::fs::read(std::env::var_os("FFE_INTRO_CACHE").unwrap()).unwrap();
    let cache = ffe_content::read(&data).unwrap();
    let mut screen = crate::screen::Screen::new(&cache).unwrap();
    let viewer = crate::model_viewer::ModelViewer::new(&cache).unwrap();
    screen.capture = true;
    for animation in [248, 328] {
        screen
            .draw_intro(Some(&viewer), animation << 10, false)
            .unwrap();
        let world = screen.world().unwrap();
        let scene = super::scene(world, None, 640, 316, &mut Default::default(), 0.0);
        let faces: Vec<_> = scene
            .batches
            .iter()
            .flat_map(|batch| &batch.triangles)
            .collect();
        assert!(faces.len() > 100);
        assert!(faces.iter().all(|face| face.texture.is_none()));
    }
}
