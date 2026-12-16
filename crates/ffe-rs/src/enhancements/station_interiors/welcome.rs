//! The welcome spot on the bay's screens: the station turning over its world, with its
//! name, its system and whose space it is.
//!
//! Drawn live as a small scene ([`scene`]) with a layer of lettering over it ([`art`]),
//! so the names are always those of the place. Presentation only.

use super::channel::Channel;
use ffe_render::{Batch, ColourMap, FaceTexture, Light, MeshInstance, Projection, Scene, Triangle};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::OnceLock;

/// The spot's length.
pub const SECONDS: f32 = 14.0;
pub(super) const WIDTH: u32 = ffe_render::SCREEN_SIZE[0];
pub(super) const HEIGHT: u32 = ffe_render::SCREEN_SIZE[1];
pub(super) const X_SCALE: f32 = 1.6;
pub(super) const Y_SCALE: f32 = 3.2;
/// Towards the sun, in the spot's own view space.
pub(super) const SUN: [f32; 3] = [-0.66, 0.36, -0.66];

/// Whose space the system is, from the galaxy record's allegiance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Faction {
    Empire,
    Federation,
    Alliance,
    Independent,
}

impl Faction {
    pub fn of(allegiance: u16) -> Self {
        match allegiance {
            1 => Self::Empire,
            2 => Self::Federation,
            3 => Self::Alliance,
            _ => Self::Independent,
        }
    }

    pub(super) fn line(self) -> &'static str {
        match self {
            Self::Empire => "IMPERIAL SPACE",
            Self::Federation => "FEDERAL SPACE",
            Self::Alliance => "ALLIANCE SPACE",
            Self::Independent => "INDEPENDENT SYSTEM",
        }
    }

    pub(super) fn colour(self) -> [f32; 3] {
        match self {
            Self::Empire => [236.0, 190.0, 84.0],
            Self::Federation => [112.0, 188.0, 255.0],
            Self::Alliance => [118.0, 226.0, 150.0],
            Self::Independent => [236.0, 150.0, 96.0],
        }
    }
}

/// The look of the world under the station.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Globe {
    Living,
    Rock,
    Ice,
    Giant,
}

impl Globe {
    /// From a body's solid radius in millimetres and its temperature in kelvin.
    pub fn of(radius: i64, kelvin: i16) -> Self {
        if radius > 16_000_000_000 {
            Self::Giant
        } else if kelvin < 220 {
            Self::Ice
        } else if kelvin <= 320 {
            Self::Living
        } else {
            Self::Rock
        }
    }
}

/// The sky and world behind the station: it does not move, so it is built once a card.
pub(crate) struct Backdrop {
    pub(super) faces: Vec<Triangle>,
    /// Faces seen through.
    pub(super) halo: Vec<Triangle>,
}

impl Backdrop {
    pub(crate) fn new(card: &Channel) -> Self {
        let (mut faces, mut halo) = (Vec::new(), Vec::new());
        sky(card, &mut faces);
        globe(card, &mut faces, &mut halo);
        Self { faces, halo }
    }
}

/// The station's own art, unturned about its origin: its large parts kept on the GPU,
/// the rest as faces.
#[derive(Default)]
pub(crate) struct Craft {
    pub meshes: Vec<MeshInstance>,
    pub triangles: Vec<Triangle>,
    pub colour_maps: Vec<ColourMap>,
}

pub(super) fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub(super) fn unit(v: [f32; 3]) -> [f32; 3] {
    let length = dot(v, v).sqrt().max(1.0e-6);
    v.map(|c| c / length)
}

pub(super) fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t)
}

pub(super) fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

pub(super) fn hash(x: i32, y: i32, z: i32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x9e37_79b9)
        ^ (y as u32).wrapping_mul(0x85eb_ca6b)
        ^ (z as u32).wrapping_mul(0xc2b2_ae35);
    h = (h ^ (h >> 15)).wrapping_mul(0x7feb_352d);
    (h >> 8) as f32 / 16_777_216.0
}

fn noise(p: [f32; 3]) -> f32 {
    let cell = p.map(f32::floor);
    let [x, y, z] = std::array::from_fn(|k| smooth(p[k] - cell[k]));
    let at = |dx: i32, dy: i32, dz: i32| {
        hash(
            cell[0] as i32 + dx,
            cell[1] as i32 + dy,
            cell[2] as i32 + dz,
        )
    };
    let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let layer = |dz| {
        lerp(
            lerp(at(0, 0, dz), at(1, 0, dz), x),
            lerp(at(0, 1, dz), at(1, 1, dz), x),
            y,
        )
    };
    lerp(layer(0), layer(1), z)
}

