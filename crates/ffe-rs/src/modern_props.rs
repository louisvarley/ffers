//! Modern only: the standing furniture of a planned settlement (street lamps,
//! cargo containers, storage tanks, colony equipment, planted trees) and the
//! small machines that move through it,
//! coloured from one palette or textured. Everything standing in a square of
//! ground with one texture is one mesh. The owner's bought models
//! (`Cities/props.bin`, baked by `tools/bake-props.py`) are used where the art
//! has them; the simple shapes here stand in where it has not.

use crate::modern_floor::{Chunk, Shown, CHUNK};
use ffe_core::planet::Tier;
use ffe_core::settlement::{Material, Part as Lot, Shape as Form};
use ffe_core::town_plan::{
    Container, DroneKind, Fitting, FittingKind, Lamp, Route, Tree, VehicleKind, CABIN_MODELS,
    HOME_MODELS,
};
use ffe_render::{MeshVertex, StaticMesh};
use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};

/// Colour map slots from here name a palette of this module.
pub const PROP_SLOT: u32 = 2_000;

/// The colours of the palette; the last few give light after dark.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Paint {
    Steel,
    DarkSteel,
    White,
    Rust,
    Blue,
    Green,
    Ochre,
    Trunk,
    Leaf,
    DarkLeaf,
    Pine,
    Glass,
    Black,
    Red,
    /// A lamp's warm light.
    Warm,
    /// A cool light of high technology.
    Cool,
    /// A navigation or tail light.
    Stop,
    /// A security beacon.
    Beacon,
    /// The ground a headlamp lights.
    Beam,
}

impl Paint {
    const ALL: [(Paint, [u8; 3], bool); 19] = [
        (Paint::Steel, [138, 142, 150], false),
        (Paint::DarkSteel, [66, 70, 78], false),
        (Paint::White, [206, 208, 204], false),
        (Paint::Rust, [146, 74, 46], false),
        (Paint::Blue, [52, 92, 132], false),
        (Paint::Green, [76, 108, 82], false),
        (Paint::Ochre, [178, 134, 48], false),
        (Paint::Trunk, [92, 70, 50], false),
        (Paint::Leaf, [78, 114, 50], false),
        (Paint::DarkLeaf, [54, 90, 42], false),
        (Paint::Pine, [38, 76, 52], false),
        (Paint::Glass, [48, 78, 104], false),
        (Paint::Black, [28, 30, 34], false),
        (Paint::Red, [160, 44, 38], false),
        (Paint::Warm, [255, 214, 140], true),
        (Paint::Cool, [150, 220, 255], true),
        (Paint::Stop, [255, 48, 36], true),
        (Paint::Beacon, [60, 120, 255], true),
        (Paint::Beam, [104, 92, 66], true),
    ];

    /// The middle of the paint's square of the palette.
    fn uv(self) -> [f32; 2] {
        let index = self as usize;
        [
            (index % 8) as f32 / 8.0 + 0.0625,
            (index / 8) as f32 / 8.0 + 0.0625,
        ]
    }
}

/// The alpha of a colour that gives light. The upload multiplies colour by
/// alpha, so it cannot be 0; the shader divides it out again.
const LIT: u8 = 160;

/// The colour map of a slot: the palette, whose alpha is [`LIT`] where the
/// colour gives light, or a bought model's texture from `art`.
pub fn texture(slot: u32, art: Option<&crate::art_source::ArtSource>) -> ffe_render::ColourMap {
    if let Some(index) = slot.checked_sub(PROP_SLOT + 1) {
        let (width, height, rgba) = art
            .and_then(|art| art.read(&format!("Cities/prop-{index:02}.png")))
            .and_then(|png| crate::ffed3d::decode_png(&png).ok())
            .unwrap_or((1, 1, vec![255; 4]));
        return ffe_render::ColourMap {
            id: (19 << 40) | u64::from(slot),
            width,
            height,
            rgba: rgba.into(),
        };
    }
    const SIDE: usize = 64;
    let mut rgba = Vec::with_capacity(SIDE * SIDE * 4);
    for y in 0..SIDE {
        for x in 0..SIDE {
            let index = (y / 8) * 8 + x / 8;
            let (_, rgb, lit) = Paint::ALL[index.min(Paint::ALL.len() - 1)];
            rgba.extend(rgb);
            rgba.push(if lit { LIT } else { 255 });
        }
    }
    ffe_render::ColourMap {
        id: (18 << 40) | u64::from(slot),
        width: SIDE as u32,
        height: SIDE as u32,
        rgba: rgba.into(),
    }
}

/// The most triangles and textures a baked model file may claim.
const MOST_TRIANGLES: usize = 20_000;
const MOST_TEXTURES: u32 = 64;

/// A bought model, about its own origin: x right, y up, z forward, metres.
struct Model {
    /// The colour map slot of its first texture, and how many it comes in.
    slot: u32,
    variants: u32,
    corners: Vec<MeshVertex>,
}

impl Model {
    /// The slot of the texture `paint` picks.
    fn painted(&self, paint: u8) -> u32 {
        self.slot + u32::from(paint) % self.variants
    }

    /// The lowest and highest points.
    fn heights(&self) -> [f64; 2] {
        self.corners
            .iter()
            .fold([f64::INFINITY, f64::NEG_INFINITY], |[low, high], v| {
                let y = f64::from(v.position[1]);
                [low.min(y), high.max(y)]
            })
    }
}

static MODELS: OnceLock<BTreeMap<String, Model>> = OnceLock::new();

