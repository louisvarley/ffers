//! Modern only: generated trees, bushes and rocks, as small triangle meshes in a local frame
//! (x and y along the ground, z up, metres, the origin where the object meets the ground).
//!
//! Everything is a pure function of a key, a size and a colour, so the same place gives the
//! same object whichever way it is approached and nothing pops. The shapes are meant to read as
//! plants and stones at the distances the scatter shows them (a few metres to a couple of
//! hundred), not to be modelled: displaced icospheres for rocks and foliage, tapered prisms for
//! trunks, stacked skirts for conifers. Nothing here reads the simulation, draws, or touches
//! Classic.
use crate::modern_world::hash;
use std::collections::HashMap;
use std::sync::OnceLock;

/// The most faces any one object here has (the scatter budgets triangles with it).
pub const MAX_FACES: usize = 192;

/// One triangle: corners, smooth or flat unit normals, how much ambient light reaches each
/// corner (crowns are darker inside and below) and the surface's own colour.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Face {
    pub points: [[f32; 3]; 3],
    pub normals: [[f32; 3]; 3],
    pub ao: [f32; 3],
    pub albedo: [f32; 3],
}

/// The light the objects are shaded by, in the same local frame: the unit direction towards the
/// star and how much of it and of the sky reaches the ground.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Light {
    pub sun: [f32; 3],
    pub sun_gain: f32,
    pub sky_gain: f32,
}

impl Light {
    /// The light for a star `sun` (unit, local frame; `None` when the world has none): full at
    /// noon, fading to a dim sky as it sets and gone below the horizon.
    pub fn from_sun(sun: Option<[f32; 3]>) -> Self {
        let sun = sun.unwrap_or([0.0, 0.0, 1.0]);
        let day = smooth(-0.08, 0.25, sun[2]);
        Self {
            sun,
            sun_gain: 0.75 * day,
            sky_gain: 0.10 + 0.30 * day,
        }
    }
}

impl Face {
    /// The corners' colours (alpha 1): the albedo under a Lambert sun and a hemisphere of sky,
    /// so a face turned to the star is lit and one turned from it keeps only the sky.
    pub fn colours(&self, light: &Light) -> [[f32; 4]; 3] {
        std::array::from_fn(|k| {
            let n = self.normals[k];
            let sun = dot(n, light.sun).max(0.0) * light.sun_gain;
            // Even a face turned straight down catches some light bounced off the ground.
            let sky = (0.2 + 0.4 + 0.4 * n[2]) * light.sky_gain * self.ao[k];
            let [r, g, b] = self.albedo.map(|c| c * (sun + sky));
            [r, g, b, 1.0]
        })
    }
}