pub(super) fn cloudy(p: [f32; 3]) -> f32 {
    (0..5)
        .map(|octave| {
            let scale = (1 << octave) as f32;
            noise(p.map(|c| c * scale)) / scale
        })
        .sum::<f32>()
        / 1.9375
}

fn plain(positions: [[f32; 3]; 3], colours: [[f32; 4]; 3]) -> Triangle {
    Triangle {
        positions,
        colours,
        texture: Some(FaceTexture::lift_strip()),
        fire: None,
        normals: None,
    }
}

/// An unlit four-cornered face, corners in order round it.
pub(super) fn quad(faces: &mut Vec<Triangle>, corners: [[f32; 3]; 4], colours: [[f32; 4]; 4]) {
    for face in [[0, 1, 2], [0, 2, 3]] {
        faces.push(plain(face.map(|k| corners[k]), face.map(|k| colours[k])));
    }
}

fn sky(card: &Channel, faces: &mut Vec<Triangle>) {
    let z = 6_000.0;
    let [w, h] = [z / X_SCALE, z / Y_SCALE];
    let tint = card.faction.colour().map(|c| c / 255.0);
    let deep = |k: f32| [tint[0] * k, tint[1] * k, tint[2] * k + 0.015, 1.0];
    quad(
        faces,
        [[-w, -h, z], [w, -h, z], [w, h, z], [-w, h, z]],
        [deep(0.012), deep(0.05), deep(0.10), deep(0.015)],
    );
    for star in 0..260 {
        let r = |k| hash(star, k, card.seed as i32);
        let z = 5_900.0;
        let x = (r(0) * 2.0 - 1.0) * z / X_SCALE;
        let y = (r(1) * 2.0 - 1.0) * z / Y_SCALE;
        let size = 3.0 + 9.0 * r(2).powi(3);
        let level = 0.2 + 0.7 * r(3).powi(2);
        let colour = [level, level, level * (0.9 + 0.35 * r(4)), 1.0];
        quad(
            faces,
            [
                [x - size, y, z],
                [x, y - size, z],
                [x + size, y, z],
                [x, y + size, z],
            ],
            [colour; 4],
        );
    }
}

/// The surface colour of a world at a point of the unit sphere.
fn ground(card: &Channel, p: [f32; 3]) -> [f32; 3] {
    let offset = (card.seed % 977) as f32 * 0.37;
    let at = |scale: f32| p.map(|c| c * scale + offset);
    let rough = cloudy(at(2.3));
    let latitude = p[1].abs();
    match card.globe {
        Globe::Living => {
            let sea = mix([0.03, 0.11, 0.26], [0.06, 0.25, 0.40], rough * 1.4);
            let land = mix(
                [0.13, 0.27, 0.10],
                [0.48, 0.40, 0.24],
                smooth((cloudy(at(5.1)) - 0.4) * 3.5),
            );
            let surface = mix(sea, land, smooth((rough - 0.51) * 18.0));
            let capped = mix(
                surface,
                [0.86, 0.90, 0.94],
                smooth((latitude - 0.82) * 12.0),
            );
            let drift = at(3.4);
            let cloud = cloudy([drift[0], drift[1] * 2.2, drift[2]]);
            mix(
                capped,
                [0.92, 0.94, 0.97],
                smooth((cloud - 0.53) * 4.5) * 0.85,
            )
        }
        Globe::Rock => {
            let base = mix([0.20, 0.13, 0.09], [0.62, 0.43, 0.27], rough * 1.5 - 0.2);
            let pits = cloudy(at(9.0));
            base.map(|c| c * (0.78 + 0.44 * pits))
        }
        Globe::Ice => mix(
            [0.40, 0.52, 0.66],
            [0.90, 0.94, 0.98],
            smooth((cloudy(at(4.0)) - 0.35) * 2.6),
        ),
        Globe::Giant => {
            let warp = p[1] * 11.0 + (rough - 0.5) * 3.2;
            let band = 0.5 + 0.5 * warp.sin();
            let fine = 0.5 + 0.5 * (warp * 3.7).sin();
            let warm = card.seed & 1 == 0;
            let (low, high) = if warm {
                ([0.46, 0.27, 0.16], [0.88, 0.76, 0.56])
            } else {
                ([0.12, 0.25, 0.48], [0.50, 0.72, 0.84])
            };
            mix(low, high, band * 0.75 + fine * 0.25)
        }
    }
}