/// The models of a baked file: "FFEPROP1", a count, then each model's name,
/// textures and corners (see `tools/bake-props.py`).
fn decode(mut data: &[u8]) -> Option<BTreeMap<String, Model>> {
    fn take<'a>(data: &mut &'a [u8], count: usize) -> Option<&'a [u8]> {
        let (head, rest) = data.split_at_checked(count)?;
        *data = rest;
        Some(head)
    }
    fn word(data: &mut &[u8]) -> Option<u32> {
        Some(u32::from_le_bytes(take(data, 4)?.try_into().ok()?))
    }
    if take(&mut data, 8)? != b"FFEPROP1" {
        return None;
    }
    let count = word(&mut data)?;
    let mut models = BTreeMap::new();
    for _ in 0..count.min(256) {
        let length = usize::from(take(&mut data, 1)?[0]);
        let name = std::str::from_utf8(take(&mut data, length)?).ok()?;
        let [first, variants, triangles] = [word(&mut data)?, word(&mut data)?, word(&mut data)?];
        if first > MOST_TEXTURES
            || !(1..=MOST_TEXTURES).contains(&variants)
            || triangles as usize > MOST_TRIANGLES
        {
            return None;
        }
        let corners = take(&mut data, triangles as usize * 3 * 32)?
            .chunks_exact(32)
            .map(|corner| {
                let at =
                    |k: usize| f32::from_le_bytes([0, 1, 2, 3].map(|byte| corner[k * 4 + byte]));
                let values: [f32; 8] = std::array::from_fn(at);
                values
                    .iter()
                    .all(|value| value.is_finite())
                    .then(|| MeshVertex {
                        position: [values[0], values[1], values[2]],
                        normal: [values[3], values[4], values[5]],
                        colour: [1.0; 4],
                        landscape: ffe_render::CITY_PROP,
                        uv: [values[6], values[7]],
                        canopy: 0.0,
                        terrain_y: 0.0,
                        relief: [0.0; 3],
                    })
            })
            .collect::<Option<Vec<_>>>()?;
        if corners.is_empty() {
            return None;
        }
        models.insert(
            name.to_owned(),
            Model {
                slot: PROP_SLOT + first,
                variants,
                corners,
            },
        );
    }
    data.is_empty().then_some(models)
}

/// Read the bought models from `art`, if it has them. The first read stands.
/// Says what was found.
pub fn install(art: &crate::art_source::ArtSource) -> Option<String> {
    let data = art.read("Cities/props.bin")?;
    let Some(models) = decode(&data) else {
        return Some("Cities/props.bin: not a baked prop file".to_owned());
    };
    let count = models.len();
    MODELS
        .set(models)
        .ok()
        .map(|()| format!("{count} vehicle, drone and street models"))
}

fn model(name: &str) -> Option<&'static Model> {
    MODELS.get()?.get(name)
}

/// A mesh being built: x east (or to a machine's right), y up, z north (or
/// forward), metres.
#[derive(Default)]
pub struct Shape {
    vertices: Vec<MeshVertex>,
}

impl Shape {
    fn triangle(&mut self, points: [[f64; 3]; 3], paint: Paint) {
        let [a, b, c] = points;
        let u: [f64; 3] = std::array::from_fn(|k| b[k] - a[k]);
        let v: [f64; 3] = std::array::from_fn(|k| c[k] - a[k]);
        let n = [
            u[1] * v[2] - u[2] * v[1],
            u[2] * v[0] - u[0] * v[2],
            u[0] * v[1] - u[1] * v[0],
        ];
        let length = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-9);
        let uv = paint.uv();
        self.vertices.extend(points.map(|p| MeshVertex {
            position: p.map(|v| v as f32),
            normal: n.map(|v| (v / length) as f32),
            colour: [1.0; 4],
            landscape: ffe_render::CITY_PROP,
            uv,
            canopy: 0.0,
            terrain_y: 0.0,
            relief: [0.0; 3],
        }));
    }

    fn quad(&mut self, [a, b, c, d]: [[f64; 3]; 4], paint: Paint) {
        self.triangle([a, b, c], paint);
        self.triangle([a, c, d], paint);
    }

    /// A box of `half` extents about `centre`, turned by `yaw` (its x axis from
    /// east towards north), with another paint under it.
    pub fn block(
        &mut self,
        centre: [f64; 3],
        half: [f64; 3],
        yaw: f64,
        paint: Paint,
        under: Paint,
    ) {
        let (sin, cos) = yaw.sin_cos();
        let at = |x: f64, y: f64, z: f64| {
            [
                centre[0] + x * half[0] * cos - z * half[2] * sin,
                centre[1] + y * half[1],
                centre[2] + x * half[0] * sin + z * half[2] * cos,
            ]
        };
        self.quad(
            [
                at(-1., 1., 1.),
                at(1., 1., 1.),
                at(1., 1., -1.),
                at(-1., 1., -1.),
            ],
            paint,
        );
        self.quad(
            [
                at(-1., -1., -1.),
                at(1., -1., -1.),
                at(1., -1., 1.),
                at(-1., -1., 1.),
            ],
            under,
        );
        for (a, b) in [
            ((-1., 1.), (1., 1.)),
            ((1., 1.), (1., -1.)),
            ((1., -1.), (-1., -1.)),
            ((-1., -1.), (-1., 1.)),
        ] {
            self.quad(
                [
                    at(a.0, -1., a.1),
                    at(b.0, -1., b.1),
                    at(b.0, 1., b.1),
                    at(a.0, 1., a.1),
                ],
                paint,
            );
        }
    }

    /// A pointed crown or cone of `sides` about the vertical at `base`.
    fn cone(&mut self, base: [f64; 3], radius: f64, height: f64, paint: Paint) {
        const SIDES: usize = 6;
        let rim = |k: usize| {
            let angle = std::f64::consts::TAU * k as f64 / SIDES as f64;
            [
                base[0] + angle.cos() * radius,
                base[1],
                base[2] + angle.sin() * radius,
            ]
        };
        let tip = [base[0], base[1] + height, base[2]];
        for k in 0..SIDES {
            self.triangle([rim(k + 1), rim(k), tip], paint);
        }
    }

    /// Add a model with its origin at `[x, up, z]`, its x axis turned `yaw`
    /// from east towards north, changing one paint of the palette for another.
    fn place(&mut self, model: &Model, origin: [f64; 3], yaw: f64, swap: Option<(Paint, Paint)>) {
        self.place_scaled(model, origin, yaw, [1.0; 3], swap);
    }

    /// `place`, with the model's width, height and depth each stretched by
    /// `scale` before it is turned.
    fn place_scaled(
        &mut self,
        model: &Model,
        origin: [f64; 3],
        yaw: f64,
        scale: [f64; 3],
        swap: Option<(Paint, Paint)>,
    ) {
        let (sin, cos) = yaw.sin_cos();
        let (sin, cos) = (sin as f32, cos as f32);
        let scale = scale.map(|v| v as f32);
        let turned = |[x, y, z]: [f32; 3]| [x * cos - z * sin, y, x * sin + z * cos];
        let origin = origin.map(|v| v as f32);
        self.vertices.extend(model.corners.iter().map(|corner| {
            let at = turned(std::array::from_fn(|k| corner.position[k] * scale[k]));
            let uv = match swap {
                Some((from, to)) if corner.uv == from.uv() => to.uv(),
                _ => corner.uv,
            };
            MeshVertex {
                position: std::array::from_fn(|k| origin[k] + at[k]),
                normal: turned(corner.normal),
                uv,
                ..*corner
            }
        }));
    }

    pub fn mesh(self) -> Option<Arc<StaticMesh>> {
        if self.vertices.is_empty() {
            return None;
        }
        let mut bounds = [[f32::INFINITY; 3], [f32::NEG_INFINITY; 3]];
        for vertex in &self.vertices {
            for k in 0..3 {
                bounds[0][k] = bounds[0][k].min(vertex.position[k]);
                bounds[1][k] = bounds[1][k].max(vertex.position[k]);
            }
        }
        Some(Arc::new(StaticMesh {
            vertices: self.vertices,
            bounds,
        }))
    }
}