fn smooth(low: f32, high: f32, x: f32) -> f32 {
    let t = ((x - low) / (high - low)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn unit(v: [f32; 3]) -> [f32; 3] {
    let length = dot(v, v).sqrt();
    if length < 1.0e-9 {
        [0.0, 0.0, 1.0]
    } else {
        v.map(|c| c / length)
    }
}
fn random(key: u32, a: i32, b: i32) -> f32 {
    hash(key, [a, b, 0], 0x6f72)
}

/// Smooth value noise in 0..1 from lattice hashes.
fn noise3(key: u32, p: [f32; 3]) -> f32 {
    let cell = p.map(f32::floor);
    let at = p.map(|c| {
        let f = c - c.floor();
        f * f * (3.0 - 2.0 * f)
    });
    let corner = |dx: i32, dy: i32, dz: i32| {
        hash(
            key,
            [
                cell[0] as i32 + dx,
                cell[1] as i32 + dy,
                cell[2] as i32 + dz,
            ],
            0x6e31,
        )
    };
    let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let layer = |dz: i32| {
        lerp(
            lerp(corner(0, 0, dz), corner(1, 0, dz), at[0]),
            lerp(corner(0, 1, dz), corner(1, 1, dz), at[0]),
            at[1],
        )
    };
    lerp(layer(0), layer(1), at[2])
}

/// The same periodic terrain noise as the ground shader. The biome seed is already
/// baked into the planet-fixed coordinates supplied by GroundFrame.
pub(crate) fn terrain_noise(p: [f32; 3], step: i32) -> f32 {
    let q = p.map(|v| v / step as f32);
    let cell = q.map(|v| v.floor() as i32);
    let weight = q.map(|v| smooth(0.0, 1.0, v - v.floor()));
    let mask = (32768 / step - 1) as u32;
    let corner = |dx, dy, dz| {
        let x = (cell[0] + dx) as u32 & mask;
        let y = (cell[1] + dy) as u32 & mask;
        let z = (cell[2] + dz) as u32 & mask;
        let h =
            x.wrapping_mul(0x9e37_79b9) ^ y.wrapping_mul(0x85eb_ca6b) ^ z.wrapping_mul(0xc2b2_ae35);
        let h = (h ^ (h >> 16)).wrapping_mul(0x7feb_352d);
        let h = (h ^ (h >> 15)).wrapping_mul(0x846c_a68b);
        ((h ^ (h >> 16)) >> 8) as f32 / 16_777_216.0
    };
    let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let layer = |z| {
        mix(
            mix(corner(0, 0, z), corner(1, 0, z), weight[0]),
            mix(corner(0, 1, z), corner(1, 1, z), weight[0]),
            weight[1],
        )
    };
    mix(layer(0), layer(1), weight[2]) - 0.5
}

pub(crate) fn woodland(p: [f32; 3], wet: f32) -> f32 {
    let basin = terrain_noise(p, 1024);
    let deposit = terrain_noise(
        std::array::from_fn(|k| p[k] + basin * [140.0, 220.0, 190.0][k]),
        256,
    );
    let clearing = terrain_noise(
        std::array::from_fn(|k| p[k] + deposit * [72.0, 58.0, 97.0][k]),
        64,
    );
    smooth(
        0.40,
        0.60,
        0.5 + 0.59 * basin + 0.43 * deposit + 0.19 * clearing,
    ) * smooth(0.40, 0.69, wet)
}

pub(crate) fn tree_density(cover: f32, wet: f32) -> f32 {
    (0.035 + 0.95 * cover.powf(0.82)) * (wet * 1.36 - 0.32).clamp(0.0, 1.0)
}

pub(crate) fn woodland_cell(point: [f64; 2], seed: u32, wet: f32) -> f32 {
    let [x, y] = point.map(|v| v.rem_euclid(32768.0) as f32);
    woodland([x, y, (seed & 32767) as f32], wet)
}

pub(crate) fn rockiness(p: [f32; 3]) -> f32 {
    let field = 0.5 + 0.75 * terrain_noise(p, 256) + 0.30 * terrain_noise(p, 64);
    smooth(0.29, 0.72, field)
}

/// How likely a scattered stone is: it follows the local stone field, the
/// slope, and a rocky body, and wet ground keeps mostly to its rocky patches
/// instead of spreading stones over lawns and fields.
pub(crate) fn rock_chance(stone: f32, wet: f32, slope: f32, rocky: bool) -> f32 {
    if !rocky && wet >= 0.35 {
        return (0.015 + 0.24 * smooth(0.42, 0.87, stone).powi(2) + 0.10 * (1.0 - slope))
            * (1.0 - 0.55 * wet);
    }
    let bare = (1.0 - 0.65 * wet).clamp(0.35, 1.0);
    (0.015 + 0.55 * stone * stone + 0.10 * (1.0 - slope) + if rocky { 0.25 } else { 0.0 }) * bare
}

/// How likely a bush is: strongest round woodland edges, and only on ground
/// wet enough to hold them.
pub(crate) fn bush_chance(cover: f32, wet: f32) -> f32 {
    let edge = 1.0 - (cover * 2.0 - 1.0).abs();
    (0.14 + 0.60 * edge + 0.18 * cover) * wet
}

/// A unit icosphere, each level splitting every triangle in four.
fn icosphere(level: u32) -> (Vec<[f32; 3]>, Vec<[usize; 3]>) {
    let t = (1.0 + 5.0f32.sqrt()) / 2.0;
    let mut verts: Vec<[f32; 3]> = [
        [-1.0, t, 0.0],
        [1.0, t, 0.0],
        [-1.0, -t, 0.0],
        [1.0, -t, 0.0],
        [0.0, -1.0, t],
        [0.0, 1.0, t],
        [0.0, -1.0, -t],
        [0.0, 1.0, -t],
        [t, 0.0, -1.0],
        [t, 0.0, 1.0],
        [-t, 0.0, -1.0],
        [-t, 0.0, 1.0],
    ]
    .map(unit)
    .to_vec();
    let mut tris: Vec<[usize; 3]> = vec![
        [0, 11, 5],
        [0, 5, 1],
        [0, 1, 7],
        [0, 7, 10],
        [0, 10, 11],
        [1, 5, 9],
        [5, 11, 4],
        [11, 10, 2],
        [10, 7, 6],
        [7, 1, 8],
        [3, 9, 4],
        [3, 4, 2],
        [3, 2, 6],
        [3, 6, 8],
        [3, 8, 9],
        [4, 9, 5],
        [2, 4, 11],
        [6, 2, 10],
        [8, 6, 7],
        [9, 8, 1],
    ];
    for _ in 0..level {
        let mut middles = HashMap::new();
        let mut split = Vec::with_capacity(tris.len() * 4);
        for [a, b, c] in tris {
            let mut middle = |i: usize, j: usize| {
                *middles.entry((i.min(j), i.max(j))).or_insert_with(|| {
                    let (p, q) = (verts[i], verts[j]);
                    verts.push(unit([p[0] + q[0], p[1] + q[1], p[2] + q[2]]));
                    verts.len() - 1
                })
            };
            let (ab, bc, ca) = (middle(a, b), middle(b, c), middle(c, a));
            split.extend([[a, ab, ca], [b, bc, ab], [c, ca, bc], [ab, bc, ca]]);
        }
        tris = split;
    }
    (verts, tris)
}

/// Vertices with their ambient light, and triangles with their colour and a point inside the
/// object they face away from (so the normals point out whichever way a triangle is wound).
#[derive(Default)]
struct Mesh {
    verts: Vec<[f32; 3]>,
    ao: Vec<f32>,
    tris: Vec<([usize; 3], [f32; 3], [f32; 3])>,
}

impl Mesh {
    fn vertex(&mut self, p: [f32; 3], ao: f32) -> usize {
        self.verts.push(p);
        self.ao.push(ao);
        self.verts.len() - 1
    }

    /// A displaced, scaled icosphere: radii `r` about `centre`, its surface moved in and out by
    /// `rough` of its size with noise, its underside clipped at `floor` (a share of `r[2]`).
    #[allow(clippy::too_many_arguments)]
    fn blob(
        &mut self,
        key: u32,
        centre: [f32; 3],
        r: [f32; 3],
        level: u32,
        rough: f32,
        floor: Option<f32>,
        albedo: [f32; 3],
        base_ao: f32,
    ) {
        type Sphere = (Vec<[f32; 3]>, Vec<[usize; 3]>);
        static LOW: OnceLock<Sphere> = OnceLock::new();
        static HIGH: OnceLock<Sphere> = OnceLock::new();
        let (dirs, tris) = if level == 0 {
            LOW.get_or_init(|| icosphere(0))
        } else {
            HIGH.get_or_init(|| icosphere(1))
        };
        let first = self.verts.len();
        for d in dirs {
            let bump = 1.0 + rough * (noise3(key, d.map(|c| c * 1.7 + 7.3)) - 0.5) * 2.0;
            let mut p = [d[0] * bump * r[0], d[1] * bump * r[1], d[2] * bump * r[2]];
            if let Some(floor) = floor {
                p[2] = p[2].max(floor * r[2]);
            }
            let ao = base_ao + (1.0 - base_ao) * (0.5 + 0.5 * d[2]);
            self.vertex([centre[0] + p[0], centre[1] + p[1], centre[2] + p[2]], ao);
        }
        for (index, &[a, b, c]) in tris.iter().enumerate() {
            let shade = 0.88 + 0.24 * random(key, index as i32, 11);
            self.tris.push((
                [first + a, first + b, first + c],
                albedo.map(|v| v * shade),
                centre,
            ));
        }
    }

    /// A tapered prism from `from` (radius `r0`) to `to` (radius `r1`), `sides` round.
    fn trunk(
        &mut self,
        from: [f32; 3],
        to: [f32; 3],
        r0: f32,
        r1: f32,
        sides: usize,
        albedo: [f32; 3],
    ) {
        let ring = |mesh: &mut Mesh, centre: [f32; 3], radius: f32, ao: f32| {
            (0..sides)
                .map(|k| {
                    let a = k as f32 / sides as f32 * std::f32::consts::TAU;
                    mesh.vertex(
                        [
                            centre[0] + a.cos() * radius,
                            centre[1] + a.sin() * radius,
                            centre[2],
                        ],
                        ao,
                    )
                })
                .collect::<Vec<_>>()
        };
        let low = ring(self, from, r0, 0.7);
        let high = ring(self, to, r1, 1.0);
        for k in 0..sides {
            let next = (k + 1) % sides;
            let axis = [(from[0] + to[0]) * 0.5, (from[1] + to[1]) * 0.5, f32::NAN];
            self.tris.push(([low[k], low[next], high[k]], albedo, axis));
            self.tris
                .push(([low[next], high[next], high[k]], albedo, axis));
        }
    }

    /// Triangles with normals: flat, or averaged where they share a vertex.
    fn finish(self, smooth_normals: bool, yaw: f32) -> Vec<Face> {
        let mut sums = vec![[0.0f32; 3]; self.verts.len()];
        let mut flat = Vec::with_capacity(self.tris.len());
        for &(tri, _, inside) in &self.tris {
            let [a, b, c] = tri.map(|i| self.verts[i]);
            let mut n = cross(sub(b, a), sub(c, a));
            let centroid = [
                (a[0] + b[0] + c[0]) / 3.0,
                (a[1] + b[1] + c[1]) / 3.0,
                (a[2] + b[2] + c[2]) / 3.0,
            ];
            // A NaN height means "level with the face": a trunk or a skirt is faced away from
            // its axis, not from a point up or down it.
            let inside = [
                inside[0],
                inside[1],
                if inside[2].is_nan() {
                    centroid[2]
                } else {
                    inside[2]
                },
            ];
            let outward = sub(centroid, inside);
            if dot(n, outward) < 0.0 {
                n = n.map(|c| -c);
            }
            for i in tri {
                for k in 0..3 {
                    sums[i][k] += n[k];
                }
            }
            flat.push(unit(n));
        }
        let (sin, cos) = yaw.sin_cos();
        let turn = |p: [f32; 3]| [p[0] * cos - p[1] * sin, p[0] * sin + p[1] * cos, p[2]];
        self.tris
            .iter()
            .enumerate()
            .map(|(t, &(tri, albedo, _))| Face {
                points: tri.map(|i| turn(self.verts[i])),
                normals: std::array::from_fn(|k| {
                    turn(if smooth_normals {
                        unit(sums[tri[k]])
                    } else {
                        flat[t]
                    })
                }),
                ao: tri.map(|i| self.ao[i]),
                albedo,
            })
            .collect()
    }
}

/// A boulder of about `size` metres: an angular, flattened ellipsoid sunk a little into the
/// ground, each facet its own shade, paler on top. `level` 0 has 20 faces and 1 has 80.
pub fn rock(key: u32, size: f32, stone: [f32; 3], level: u32) -> Vec<Face> {
    let size = size.max(0.05);
    let radii = [
        size * (0.85 + 0.35 * random(key, 1, 1)),
        size * (0.65 + 0.35 * random(key, 2, 1)),
        size * (0.42 + 0.28 * random(key, 3, 1)),
    ];
    let mut mesh = Mesh::default();
    mesh.blob(
        key,
        [0.0, 0.0, radii[2] * 0.1],
        radii,
        level.min(1),
        0.22,
        Some(-0.5),
        stone,
        1.0,
    );
    let mut faces = mesh.finish(false, random(key, 4, 1) * std::f32::consts::TAU);
    // Dust and lichen settle on the upward facets.
    for face in &mut faces {
        let up = (face.normals[0][2]).max(0.0);
        face.albedo = face.albedo.map(|c| c * (0.9 + 0.22 * up));
    }
    faces
}

/// A low bush of about `height` metres: a few overlapping leaf blobs on the ground.
pub fn bush(key: u32, height: f32, leaf: [f32; 3]) -> Vec<Face> {
    let height = height.max(0.1);
    let mut mesh = Mesh::default();
    let blobs = 2 + (random(key, 1, 2) * 2.0) as i32;
    for k in 0..blobs {
        let angle = random(key, k, 3) * std::f32::consts::TAU;
        let spread = height * 0.35 * k.min(1) as f32;
        let r = height * (0.38 + 0.2 * random(key, k, 4));
        mesh.blob(
            key.wrapping_add(k as u32 * 977),
            [angle.cos() * spread, angle.sin() * spread, r * 0.62],
            [r * 1.1, r * 1.1, r * 0.85],
            0,
            0.26,
            Some(-0.6),
            leaf.map(|c| c * (0.9 + 0.2 * random(key, k, 5))),
            0.55,
        );
    }
    mesh.finish(true, random(key, 6, 2) * std::f32::consts::TAU)
}

/// A tuft of bent grass blades or a small rosette of broader leaves.
pub(crate) fn ground_plant(key: u32, height: f32, colour: [f32; 3]) -> Vec<Face> {
    let broadleaf = random(key, 0, 8) < 0.21;
    let blades = if broadleaf { 6 } else { 9 };
    tuft(key, height, colour, blades, broadleaf)
}

/// How much detail a grass tuft gets at a distance: real 3-D blades near, a
/// clump of a few blades further, crossed cards at the edge of sight.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GrassLod {
    Blade,
    Clump,
    Card,
}

impl GrassLod {
    /// The band `metres` from the eye falls in: 0 to 30 blades, 30 to 100
    /// clumps, 100 to 250 cards, past that none (the ground shows alone).
    pub fn at(metres: f32) -> Option<Self> {
        match metres {
            m if m < 30.0 => Some(Self::Blade),
            m if m < 100.0 => Some(Self::Clump),
            m if m < 250.0 => Some(Self::Card),
            _ => None,
        }
    }
}

/// A grass tuft at one level of detail: the same key and height give the same
/// silhouette, only simpler with distance.
pub(crate) fn grass_tuft(key: u32, height: f32, colour: [f32; 3], lod: GrassLod) -> Vec<Face> {
    match lod {
        GrassLod::Blade => ground_plant(key, height, colour),
        GrassLod::Clump => tuft(key, height, colour, 5, false),
        GrassLod::Card => {
            // Two crossed tapered cards: no thickness, but no hole either.
            let mut faces = Vec::with_capacity(4);
            for side in 0..2 {
                let angle = side as f32 * std::f32::consts::FRAC_PI_2 + random(key, side, 1) * 0.6;
                let (sin, cos) = angle.sin_cos();
                let half = height * (0.26 + 0.16 * random(key, side, 2));
                let top = height * (0.62 + 0.38 * random(key, side, 3));
                let point = |out: f32, z: f32| [cos * out, sin * out, z];
                let corners = [
                    point(-half, -0.01),
                    point(half, -0.01),
                    point(half * 0.55, top),
                    point(-half * 0.55, top),
                ];
                let albedo = colour.map(|v| v * (0.84 + 0.36 * random(key, side, 4)));
                let normal = unit([-sin, cos, 0.35]);
                for indices in [[0, 1, 2], [0, 2, 3]] {
                    faces.push(Face {
                        points: indices.map(|i| corners[i]),
                        normals: [normal; 3],
                        ao: indices.map(|k| if k < 2 { 0.72 } else { 1.0 }),
                        albedo,
                    });
                }
            }
            faces
        }
    }
}

/// `blades` bent blades, each a base quad and a tip, in a ring round the root.
fn tuft(key: u32, height: f32, colour: [f32; 3], blades: i32, broadleaf: bool) -> Vec<Face> {
    let mut faces = Vec::with_capacity(blades as usize * 3);
    for blade in 0..blades {
        let angle = (blade as f32 + random(key, blade, 1)) * std::f32::consts::TAU / blades as f32;
        let (sin, cos) = angle.sin_cos();
        let tall = height * (0.44 + 0.56 * random(key, blade, 2));
        let width = tall * if broadleaf { 0.19 } else { 0.070 };
        let lean = tall * if broadleaf { 1.0 } else { 0.52 };
        let root = tall * 0.08 * random(key, blade, 3);
        let point = |out: f32, side: f32, z: f32| {
            [
                cos * (root + out) - sin * side,
                sin * (root + out) + cos * side,
                z,
            ]
        };
        let base = width * if broadleaf { 0.36 } else { 0.65 };
        let points = [
            point(0.0, -base, -0.014),
            point(0.0, base, -0.014),
            point(lean * 0.36, -width, tall * 0.64),
            point(lean * 0.36, width, tall * 0.64),
            point(lean, 0.0, tall * if broadleaf { 0.78 } else { 1.0 }),
        ];
        let tint = 0.83 + 0.39 * random(key, blade, 4);
        let albedo = colour.map(|v| v * tint);
        let normal = unit([-cos * 0.42, -sin * 0.42, 0.91]);
        for indices in [[0, 1, 3], [0, 3, 2], [2, 3, 4]] {
            faces.push(Face {
                points: indices.map(|k| points[k]),
                normals: [normal; 3],
                ao: indices.map(|k| if k < 2 { 0.68 } else { 1.0 }),
                albedo,
            });
        }
    }
    faces
}

/// Dryland succulents range from low barrels to branched columns.
pub(crate) fn cactus(key: u32, height: f32, green: [f32; 3]) -> Vec<Face> {
    let h = height.max(0.15);
    let mut mesh = Mesh::default();
    let yaw = random(key, 8, 3) * std::f32::consts::TAU;
    if h < 1.45 {
        mesh.blob(
            key,
            [0.0, 0.0, h * 0.43],
            [h * 0.55, h * 0.47, h * 0.57],
            0,
            0.17,
            Some(-0.78),
            green,
            0.55,
        );
        return mesh.finish(true, yaw);
    }
    let r = h * (0.066 + random(key, 2, 33) * 0.035);
    let top = [h * (random(key, 1, 33) - 0.5) * 0.10, 0.0, h - r * 0.66];
    mesh.trunk([0.0; 3], top, r, r * 0.83, 8, green);
    mesh.blob(
        key,
        top,
        [r * 0.83, r * 0.83, r * 0.67],
        0,
        0.04,
        Some(-0.12),
        green,
        0.65,
    );
    let arms = (random(key, 3, 33) * 4.0) as i32;
    for arm in 0..arms {
        let angle = (arm as f32 + random(key, arm, 34) * 0.32) * 2.39;
        let spread = h * (0.18 + random(key, arm, 35) * 0.11);
        let z = h * (0.34 + random(key, arm, 36) * 0.24);
        let at = [top[0] * z / h, 0.0, z];
        let bend = [
            angle.cos() * spread + at[0],
            angle.sin() * spread,
            z + h * 0.12,
        ];
        let tip = [
            bend[0] * 1.08,
            bend[1] * 1.08,
            bend[2] + h * (0.15 + random(key, arm, 37) * 0.16),
        ];
        let width = r * (0.53 + random(key, arm, 38) * 0.19);
        let tint = green.map(|v| v * (0.86 + random(key, arm, 39) * 0.17));
        mesh.trunk(at, bend, width * 0.87, width, 5, tint);
        mesh.trunk(bend, tip, width, width * 0.72, 5, tint);
        mesh.blob(
            key ^ arm as u32,
            tip,
            [width * 0.72; 3],
            0,
            0.03,
            Some(-0.13),
            tint,
            0.61,
        );
    }
    mesh.finish(true, yaw)
}

/// A broadleaf tree of about `height` metres: a leaning trunk and a crown of overlapping blobs.
pub fn broadleaf(key: u32, height: f32, leaf: [f32; 3], bark: [f32; 3]) -> Vec<Face> {
    let h = height.max(0.5);
    let lean = [
        (random(key, 1, 5) - 0.5) * 0.10 * h,
        (random(key, 2, 5) - 0.5) * 0.10 * h,
    ];
    let mut mesh = Mesh::default();
    let radius = 0.018 * h + 0.07;
    mesh.trunk(
        [0.0, 0.0, 0.0],
        [lean[0], lean[1], 0.55 * h],
        radius,
        radius * 0.55,
        6,
        bark,
    );
    let blobs = 3 + (random(key, 3, 5) * 2.0) as i32;
    let spread = 0.83 + random(key, 5, 5) * 0.42;
    let crown_height = 0.60 + random(key, 9, 5) * 0.12;
    for k in 0..blobs {
        let angle = (k as f32 + random(key, k, 6)) / blobs as f32 * std::f32::consts::TAU;
        let out = if k == 0 { 0.0 } else { 0.23 * h * spread };
        let rise = crown_height * h
            + if k == 0 {
                0.10 * h
            } else {
                (random(key, k, 7) - 0.4) * 0.19 * h
            };
        let r = h * (0.18 + 0.08 * random(key, k, 8));
        if k != 0 {
            mesh.trunk(
                [
                    lean[0] * 0.65,
                    lean[1] * 0.65,
                    h * (0.30 + 0.12 * random(key, k, 17)),
                ],
                [
                    lean[0] + angle.cos() * out,
                    lean[1] + angle.sin() * out,
                    rise - r * 0.19,
                ],
                radius * 0.46,
                radius * 0.13,
                4,
                bark,
            );
        }
        mesh.blob(
            key.wrapping_add(k as u32 * 7919),
            [
                lean[0] + angle.cos() * out,
                lean[1] + angle.sin() * out,
                rise,
            ],
            [
                r * 1.39 * spread,
                r * (0.95 + 0.35 * random(key, k, 18)),
                r * 0.95,
            ],
            u32::from(k == 0),
            0.31,
            Some(-0.7),
            leaf.map(|c| c * (0.86 + 0.28 * random(key, k, 9))),
            0.42,
        );
    }
    mesh.finish(true, random(key, 7, 5) * std::f32::consts::TAU)
}

/// A conifer of about `height` metres: a bare trunk below stacked skirts with ragged edges.
pub fn conifer(key: u32, height: f32, needle: [f32; 3], bark: [f32; 3]) -> Vec<Face> {
    let h = height.max(0.5);
    let mut mesh = Mesh::default();
    let radius = 0.011 * h + 0.06;
    mesh.trunk(
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 0.3 * h],
        radius,
        radius * 0.7,
        6,
        bark,
    );
    let tiers = 4 + (random(key, 1, 8) * 2.0) as i32;
    for i in 0..tiers {
        let share = i as f32 / tiers as f32;
        let foot = h * (0.12 + 0.62 * share);
        let top = if i == tiers - 1 { h } else { foot + h * 0.30 };
        let reach = h * 0.30 * (1.0 - 0.78 * share);
        let sides = 8usize;
        let ring: Vec<usize> = (0..sides)
            .map(|k| {
                let a = k as f32 / sides as f32 * std::f32::consts::TAU;
                let ragged = 1.0
                    + (random(key, i * 16 + k as i32, 9) - 0.5) * 0.34
                    + if k % 2 == 0 { 0.12 } else { -0.10 };
                mesh.vertex(
                    [a.cos() * reach * ragged, a.sin() * reach * ragged, foot],
                    0.45 + 0.4 * share,
                )
            })
            .collect();
        let apex = mesh.vertex([0.0, 0.0, top], 1.0);
        let shade = needle.map(|c| c * (0.88 + 0.24 * random(key, i, 10)));
        for k in 0..sides {
            mesh.tris.push((
                [apex, ring[k], ring[(k + 1) % sides]],
                shade,
                [0.0, 0.0, f32::NAN],
            ));
        }
    }
    mesh.finish(true, random(key, 8, 8) * std::f32::consts::TAU)
}