/// The world's centre and radius in the spot.
fn world_place(card: &Channel) -> ([f32; 3], f32) {
    if card.orbital {
        ([560.0, -1_330.0, 3_000.0], 1_200.0)
    } else {
        ([1_000.0, -340.0, 3_000.0], 780.0)
    }
}

fn globe(card: &Channel, faces: &mut Vec<Triangle>, halo: &mut Vec<Triangle>) {
    let (centre, radius) = world_place(card);
    let (rings, around) = (56_usize, 128_usize);
    let sun = unit(SUN);
    let air = match card.globe {
        Globe::Living => [0.35, 0.62, 1.0],
        Globe::Rock => [0.85, 0.55, 0.35],
        Globe::Ice => [0.70, 0.85, 1.0],
        Globe::Giant => [0.85, 0.75, 0.62],
    };
    let vertex = |ring: usize, step: usize| -> ([f32; 3], [f32; 4]) {
        // Closer rings toward the limb, where the surface turns away fastest.
        let polar = (ring as f32 / rings as f32).sqrt() * 1.78;
        let turn = step as f32 / around as f32 * std::f32::consts::TAU;
        let normal = [
            polar.sin() * turn.cos(),
            polar.sin() * turn.sin(),
            -polar.cos(),
        ];
        let lit = smooth(dot(normal, sun) * 1.5 + 0.12);
        let rim = (1.0 + normal[2]).clamp(0.0, 1.0).powi(3);
        // The poles lie to the sides, so that no cap fills the visible limb.
        let surface = ground(card, [normal[1], normal[0], normal[2]]);
        let colour: [f32; 3] = std::array::from_fn(|k| {
            surface[k] * (0.03 + 0.78 * lit) + air[k] * rim * (0.05 + 0.38 * lit)
        });
        (
            std::array::from_fn(|k| centre[k] + normal[k] * radius),
            [colour[0], colour[1], colour[2], 1.0],
        )
    };
    let grid: Vec<_> = (0..=rings)
        .flat_map(|ring| (0..=around).map(move |step| (ring, step)))
        .map(|(ring, step)| vertex(ring, step))
        .collect();
    let at = |ring: usize, step: usize| grid[ring * (around + 1) + step];
    for ring in 0..rings {
        for step in 0..around {
            let corners = [
                at(ring, step),
                at(ring + 1, step),
                at(ring + 1, step + 1),
                at(ring, step + 1),
            ];
            quad(faces, corners.map(|c| c.0), corners.map(|c| c.1));
        }
    }
    // The air past the limb, fading out, as seen from the eye.
    let range = dot(centre, centre).sqrt();
    let limb = radius * range / (range * range - radius * radius).sqrt();
    let z = centre[2];
    let place = |turn: f32, by: f32| {
        [
            centre[0] + turn.cos() * limb * by,
            centre[1] + turn.sin() * limb * by,
            z,
        ]
    };
    for step in 0..around {
        let [a, b] = [step, step + 1].map(|k| k as f32 / around as f32 * std::f32::consts::TAU);
        let glow = |turn: f32| {
            let lit = smooth(turn.cos() * sun[0] + turn.sin() * sun[1] + 0.55);
            [air[0], air[1], air[2], 0.45 * lit]
        };
        let clear = [air[0], air[1], air[2], 0.0];
        quad(
            halo,
            [
                place(a, 0.995),
                place(b, 0.995),
                place(b, 1.06),
                place(a, 1.06),
            ],
            [glow(a), glow(b), clear, clear],
        );
    }
}