/// The body colours vehicles come in.
const LIVERY: [Paint; 4] = [Paint::White, Paint::Blue, Paint::Red, Paint::Black];
const VEHICLES: [VehicleKind; 5] = [
    VehicleKind::Car,
    VehicleKind::Van,
    VehicleKind::Freight,
    VehicleKind::Security,
    VehicleKind::Utility,
];
const DRONES: [DroneKind; 4] = [
    DroneKind::Security,
    DroneKind::Farm,
    DroneKind::Courier,
    DroneKind::Survey,
];

/// A box across a machine: `x` to its right, `y` up, `z` forward.
fn part(shape: &mut Shape, centre: [f64; 3], half: [f64; 3], paint: Paint) {
    shape.block(centre, half, 0.0, paint, paint);
}

/// A hover vehicle about its own middle, facing `z`, wheels never touching.
fn vehicle_shape(kind: VehicleKind, paint: Paint) -> Shape {
    let mut shape = Shape::default();
    let s = &mut shape;
    // Half width, half length.
    let (wide, long) = match kind {
        VehicleKind::Car | VehicleKind::Security => (0.95, 2.2),
        VehicleKind::Van => (1.1, 2.7),
        VehicleKind::Freight => (1.3, 5.6),
        VehicleKind::Utility => (1.2, 2.4),
    };
    match kind {
        VehicleKind::Car | VehicleKind::Security => {
            let body = if kind == VehicleKind::Security {
                Paint::White
            } else {
                paint
            };
            part(s, [0.0, 0.0, 0.0], [wide, 0.34, long], body);
            part(s, [0.0, -0.02, long + 0.28], [wide * 0.72, 0.2, 0.32], body);
            part(
                s,
                [0.0, 0.52, -0.25],
                [wide * 0.78, 0.2, long * 0.48],
                Paint::Glass,
            );
            part(s, [0.0, 0.76, -0.4], [wide * 0.7, 0.05, long * 0.34], body);
            if kind == VehicleKind::Security {
                part(
                    s,
                    [0.0, 0.2, 0.0],
                    [wide + 0.02, 0.09, long * 0.7],
                    Paint::Blue,
                );
                part(s, [-0.35, 0.9, -0.4], [0.22, 0.09, 0.18], Paint::Beacon);
                part(s, [0.35, 0.9, -0.4], [0.22, 0.09, 0.18], Paint::Stop);
            }
        }
        VehicleKind::Van => {
            part(s, [0.0, 0.55, -0.5], [wide, 0.95, long - 0.5], Paint::White);
            part(s, [0.0, 0.2, long - 0.1], [wide, 0.6, 0.65], paint);
            part(
                s,
                [0.0, 0.98, long - 0.35],
                [wide * 0.94, 0.28, 0.42],
                Paint::Glass,
            );
        }
        VehicleKind::Freight => {
            part(
                s,
                [0.0, -0.1, 0.0],
                [wide * 0.8, 0.22, long],
                Paint::DarkSteel,
            );
            part(s, [0.0, 1.0, long - 1.0], [wide, 1.05, 0.95], paint);
            part(
                s,
                [0.0, 1.55, long - 0.04],
                [wide * 0.9, 0.42, 0.04],
                Paint::Glass,
            );
            let load = [Paint::Rust, Paint::Blue, Paint::Green, Paint::Ochre][paint as usize % 4];
            part(s, [0.0, 1.4, -1.3], [wide * 0.96, 1.27, 3.05], load);
            for end in [-4.28, -1.3, 1.68] {
                part(s, [0.0, 1.4, end], [wide, 1.3, 0.08], Paint::DarkSteel);
            }
        }
        VehicleKind::Utility => {
            part(s, [0.0, 0.2, -0.3], [wide, 0.45, long - 0.3], Paint::Ochre);
            part(s, [0.0, 1.05, 0.6], [wide * 0.7, 0.42, 0.7], Paint::Glass);
            part(s, [0.0, 1.52, 0.6], [wide * 0.74, 0.05, 0.74], Paint::Ochre);
            part(
                s,
                [0.0, -0.35, long + 0.15],
                [wide * 1.4, 0.12, 0.25],
                Paint::DarkSteel,
            );
            part(s, [0.0, 1.66, 0.6], [0.16, 0.09, 0.16], Paint::Warm);
        }
    }
    // Lift pods, and the glow under them.
    for (x, z) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
        let at = [x * wide * 0.92, -0.34, z * long * 0.68];
        part(s, at, [0.24, 0.16, 0.5], Paint::DarkSteel);
        part(s, [at[0], -0.52, at[2]], [0.16, 0.03, 0.38], Paint::Cool);
    }
    // Headlamps ahead and tail lamps behind.
    let front = match kind {
        VehicleKind::Car | VehicleKind::Security => long + 0.6,
        VehicleKind::Van => long + 0.56,
        VehicleKind::Freight => long - 0.04,
        VehicleKind::Utility => long - 0.28,
    };
    for x in [-0.62, 0.62] {
        part(s, [x * wide, 0.02, front], [0.2, 0.11, 0.07], Paint::Warm);
        part(
            s,
            [x * wide, 0.02, -long - 0.03],
            [0.22, 0.08, 0.05],
            Paint::Stop,
        );
    }
    shape
}