/// A low-cost silhouette for the same species. The branch structure is below
/// a pixel here, but keeping the tiering and crown outline preserves the stand.
pub(crate) fn distant_tree(
    key: u32,
    h: f32,
    conifer: bool,
    leaf: [f32; 3],
    bark: [f32; 3],
    mid: bool,
) -> Vec<Face> {
    let mut mesh = Mesh::default();
    if mid {
        mesh.trunk(
            [0.0; 3],
            [0.0, 0.0, h * 0.65],
            h * 0.018,
            h * 0.010,
            3,
            bark,
        );
    }
    if mid && !conifer {
        let spread = 0.86 + 0.30 * random(key, 5, 5);
        for k in 0..2 {
            let side = if k == 0 { -1.0 } else { 1.0 };
            mesh.blob(
                key ^ ((k + 1) * 0x4d59),
                [
                    side * h * 0.11,
                    h * (random(key, k as i32, 18) - 0.5) * 0.13,
                    h * (0.65 + 0.11 * random(key, k as i32, 7)),
                ],
                [
                    h * 0.29 * spread,
                    h * 0.22,
                    h * (0.20 + 0.055 * random(key, k as i32, 8)),
                ],
                0,
                0.28,
                Some(-0.66),
                leaf.map(|v| v * (0.88 + k as f32 * 0.14)),
                0.43,
            );
        }
        return mesh.finish(true, random(key, 7, 5) * std::f32::consts::TAU);
    }
    let crowns: &[(f32, f32, f32)] = if conifer {
        if mid {
            &[(0.24, 0.56, 0.28), (0.43, 0.78, 0.21), (0.64, 1.0, 0.14)]
        } else {
            &[(0.32, 0.76, 0.26), (0.61, 1.0, 0.16)]
        }
    } else {
        &[(0.62, 0.98, 0.32)]
    };
    for &(base, top, width) in crowns {
        let middle = [0.0, 0.0, h * (base + top) * 0.5];
        let apex = mesh.vertex([h * (random(key, 12, 9) - 0.5) * 0.13, 0.0, h * top], 1.0);
        let foot = mesh.vertex(
            [0.0, 0.0, h * if conifer { base - 0.02 } else { 0.31 }],
            0.49,
        );
        let radius = width * h * (0.89 + random(key, 11, 8) * 0.25);
        let ring = std::array::from_fn::<_, 6, _>(|k| {
            let angle = k as f32 * std::f32::consts::TAU / 6.0;
            let r = radius * (0.78 + 0.42 * random(key, k as i32, 45));
            mesh.vertex(
                [
                    angle.cos() * r,
                    angle.sin() * r,
                    h * (base + (random(key, k as i32, 46) - 0.5) * 0.10),
                ],
                0.68,
            )
        });
        for k in 0..6 {
            let next = (k + 1) % 6;
            mesh.tris.push(([apex, ring[k], ring[next]], leaf, middle));
            if mid || !conifer {
                mesh.tris.push(([foot, ring[next], ring[k]], leaf, middle));
            }
        }
    }
    mesh.finish(true, random(key, 7, 5) * std::f32::consts::TAU)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn woodland_has_groves_and_clearings_and_stays_fixed_across_rebases() {
        let mut low = 1.0_f32;
        let mut high = 0.0_f32;
        for x in -18..18 {
            for y in -18..18 {
                let p = [x as f32 * 57.0, 337.25, y as f32 * 57.0];
                let density = woodland(p, 0.90);
                low = low.min(density);
                high = high.max(density);
                assert!(
                    (density - woodland([p[0] + 32768.0, p[1], p[2] - 32768.0], 0.90)).abs()
                        < 0.001
                );
                assert_eq!(woodland(p, 0.2), 0.0);
            }
        }
        assert!(low < 0.1 && high > 0.9, "woodland range {low} to {high}");
    }

    const STONE: [f32; 3] = [0.29, 0.26, 0.22];
    const LEAF: [f32; 3] = [0.09, 0.21, 0.07];
    const BARK: [f32; 3] = [0.20, 0.14, 0.09];

    fn bounds(faces: &[Face]) -> ([f32; 3], [f32; 3]) {
        let mut low = [f32::INFINITY; 3];
        let mut high = [f32::NEG_INFINITY; 3];
        for p in faces.iter().flat_map(|f| f.points) {
            for k in 0..3 {
                low[k] = low[k].min(p[k]);
                high[k] = high[k].max(p[k]);
            }
        }
        (low, high)
    }

    #[test]
    fn objects_repeat_for_a_key_and_differ_between_keys() {
        for make in [
            (|k| rock(k, 1.0, STONE, 1)) as fn(u32) -> Vec<Face>,
            |k| broadleaf(k, 10.0, LEAF, BARK),
            |k| conifer(k, 10.0, LEAF, BARK),
            |k| bush(k, 1.5, LEAF),
        ] {
            assert_eq!(make(7), make(7));
            assert_ne!(make(7), make(8));
        }
    }

    #[test]
    fn every_object_stays_within_its_face_budget_and_size() {
        for key in 0..40 {
            for (faces, height) in [
                (rock(key, 1.0, STONE, 1), 1.4),
                (rock(key, 1.0, STONE, 0), 1.4),
                (broadleaf(key, 12.0, LEAF, BARK), 14.0),
                (conifer(key, 12.0, LEAF, BARK), 12.5),
                (bush(key, 1.5, LEAF), 2.0),
            ] {
                assert!(
                    !faces.is_empty() && faces.len() <= MAX_FACES,
                    "{}",
                    faces.len()
                );
                let (low, high) = bounds(&faces);
                assert!(high[2] <= height, "too tall: {}", high[2]);
                assert!(high[2] > 0.3 * height, "too short: {}", high[2]);
                assert!(low[2] >= -0.8, "sunk too deep: {}", low[2]);
                assert!(
                    (0..2).all(|k| high[k] - low[k] < height * 2.0),
                    "too wide: {low:?} {high:?}"
                );
            }
        }
    }

    #[test]
    fn stones_follow_rocky_ground_and_bushes_follow_wet_ground() {
        let lawn = rock_chance(0.2, 0.8, 1.0, false);
        let crag = rock_chance(0.8, 0.8, 1.0, false);
        assert!(crag > lawn * 2.0, "lawn {lawn}, crag {crag}");
        assert!(rock_chance(0.8, 0.0, 1.0, true) > crag);
        assert!(bush_chance(0.5, 0.9) > bush_chance(0.5, 0.2));
    }

    #[test]
    fn ground_plants_have_bent_blades_and_seeded_silhouettes() {
        let colour = [0.14, 0.26, 0.08];
        let grass = ground_plant(12, 0.5, colour);
        assert_eq!(grass, ground_plant(12, 0.5, colour));
        assert_ne!(grass, ground_plant(17, 0.5, colour));
        let (low, high) = bounds(&grass);
        assert!(low[2] < 0.0 && high[2] > 0.25 && high[2] <= 0.5);
        assert!(high[0] - low[0] > 0.10 && high[1] - low[1] > 0.10);
        assert!(grass.len() <= 27);
    }

    #[test]
    fn grass_thins_out_with_distance() {
        let colour = [0.2, 0.3, 0.1];
        let blade = grass_tuft(12, 0.5, colour, GrassLod::Blade);
        let clump = grass_tuft(12, 0.5, colour, GrassLod::Clump);
        let card = grass_tuft(12, 0.5, colour, GrassLod::Card);
        assert!(blade.len() > clump.len() && clump.len() > card.len());
        assert!(card.len() <= 4, "{} faces", card.len());
        assert_eq!(card, grass_tuft(12, 0.5, colour, GrassLod::Card));
        for faces in [&blade, &clump, &card] {
            let (low, high) = bounds(faces);
            assert!(
                low[2] >= -0.8 && high[2] > 0.2 && high[2] <= 0.5,
                "{low:?} {high:?}"
            );
        }
        assert_eq!(GrassLod::at(10.0), Some(GrassLod::Blade));
        assert_eq!(GrassLod::at(50.0), Some(GrassLod::Clump));
        assert_eq!(GrassLod::at(150.0), Some(GrassLod::Card));
        assert_eq!(GrassLod::at(300.0), None);
    }

    #[test]
    fn rocks_sit_in_the_ground_and_trees_stand_on_it() {
        for key in 0..20 {
            let (low, high) = bounds(&rock(key, 2.0, STONE, 1));
            assert!(
                low[2] < 0.0 && low[2] > -1.2,
                "the base is a little under: {}",
                low[2]
            );
            assert!(high[2] > 0.5 && high[2] < 2.4, "{}", high[2]);
            for faces in [
                broadleaf(key, 10.0, LEAF, BARK),
                conifer(key, 10.0, LEAF, BARK),
            ] {
                let (low, high) = bounds(&faces);
                assert!(
                    low[2].abs() < 1.0e-4,
                    "trunk starts at the ground: {}",
                    low[2]
                );
                assert!(high[2] > 6.0, "{}", high[2]);
            }
        }
    }

    #[test]
    fn normals_are_unit_and_point_out_of_the_object() {
        for faces in [
            rock(3, 1.0, STONE, 1),
            broadleaf(3, 10.0, LEAF, BARK),
            conifer(3, 10.0, LEAF, BARK),
        ] {
            for face in &faces {
                for n in face.normals {
                    assert!((dot(n, n) - 1.0).abs() < 1.0e-3, "{n:?}");
                }
            }
            // The topmost point's normal looks up, and most of the solid part (the crown, or
            // the whole rock) is turned away from its own middle.
            let vertices: Vec<_> = faces
                .iter()
                .flat_map(|f| f.points.into_iter().zip(f.normals))
                .collect();
            let top = vertices
                .iter()
                .max_by(|a, b| a.0[2].total_cmp(&b.0[2]))
                .unwrap();
            assert!(top.1[2] > 0.0, "{top:?}");
            let height = top.0[2];
            let solid: Vec<_> = vertices.iter().filter(|v| v.0[2] > 0.35 * height).collect();
            let middle: [f32; 3] = std::array::from_fn(|k| {
                solid.iter().map(|v| v.0[k]).sum::<f32>() / solid.len() as f32
            });
            let out = solid
                .iter()
                .filter(|v| dot(v.1, sub(v.0, middle)) > 0.0)
                .count();
            assert!(out * 10 >= solid.len() * 8, "{out} of {}", solid.len());
        }
    }

    #[test]
    fn faces_turned_to_the_sun_are_brighter_and_night_leaves_only_a_dim_sky() {
        let faces = broadleaf(5, 10.0, LEAF, BARK);
        let noon = Light::from_sun(Some([0.0, 0.0, 1.0]));
        let brightness = |light: &Light, up: bool| {
            faces
                .iter()
                .filter(|f| (f.normals[0][2] > 0.6) == up)
                .map(|f| f.colours(light)[0][1])
                .sum::<f32>()
                / faces
                    .iter()
                    .filter(|f| (f.normals[0][2] > 0.6) == up)
                    .count()
                    .max(1) as f32
        };
        assert!(brightness(&noon, true) > brightness(&noon, false) * 1.5);
        let night = Light::from_sun(Some([0.0, 0.0, -1.0]));
        assert_eq!(night.sun_gain, 0.0);
        assert!(brightness(&night, true) < brightness(&noon, true) * 0.35);
        // Stone keeps its warm hue (red above green) in any light.
        for face in rock(2, 1.0, STONE, 1) {
            let [r, g, _, _] = face.colours(&noon)[0];
            assert!(r >= g);
        }
    }

    #[test]
    fn a_missing_star_lights_from_overhead_and_budgets_hold_for_extreme_sizes() {
        assert_eq!(Light::from_sun(None).sun, [0.0, 0.0, 1.0]);
        for size in [0.0, 1.0e-6, 1.0e4] {
            assert!(rock(1, size, STONE, 9).len() <= MAX_FACES);
            assert!(broadleaf(1, size, LEAF, BARK).len() <= MAX_FACES);
            assert!(conifer(1, size, LEAF, BARK).len() <= MAX_FACES);
            assert!(bush(1, size, LEAF).len() <= MAX_FACES);
        }
    }
}
/// Optional local scenery meshes. The scatter field still owns placement and
/// picks procedural geometry whenever a local mesh or its skin is missing.
#[derive(Default)]
pub(crate) struct Scenery {
    plants: Option<ffe_render::ColourMap>,
    rocks: Option<ffe_render::ColourMap>,
    trees: Vec<std::sync::Arc<ffe_render::StaticMesh>>,
    bushes: Vec<std::sync::Arc<ffe_render::StaticMesh>>,
    stones: Vec<std::sync::Arc<ffe_render::StaticMesh>>,
}