/// A port on the ground: rings spreading from a light on the world.
fn beacon(card: &Channel, seconds: f32, faces: &mut Vec<Triangle>) {
    let (centre, radius) = world_place(card);
    let normal = unit([-0.46, 0.20, -0.86]);
    let across = unit([-normal[2], 0.0, normal[0]]);
    let up = [
        normal[1] * across[2] - normal[2] * across[1],
        normal[2] * across[0] - normal[0] * across[2],
        normal[0] * across[1] - normal[1] * across[0],
    ];
    let spot = |turn: f32, out: f32| -> [f32; 3] {
        std::array::from_fn(|k| {
            centre[k]
                + normal[k] * radius * 1.012
                + (across[k] * turn.cos() + up[k] * turn.sin()) * out
        })
    };
    let tint = card.faction.colour().map(|c| c / 255.0 * 1.2);
    let mut ring = |inner: f32, outer: f32, level: f32| {
        for step in 0..48 {
            let [a, b] = [step, step + 1].map(|k| k as f32 / 48.0 * std::f32::consts::TAU);
            let colour = [tint[0] * level, tint[1] * level, tint[2] * level, 1.0];
            quad(
                faces,
                [
                    spot(a, inner),
                    spot(b, inner),
                    spot(b, outer),
                    spot(a, outer),
                ],
                [colour; 4],
            );
        }
    };
    ring(0.0, 16.0, 1.0);
    for wave in 0..2 {
        let age = (seconds * 0.6 + wave as f32 * 0.5).fract();
        let size = 30.0 + 150.0 * age;
        ring(size, size + 7.0 * (1.0 - age) + 1.0, 1.0 - 0.6 * age);
    }
}

/// A station's bare plate: body and trim alike.
pub(super) const PLATE: [[f32; 3]; 2] = [[0.25, 0.26, 0.28], [0.25, 0.26, 0.28]];

/// A model from its own faces, in a plate finish of `paint`'s body and trim colours,
/// for when there is no art.
pub(super) fn hulled(hull: &[[[f32; 3]; 4]], model: u32, paint: [[f32; 3]; 2]) -> Craft {
    let mut triangles = Vec::new();
    for (index, quad) in hull.iter().enumerate() {
        let edge = |k: usize| -> [f32; 3] { std::array::from_fn(|i| quad[k][i] - quad[0][i]) };
        let (u, v) = (edge(2), edge(3));
        let first = edge(1);
        // A triangle written as a quad repeats a corner: take the wider pair of edges.
        let cross = |a: [f32; 3], b: [f32; 3]| -> [f32; 3] {
            std::array::from_fn(|i| {
                a[(i + 1) % 3] * b[(i + 2) % 3] - a[(i + 2) % 3] * b[(i + 1) % 3]
            })
        };
        let (a, b) = (cross(first, u), cross(u, v));
        let normal = unit(if dot(a, a) > dot(b, b) { a } else { b });
        let level = 0.80 + 0.40 * hash(index as i32, 7, model as i32);
        // Trim in runs, so it reads as panels and not as speckle.
        let colour = paint[usize::from(hash(index as i32 / 7, 3, model as i32) < 0.24)];
        for face in [[0, 1, 2], [0, 2, 3]] {
            triangles.push(Triangle {
                positions: face.map(|k| quad[k]),
                colours: [[colour[0] * level, colour[1] * level, colour[2] * level, 1.0]; 3],
                texture: None,
                fire: None,
                normals: Some([normal; 3]),
            });
        }
    }
    Craft {
        triangles,
        ..Craft::default()
    }
}

/// `craft` turned by `turn` about its middle, brought to `radius` and set at `at`.
pub(super) fn posed(
    craft: &Craft,
    turn: impl Fn([f32; 3]) -> [f32; 3],
    radius: f32,
    at: [f32; 3],
) -> (Vec<Triangle>, Vec<MeshInstance>) {
    // Everything's corners: each face's, and each kept part's box.
    let corners = || {
        let faces = craft.triangles.iter().flat_map(|face| face.positions);
        let boxes = craft.meshes.iter().flat_map(|part| {
            (0..8).map(move |corner| {
                let p: [f32; 3] = std::array::from_fn(|k| part.mesh.bounds[(corner >> k) & 1][k]);
                std::array::from_fn(|k| {
                    part.origin[k] + (0..3).map(|axis| part.rows[axis][k] * p[axis]).sum::<f32>()
                })
            })
        });
        faces.chain(boxes)
    };
    let (mut low, mut high) = ([f32::MAX; 3], [f32::MIN; 3]);
    for p in corners() {
        for k in 0..3 {
            low[k] = low[k].min(p[k]);
            high[k] = high[k].max(p[k]);
        }
    }
    let middle: [f32; 3] = std::array::from_fn(|k| (low[k] + high[k]) * 0.5);
    let reach = corners()
        .map(|p| {
            let d: [f32; 3] = std::array::from_fn(|k| p[k] - middle[k]);
            dot(d, d).sqrt()
        })
        .fold(1.0e-3, f32::max);
    let size = radius / reach;
    let place = |p: [f32; 3]| -> [f32; 3] {
        let v = turn(std::array::from_fn(|k| (p[k] - middle[k]) * size));
        std::array::from_fn(|k| v[k] + at[k])
    };
    let faces = craft
        .triangles
        .iter()
        .map(|face| {
            let positions = face.positions.map(&place);
            let normals = face.normals.map(|normals| {
                normals.map(|normal| {
                    let normal = turn(normal);
                    // A plate with no art is lit on whichever side is seen.
                    if face.texture.is_none() && dot(normal, positions[0]) > 0.0 {
                        normal.map(|v| -v)
                    } else {
                        normal
                    }
                })
            });
            Triangle {
                positions,
                normals,
                ..*face
            }
        })
        .collect();
    let meshes = craft
        .meshes
        .iter()
        .map(|part| MeshInstance {
            rows: part.rows.map(|row| turn(row).map(|v| v * size)),
            origin: place(part.origin),
            ..part.clone()
        })
        .collect();
    (faces, meshes)
}

