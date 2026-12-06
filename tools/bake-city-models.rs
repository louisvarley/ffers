//! Bake the base kit's pieces for the settlements. `tools/bake-city-packs.cjs`
//! builds and runs this from the repository root, giving it the directory of
//! piece OBJs and their colour map.
use std::collections::HashSet;
use std::fs;
use std::path::Path;

type Point = [f32; 3];
#[derive(Clone, Copy)]
struct Face {
    points: [Point; 3],
    uv: [[f32; 2]; 3],
}
const NEAR_TRIANGLES: usize = 3_000;
const DISTANT_TRIANGLES: usize = 200;

/// A piece's atlas, which the renderer reads as one 512 by 512 map: the top
/// half is its four sides, `COLUMN` wide each, the bottom half the view from
/// above.
const SIDE: usize = 512;
const COLUMN: usize = SIDE / 4;
const FACADE: usize = SIDE / 2;
/// Samples per texel along each axis.
const SAMPLES: usize = 2;
/// The kit's maps are very dark beside the starport's own art: values are
/// raised to this power to lift them.
const LIFT: f32 = 0.68;

fn obj_index(raw: &str, len: usize) -> Option<usize> {
    let value = raw.parse::<usize>().ok()?;
    value.checked_sub(1).filter(|&index| index < len)
}

/// One of the pieces the Node script wrote: `v`, `vt` and triangle `f` lines.
fn load(path: &Path) -> Result<Vec<Face>, String> {
    let obj = fs::read_to_string(path).map_err(|e| e.to_string())?;
    let mut points: Vec<Point> = Vec::new();
    let mut coordinates: Vec<[f32; 2]> = Vec::new();
    let mut faces = Vec::new();
    for line in obj.lines() {
        let mut words = line.split_whitespace();
        let kind = words.next();
        let numbers = || {
            line.split_whitespace()
                .skip(1)
                .map(|word| word.parse::<f32>().map_err(|e| e.to_string()))
                .collect::<Result<Vec<_>, _>>()
        };
        match kind {
            Some("v") => points.push(numbers()?.try_into().map_err(|_| "invalid vertex")?),
            Some("vt") => {
                coordinates.push(numbers()?.try_into().map_err(|_| "invalid texture vertex")?)
            }
            Some("f") => {
                let corners = words
                    .map(|word| {
                        let (point, uv) = word.split_once('/')?;
                        Some((
                            points[obj_index(point, points.len())?],
                            coordinates[obj_index(uv, coordinates.len())?],
                        ))
                    })
                    .collect::<Option<Vec<_>>>()
                    .ok_or("invalid face")?;
                let [a, b, c]: [_; 3] = corners.try_into().map_err(|_| "not a triangle")?;
                faces.push(Face {
                    points: [a.0, b.0, c.0],
                    uv: [a.1, b.1, c.1],
                });
            }
            _ => {}
        }
    }
    if faces.is_empty() {
        return Err("no faces".into());
    }
    Ok(faces)
}

fn bounds(faces: &[Face]) -> (Point, Point) {
    let mut low = [f32::INFINITY; 3];
    let mut high = [f32::NEG_INFINITY; 3];
    for p in faces.iter().flat_map(|face| face.points) {
        for k in 0..3 {
            low[k] = low[k].min(p[k]);
            high[k] = high[k].max(p[k]);
        }
    }
    (low, high)
}

fn simplify(faces: &[Face], target: usize) -> Result<Vec<Face>, String> {
    if faces.len() <= target {
        return Ok(faces.to_vec());
    }
    let (low, high) = bounds(faces);
    // Snap nearby vertices to the same grid point. Degenerate and overlapping
    // triangles disappear, while the remaining faces keep their texture places.
    for resolution in [128, 96, 72, 54, 40, 30, 22, 16, 12, 8, 6, 4, 3] {
        let mut seen = HashSet::new();
        let step: Point = std::array::from_fn(|k| (high[k] - low[k]) / resolution as f32);
        let result: Vec<_> = faces
            .iter()
            .filter_map(|&face| {
                let cells: [[i32; 3]; 3] = face.points.map(|point| {
                    std::array::from_fn(|k| ((point[k] - low[k]) / step[k]).round() as i32)
                });
                let mut key = cells;
                key.sort_unstable();
                let a: [i32; 3] = std::array::from_fn(|k| cells[1][k] - cells[0][k]);
                let b: [i32; 3] = std::array::from_fn(|k| cells[2][k] - cells[0][k]);
                let has_area = (0..3).any(|k| {
                    let i = (k + 1) % 3;
                    let j = (k + 2) % 3;
                    a[i] * b[j] != a[j] * b[i]
                });
                (has_area && seen.insert(key)).then(|| {
                    let points = cells
                        .map(|cell| std::array::from_fn(|k| low[k] + cell[k] as f32 * step[k]));
                    Face { points, ..face }
                })
            })
            .collect();
        if !result.is_empty() && result.len() <= target {
            return Ok(result);
        }
    }
    Err("mesh exceeds the triangle budget after simplification".into())
}