/// A drone about its own middle, facing `z`.
fn drone_shape(kind: DroneKind) -> Shape {
    let mut shape = Shape::default();
    let s = &mut shape;
    let body = match kind {
        DroneKind::Security => Paint::DarkSteel,
        DroneKind::Farm => Paint::Green,
        DroneKind::Courier => Paint::White,
        DroneKind::Survey => Paint::Ochre,
    };
    part(s, [0.0, 0.0, 0.0], [0.42, 0.18, 0.52], body);
    part(s, [0.0, 0.22, -0.05], [0.26, 0.07, 0.3], Paint::Steel);
    // The eye and the downward lamp.
    part(s, [0.0, -0.06, 0.56], [0.13, 0.1, 0.06], Paint::Black);
    part(s, [0.0, -0.22, 0.3], [0.11, 0.05, 0.11], Paint::Warm);
    for (x, z) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
        part(
            s,
            [x * 0.58, 0.05, z * 0.58],
            [0.22, 0.04, 0.05],
            Paint::Steel,
        );
        part(
            s,
            [x * 0.86, 0.16, z * 0.62],
            [0.4, 0.015, 0.06],
            Paint::Black,
        );
        part(
            s,
            [x * 0.86, 0.16, z * 0.62],
            [0.06, 0.015, 0.4],
            Paint::Black,
        );
        part(s, [x * 0.86, 0.03, z * 0.62], [0.07, 0.1, 0.07], body);
    }
    part(s, [-1.12, 0.03, 0.62], [0.07, 0.06, 0.07], Paint::Stop);
    part(s, [1.12, 0.03, 0.62], [0.07, 0.06, 0.07], Paint::Cool);
    match kind {
        DroneKind::Security => part(s, [0.0, 0.34, -0.2], [0.12, 0.06, 0.12], Paint::Beacon),
        DroneKind::Courier => part(s, [0.0, -0.46, -0.05], [0.28, 0.22, 0.28], Paint::Ochre),
        DroneKind::Farm => part(s, [0.0, -0.3, -0.2], [0.9, 0.04, 0.05], Paint::Steel),
        DroneKind::Survey => part(s, [0.0, -0.34, -0.15], [0.16, 0.16, 0.16], Paint::Glass),
    }
    shape
}

/// The pools of two headlamps on the road, `below` the machine's middle.
fn beams(shape: &mut Shape, front: f64, below: f64) {
    for x in [-0.7, 0.7] {
        let at = |across: f64, ahead: f64| [x + across, -below, front + ahead];
        shape.quad(
            [at(-0.3, 1.2), at(-0.9, 8.5), at(0.9, 8.5), at(0.3, 1.2)],
            Paint::Beam,
        );
    }
}

/// A machine's mesh and the colour map slot it is drawn with.
pub type Part = (Arc<StaticMesh>, u32);

/// The lamps of the bought car, and their light on the road, after dark.
fn car_lamps(ride_low: bool) -> Option<Arc<StaticMesh>> {
    static MESHES: OnceLock<[Option<Arc<StaticMesh>>; 2]> = OnceLock::new();
    MESHES.get_or_init(|| {
        [false, true].map(|on_road| {
            let mut shape = Shape::default();
            for x in [-0.72, 0.72] {
                // Just proud of the nose and the tail.
                part(
                    &mut shape,
                    [x, -0.12, 2.46],
                    [0.18, 0.08, 0.07],
                    Paint::Warm,
                );
                part(
                    &mut shape,
                    [x, -0.15, -2.46],
                    [0.18, 0.06, 0.05],
                    Paint::Stop,
                );
            }
            if on_road {
                beams(&mut shape, 2.5, 0.95);
            }
            shape.mesh()
        })
    })[usize::from(ride_low)]
    .clone()
}

/// A vehicle too far off for its shape to show: a body in its livery, with
/// points for its lamps after dark.
fn far_vehicle(paint: u8, dark: bool) -> Option<Part> {
    static MESHES: OnceLock<Vec<Option<Arc<StaticMesh>>>> = OnceLock::new();
    let meshes = MESHES.get_or_init(|| {
        [false, true]
            .iter()
            .flat_map(|&dark| {
                LIVERY.map(|livery| {
                    let mut shape = Shape::default();
                    part(&mut shape, [0.0, 0.0, 0.0], [1.0, 0.45, 2.4], livery);
                    if dark {
                        part(
                            &mut shape,
                            [0.0, 0.0, 2.45],
                            [0.75, 0.12, 0.08],
                            Paint::Warm,
                        );
                        part(
                            &mut shape,
                            [0.0, 0.0, -2.45],
                            [0.75, 0.1, 0.08],
                            Paint::Stop,
                        );
                    }
                    shape.mesh()
                })
            })
            .collect()
    });
    meshes[usize::from(dark) * LIVERY.len() + usize::from(paint) % LIVERY.len()]
        .clone()
        .map(|mesh| (mesh, PROP_SLOT))
}

/// What draws a vehicle of `kind` in one of its liveries, with its headlamps,
/// and their light on the road, when `dark`. `ride` is how high it hovers; a
/// `far` one is drawn simply.
pub fn vehicle(
    kind: VehicleKind,
    paint: u8,
    dark: bool,
    ride: f64,
    far: bool,
) -> [Option<Part>; 2] {
    // The long freighters keep their shape: it is cheap, and tells them apart.
    if far && kind != VehicleKind::Freight {
        return [far_vehicle(paint, dark), None];
    }
    static BOUGHT: OnceLock<Option<Arc<StaticMesh>>> = OnceLock::new();
    // Only machines near the road light it.
    let low = ride < 4.0;
    if kind == VehicleKind::Car {
        if let Some(car) = model("car") {
            let mesh = BOUGHT.get_or_init(|| {
                Shape {
                    vertices: car.corners.clone(),
                }
                .mesh()
            });
            return [
                mesh.clone().map(|mesh| (mesh, car.painted(paint))),
                car_lamps(low)
                    .filter(|_| dark)
                    .map(|mesh| (mesh, PROP_SLOT)),
            ];
        }
    }
    static MESHES: OnceLock<Vec<Option<Arc<StaticMesh>>>> = OnceLock::new();
    let meshes = MESHES.get_or_init(|| {
        [false, true]
            .iter()
            .flat_map(|&dark| {
                VEHICLES.iter().flat_map(move |&kind| {
                    LIVERY.map(|paint| {
                        let mut shape = vehicle_shape(kind, paint);
                        if dark {
                            let front = if kind == VehicleKind::Freight {
                                5.6
                            } else {
                                2.5
                            };
                            beams(&mut shape, front, 0.95);
                        }
                        shape.mesh()
                    })
                })
            })
            .collect()
    });
    let dark = usize::from(dark && low);
    let Some(kind) = VEHICLES.iter().position(|&k| k == kind) else {
        return [None, None];
    };
    let own = kind * LIVERY.len() + usize::from(paint) % LIVERY.len();
    let mesh = meshes[dark * VEHICLES.len() * LIVERY.len() + own].clone();
    [mesh.map(|mesh| (mesh, PROP_SLOT)), None]
}