pub(crate) enum SceneryKind {
    Tree,
    Bush,
    Rock,
}

impl Scenery {
    pub(crate) fn load(source: &crate::art_source::ArtSource) -> Self {
        let texture = |name: &str, id| {
            let bytes = source.read(&format!("Scenery/textures/{name}/albedo.png"))?;
            let (width, height, rgba) = crate::ffed3d::decode_png(&bytes).ok()?;
            Some(ffe_render::ColourMap {
                id,
                width,
                height,
                rgba: rgba.into(),
            })
        };
        let load = |name: &str, count| {
            (1..=count)
                .filter_map(|index| {
                    let path = format!("Scenery/{name}-{index}");
                    let bytes = source.scenery_mesh(&path)?;
                    match ffe_convert::xfile::read(&bytes) {
                        Ok(model) => scenery_mesh(&model).map(std::sync::Arc::new),
                        Err(error) => {
                            eprintln!("Modern scenery {path}: {error}");
                            None
                        }
                    }
                })
                .collect()
        };
        Self {
            plants: texture("plants", 13 << 40),
            rocks: texture("rocks", (13 << 40) + 1),
            trees: load("tree", 3),
            bushes: load("bush", 3),
            stones: load("rock", 8),
        }
    }

    /// The tree meshes (each one unit tall, standing on its own origin) and the plants picture
    /// they wear, when the art has both.
    pub(crate) fn trees(
        &self,
    ) -> Option<(
        &[std::sync::Arc<ffe_render::StaticMesh>],
        &ffe_render::ColourMap,
    )> {
        let plants = self.plants.as_ref()?;
        (!self.trees.is_empty()).then_some((self.trees.as_slice(), plants))
    }