/// The kit's colour map: its size and RGB texels.
struct Texture {
    width: usize,
    height: usize,
    rgb: Vec<u8>,
}

impl Texture {
    fn load(path: &Path) -> Result<Self, String> {
        let bytes = fs::read(path).map_err(|e| e.to_string())?;
        let word = |at: usize| {
            bytes
                .get(at..at + 4)
                .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize)
                .ok_or("short colour map")
        };
        let (width, height) = (word(0)?, word(4)?);
        if width == 0 || height == 0 || bytes.len() != 8 + width * height * 3 {
            return Err("invalid colour map".into());
        }
        Ok(Self {
            width,
            height,
            rgb: bytes[8..].to_vec(),
        })
    }

    fn sample(&self, [u, v]: [f32; 2]) -> [f32; 3] {
        let x = (u.rem_euclid(1.0) * self.width as f32) as usize % self.width;
        // OBJ counts v from the bottom of the image.
        let y = ((1.0 - v.rem_euclid(1.0)) * self.height as f32) as usize % self.height;
        let at = (y * self.width + x) * 3;
        std::array::from_fn(|k| f32::from(self.rgb[at + k]))
    }
}

/// Where a point of a piece one unit tall falls on side `side` of its atlas:
/// across the column (0..1) and how near that side's viewer it is.
fn project(point: Point, side: usize, half: [f32; 2]) -> (f32, f32) {
    let (across, extent, near) = match side {
        0 => (point[2], half[1], point[0]),
        1 => (point[0], half[0], point[2]),
        2 => (point[2], half[1], -point[0]),
        _ => (point[0], half[0], -point[2]),
    };
    ((across + extent) / (2.0 * extent), near)
}

fn normal(points: [Point; 3]) -> Point {
    let a: Point = std::array::from_fn(|k| points[1][k] - points[0][k]);
    let b: Point = std::array::from_fn(|k| points[2][k] - points[0][k]);
    let n: Point = std::array::from_fn(|axis| {
        let i = (axis + 1) % 3;
        let j = (axis + 2) % 3;
        a[i] * b[j] - a[j] * b[i]
    });
    let length = n.iter().map(|v| v * v).sum::<f32>().sqrt().max(1.0e-12);
    n.map(|v| v / length)
}