/// A turn about the upright, then the nose-to-tail axis, in radians.
pub(super) fn yawed([x, y, z]: [f32; 3], by: f32) -> [f32; 3] {
    let (s, c) = by.sin_cos();
    [x * c + z * s, y, -x * s + z * c]
}

/// A turn about the across axis: negative shows the top.
pub(super) fn pitched([x, y, z]: [f32; 3], by: f32) -> [f32; 3] {
    let (s, c) = by.sin_cos();
    [x, y * c - z * s, y * s + z * c]
}

/// One screen's scene: `backdrop`, and a lit `subject` drawn over it.
pub(super) fn picture(
    seconds: f32,
    backdrop: &Backdrop,
    subject: Option<(Vec<Triangle>, Vec<MeshInstance>)>,
    colour_maps: Vec<ColourMap>,
) -> Scene {
    let mut batches = vec![Batch {
        triangles: backdrop.faces.clone(),
        translucent_faces: backdrop.halo.clone(),
        ..Batch::default()
    }];
    if let Some((triangles, meshes)) = subject {
        batches.push(Batch {
            triangles,
            meshes,
            light: Some(Light {
                direction: unit(SUN),
                colour: [0.92, 0.88, 0.82],
                ambient: 0.20,
                ship: false,
                building: false,
                hull: None,
            }),
            ..Batch::default()
        });
    }
    Scene {
        width: WIDTH,
        height: HEIGHT,
        background: None,
        projection: Projection {
            x_scale: X_SCALE,
            y_scale: Y_SCALE,
            near: 8.0,
            y_offset: 0.0,
        },
        batches,
        water: Default::default(),
        shadow_sun: None,
        local_lights: Vec::new(),
        secondary_stars: Vec::new(),
        surface_shadow: None,
        bloom: 0.0,
        time: seconds,
        sky: None,
        supersample: 1.0,
        maps: Vec::new(),
        palettes: Vec::new(),
        colour_maps,
    }
}

/// The spot's picture `seconds` into it.
pub(super) fn scene(
    card: &Channel,
    seconds: f32,
    backdrop: &Backdrop,
    craft: Option<&Craft>,
) -> Scene {
    let station = craft.filter(|_| card.orbital).map(|craft| {
        // About the docking axis first, then tipped to be seen from a corner.
        let turn = |[x, y, z]: [f32; 3]| {
            let (s, c) = (seconds * 0.24).sin_cos();
            pitched(yawed([x * c - y * s, x * s + y * c, z], 0.62), -0.34)
        };
        let drift = (seconds * 0.45).sin() * 8.0;
        posed(craft, turn, 215.0, [385.0, 40.0 + drift, 1_150.0])
    });
    let mut backdrop_faces = Backdrop {
        faces: Vec::new(),
        halo: Vec::new(),
    };
    let shown = if card.orbital {
        backdrop
    } else {
        backdrop_faces.faces.clone_from(&backdrop.faces);
        backdrop_faces.halo.clone_from(&backdrop.halo);
        beacon(card, seconds, &mut backdrop_faces.faces);
        &backdrop_faces
    };
    picture(
        seconds,
        shown,
        station,
        craft.map_or_else(Vec::new, |craft| craft.colour_maps.clone()),
    )
}

// Lettering ------------------------------------------------------------------------------------