/// A drone of `kind`: the bought security drone and sphere where the art has
/// them, each with a lamp under it.
fn drone_model(kind: DroneKind) -> Option<Shape> {
    let (name, below) = match kind {
        DroneKind::Security => ("drone-security", -0.5),
        DroneKind::Survey => ("drone-sphere", -0.6),
        DroneKind::Farm | DroneKind::Courier => return None,
    };
    let model = model(name)?;
    let mut shape = Shape::default();
    shape.place(model, [0.0; 3], 0.0, None);
    part(&mut shape, [0.0, below, 0.3], [0.1, 0.05, 0.1], Paint::Warm);
    if kind == DroneKind::Security {
        part(
            &mut shape,
            [0.0, 0.55, -0.15],
            [0.09, 0.05, 0.09],
            Paint::Beacon,
        );
    }
    Some(shape)
}

/// The shared mesh of a drone of `kind`.
pub fn drone(kind: DroneKind, far: bool) -> Option<Part> {
    // Far off a drone is a speck under its lamp.
    if far {
        static SPECK: OnceLock<Option<Arc<StaticMesh>>> = OnceLock::new();
        return SPECK
            .get_or_init(|| {
                let mut shape = Shape::default();
                part(
                    &mut shape,
                    [0.0, 0.0, 0.0],
                    [0.6, 0.18, 0.6],
                    Paint::DarkSteel,
                );
                part(
                    &mut shape,
                    [0.0, -0.24, 0.0],
                    [0.16, 0.08, 0.16],
                    Paint::Warm,
                );
                shape.mesh()
            })
            .clone()
            .map(|mesh| (mesh, PROP_SLOT));
    }
    static MESHES: OnceLock<Vec<Option<Arc<StaticMesh>>>> = OnceLock::new();
    let meshes = MESHES.get_or_init(|| {
        DRONES
            .map(|kind| {
                drone_model(kind)
                    .unwrap_or_else(|| drone_shape(kind))
                    .mesh()
            })
            .to_vec()
    });
    let mesh = meshes[DRONES.iter().position(|&k| k == kind)?].clone()?;
    Some((mesh, PROP_SLOT))
}

/// The kinds of standing thing: each has its own farthest distance.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Lamps,
    Containers,
    Works,
    Trees,
    /// The houses and tenements of a town's streets.
    Homes,
}

impl Kind {
    fn far(self) -> f64 {
        match self {
            Kind::Lamps => 1_100.0,
            Kind::Containers => 1_800.0,
            Kind::Works => 3_500.0,
            Kind::Trees => 1_400.0,
            Kind::Homes => 6_000.0,
        }
    }
}

/// Shapes by kind, detail, colour map slot and square.
type Squares = BTreeMap<(Kind, Shown, u32, i32, i32), Shape>;

/// The shape of the square `at` lies in, and the place of `at` in it.
fn square(
    squares: &mut Squares,
    kind: Kind,
    shown: Shown,
    slot: u32,
    at: [f64; 2],
) -> (&mut Shape, [f64; 2]) {
    let cell = at.map(|v| (v / CHUNK).floor() as i32);
    let middle = cell.map(|v| (f64::from(v) + 0.5) * CHUNK);
    (
        squares
            .entry((kind, shown, slot, cell[0], cell[1]))
            .or_default(),
        [at[0] - middle[0], at[1] - middle[1]],
    )
}

fn lamp(shape: &mut Shape, [x, z]: [f64; 2], ground: f64, lamp: &Lamp, cool: bool) {
    // The arm reaches out over a main road; a slim post lines the lesser ways.
    if let Some(model) = model(if lamp.tall { "lamp-road" } else { "lamp-post" }) {
        let swap = cool.then_some((Paint::Warm, Paint::Cool));
        shape.place(model, [x, ground, z], lamp.yaw, swap);
        return;
    }
    let height = if lamp.tall { 8.6 } else { 6.2 };
    let (sin, cos) = lamp.yaw.sin_cos();
    shape.block(
        [x, ground + height * 0.5, z],
        [0.09, height * 0.5, 0.09],
        lamp.yaw,
        Paint::Steel,
        Paint::Steel,
    );
    let reach = if lamp.tall { 1.7 } else { 1.1 };
    let top = ground + height;
    shape.block(
        [x + cos * reach * 0.5, top, z + sin * reach * 0.5],
        [reach * 0.5, 0.06, 0.06],
        lamp.yaw,
        Paint::DarkSteel,
        Paint::DarkSteel,
    );
    let light = if cool { Paint::Cool } else { Paint::Warm };
    // A flat dark hood over a lens that shows from the sides and beneath.
    let head = [x + cos * reach, z + sin * reach];
    shape.block(
        [head[0], top + 0.07, head[1]],
        [0.4, 0.05, 0.22],
        lamp.yaw,
        Paint::DarkSteel,
        Paint::DarkSteel,
    );
    shape.block(
        [head[0], top - 0.09, head[1]],
        [0.46, 0.11, 0.28],
        lamp.yaw,
        light,
        light,
    );
}

/// A lamp too far off for its shape to show: a post and its lit head.
fn far_lamp(shape: &mut Shape, [x, z]: [f64; 2], ground: f64, lamp: &Lamp, cool: bool) {
    let (height, reach) = if lamp.tall { (8.4, 1.7) } else { (5.2, 0.0) };
    shape.block(
        [x, ground + height * 0.5, z],
        [0.1, height * 0.5, 0.1],
        lamp.yaw,
        Paint::DarkSteel,
        Paint::DarkSteel,
    );
    let (sin, cos) = lamp.yaw.sin_cos();
    let light = if cool { Paint::Cool } else { Paint::Warm };
    shape.block(
        [x + cos * reach, ground + height, z + sin * reach],
        [0.36, 0.12, 0.24],
        lamp.yaw,
        light,
        light,
    );
}

fn container(shape: &mut Shape, [x, z]: [f64; 2], ground: f64, item: &Container) {
    // A twenty-foot box, 2.6 m high.
    const HALF: [f64; 3] = [3.05, 1.29, 1.22];
    let (sin, cos) = item.yaw.sin_cos();
    for level in 0..item.stack {
        let paint = [Paint::Rust, Paint::Blue, Paint::Green, Paint::Ochre]
            [usize::from(item.paint + level * 3) % 4];
        let y = ground + HALF[1] + f64::from(level) * 2.62;
        shape.block([x, y, z], HALF, item.yaw, paint, Paint::DarkSteel);
        // The frame at each end and ribs along the sides.
        for end in [-1.0, -0.5, 0.0, 0.5, 1.0] {
            let off = end * (HALF[0] - 0.07);
            let wide = if end == 1.0 || end == -1.0 {
                0.09
            } else {
                0.05
            };
            shape.block(
                [x + cos * off, y, z + sin * off],
                [wide, HALF[1] + 0.01, HALF[2] + 0.04],
                item.yaw,
                Paint::DarkSteel,
                Paint::DarkSteel,
            );
        }
    }
}