    pub(crate) fn maps(&self, maps: &mut Vec<ffe_render::ColourMap>) -> [Option<u32>; 2] {
        [&self.plants, &self.rocks].map(|texture| {
            let index = maps.len() as u32;
            maps.push(texture.as_ref()?.clone());
            Some(index)
        })
    }

    pub(crate) fn instance(
        &self,
        kind: SceneryKind,
        key: u32,
        rows: [[f32; 3]; 3],
        origin: [f32; 3],
        maps: [Option<u32>; 2],
    ) -> Option<ffe_render::MeshInstance> {
        let (meshes, map) = match kind {
            SceneryKind::Tree => (&self.trees, maps[0]?),
            SceneryKind::Bush => (&self.bushes, maps[0]?),
            SceneryKind::Rock => (&self.stones, maps[1]?),
        };
        let mesh = meshes
            .get((key as usize).checked_rem(meshes.len())?)?
            .clone();
        Some(ffe_render::MeshInstance {
            mesh,
            rows,
            origin,
            map,
            landscaping: None,
            opacity: 1.0,
            shadow_only: false,
            woodland: None,
            geology: None,
            relief_weight: 0.0,
            windows: 0,
            indices: None,
        })
    }
}

fn scenery_mesh(model: &ffe_convert::xfile::Model) -> Option<ffe_render::StaticMesh> {
    let mut bounds = [[f32::INFINITY; 3], [f32::NEG_INFINITY; 3]];
    for point in model.triangles.iter().flat_map(|face| face.positions) {
        for k in 0..3 {
            bounds[0][k] = bounds[0][k].min(point[k]);
            bounds[1][k] = bounds[1][k].max(point[k]);
        }
    }
    let height = bounds[1][1] - bounds[0][1];
    if !height.is_finite() || height <= 1.0e-5 {
        return None;
    }
    let origin = [
        0.5 * (bounds[0][0] + bounds[1][0]),
        bounds[0][1],
        0.5 * (bounds[0][2] + bounds[1][2]),
    ];
    let normalise = |point: [f32; 3]| std::array::from_fn(|k| (point[k] - origin[k]) / height);
    let mut vertices = Vec::with_capacity(model.triangles.len() * 3);
    for face in &model.triangles {
        let normals = face.normals?;
        let uvs = face.uvs?;
        for k in 0..3 {
            vertices.push(ffe_render::MeshVertex {
                position: normalise(face.positions[k]),
                landscape: -1.0,
                normal: normals[k],
                uv: uvs[k],
                colour: [1.0; 4],
                canopy: 0.0,
                terrain_y: 0.0,
                relief: [0.0; 3],
            });
        }
    }
    Some(ffe_render::StaticMesh {
        vertices,
        bounds: bounds.map(normalise),
    })
}