/// Draw the faces onto a `width` by `height` picture. `view` places a point:
/// across and down (0..1), and how near the viewer it is; `axis` is the line of
/// sight and `reach` the piece's half size along it.
fn render(
    faces: &[Face],
    [width, height]: [usize; 2],
    view: impl Fn(Point) -> [f32; 3],
    (axis, reach): (usize, f32),
    texture: &Texture,
) -> Vec<Option<[u8; 3]>> {
    let [wide, high] = [width * SAMPLES, height * SAMPLES];
    let mut depth = vec![f32::NEG_INFINITY; wide * high];
    let mut colours = vec![[0.0_f32; 3]; wide * high];
    for face in faces {
        let facing = normal(face.points)[axis].abs();
        if facing < 0.05 {
            continue;
        }
        let at: [[f32; 3]; 3] = face.points.map(|point| {
            let [across, down, near] = view(point);
            [across * wide as f32, down * high as f32, near]
        });
        let area = (at[1][0] - at[0][0]) * (at[2][1] - at[0][1])
            - (at[2][0] - at[0][0]) * (at[1][1] - at[0][1]);
        if area.abs() < 1.0e-9 {
            continue;
        }
        let bound = |k: usize, limit: usize| {
            let low = at.iter().map(|p| p[k]).fold(f32::INFINITY, f32::min);
            let high = at.iter().map(|p| p[k]).fold(f32::NEG_INFINITY, f32::max);
            (low.floor().max(0.0) as usize)..(high.ceil().max(0.0) as usize).min(limit)
        };
        for y in bound(1, high) {
            for x in bound(0, wide) {
                let p = [x as f32 + 0.5, y as f32 + 0.5];
                let weight: [f32; 3] = std::array::from_fn(|k| {
                    let (a, b) = (at[(k + 1) % 3], at[(k + 2) % 3]);
                    ((b[0] - a[0]) * (p[1] - a[1]) - (p[0] - a[0]) * (b[1] - a[1])) / area
                });
                if weight.iter().any(|w| *w < -1.0e-4) {
                    continue;
                }
                let near = (0..3).map(|i| weight[i] * at[i][2]).sum::<f32>();
                let index = y * wide + x;
                if near <= depth[index] {
                    continue;
                }
                depth[index] = near;
                let uv = std::array::from_fn(|c| (0..3).map(|i| weight[i] * face.uv[i][c]).sum());
                let rgb = texture
                    .sample(uv)
                    .map(|c| 255.0 * (c / 255.0).powf(LIFT));
                // Surfaces turned away and set back read darker.
                let recess = ((reach - near) / (2.0 * reach)).clamp(0.0, 1.0);
                let shade = (0.58 + 0.42 * facing) * (1.0 - 0.42 * recess);
                colours[index] = rgb.map(|c| c * shade);
            }
        }
    }
    (0..width * height)
        .map(|texel| {
            let (x, y) = (texel % width, texel / width);
            let mut sum = [0.0_f32; 3];
            let mut count = 0.0;
            for sy in 0..SAMPLES {
                for sx in 0..SAMPLES {
                    let index = (y * SAMPLES + sy) * wide + x * SAMPLES + sx;
                    if depth[index].is_finite() {
                        for k in 0..3 {
                            sum[k] += colours[index][k];
                        }
                        count += 1.0;
                    }
                }
            }
            (count > 0.0).then(|| sum.map(|c| (c / count).clamp(0.0, 255.0) as u8))
        })
        .collect()
}

/// Copy a rendered picture into the atlas at `left`, `top`; gaps beside the
/// outline take the nearest colour in their row.
fn place(out: &mut [u8], picture: &[Option<[u8; 3]>], width: usize, at: [usize; 2], fill: [u8; 3]) {
    for (y, row) in picture.chunks_exact(width).enumerate() {
        for x in 0..width {
            // Only a little way: farther out is plain, not streaks.
            let nearest = (0..width.min(6))
                .find_map(|step| {
                    row[x.saturating_sub(step)].or_else(|| row[(x + step).min(width - 1)])
                })
                .unwrap_or(fill);
            let index = ((at[1] + y) * SIDE + at[0] + x) * 3;
            out[index..index + 3].copy_from_slice(&nearest);
        }
    }
}

/// Draw the full-detail piece as seen from its four sides and from above, so
/// that the simplified mesh still shows every window and panel.
fn atlas(faces: &[Face], half: [f32; 2], texture: &Texture) -> Vec<u8> {
    let fill = [34, 33, 34];
    let mut out = vec![0_u8; SIDE * SIDE * 3];
    for side in 0..4 {
        let reach = half[usize::from(side % 2 == 1)].max(1.0e-3);
        let picture = render(
            faces,
            [COLUMN, FACADE],
            |point| {
                let (across, near) = project(point, side, half);
                [across, 1.0 - point[1], near]
            },
            (if side % 2 == 0 { 0 } else { 2 }, reach),
            texture,
        );
        place(&mut out, &picture, COLUMN, [side * COLUMN, 0], fill);
    }
    let picture = render(
        faces,
        [SIDE, SIDE - FACADE],
        |point| {
            let [across, down] = plan(point, half);
            [across, down, point[1]]
        },
        (1, 0.5),
        texture,
    );
    place(&mut out, &picture, SIDE, [0, FACADE], fill);
    out
}

/// Where a point falls on the view from above (0..1 each way).
fn plan(point: Point, half: [f32; 2]) -> [f32; 2] {
    [
        (point[0] + half[0]) / (2.0 * half[0]),
        (point[2] + half[1]) / (2.0 * half[1]),
    ]
}