/// A bought container, or a stack of them. Its length runs along the model's z
/// and along `yaw` on the ground.
fn bought_container(
    shape: &mut Shape,
    model: &Model,
    [x, z]: [f64; 2],
    ground: f64,
    item: &Container,
) {
    let [low, high] = model.heights();
    for level in 0..item.stack {
        let y = ground - low + f64::from(level) * (high - low - 0.06);
        shape.place(
            model,
            [x, y, z],
            item.yaw - std::f64::consts::FRAC_PI_2,
            None,
        );
    }
}

/// A stack of bought containers too far off for their ribs to show: one box
/// wearing a panel of their texture.
fn far_container(
    shape: &mut Shape,
    model: &Model,
    [x, z]: [f64; 2],
    ground: f64,
    item: &Container,
) {
    let [low, high] = model.heights();
    let reach = |axis: usize| {
        model
            .corners
            .iter()
            .map(|v| f64::from(v.position[axis]).abs())
            .fold(0.0, f64::max)
    };
    let tall = (high - low) * f64::from(item.stack);
    let first = shape.vertices.len();
    // The model's length is along its z, and along `yaw` on the ground.
    shape.block(
        [x, ground + tall * 0.5, z],
        [reach(2), tall * 0.5, reach(0)],
        item.yaw,
        Paint::Steel,
        Paint::Steel,
    );
    // The texture holds two panels side by side: the first on every face.
    const FACE: [[f32; 2]; 6] = [
        [0.02, 0.98],
        [0.48, 0.98],
        [0.48, 0.02],
        [0.02, 0.98],
        [0.48, 0.02],
        [0.02, 0.02],
    ];
    for (vertex, uv) in shape.vertices[first..].iter_mut().zip(FACE.iter().cycle()) {
        vertex.uv = *uv;
    }
}

fn tree(shape: &mut Shape, [x, z]: [f64; 2], ground: f64, tree: &Tree) {
    let height = tree.height;
    shape.block(
        [x, ground + height * 0.2, z],
        [0.16, height * 0.2, 0.16],
        0.6,
        Paint::Trunk,
        Paint::Trunk,
    );
    if tree.kind % 3 == 2 {
        // A conifer: three skirts.
        for k in 0..3 {
            let k = f64::from(k);
            shape.cone(
                [x, ground + height * (0.25 + 0.2 * k), z],
                height * (0.27 - 0.055 * k),
                height * 0.4,
                Paint::Pine,
            );
        }
    } else {
        // A broad crown: a cone up and a shallow one down from its waist.
        let paint = if tree.kind % 3 == 0 {
            Paint::Leaf
        } else {
            Paint::DarkLeaf
        };
        let waist = ground + height * 0.55;
        let radius = height * 0.3;
        shape.cone([x, waist, z], radius, height * 0.45, paint);
        shape.cone([x, waist + 0.01, z], radius, -height * 0.24, paint);
        shape.cone(
            [x, waist + height * 0.14, z],
            radius * 0.72,
            height * 0.38,
            paint,
        );
    }
}

/// The baked model of a fitting; its plain distant shape is "<name>-far".
fn fitting_model(item: &Fitting) -> String {
    let name = match item.kind {
        FittingKind::SphereTank => "tank-sphere",
        FittingKind::UprightTank => "tank-upright",
        FittingKind::LongTank => "tank-long",
        FittingKind::BulkTank => "tank-bulk",
        FittingKind::LargeTank => "tank-large",
        FittingKind::ProcessTank => "tank-process",
        FittingKind::Drums => "drums",
        FittingKind::Habitat => "habitat",
        FittingKind::Hangar => "hangar",
        FittingKind::Dome => "dome",
        FittingKind::BioZone => "biozone",
        FittingKind::Solar => "solar",
        FittingKind::RadarMast => "mast-radar",
        FittingKind::CommsMast => "mast-comms",
        FittingKind::Dish => "dish",
        FittingKind::Generator => "generator",
        FittingKind::Factory => "factory",
        FittingKind::Slum => "slum",
        FittingKind::Gateway => "gateway",
        FittingKind::Home => return format!("home-{}", item.paint % HOME_MODELS),
        FittingKind::Cabin => return format!("cabin-{}", item.paint % CABIN_MODELS),
    };
    name.to_owned()
}

/// A tank or colony piece, near and far: the bought model where the art has
/// it, else a plain block of its size.
fn fitting(squares: &mut Squares, item: &Fitting, ground: f64) {
    let name = fitting_model(item);
    let name = name.as_str();
    // Its foot is a little in the ground, so no light shows under it.
    let foot = ground - 0.15;
    let Some(near) = model(name) else {
        let [wide, tall, deep] = item.kind.size();
        let (shape, [x, z]) = square(squares, Kind::Works, Shown::Always, PROP_SLOT, item.at);
        shape.block(
            [x, foot + tall * 0.5, z],
            [wide * 0.5, tall * 0.5, deep * 0.5],
            item.yaw,
            Paint::Steel,
            Paint::DarkSteel,
        );
        return;
    };
    // Drums are specks far off and are left out; what has no plainer shape
    // keeps its own.
    let far =
        model(&format!("{name}-far")).or_else(|| (item.kind != FittingKind::Drums).then_some(near));
    let shapes = [(Shown::Near, Some(near)), (Shown::Far, far)];
    for (shown, model) in shapes
        .into_iter()
        .filter_map(|(shown, model)| model.map(|model| (shown, model)))
    {
        let slot = model.painted(item.paint);
        let (shape, [x, z]) = square(squares, Kind::Works, shown, slot, item.at);
        shape.place(model, [x, foot, z], item.yaw, None);
    }
}

/// A house or tenement of the bought models standing where the planner laid a
/// plain lot: the town's own buildings, in the style of its tech and means.
#[derive(Debug, Clone, PartialEq)]
pub struct Dwelling {
    /// The lot it replaces.
    pub part: Lot,
    name: String,
    yaw: f64,
    scale: [f64; 3],
    paint: u8,
    /// Whether it has the detailed model as well as the plain one.
    detailed: bool,
}

