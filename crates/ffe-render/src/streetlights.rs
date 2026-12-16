//! The streetlights of a town at night, as lights that fall on whatever stands
//! round them: roads, kerbs, yards, walls and roofs.
//!
//! The lamps are read from the scene itself. Each pool of light the game lays
//! under a standing lamp ([`CITY_POOL`]) says where the lamp is, how far it
//! reaches and what colour it is, and each town building ([`CITY_FACADE`]) has
//! a dim warm light at its door. They are filed into a square grid of the
//! ground round the eye, so a fragment only weighs the few lamps of its own
//! cell. The grid travels at the front of nothing new: it is a block of the
//! lights buffer, and the shader finds it from the buffer's last element.
//! Beyond the grid the flat pools stand in. Presentation only; lamps cast no
//! shadows.

use crate::{Batch, MeshInstance, CITY_FACADE, CITY_POOL};

/// The vertices of one lamp's pool: two squares each way, six corners each.
const POOL_VERTICES: usize = 24;
/// The side of a grid cell and the cells along the grid's side. The shader's
/// fade (`streetlight_reach`) must end inside half of `CELLS`.
const CELL_METRES: f32 = 28.0;
const CELLS: usize = 96;
/// Lamps a cell can name: three `vec4`s of numbers.
const PER_CELL: usize = 12;
/// The most lamps one frame files.
const MOST: usize = 6000;