fn font() -> &'static fontdue::Font {
    static FONT: OnceLock<fontdue::Font> = OnceLock::new();
    FONT.get_or_init(|| {
        let read = |bytes: Vec<u8>| {
            fontdue::Font::from_bytes(bytes, fontdue::FontSettings::default()).ok()
        };
        [
            "C:/Windows/Fonts/bahnschrift.ttf",
            "C:/Windows/Fonts/segoeuib.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
            "/System/Library/Fonts/Supplemental/Arial Bold.ttf",
        ]
        .iter()
        .filter_map(|path| std::fs::read(path).ok())
        .find_map(read)
        .or_else(|| read(epaint_default_fonts::UBUNTU_LIGHT.to_vec()))
        .expect("the bundled font parses")
    })
}

pub(super) type Glyph = Rc<(fontdue::Metrics, Vec<u8>)>;

pub(super) fn glyph(ch: char, size: f32) -> Glyph {
    thread_local! {
        static GLYPHS: RefCell<HashMap<(char, u32), Glyph>> = RefCell::new(HashMap::new());
    }
    GLYPHS.with(|cache| {
        cache
            .borrow_mut()
            .entry((ch, size.to_bits()))
            .or_insert_with(|| Rc::new(font().rasterize(ch, size)))
            .clone()
    })
}

/// A straight-alpha picture.
pub(super) struct Canvas(pub Vec<u8>);

impl Canvas {
    /// Lay `rgb` over one pixel with `alpha`.
    pub(super) fn blend(&mut self, x: i32, y: i32, rgb: [f32; 3], alpha: f32) {
        if x < 0 || y < 0 || x >= WIDTH as i32 || y >= HEIGHT as i32 || alpha <= 0.0 {
            return;
        }
        let at = (y as usize * WIDTH as usize + x as usize) * 4;
        let texel = &mut self.0[at..at + 4];
        let alpha = alpha.min(1.0);
        let under = f32::from(texel[3]) / 255.0;
        let total = alpha + under * (1.0 - alpha);
        for k in 0..3 {
            let mixed = (rgb[k] * alpha + f32::from(texel[k]) * under * (1.0 - alpha)) / total;
            texel[k] = mixed.clamp(0.0, 255.0) as u8;
        }
        texel[3] = (total * 255.0).round() as u8;
    }

    pub(super) fn fill(&mut self, [x0, y0, x1, y1]: [i32; 4], rgb: [f32; 3], alpha: f32) {
        for y in y0..y1 {
            for x in x0..x1 {
                self.blend(x, y, rgb, alpha);
            }
        }
    }

    /// Lettering with its baseline at `y`, `spacing` between letters, over a soft shadow.
    pub(super) fn text(
        &mut self,
        [x, y]: [f32; 2],
        content: &str,
        size: f32,
        spacing: f32,
        rgb: [f32; 3],
        alpha: f32,
    ) {
        for (offset, colour, strength) in [(3, [0.0; 3], 0.7), (0, rgb, 1.0)] {
            let mut pen = x;
            for ch in content.chars() {
                let glyph = glyph(ch, size);
                let (metrics, coverage) = (&glyph.0, &glyph.1);
                let left = (pen + metrics.xmin as f32).round() as i32 + offset;
                let top = (y - metrics.ymin as f32).round() as i32 - metrics.height as i32 + offset;
                for row in 0..metrics.height {
                    for column in 0..metrics.width {
                        let cover = f32::from(coverage[row * metrics.width + column]) / 255.0;
                        self.blend(
                            left + column as i32,
                            top + row as i32,
                            colour,
                            cover * alpha * strength,
                        );
                    }
                }
                pen += metrics.advance_width + spacing;
            }
        }
    }

    /// Black over everything as a spot comes on and goes off.
    pub(super) fn fade(&mut self, seconds: f32, length: f32) {
        let level = smooth(seconds / 0.25).min(smooth((length - seconds) / 0.25));
        if level >= 1.0 {
            return;
        }
        let black = 1.0 - level;
        for texel in self.0.chunks_exact_mut(4) {
            let under = f32::from(texel[3]) / 255.0;
            let total = black + under * (1.0 - black);
            let kept = if total > 0.0 {
                under * (1.0 - black) / total
            } else {
                0.0
            };
            for c in &mut texel[..3] {
                *c = (f32::from(*c) * kept) as u8;
            }
            texel[3] = (total * 255.0).round() as u8;
        }
    }