/// The houses with a detailed model each: the nearest to the town's middle (and
/// so to a port's field), where the player is. The rest keep the plain one.
const DETAILED_HOMES: usize = 110;
const DETAILED_TENEMENTS: usize = 14;
/// The most dwellings drawn as models; more distant lots stay plain.
const MOST_DWELLINGS: usize = 1_800;
/// How a house's lot compares with the model: the smallest and largest stretch.
const HOME_STRETCH: [f64; 2] = [0.62, 1.12];

/// The width, height and depth of a baked model.
fn extent(model: &Model) -> [f64; 3] {
    let mut low = [f64::INFINITY; 3];
    let mut high = [f64::NEG_INFINITY; 3];
    for corner in &model.corners {
        for k in 0..3 {
            low[k] = low[k].min(f64::from(corner.position[k]));
            high[k] = high[k].max(f64::from(corner.position[k]));
        }
    }
    std::array::from_fn(|k| (high[k] - low[k]).max(0.1))
}

/// A hash of where a lot stands.
fn lot_hash(at: [f64; 2]) -> u64 {
    let key = (at[0].round() as i64 as u64).rotate_left(32) ^ at[1].round() as i64 as u64;
    let mut hash = key.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    hash ^= hash >> 29;
    hash.wrapping_mul(0xbf58_476d_1ce4_e5b9) >> 16
}

/// The direction from `at` to the nearest point of a road, east and north.
fn towards_road(at: [f64; 2], routes: &[Route]) -> Option<[f64; 2]> {
    let mut best: Option<(f64, [f64; 2])> = None;
    for route in routes {
        for pair in route.points.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let edge = [b[0] - a[0], b[1] - a[1]];
            let length2 = (edge[0] * edge[0] + edge[1] * edge[1]).max(1e-9);
            let along =
                (((at[0] - a[0]) * edge[0] + (at[1] - a[1]) * edge[1]) / length2).clamp(0.0, 1.0);
            let near = [a[0] + edge[0] * along, a[1] + edge[1] * along];
            let to = [near[0] - at[0], near[1] - at[1]];
            let range = to[0] * to[0] + to[1] * to[1];
            if best.is_none_or(|(least, _)| range < least) {
                best = Some((range, to));
            }
        }
    }
    best.map(|(_, to)| to)
}

/// Take the houses and apartment blocks out of `parts` and give them models,
/// where the art has them: cabins on the frontier, the housing collection's
/// houses elsewhere, and the cyberpunk tenements in the poor and the dense
/// places. Each faces its street. `rundown` says the place is poor and grimy.
pub fn dwellings(
    parts: &mut Vec<Lot>,
    tier: Tier,
    rundown: bool,
    routes: &[Route],
) -> Vec<Dwelling> {
    let frontier = tier == Tier::Frontier;
    let (Some(home), Some(slum)) = (
        model(if frontier { "cabin-0" } else { "home-0" }),
        model("slum"),
    ) else {
        return Vec::new();
    };
    let _ = (home, slum);
    let mut found: Vec<Dwelling> = Vec::new();
    let mut kept = Vec::with_capacity(parts.len());
    for part in parts.drain(..) {
        let [width, height, depth] = part.size;
        let hash = lot_hash(part.at);
        let wall = matches!(part.material, Material::Wall(_));
        let house = part.shape == Form::Gable
            || (part.shape == Form::Block && wall && height <= 9.0 && width <= 16.0);
        let flats = part.shape == Form::Block
            && wall
            && !frontier
            && width >= 24.0
            && depth <= 19.0
            && height >= 13.0
            && (rundown || hash % 100 < 30);
        let name = if flats {
            "slum".to_owned()
        } else if house && frontier {
            format!("cabin-{}", hash % u64::from(CABIN_MODELS))
        } else if house {
            format!("home-{}", hash % u64::from(HOME_MODELS))
        } else {
            kept.push(part);
            continue;
        };
        let Some(base) = model(&name) else {
            kept.push(part);
            continue;
        };
        let [wide, tall, deep] = extent(base);
        let stretch = |lot: f64, own: f64| (lot / own).clamp(HOME_STRETCH[0], HOME_STRETCH[1]);
        let mut scale = [stretch(width, wide), 1.0, stretch(depth, deep)];
        scale[1] = if flats {
            (height / tall).clamp(0.6, 1.25)
        } else {
            (scale[0] + scale[2]) * 0.5
        };
        // The front looks along the model's +z: turn it to the street.
        let mut yaw = part.yaw;
        if let Some(to) = towards_road(part.at, routes) {
            let front = [-yaw.sin(), yaw.cos()];
            if front[0] * to[0] + front[1] * to[1] < 0.0 {
                yaw += std::f64::consts::PI;
            }
        }
        found.push(Dwelling {
            part,
            name,
            yaw,
            scale,
            paint: (hash >> 8) as u8,
            detailed: false,
        });
    }
    // The middle of the town first: that is where the detailed ones go.
    let range = |d: &Dwelling| d.part.at[0].hypot(d.part.at[1]);
    found.sort_by(|a, b| range(a).total_cmp(&range(b)));
    for dwelling in found.drain(MOST_DWELLINGS.min(found.len())..) {
        kept.push(dwelling.part);
    }
    let (mut houses, mut flats) = (0, 0);
    for dwelling in &mut found {
        let (count, most) = if dwelling.name == "slum" {
            (&mut flats, DETAILED_TENEMENTS)
        } else {
            (&mut houses, DETAILED_HOMES)
        };
        dwelling.detailed = *count < most;
        *count += 1;
    }
    *parts = kept;
    found
}

/// The meshes of the town's houses and tenements, each on the ground under it.
pub fn build_dwellings(
    dwellings: &[Dwelling],
    ground: impl Fn([f64; 2]) -> Option<f64>,
) -> Vec<Chunk> {
    let mut squares = Squares::new();
    for item in dwellings {
        let Some(height) = ground(item.part.at) else {
            continue;
        };
        let foot = height - 0.15;
        let Some(near) = model(&item.name) else {
            continue;
        };
        let far = model(&format!("{}-far", item.name)).unwrap_or(near);
        let shapes = if item.detailed {
            vec![(Shown::Near, near), (Shown::Far, far)]
        } else {
            vec![(Shown::Always, far)]
        };
        for (shown, model) in shapes {
            let slot = model.painted(item.paint);
            let (shape, [x, z]) = square(&mut squares, Kind::Homes, shown, slot, item.part.at);
            shape.place_scaled(model, [x, foot, z], item.yaw, item.scale, None);
        }
    }
    squares
        .into_iter()
        .filter_map(|((kind, shown, slot, east, north), shape)| {
            Some(Chunk {
                middle: [east, north].map(|v| (f64::from(v) + 0.5) * CHUNK),
                far: kind.far(),
                shown,
                slot,
                mesh: shape.mesh()?,
            })
        })
        .collect()
}