#[derive(Clone, Copy)]
struct Lamp {
    at: [f32; 3],
    reach: f32,
    colour: [f32; 3],
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn unit(v: [f32; 3]) -> Option<[f32; 3]> {
    let length = dot(v, v).sqrt();
    (length.is_finite() && length > 1.0e-6).then(|| v.map(|c| c / length))
}

/// A mesh's local axis `k` in view space.
fn axis(mesh: &MeshInstance, k: usize) -> [f32; 3] {
    [mesh.rows[0][k], mesh.rows[1][k], mesh.rows[2][k]]
}

/// The tangent basis and unit scale of the first town mesh.
struct Ground {
    east: [f32; 3],
    north: [f32; 3],
    up: [f32; 3],
    /// Scaled view units a metre.
    metre: f32,
}

fn ground(mesh: &MeshInstance, scale: f32) -> Option<Ground> {
    let east = unit(axis(mesh, 0))?;
    let up = unit(axis(mesh, 1))?;
    let north = unit(axis(mesh, 2))?;
    let metre = dot(axis(mesh, 0), axis(mesh, 0)).sqrt() * scale;
    (metre.is_finite() && metre > 0.0).then_some(Ground {
        east,
        north,
        up,
        metre,
    })
}

/// The grid for a scene's batches, ready to append to the lights buffer, or
/// nothing by day or away from any town.
pub(crate) fn grid(batches: &[Batch]) -> Vec<[f32; 4]> {
    let mut lamps: Vec<Lamp> = Vec::new();
    let mut base: Option<Ground> = None;
    for batch in batches {
        let scale = batch.shadow_scale.abs();
        if scale <= 0.0 || batch.daylight.unwrap_or(1.0) >= 0.72 {
            continue;
        }
        for mesh in &batch.meshes {
            let Some(first) = mesh.mesh.vertices.first() else {
                continue;
            };
            let kind = first.landscape;
            if mesh.shadow_only || (kind != CITY_POOL && kind != CITY_FACADE) {
                continue;
            }
            let Some(here) = ground(mesh, scale) else {
                continue;
            };
            let place = |p: [f32; 3]| mesh.point(p).map(|v| v * scale);
            if kind == CITY_POOL {
                for pool in mesh.mesh.vertices.chunks_exact(POOL_VERTICES) {
                    // The pool's third corner is under the lamp; the first
                    // lies a radius off along both ways.
                    let [centre, edge] = [pool[2].position, pool[0].position];
                    let radius = (edge[0] - centre[0]).abs();
                    let height = if radius > 15.0 { 7.4 } else { 5.4 };
                    let [r, g, b, _] = pool[2].colour;
                    // Half way to white: warm lamps that leave greens green.
                    let grey = 0.3 * r + 0.59 * g + 0.11 * b;
                    lamps.push(Lamp {
                        at: place([centre[0], centre[1] + height, centre[2]]),
                        reach: radius * 1.6 * here.metre,
                        colour: [r, g, b].map(|c| (c + grey) * 1.35),
                    });
                }
            } else {
                // A light over the door on the piece's front, low and warm.
                let [low, high] = mesh.mesh.bounds;
                if high[1] - low[1] < 40.0 {
                    lamps.push(Lamp {
                        at: place([(low[0] + high[0]) * 0.5, low[1] + 2.8, high[2] + 0.9]),
                        reach: 7.0 * here.metre,
                        colour: [0.85, 0.52, 0.26],
                    });
                }
            }
            base.get_or_insert(here);
        }
    }
    let Some(base) = base else {
        return Vec::new();
    };
    // The eye is the origin of the view, so the grid is centred on it.
    let cell = CELL_METRES * base.metre;
    let half = CELLS as f32 * 0.5;
    let place = |lamp: &Lamp| {
        [
            dot(lamp.at, base.east) / cell + half,
            dot(lamp.at, base.north) / cell + half,
        ]
    };
    lamps.retain(|lamp| {
        place(lamp)
            .iter()
            .all(|p| p.is_finite() && *p > -2.0 && *p < CELLS as f32 + 2.0)
    });
    // Nearest first, so a crowded cell keeps the lamps seen largest.
    lamps.sort_by(|a, b| dot(a.at, a.at).total_cmp(&dot(b.at, b.at)));
    lamps.truncate(MOST);
    if lamps.is_empty() {
        return Vec::new();
    }
    let mut cells = vec![[0u32; PER_CELL]; CELLS * CELLS];
    let mut used = vec![0u8; CELLS * CELLS];
    for (number, lamp) in lamps.iter().enumerate() {
        let [x, y] = place(lamp);
        let reach = lamp.reach / cell;
        let span = |p: f32| {
            let first = (p - reach).floor().max(0.0) as usize;
            let last = (p + reach).floor().min(CELLS as f32 - 1.0);
            first..((last + 1.0).max(0.0) as usize)
        };
        for row in span(y) {
            for column in span(x) {
                let at = row * CELLS + column;
                if usize::from(used[at]) < PER_CELL {
                    cells[at][usize::from(used[at])] = number as u32 + 1;
                    used[at] += 1;
                }
            }
        }
    }
    let mut data = Vec::with_capacity(3 + CELLS * CELLS * 3 + lamps.len() * 2);
    let [ex, ey, ez] = base.east;
    let [nx, ny, nz] = base.north;
    let [ux, uy, uz] = base.up;
    data.push([ex, ey, ez, cell]);
    data.push([nx, ny, nz, CELLS as f32]);
    data.push([ux, uy, uz, 0.0]);
    for names in &cells {
        for four in names.chunks_exact(4) {
            data.push(std::array::from_fn(|k| four[k] as f32));
        }
    }
    for lamp in &lamps {
        let [x, y, z] = lamp.at;
        let [r, g, b] = lamp.colour;
        data.push([x, y, z, lamp.reach]);
        data.push([r, g, b, 0.0]);
    }
    data
}

/// The shader's side: what the lamps of its cell give a point `position`
/// (scaled view space) on a surface facing `n`, and how much of the flat pools
/// the grid leaves to be drawn there.
pub(crate) const WGSL: &str = r#"
// 1 where the lamps themselves light the ground, 0 where the grid has faded
// out and the flat pools take over. 0 without a grid.
fn streetlight_reach(position: vec3<f32>) -> f32 {
    let start = u32(lights[arrayLength(&lights) - 1u].w);
    if (start == 0u) { return 0.0; }
    let cell = lights[start - 1u].w;
    return 1.0 - smoothstep(36.0, 46.0, length(position) / cell);
}

fn streetlights(position: vec3<f32>, n: vec3<f32>) -> vec3<f32> {
    let reach = streetlight_reach(position);
    if (reach <= 0.0) { return vec3<f32>(0.0); }
    let start = u32(lights[arrayLength(&lights) - 1u].w) - 1u;
    let east = lights[start];
    let north = lights[start + 1u];
    let up = lights[start + 2u].xyz;
    let side = u32(north.w);
    let at = vec2<f32>(dot(position, east.xyz), dot(position, north.xyz)) / east.w + north.w * 0.5;
    if (any(at < vec2<f32>(0.0)) || any(at >= vec2<f32>(north.w))) { return vec3<f32>(0.0); }
    let cell = start + 3u + (u32(at.y) * side + u32(at.x)) * 3u;
    let first = start + 3u + side * side * 3u;
    var sum = vec3<f32>(0.0);
    for (var k = 0u; k < 3u; k += 1u) {
        let names = lights[cell + k];
        for (var j = 0u; j < 4u; j += 1u) {
            let name = u32(names[j]);
            if (name == 0u) { return sum * reach; }
            let lamp = lights[first + (name - 1u) * 2u];
            let delta = lamp.xyz - position;
            let distance = max(length(delta), 1.0e-6);
            let r = distance / lamp.w;
            if (r >= 1.0) { continue; }
            let toward = delta / distance;
            // A shaded lamp throws down and out, little above itself.
            let under = smoothstep(-0.12, 0.35, dot(toward, up));
            let facing = 0.12 + 0.88 * max(dot(n, toward), 0.0);
            let edge = 1.0 - r * r;
            sum += lights[first + (name - 1u) * 2u + 1u].rgb
                * (edge * edge / (1.0 + 11.0 * r * r) * facing * under);
        }
    }
    return sum * reach;
}
"#;