/// The atlas coordinates of a simplified triangle: the view it mostly faces.
fn atlas_uv(triangle: [Point; 3], half: [f32; 2]) -> [[f32; 2]; 3] {
    let n = normal(triangle);
    let facade = FACADE as f32 / SIDE as f32;
    if n[1].abs() > n[0].abs().max(n[2].abs()) {
        return triangle.map(|point| {
            let [across, down] = plan(point, half).map(|v| v.clamp(0.002, 0.998));
            [across, facade + down * (1.0 - facade)]
        });
    }
    let side = if n[0].abs() > n[2].abs() {
        if n[0] > 0.0 {
            0
        } else {
            2
        }
    } else if n[2] > 0.0 {
        1
    } else {
        3
    };
    let margin = 0.5 / COLUMN as f32;
    triangle.map(|point| {
        let (t, _) = project(point, side, half);
        [
            (side as f32 + t.clamp(margin, 1.0 - margin)) / 4.0,
            (1.0 - point[1]).clamp(0.0, 1.0) * facade,
        ]
    })
}

fn bake(target: &Path, models: &[Vec<Face>], triangles: usize) -> Result<(), String> {
    let mut out = b"FFECITY3".to_vec();
    out.extend((models.len() as u32).to_le_bytes());
    for faces in models {
        let (low, high) = bounds(faces);
        let size: Point = std::array::from_fn(|k| high[k] - low[k]);
        if size.iter().any(|s| !s.is_finite() || *s <= 0.0) {
            return Err("flat or invalid piece".into());
        }
        let aspect = size[1] / size[0].max(size[2]);
        if !(0.05..=30.0).contains(&aspect) {
            return Err(format!("unsupported piece aspect ratio {aspect}"));
        }
        let origin = [low[0] + size[0] * 0.5, low[1], low[2] + size[2] * 0.5];
        let half = [size[0] / size[1] * 0.5, size[2] / size[1] * 0.5];
        let faces = simplify(faces, triangles)?;
        out.extend((faces.len() as u32).to_le_bytes());
        out.extend(aspect.to_le_bytes());
        for face in faces {
            let triangle = face
                .points
                .map(|point| std::array::from_fn(|k| (point[k] - origin[k]) / size[1]));
            for point in triangle {
                for axis in point {
                    out.extend(axis.to_le_bytes());
                }
            }
            for value in atlas_uv(triangle, half).into_iter().flatten() {
                out.extend(value.to_le_bytes());
            }
            out.extend([255; 3]);
        }
    }
    fs::write(target, &out).map_err(|e| e.to_string())?;
    println!("{}: {} bytes", target.display(), out.len());
    Ok(())
}

/// A piece's faces about its own base centre, one unit tall, with the half
/// width and depth it then has.
fn unit(faces: &[Face]) -> (Vec<Face>, [f32; 2]) {
    let (low, high) = bounds(faces);
    let size: Point = std::array::from_fn(|k| (high[k] - low[k]).max(1.0e-6));
    let origin = [low[0] + size[0] * 0.5, low[1], low[2] + size[2] * 0.5];
    let moved = faces
        .iter()
        .map(|face| Face {
            points: face
                .points
                .map(|p| std::array::from_fn(|k| (p[k] - origin[k]) / size[1])),
            ..*face
        })
        .collect();
    (moved, [size[0] / size[1] * 0.5, size[2] / size[1] * 0.5])
}

fn main() -> Result<(), String> {
    let target = Path::new("assets/Cities");
    fs::create_dir_all(target).map_err(|e| e.to_string())?;
    let directory = std::env::args_os()
        .nth(1)
        .ok_or("expected the directory of piece OBJs")?;
    let directory = Path::new(&directory);
    let mut paths = fs::read_dir(directory)
        .map_err(|error| error.to_string())?
        .map(|entry| {
            entry
                .map(|entry| entry.path())
                .map_err(|error| error.to_string())
        })
        .collect::<Result<Vec<_>, _>>()?;
    paths.retain(|path| path.extension().is_some_and(|ext| ext == "obj"));
    paths.sort();
    if !(1..=64).contains(&paths.len()) {
        return Err(format!("invalid piece count {}", paths.len()));
    }
    let models = paths
        .iter()
        .map(|path| load(path).map_err(|error| format!("{}: {error}", path.display())))
        .collect::<Result<Vec<_>, _>>()?;
    println!("{} pieces", models.len());
    let texture = Texture::load(&directory.join("colour.raw"))?;
    for (index, faces) in models.iter().enumerate() {
        let (faces, half) = unit(faces);
        let rgb = atlas(&faces, half, &texture);
        fs::write(target.join(format!("piece-{index:02}.rgb")), rgb).map_err(|e| e.to_string())?;
    }
    bake(&target.join("pieces.bin"), &models, NEAR_TRIANGLES)?;
    bake(
        &target.join("pieces-distant.bin"),
        &models,
        DISTANT_TRIANGLES,
    )
}