#[cfg(test)]
#[test]
#[ignore = "Local-only: needs a prepared Scenery pack under FFE_SCENERY_DIR"]
fn the_local_scenery_pack_supplies_normalised_meshes_and_skins() {
    let source = crate::art_source::ArtSource::Folder(
        std::env::var_os("FFE_SCENERY_DIR")
            .expect("prepared assets directory")
            .into(),
    );
    let scenery = Scenery::load(&source);
    assert_eq!(
        (
            scenery.trees.len(),
            scenery.bushes.len(),
            scenery.stones.len()
        ),
        (3, 3, 8)
    );
    let mut maps = Vec::new();
    let bindings = scenery.maps(&mut maps);
    assert_eq!(bindings, [Some(0), Some(1)]);
    assert!(maps[0].rgba.chunks_exact(4).any(|pixel| pixel[3] < 128));
    for mesh in scenery
        .trees
        .iter()
        .chain(&scenery.bushes)
        .chain(&scenery.stones)
    {
        assert_eq!([mesh.bounds[0][1], mesh.bounds[1][1]], [0.0, 1.0]);
        assert!(!mesh.vertices.is_empty());
        assert!(mesh.vertices.iter().all(|v| v
            .position
            .iter()
            .chain(&v.normal)
            .chain(&v.uv)
            .all(|x| x.is_finite())));
    }
}