    /// The faction's mark about `centre`.
    pub(super) fn emblem(&mut self, faction: Faction, centre: [f32; 2], radius: f32, alpha: f32) {
        let colour = faction.colour();
        let reach = radius.ceil() as i32 + 2;
        for dy in -reach..=reach {
            for dx in -reach..=reach {
                let p = [dx as f32 / radius, dy as f32 / radius];
                let distance = emblem_distance(faction, p) * radius;
                let cover = (0.5 - distance).clamp(0.0, 1.0);
                self.blend(
                    centre[0] as i32 + dx,
                    centre[1] as i32 + dy,
                    colour,
                    cover * alpha,
                );
            }
        }
    }
}

/// Signed distance to a faction's mark, in a circle of radius 1.
fn emblem_distance(faction: Faction, [x, y]: [f32; 2]) -> f32 {
    let round = |cx: f32, cy: f32, r: f32, half: f32| ((x - cx).hypot(y - cy) - r).abs() - half;
    let diamond = |r: f32| (x.abs() + y.abs() - r) * std::f32::consts::FRAC_1_SQRT_2;
    match faction {
        // A ringed five-pointed star.
        Faction::Federation => {
            let angle = x.atan2(-y);
            let sector = std::f32::consts::TAU / 5.0;
            let within = (angle.rem_euclid(sector) / sector - 0.5).abs() * 2.0;
            let star = x.hypot(y) - (0.27 + 0.39 * within * within);
            round(0.0, 0.0, 0.90, 0.075).min(star)
        }
        // Nested diamonds under a bar.
        Faction::Empire => (diamond(0.98).abs() - 0.075)
            .min(diamond(0.46))
            .min((y.abs() - 0.06).max(x.abs() - 0.98)),
        // Three linked rings.
        Faction::Alliance => round(0.0, -0.40, 0.46, 0.07)
            .min(round(-0.38, 0.28, 0.46, 0.07))
            .min(round(0.38, 0.28, 0.46, 0.07)),
        // A free hexagon about a point.
        Faction::Independent => {
            let (ax, ay) = (x.abs(), y.abs());
            let hexagon = (ax * 0.866 + ay * 0.5).max(ay) - 0.84;
            (hexagon.abs() - 0.075).min(x.hypot(y) - 0.24)
        }
    }
}

/// `text`'s width at `size`.
pub(super) fn width(text: &str, size: f32, spacing: f32) -> f32 {
    text.chars()
        .map(|ch| glyph(ch, size).0.advance_width + spacing)
        .sum()
}

/// The largest of `size` downward, to `least`, at which `text` fits in `room`.
pub(super) fn fitted(text: &str, size: f32, least: f32, room: f32) -> f32 {
    (size * room / width(text, size, 0.0).max(1.0))
        .min(size)
        .max(least)
        .floor()
}

/// The unmoving part of the lettering: the shade behind the words and the foot's band.
pub(super) fn shade(faction: Faction) -> &'static [u8] {
    static SHADES: [OnceLock<Vec<u8>>; 4] = [const { OnceLock::new() }; 4];
    SHADES[faction as usize].get_or_init(|| {
        let mut canvas = Canvas(vec![0; (WIDTH * HEIGHT * 4) as usize]);
        let accent = faction.colour();
        for x in 0..760 {
            let alpha = 0.68 * (1.0 - smooth((x as f32 - 360.0) / 400.0));
            canvas.fill([x, 0, x + 1, HEIGHT as i32], [3.0, 7.0, 16.0], alpha);
        }
        canvas.fill([0, 0, WIDTH as i32, 8], accent, 0.95);
        canvas.fill(
            [0, 446, WIDTH as i32, HEIGHT as i32],
            [4.0, 9.0, 20.0],
            0.86,
        );
        canvas.fill([0, 446, WIDTH as i32, 449], accent, 0.9);
        canvas.0
    })
}