/// The meshes of a settlement's standing things, each on the ground under it.
pub fn build(
    lamps: &[Lamp],
    containers: &[Container],
    fittings: &[Fitting],
    trees: &[Tree],
    cool_lights: bool,
    ground: impl Fn([f64; 2]) -> Option<f64>,
) -> Vec<Chunk> {
    let mut squares = Squares::new();
    for item in lamps {
        if let Some(height) = ground(item.at) {
            let lamps = Kind::Lamps;
            // The streets of the most advanced places have the road pack's own lamp.
            if let Some(pack) = cool_lights
                .then(|| model("road-lamp"))
                .flatten()
                .filter(|_| !item.tall)
            {
                let slot = pack.painted(0);
                let far = model("road-lamp-far").unwrap_or(pack);
                for (shown, model) in [(Shown::Near, pack), (Shown::Far, far)] {
                    let (shape, [x, z]) = square(&mut squares, lamps, shown, slot, item.at);
                    shape.place(model, [x, height - 0.05, z], item.yaw, None);
                }
                continue;
            }
            let (shape, at) = square(&mut squares, lamps, Shown::Near, PROP_SLOT, item.at);
            lamp(shape, at, height, item, cool_lights);
            let (shape, at) = square(&mut squares, lamps, Shown::Far, PROP_SLOT, item.at);
            far_lamp(shape, at, height, item, cool_lights);
        }
    }
    for item in containers {
        if let Some(height) = ground(item.at) {
            let boxes = Kind::Containers;
            if let Some(model) = model("container") {
                let slot = model.painted(item.paint);
                let (shape, at) = square(&mut squares, boxes, Shown::Near, slot, item.at);
                bought_container(shape, model, at, height, item);
                let (shape, at) = square(&mut squares, boxes, Shown::Far, slot, item.at);
                far_container(shape, model, at, height, item);
            } else {
                // The plain ones are cheap enough at any distance.
                let (shape, at) = square(&mut squares, boxes, Shown::Always, PROP_SLOT, item.at);
                container(shape, at, height, item);
            }
        }
    }
    for item in fittings {
        if let Some(height) = ground(item.at) {
            fitting(&mut squares, item, height);
        }
    }
    for item in trees {
        if let Some(height) = ground(item.at) {
            let trees = Kind::Trees;
            let (shape, at) = square(&mut squares, trees, Shown::Always, PROP_SLOT, item.at);
            tree(shape, at, height - 0.2, item);
        }
    }
    squares
        .into_iter()
        .filter_map(|((kind, shown, slot, east, north), shape)| {
            Some(Chunk {
                middle: [east, north].map(|v| (f64::from(v) + 0.5) * CHUNK),
                far: kind.far(),
                shown,
                slot,
                mesh: shape.mesh()?,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standing_things_are_one_mesh_a_square_on_their_ground() {
        let lamps: Vec<Lamp> = (0..10)
            .map(|k| Lamp {
                at: [10.0 + 60.0 * f64::from(k), 5.0],
                yaw: 1.0,
                tall: k % 2 == 0,
            })
            .collect();
        let containers = [Container {
            at: [20.0, 20.0],
            yaw: 0.0,
            stack: 2,
            paint: 1,
        }];
        let chunks = build(&lamps, &containers, &[], &[], false, |_| Some(3.0));
        // Lamps in the first and second squares, near and far, and the plain
        // containers in the first.
        assert_eq!(chunks.len(), 5);
        assert!(chunks.iter().all(|chunk| {
            chunk.shown.at(0.0) != chunk.shown.at(Shown::DETAIL) || chunk.shown == Shown::Always
        }));
        for chunk in &chunks {
            assert!(chunk.mesh.bounds[0][1] >= 2.9);
            assert!(chunk.far < 2_000.0);
        }
        assert!(texture(PROP_SLOT, None)
            .rgba
            .chunks_exact(4)
            .any(|texel| texel[3] == LIT));
        assert!(build(&lamps, &containers, &[], &[], false, |_| None).is_empty());
        // Without the art a tank is a block of its size, on the ground.
        let tank = Fitting {
            at: [20.0, 20.0],
            yaw: 0.0,
            kind: FittingKind::LargeTank,
            paint: 0,
        };
        let chunks = build(&[], &[], &[tank], &[], false, |_| Some(3.0));
        assert_eq!(chunks.len(), 1);
        let [low, high] = chunks[0].mesh.bounds;
        assert!(low[1] > 2.8 && high[1] > 18.0);
    }

    #[test]
    fn without_the_art_the_plain_lots_stay() {
        let lot = |shape| Lot {
            shape,
            material: Material::Wall(1),
            at: [10.0, 20.0],
            size: [10.0, 6.0, 9.0],
            yaw: 0.3,
        };
        let mut parts = vec![lot(Form::Gable), lot(Form::Block)];
        let made = dwellings(&mut parts, Tier::Advanced, true, &[]);
        assert!(made.is_empty());
        assert_eq!(parts.len(), 2);
        assert!(build_dwellings(&made, |_| Some(0.0)).is_empty());
    }

    #[test]
    fn a_baked_file_is_read_whole_or_not_at_all() {
        let mut data = b"FFEPROP1".to_vec();
        data.extend(1_u32.to_le_bytes());
        data.push(3);
        data.extend(b"car");
        for word in [1_u32, 4, 1] {
            data.extend(word.to_le_bytes());
        }
        for value in [0.5_f32; 24] {
            data.extend(value.to_le_bytes());
        }
        let models = decode(&data).unwrap();
        let car = &models["car"];
        assert_eq!(
            (car.slot, car.variants, car.corners.len()),
            (PROP_SLOT + 1, 4, 3)
        );
        assert_eq!(car.painted(5), PROP_SLOT + 2);
        assert_eq!(car.heights(), [0.5, 0.5]);
        assert!(decode(&data[..data.len() - 1]).is_none());
        data.push(0);
        assert!(decode(&data).is_none());
    }
}