/// The spot's lettering at `seconds`: straight-alpha RGBA of [`ffe_render::SCREEN_SIZE`].
pub(super) fn art(card: &Channel, seconds: f32) -> Vec<u8> {
    let mut canvas = Canvas(shade(card.faction).to_vec());
    let time = seconds.rem_euclid(SECONDS);
    let accent = card.faction.colour();
    // Each line slides in after the one before; all leave together at the end.
    let line = |start: f32| {
        let arrived = smooth((time - start) / 0.55);
        let alpha = arrived * smooth((SECONDS - time) / 0.4);
        (alpha, (arrived - 1.0) * 70.0)
    };
    let (alpha, slide) = line(0.15);
    canvas.text(
        [56.0 + slide, 112.0],
        "WELCOME TO",
        44.0,
        9.0,
        accent,
        alpha,
    );
    let (alpha, slide) = line(0.5);
    let name = card.station.to_uppercase();
    let size = fitted(&name, 112.0, 36.0, 570.0);
    canvas.text(
        [52.0 + slide, 224.0],
        &name,
        size,
        0.0,
        [244.0, 248.0, 255.0],
        alpha,
    );
    let (alpha, _) = line(0.95);
    let rule = (360.0 * smooth((time - 0.95) / 0.8)) as i32;
    canvas.fill([56, 250, 56 + rule, 256], accent, alpha);
    let (alpha, slide) = line(1.25);
    let system = format!("{} SYSTEM", card.system.to_uppercase());
    let size = fitted(&system, 44.0, 28.0, 560.0);
    canvas.text(
        [56.0 + slide, 312.0],
        &system,
        size,
        2.0,
        [206.0, 218.0, 234.0],
        alpha,
    );
    let (alpha, slide) = line(1.7);
    canvas.emblem(card.faction, [98.0 + slide, 384.0], 40.0, alpha);
    canvas.text(
        [160.0 + slide, 397.0],
        card.faction.line(),
        36.0,
        3.0,
        accent,
        alpha,
    );

    // The notice running along the foot.
    let notice = if card.orbital {
        "DOCKING COMPLETE   \u{2022}   PLEASE KEEP BAY DOORS CLEAR   \u{2022}   ENJOY YOUR STAY   \u{2022}   "
    } else {
        "TOUCHDOWN CONFIRMED   \u{2022}   PLEASE KEEP LANDING BAYS CLEAR   \u{2022}   ENJOY YOUR STAY   \u{2022}   "
    };
    let span = width(notice, 30.0, 1.0);
    let mut x = -(seconds.rem_euclid(span / 110.0) * 110.0);
    while x < WIDTH as f32 {
        canvas.text([x, 489.0], notice, 30.0, 1.0, [222.0, 232.0, 246.0], 1.0);
        x += span.max(1.0);
    }
    canvas.fade(time, SECONDS);
    canvas.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card() -> Channel {
        let mut card = Channel::sample(
            "A Station With A Very Long Name Indeed",
            "Ross 154",
            Faction::Federation,
            Globe::Living,
        );
        card.hull = vec![[
            [-1.0, -1.0, 0.0],
            [1.0, -1.0, 0.0],
            [1.0, 1.0, 0.0],
            [-1.0, 1.0, 0.0],
        ]];
        card
    }

    #[test]
    fn the_picture_is_whole_and_changes_with_time() {
        let (first, later) = (art(&card(), 3.0), art(&card(), 5.0));
        assert_eq!(first.len(), (WIDTH * HEIGHT * 4) as usize);
        assert_ne!(first, later);
        // The far side is left clear for the station.
        assert_eq!(first[(100 * WIDTH as usize + 1000) * 4 + 3], 0);
        let craft = hulled(&card().hull, 74, PLATE);
        let scene = scene(&card(), 3.0, &Backdrop::new(&card()), Some(&craft));
        assert_eq!([scene.width, scene.height], ffe_render::SCREEN_SIZE);
        assert_eq!(scene.batches.len(), 2);
        assert!(scene
            .batches
            .iter()
            .flat_map(|batch| &batch.triangles)
            .all(|face| face.positions.iter().flatten().all(|v| v.is_finite())));
    }

    #[test]
    fn a_ground_port_has_no_orbiting_station_and_names_fit() {
        let mut ground = card();
        ground.orbital = false;
        let backdrop = Backdrop::new(&ground);
        assert_eq!(scene(&ground, 1.0, &backdrop, None).batches.len(), 1);
        assert!(fitted(&ground.station, 112.0, 36.0, 570.0) < 112.0);
        assert_eq!(Faction::of(0), Faction::Independent);
        assert_eq!(Faction::of(2), Faction::Federation);
        assert_eq!(Globe::of(6_371_000_000, 288), Globe::Living);
        assert_eq!(Globe::of(24_600_000_000, 70), Globe::Giant);
    }
}
