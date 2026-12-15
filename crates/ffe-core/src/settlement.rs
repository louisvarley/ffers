//! Procedural settlements for the living planets enhancement (`enhancement-25`).
//!
//! Nothing here is in the original game: its planets carry only starports (their
//! buildings are child models of the starport) and the terrain itself. This module
//! invents the rest, deterministically, from the system's population band (0 to 9,
//! the order of magnitude of its people), the body's climate and the body's own
//! seed, so a planet looks the same on every visit and a more populous one is
//! denser. It owns no random state of the game: every choice is a hash of the
//! body's seed and an index, so the original's random numbers and its saves are
//! untouched.
//!
//! A *settlement* is an anchor on the sphere (a unit direction in the planet's own
//! frame) with a class (outpost to metropolis); its *layout* is a list of parts in
//! a local frame of metres (east, up, north) around the anchor, which the caller
//! stands on the terrain. A part's [`faces`] are convex polygons with a material.

use std::f64::consts::TAU;

/// The highest population band (more than ten billion people).
pub const MAX_BAND: u8 = 9;

/// The planet size the settlement counts are given for: Earth's radius in
/// millimetres. Smaller bodies get fewer settlements, larger ones more.
const REFERENCE_RADIUS_MM: f64 = 6.4e9;

/// What a body's surface is like, from its temperature and whether it has an
/// atmosphere. It decides the buildings' look and whether fields can be farmed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Climate {
    /// No atmosphere: sealed domes and bunkers.
    Airless,
    /// Below about 250 K.
    Frozen,
    /// Roughly 250 to 320 K: farms and green land.
    Temperate,
    /// Above about 320 K: dry land.
    Hot,
}

/// The climate of a body of `temperature` kelvin, with or without an atmosphere.
pub fn climate(temperature: i32, atmosphere: bool) -> Climate {
    if !atmosphere {
        Climate::Airless
    } else if temperature < 250 {
        Climate::Frozen
    } else if temperature > 320 {
        Climate::Hot
    } else {
        Climate::Temperate
    }
}

/// How a planet is settled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Profile {
    /// The system's population band, less two for a planet that is not the main
    /// one (a hub holds the starports). Zero is uninhabited.
    pub band: u8,
    pub climate: Climate,
    /// The body's own seed: the same planet is always settled the same way.
    pub seed: u32,
    /// A green and wet world, however warm; temperate ones are by default.
    pub green: bool,
    /// A polluted world: its towns grow as industrial works, round habitat
    /// domes as well as streets.
    pub polluted: bool,
}

impl Profile {
    /// The profile of a body, or `None` when nobody lives there. A body with
    /// starports (`hub`) carries the system's whole band; any other populated
    /// body two bands fewer.
    pub fn new(population_band: u8, hub: bool, climate: Climate, seed: u32) -> Option<Self> {
        let band = population_band.min(MAX_BAND);
        let band = if hub { band } else { band.saturating_sub(2) };
        (band > 0).then_some(Self {
            band,
            climate,
            seed,
            green: climate == Climate::Temperate,
            polluted: false,
        })
    }

    /// How many settlements the planet has, from its band and size.
    pub fn count(&self, radius_mm: i64) -> usize {
        const BASE: [f64; 10] = [0.0, 1.0, 3.0, 5.0, 10.0, 20.0, 40.0, 80.0, 160.0, 320.0];
        let area = (radius_mm.max(1) as f64 / REFERENCE_RADIUS_MM).powi(2);
        let scaled = BASE[usize::from(self.band.min(MAX_BAND))] * area.clamp(0.15, 4.0);
        (scaled.round() as usize).clamp(1, 600)
    }

    /// The biggest class of settlement the band supports.
    pub fn largest(&self) -> Class {
        match self.band {
            0..=1 => Class::Outpost,
            2 => Class::Village,
            3 => Class::Town,
            4..=5 => Class::City,
            _ => Class::Metropolis,
        }
    }
}

/// How big a settlement is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Class {
    Outpost,
    Hamlet,
    Village,
    Town,
    City,
    Metropolis,
}

impl Class {
    pub const ALL: [Class; 6] = [
        Class::Outpost,
        Class::Hamlet,
        Class::Village,
        Class::Town,
        Class::City,
        Class::Metropolis,
    ];

    /// The settlement's radius in metres.
    pub fn radius(self) -> f64 {
        match self {
            Class::Outpost => 120.0,
            Class::Hamlet => 260.0,
            Class::Village => 520.0,
            Class::Town => 1_200.0,
            Class::City => 2_800.0,
            Class::Metropolis => 4_600.0,
        }
    }
}

/// One settlement of a planet.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Settlement {
    /// A stable number on its planet.
    pub index: u32,
    /// The anchor, a unit vector in the planet's own frame.
    pub direction: [f64; 3],
    pub class: Class,
    pub seed: u32,
    /// The town round a starport: the port's own buildings stand in its middle.
    pub port: bool,
}

/// The least reach of a town round a starport, metres. A port's own buildings
/// cover a couple of kilometres, so a smaller ring would be all under them.
const PORT_CITY_RADIUS: f64 = 3_200.0;

impl Settlement {
    /// The settlement's radius in metres.
    pub fn radius(&self) -> f64 {
        if self.port {
            self.class.radius().max(PORT_CITY_RADIUS)
        } else {
            self.class.radius()
        }
    }

    /// How far from its anchor its farms, mines and pads may reach, metres.
    pub fn extent(&self) -> f64 {
        let share = match self.class {
            _ if self.port => 1.2,
            Class::Outpost | Class::Hamlet => 2.2,
            Class::Village => 2.0,
            Class::Town => 1.7,
            Class::City => 1.4,
            Class::Metropolis => 1.3,
        };
        self.radius() * share
    }
}

/// SplitMix64: a hash of a seed and counters, so every choice is reproducible.
fn mix(mut value: u64) -> u64 {
    value = value.wrapping_add(0x9e37_79b9_7f4a_7c15);
    value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    value ^ (value >> 31)
}

/// A small deterministic stream from a seed.
pub(crate) struct Stream(pub(crate) u64);

impl Stream {
    pub(crate) fn new(seed: u32, salt: u64) -> Self {
        Stream(mix(u64::from(seed) ^ mix(salt)))
    }

    pub(crate) fn next(&mut self) -> u64 {
        self.0 = mix(self.0);
        self.0
    }

    /// 0 up to but not including 1.
    pub(crate) fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }

    pub(crate) fn between(&mut self, low: f64, high: f64) -> f64 {
        low + (high - low) * self.unit()
    }

    pub(crate) fn below(&mut self, count: usize) -> usize {
        (self.next() % count.max(1) as u64) as usize
    }
}

/// A unit direction, uniform over the sphere.
fn uniform_direction(stream: &mut Stream) -> [f64; 3] {
    let y = stream.between(-1.0, 1.0);
    let angle = stream.unit() * TAU;
    let ring = (1.0 - y * y).sqrt();
    [ring * angle.cos(), y, ring * angle.sin()]
}

/// A starport the settlements grow round.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hub {
    /// Where it stands, a unit vector in the planet's frame.
    pub direction: [f64; 3],
    /// The way a ship leaving it faces, in the same frame (any length; it is
    /// taken along the ground). The first city is built that way, so it is what
    /// a pilot sees on taking off. `None` puts it in a random direction.
    pub heading: Option<[f64; 3]>,
}

/// `direction` moved over the sphere by `arc` radians towards a random bearing.
fn move_over(direction: [f64; 3], arc: f64, stream: &mut Stream) -> [f64; 3] {
    let bearing = stream.unit() * TAU;
    move_bearing(direction, arc, bearing)
}

/// `direction` moved over the sphere by `arc` radians along `bearing`, an angle
/// from the tangent basis's east towards its north.
fn move_bearing(direction: [f64; 3], arc: f64, bearing: f64) -> [f64; 3] {
    // Any vector not parallel to the direction gives a tangent basis.
    let helper = if direction[1].abs() < 0.9 {
        [0.0, 1.0, 0.0]
    } else {
        [1.0, 0.0, 0.0]
    };
    let east = normalise(cross(helper, direction));
    let north = cross(direction, east);
    let tangent: [f64; 3] =
        std::array::from_fn(|k| east[k] * bearing.cos() + north[k] * bearing.sin());
    normalise(std::array::from_fn(|k| {
        direction[k] * arc.cos() + tangent[k] * arc.sin()
    }))
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn normalise(v: [f64; 3]) -> [f64; 3] {
    let length = v.iter().map(|c| c * c).sum::<f64>().sqrt().max(1e-12);
    v.map(|c| c / length)
}

/// The bearing of `heading` in the tangent basis [`move_bearing`] uses at
/// `direction`, if the heading has any length along the ground.
fn bearing_of(direction: [f64; 3], heading: [f64; 3]) -> Option<f64> {
    let helper = if direction[1].abs() < 0.9 {
        [0.0, 1.0, 0.0]
    } else {
        [1.0, 0.0, 0.0]
    };
    let east = normalise(cross(helper, direction));
    let north = cross(direction, east);
    let along = |axis: [f64; 3]| (0..3).map(|k| heading[k] * axis[k]).sum::<f64>();
    let (x, y) = (along(east), along(north));
    (x * x + y * y > 1e-12).then(|| y.atan2(x))
}

/// The settlements of a planet of `radius_mm`. `hubs` are its starports: where
/// the band allows a town or more, each stands in the middle of the biggest city;
/// otherwise a small place lies beside it. Most of the others cluster in the
/// regions round the ports.
pub fn settlements(profile: &Profile, radius_mm: i64, hubs: &[Hub]) -> Vec<Settlement> {
    let radius_m = (radius_mm.max(1) as f64) / 1000.0;
    let largest = profile.largest();
    let mut out: Vec<Settlement> = Vec::new();
    for (index, hub) in hubs.iter().enumerate() {
        let mut stream = Stream::new(profile.seed, 0x1000 + index as u64);
        let hub_direction = normalise(hub.direction);
        let heading = hub
            .heading
            .and_then(|heading| bearing_of(hub_direction, heading));
        let (direction, port) = if largest >= Class::Town {
            (hub_direction, true)
        } else {
            // Ahead of the port, a little to one side, so it is seen on leaving.
            let offset = (largest.radius() + 900.0) / radius_m;
            let direction = match heading {
                Some(bearing) => {
                    let swing = stream.between(-0.35, 0.35);
                    move_bearing(hub_direction, offset, bearing + swing)
                }
                None => move_over(hub_direction, offset, &mut stream),
            };
            (direction, false)
        };
        out.push(Settlement {
            index: out.len() as u32,
            direction,
            class: largest,
            seed: stream.next() as u32,
            port,
        });
    }
    let wanted = profile.count(radius_mm).max(out.len());
    let mut serial = 0u64;
    while out.len() < wanted {
        let mut stream = Stream::new(profile.seed, 0x2000 + serial);
        serial += 1;
        // The size: most places are small, a few as big as the band allows.
        let mut class = Class::Outpost;
        for candidate in Class::ALL {
            if candidate > largest {
                break;
            }
            class = candidate;
            // Each step up is less likely than the last.
            if stream.unit() < 0.58 {
                break;
            }
        }
        let direction = if !hubs.is_empty() && stream.unit() < 0.6 {
            let hub = hubs[stream.below(hubs.len())].direction;
            // Within a few hundred kilometres of a port, nearer for a big band.
            let reach = stream.between(8_000.0, 60_000.0 + 40_000.0 * f64::from(profile.band));
            move_over(normalise(hub), (reach / radius_m).min(2.5), &mut stream)
        } else {
            uniform_direction(&mut stream)
        };
        out.push(Settlement {
            index: out.len() as u32,
            direction,
            class,
            seed: stream.next() as u32,
            port: false,
        });
    }
    out
}

/// What a part is made of; the renderer picks the colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Material {
    /// A building's wall, one of eight tones.
    Wall(u8),
    /// A roof, one of eight tones.
    Roof(u8),
    /// Tower glass.
    Glass,
    /// Bare metal: sealed colonies, stacks, silos.
    Metal,
    /// A road: its length runs along the part's longer side.
    Asphalt,
    /// Paving under a built-up place.
    Concrete,
    /// A hard apron or yard under a building or round a pad.
    Tarmac,
    /// A marked landing pad: one marking over the whole part.
    Pad,
    /// A field, one of four crops or soils.
    Field(u8),
    /// A lit window band or beacon.
    Light,
}

/// The kinds of part a settlement is made of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    /// A cuboid with a flat roof.
    Block,
    /// A cuboid under a ridged roof.
    Gable,
    /// A tower: three tiers, each narrower, ribbed with window bands.
    Tower,
    /// A tower with a mast and beacon on top.
    Spire,
    /// A round tower with window bands.
    Round,
    /// A pressure dome. One of [`Material::Glass`] is clear: only its footing
    /// has faces, and the renderer draws the glass.
    Dome,
    /// A pressurised passage between two domes, along the part's width.
    Tube,
    /// A silo or stack: a tall eight-sided column.
    Silo,
    /// A flat patch on the ground: road, field or pad.
    Flat,
    /// A flat round patch: the paving under a town.
    Disc,
}

/// One part of a settlement in its local frame: x east, y up, z north, metres.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Part {
    pub shape: Shape,
    pub material: Material,
    /// The centre of the base, on the ground.
    pub at: [f64; 2],
    /// Width (east-west before turning), height and depth in metres.
    pub size: [f64; 3],
    /// The turn about the vertical, radians.
    pub yaw: f64,
}

/// A convex polygon of a part, counter-clockwise seen from outside.
#[derive(Debug, Clone, PartialEq)]
pub struct Face {
    pub points: Vec<[f64; 3]>,
    pub normal: [f64; 3],
    pub material: Material,
    /// Unlit by the sun: windows and beacons.
    pub glow: bool,
    /// A thin upright strip (a window band): the renderer drops it when it would
    /// be under a pixel or two tall, which is most of a distant tower's faces.
    pub detail: bool,
}

/// The height of the wall a glass dome stands on, metres.
pub const DOME_FOOTING: f64 = 3.0;

/// How far below the ground a part's base reaches, so a building on a slope the
/// flat local frame ignores does not show a gap under it.
pub const FOUNDATION: f64 = 6.0;

/// A settlement's parts on flat open ground, as [`crate::town_plan`] plans a
/// place of middling character. The renderer plans on the real ground with
/// [`crate::town_plan::plan`], which also gives the roads and the life of it.
pub fn layout(profile: &Profile, settlement: &Settlement) -> Vec<Part> {
    let ground = crate::town_plan::Ground {
        height: &|_| Some(0.0),
        reserved: &|_| false,
        extent: settlement.extent(),
    };
    crate::town_plan::plan(profile, &Default::default(), settlement, &ground).parts
}

/// A round piece of ground.
fn disc(material: Material, at: [f64; 2], diameter: f64) -> Part {
    Part {
        shape: Shape::Disc,
        material,
        at,
        size: [diameter, 0.1, diameter],
        yaw: 0.0,
    }
}

/// A clear dome with its paved floor.
pub(crate) fn dome(parts: &mut Vec<Part>, at: [f64; 2], diameter: f64) {
    parts.push(disc(Material::Concrete, at, diameter + 16.0));
    // A light floor, so what stands under the glass reads.
    parts.push(disc(Material::Concrete, at, diameter * 0.96));
    parts.push(Part {
        shape: Shape::Dome,
        material: Material::Glass,
        at,
        size: [diameter, diameter * DOME_RISE, diameter],
        yaw: 0.0,
    });
}

/// A glass dome's height as a share of its width.
pub(crate) const DOME_RISE: f64 = 0.42;

/// A part with its faces made, as the renderer keeps it.
#[derive(Debug, Clone, PartialEq)]
pub struct Built {
    pub part: Part,
    pub faces: Vec<Face>,
    /// A plain box (and a mast) for the part seen from far off, where its tiers and
    /// window bands are under a pixel; empty for a part with no such detail.
    pub far: Vec<Face>,
    /// The most any face reaches from the part's middle on the ground, metres:
    /// the part is on screen only if its sphere of this radius is.
    pub reach: f64,
}

/// A settlement's parts with their faces, once, for the renderer to keep.
pub fn build(profile: &Profile, settlement: &Settlement) -> Vec<Built> {
    build_parts(layout(profile, settlement))
}

/// Parts with their faces.
pub fn build_parts(parts: Vec<Part>) -> Vec<Built> {
    parts
        .into_iter()
        .map(|part| {
            let faces = faces(&part);
            let reach = faces
                .iter()
                .flat_map(|face| face.points.iter())
                .map(|p| {
                    let (dx, dz) = (p[0] - part.at[0], p[2] - part.at[1]);
                    (dx * dx + dz * dz + p[1] * p[1]).sqrt()
                })
                .fold(0.0, f64::max);
            let far = far_faces(&part);
            Built {
                part,
                faces,
                far,
                reach,
            }
        })
        .collect()
}

/// Fit built parts to the ground under them. `ground` gives, for a point of the
/// local frame (east, north metres), how far the ground is above the anchor's, or
/// `None` where there is no ground to build on (open water). A part is lifted to
/// the lowest ground under its middle and corners, so none of it hangs over a
/// slope, and dropped when any of the points along a long part (a street) has none.
pub fn fit(parts: Vec<Built>, ground: impl Fn([f64; 2]) -> Option<f64>) -> Vec<Built> {
    parts
        .into_iter()
        .filter_map(|mut built| {
            let part = built.part;
            let mut lift = ground(part.at)?;
            let (sin, cos) = part.yaw.sin_cos();
            let [width, _, depth] = part.size;
            if width.max(depth) <= 150.0 {
                for (x, z) in [(-0.5, -0.5), (0.5, -0.5), (0.5, 0.5), (-0.5, 0.5)] {
                    let (x, z) = (width * x, depth * z);
                    let corner = [
                        part.at[0] + x * cos - z * sin,
                        part.at[1] + x * sin + z * cos,
                    ];
                    lift = ground(corner).map_or(lift, |height| lift.min(height));
                }
            }
            // A long part must stand on ground along its length.
            for (length, direction) in [(part.size[0], [cos, sin]), (part.size[2], [-sin, cos])] {
                if length > 150.0 {
                    for end in [-0.5, 0.5] {
                        ground([
                            part.at[0] + direction[0] * length * end,
                            part.at[1] + direction[1] * length * end,
                        ])?;
                    }
                }
            }
            if lift != 0.0 {
                for face in &mut built.faces {
                    for point in &mut face.points {
                        point[1] += lift;
                    }
                }
            }
            Some(built)
        })
        .collect()
}

fn rotate_y(point: [f64; 3], yaw: f64, at: [f64; 2]) -> [f64; 3] {
    let (sin, cos) = yaw.sin_cos();
    [
        at[0] + point[0] * cos - point[2] * sin,
        point[1],
        at[1] + point[0] * sin + point[2] * cos,
    ]
}

/// The few faces a tall part is drawn with from far off: a box of its mean width
/// to its full height, and a mast for a spire. Empty for other parts.
pub fn far_faces(part: &Part) -> Vec<Face> {
    if !matches!(part.shape, Shape::Tower | Shape::Spire | Shape::Round) {
        return Vec::new();
    }
    let [width, height, depth] = part.size;
    let (hx, hz) = (width * 0.4, depth * 0.4);
    let mut out: Vec<Face> = Vec::new();
    let mut push = |points: Vec<[f64; 3]>, material: Material, glow: bool| {
        let points: Vec<[f64; 3]> = points
            .into_iter()
            .map(|p| rotate_y(p, part.yaw, part.at))
            .collect();
        let normal = normalise(cross(sub(points[1], points[0]), sub(points[2], points[0])));
        out.push(Face {
            points,
            normal,
            material,
            glow,
            detail: false,
        });
    };
    let walls = |x: f64, z: f64, low: f64, high: f64| -> [Vec<[f64; 3]>; 4] {
        [
            vec![[-x, low, z], [x, low, z], [x, high, z], [-x, high, z]],
            vec![[x, low, z], [x, low, -z], [x, high, -z], [x, high, z]],
            vec![[x, low, -z], [-x, low, -z], [-x, high, -z], [x, high, -z]],
            vec![[-x, low, -z], [-x, low, z], [-x, high, z], [-x, high, -z]],
        ]
    };
    for wall in walls(hx, hz, -FOUNDATION, height) {
        push(wall, part.material, false);
    }
    push(
        vec![
            [-hx, height, hz],
            [hx, height, hz],
            [hx, height, -hz],
            [-hx, height, -hz],
        ],
        Material::Roof(3),
        false,
    );
    if part.shape == Shape::Spire {
        let mast = (width * 0.025).max(0.4);
        for wall in walls(mast, mast, height, height * 1.22) {
            push(wall, Material::Metal, false);
        }
    }
    out
}

/// The convex faces of a part, in the settlement's local frame, outward facing.
pub fn faces(part: &Part) -> Vec<Face> {
    let [width, height, depth] = part.size;
    let (hx, hz) = (width * 0.5, depth * 0.5);
    let bottom = -FOUNDATION;
    let mut out: Vec<Face> = Vec::new();
    let mut push = |points: Vec<[f64; 3]>, material: Material, glow: bool| {
        let points: Vec<[f64; 3]> = points
            .into_iter()
            .map(|p| rotate_y(p, part.yaw, part.at))
            .collect();
        let a = sub(points[1], points[0]);
        let b = sub(points[2], points[0]);
        let normal = normalise(cross(a, b));
        let (low, high) = points.iter().fold((f64::MAX, f64::MIN), |(lo, hi), p| {
            (lo.min(p[1]), hi.max(p[1]))
        });
        let detail = normal[1].abs() < 0.3 && high - low < 1.8;
        out.push(Face {
            points,
            normal,
            material,
            glow,
            detail,
        });
    };
    // A box's four walls (counter-clockwise from outside) between two heights.
    let walls = |x: f64, z: f64, low: f64, high: f64| -> [Vec<[f64; 3]>; 4] {
        [
            vec![[-x, low, z], [x, low, z], [x, high, z], [-x, high, z]],
            vec![[x, low, z], [x, low, -z], [x, high, -z], [x, high, z]],
            vec![[x, low, -z], [-x, low, -z], [-x, high, -z], [x, high, -z]],
            vec![[-x, low, -z], [-x, low, z], [-x, high, z], [-x, high, -z]],
        ]
    };
    match part.shape {
        Shape::Flat => {
            let top = height;
            push(
                vec![
                    [-hx, top, hz],
                    [hx, top, hz],
                    [hx, top, -hz],
                    [-hx, top, -hz],
                ],
                part.material,
                false,
            );
        }
        Shape::Disc => {
            let ring: Vec<[f64; 3]> = (0..16)
                .rev()
                .map(|k| {
                    let angle = TAU * f64::from(k) / 16.0;
                    [hx * angle.cos(), height, hx * angle.sin()]
                })
                .collect();
            push(ring, part.material, false);
        }
        Shape::Block => {
            for wall in walls(hx, hz, bottom, height) {
                push(wall, part.material, false);
            }
            push(
                vec![
                    [-hx, height, hz],
                    [hx, height, hz],
                    [hx, height, -hz],
                    [-hx, height, -hz],
                ],
                Material::Roof(3),
                false,
            );
        }
        Shape::Gable => {
            let eave = height * 0.65;
            for wall in walls(hx, hz, bottom, eave) {
                push(wall, Material::Wall(5), false);
            }
            // The ridge runs east-west: two roof slopes and two gable ends.
            let (a, b) = ([-hx, height, 0.0], [hx, height, 0.0]);
            push(
                vec![[-hx, eave, hz], [hx, eave, hz], b, a],
                part.material,
                false,
            );
            push(
                vec![[hx, eave, -hz], [-hx, eave, -hz], a, b],
                part.material,
                false,
            );
            push(
                vec![[hx, eave, hz], [hx, eave, -hz], b],
                Material::Wall(5),
                false,
            );
            push(
                vec![[-hx, eave, -hz], [-hx, eave, hz], a],
                Material::Wall(5),
                false,
            );
        }
        Shape::Tower | Shape::Spire => {
            // Three tiers, each narrower than the one under it, ribbed with window
            // bands (some lit, some dark glass), and for a spire a mast with a
            // beacon.
            let steps = [
                (1.0, 0.0, height * 0.58),
                (0.76, height * 0.58, height * 0.84),
                (0.52, height * 0.84, height),
            ];
            let seed =
                mix((part.at[0] * 16.0) as i64 as u64 ^ mix((part.at[1] * 16.0) as i64 as u64));
            for (tier, (scale, from, to)) in steps.iter().enumerate() {
                let (x, z) = (hx * scale, hz * scale);
                let low = if tier == 0 { bottom } else { *from };
                for wall in walls(x, z, low, *to) {
                    push(wall, part.material, false);
                }
                // The window bands, a ribbon every sixteen metres or so.
                let count = (((to - from) / 16.0).floor() as usize).min(9);
                if height > 26.0 {
                    for band in 0..count {
                        let middle = from + (band as f64 + 0.5) * (to - from) / count as f64;
                        let lit = mix(seed ^ (tier as u64 * 31 + band as u64)) % 5 < 2;
                        let material = if lit {
                            Material::Light
                        } else {
                            Material::Glass
                        };
                        for strip in walls(x + 0.06, z + 0.06, middle - 0.55, middle + 0.55) {
                            push(strip, material, lit);
                        }
                    }
                }
            }
            // The ledges the upper tiers stand on, and the crown.
            for pair in steps.windows(2) {
                let (outer, inner, y) = (pair[0].0, pair[1].0, pair[0].2);
                let (ox, oz, ix, iz) = (hx * outer, hz * outer, hx * inner, hz * inner);
                for ledge in [
                    vec![[-ox, y, oz], [ox, y, oz], [ix, y, iz], [-ix, y, iz]],
                    vec![[ox, y, oz], [ox, y, -oz], [ix, y, -iz], [ix, y, iz]],
                    vec![[ox, y, -oz], [-ox, y, -oz], [-ix, y, -iz], [ix, y, -iz]],
                    vec![[-ox, y, -oz], [-ox, y, oz], [-ix, y, iz], [-ix, y, -iz]],
                ] {
                    push(ledge, Material::Roof(2), false);
                }
            }
            let (cx, cz) = (hx * 0.52, hz * 0.52);
            push(
                vec![
                    [-cx, height, cz],
                    [cx, height, cz],
                    [cx, height, -cz],
                    [-cx, height, -cz],
                ],
                Material::Roof(3),
                false,
            );
            if part.shape == Shape::Spire {
                let (mast, rise) = ((hx * 0.05).max(0.4), height * 0.22);
                for wall in walls(mast, mast, height, height + rise) {
                    push(wall, Material::Metal, false);
                }
                let tip = height + rise;
                for wall in walls(0.9, 0.9, tip, tip + 1.8) {
                    push(wall, Material::Light, true);
                }
                push(
                    vec![
                        [-0.9, tip + 1.8, 0.9],
                        [0.9, tip + 1.8, 0.9],
                        [0.9, tip + 1.8, -0.9],
                        [-0.9, tip + 1.8, -0.9],
                    ],
                    Material::Light,
                    true,
                );
            }
        }
        Shape::Round => {
            // A ten-sided drum tower with window bands and a flat crown.
            let sides = 10usize;
            let ring = |grow: f64| -> Vec<[f64; 2]> {
                (0..sides)
                    .map(|k| {
                        let angle = TAU * k as f64 / sides as f64;
                        [(hx + grow) * angle.cos(), (hx + grow) * angle.sin()]
                    })
                    .collect()
            };
            let (wall_ring, band_ring) = (ring(0.0), ring(0.06));
            let seed =
                mix((part.at[0] * 16.0) as i64 as u64 ^ mix((part.at[1] * 16.0) as i64 as u64));
            for k in 0..sides {
                let (a, b) = (wall_ring[k], wall_ring[(k + 1) % sides]);
                push(
                    vec![
                        [b[0], bottom, b[1]],
                        [a[0], bottom, a[1]],
                        [a[0], height, a[1]],
                        [b[0], height, b[1]],
                    ],
                    part.material,
                    false,
                );
            }
            push(
                wall_ring
                    .iter()
                    .rev()
                    .map(|p| [p[0], height, p[1]])
                    .collect(),
                Material::Roof(2),
                false,
            );
            let count = ((height / 14.0).floor() as usize).min(12);
            if height > 24.0 {
                for band in 0..count {
                    let middle = (band as f64 + 0.5) * height / count as f64;
                    let lit = mix(seed ^ band as u64) % 5 < 2;
                    let material = if lit {
                        Material::Light
                    } else {
                        Material::Glass
                    };
                    for k in 0..sides {
                        let (a, b) = (band_ring[k], band_ring[(k + 1) % sides]);
                        push(
                            vec![
                                [b[0], middle - 0.55, b[1]],
                                [a[0], middle - 0.55, a[1]],
                                [a[0], middle + 0.55, a[1]],
                                [b[0], middle + 0.55, b[1]],
                            ],
                            material,
                            lit,
                        );
                    }
                }
            }
        }
        Shape::Silo => {
            let radius = hx;
            let ring: Vec<[f64; 2]> = (0..8)
                .map(|k| {
                    let angle = TAU * f64::from(k) / 8.0;
                    [radius * angle.cos(), radius * angle.sin()]
                })
                .collect();
            for k in 0..8 {
                let (a, b) = (ring[k], ring[(k + 1) % 8]);
                // Counter-clockwise seen from outside means from b to a here.
                push(
                    vec![
                        [b[0], bottom, b[1]],
                        [a[0], bottom, a[1]],
                        [a[0], height, a[1]],
                        [b[0], height, b[1]],
                    ],
                    part.material,
                    false,
                );
            }
            push(
                ring.iter().rev().map(|p| [p[0], height, p[1]]).collect(),
                Material::Roof(1),
                false,
            );
        }
        Shape::Dome if part.material == Material::Glass => {
            // Only the footing the glass stands on.
            let sides = 16usize;
            let ring: Vec<[f64; 2]> = (0..sides)
                .map(|k| {
                    let angle = TAU * k as f64 / sides as f64;
                    [(hx + 0.6) * angle.cos(), (hx + 0.6) * angle.sin()]
                })
                .collect();
            for k in 0..sides {
                let (a, b) = (ring[k], ring[(k + 1) % sides]);
                push(
                    vec![
                        [b[0], bottom, b[1]],
                        [a[0], bottom, a[1]],
                        [a[0], DOME_FOOTING, a[1]],
                        [b[0], DOME_FOOTING, b[1]],
                    ],
                    Material::Metal,
                    false,
                );
            }
        }
        Shape::Tube => {
            // A rounded corridor, narrower than the ground it keeps, with a
            // rib at each joint and a lit porthole either side between them.
            const ARC: usize = 6;
            let radius = hz * 0.66;
            let (eave, top) = (height * 0.4, height * 0.88);
            let length = hx * 2.0;
            let sections = (length / 4.0).ceil().max(1.0) as usize;
            let profile = |k: usize, out: f64| -> [f64; 2] {
                let angle = std::f64::consts::PI * k as f64 / ARC as f64;
                [
                    (radius + out) * angle.cos(),
                    eave + (top - eave + out) * angle.sin(),
                ]
            };
            let mut shell = |x0: f64, x1: f64, out: f64, material: Material| {
                let z = radius + out;
                push(
                    vec![
                        [x0, bottom, z],
                        [x1, bottom, z],
                        [x1, eave, z],
                        [x0, eave, z],
                    ],
                    material,
                    false,
                );
                push(
                    vec![
                        [x1, bottom, -z],
                        [x0, bottom, -z],
                        [x0, eave, -z],
                        [x1, eave, -z],
                    ],
                    material,
                    false,
                );
                for k in 0..ARC {
                    let ([za, ya], [zb, yb]) = (profile(k, out), profile(k + 1, out));
                    push(
                        vec![[x0, ya, za], [x1, ya, za], [x1, yb, zb], [x0, yb, zb]],
                        material,
                        false,
                    );
                }
            };
            shell(-hx, hx, 0.0, Material::Roof(3));
            for joint in 0..=sections {
                let x = -hx + length * joint as f64 / sections as f64;
                shell(
                    (x - 0.3).max(-hx),
                    (x + 0.3).min(hx),
                    0.2,
                    Material::Roof(2),
                );
            }
            for section in 0..sections {
                let x = -hx + length * (section as f64 + 0.5) / sections as f64;
                let (y0, y1) = (eave * 0.45, eave * 0.92);
                let z = radius + 0.05;
                push(
                    vec![
                        [x - 0.5, y0, z],
                        [x + 0.5, y0, z],
                        [x + 0.5, y1, z],
                        [x - 0.5, y1, z],
                    ],
                    Material::Light,
                    true,
                );
                push(
                    vec![
                        [x + 0.5, y0, -z],
                        [x - 0.5, y0, -z],
                        [x - 0.5, y1, -z],
                        [x + 0.5, y1, -z],
                    ],
                    Material::Light,
                    true,
                );
            }
        }
        Shape::Dome => {
            // An eight-sided drum, a shoulder ring and a flat crown.
            let radius = hx;
            let ring = |scale: f64| -> Vec<[f64; 2]> {
                (0..8)
                    .map(|k| {
                        let angle = TAU * f64::from(k) / 8.0;
                        [radius * scale * angle.cos(), radius * scale * angle.sin()]
                    })
                    .collect()
            };
            let (outer, shoulder, crown) = (ring(1.0), ring(0.82), ring(0.38));
            let (wall, rise) = (height * 0.45, height * 0.85);
            for k in 0..8 {
                let (a, b) = (outer[k], outer[(k + 1) % 8]);
                push(
                    vec![
                        [b[0], bottom, b[1]],
                        [a[0], bottom, a[1]],
                        [a[0], wall, a[1]],
                        [b[0], wall, b[1]],
                    ],
                    part.material,
                    false,
                );
                let (c, d) = (shoulder[k], shoulder[(k + 1) % 8]);
                push(
                    vec![
                        [b[0], wall, b[1]],
                        [a[0], wall, a[1]],
                        [c[0], rise, c[1]],
                        [d[0], rise, d[1]],
                    ],
                    Material::Glass,
                    false,
                );
                let (e, f) = (crown[k], crown[(k + 1) % 8]);
                push(
                    vec![
                        [d[0], rise, d[1]],
                        [c[0], rise, c[1]],
                        [e[0], height, e[1]],
                        [f[0], height, f[1]],
                    ],
                    Material::Glass,
                    false,
                );
            }
            push(
                crown.iter().rev().map(|p| [p[0], height, p[1]]).collect(),
                Material::Glass,
                false,
            );
        }
    }
    out
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

/// The RGB of a material by the planet's climate: `lit` is the sun's share of
/// the face (0 dark to 1 full), which the renderer takes from the face's normal.
pub fn colour(material: Material, climate: Climate, lit: f64) -> [u8; 3] {
    let lit = lit.clamp(0.0, 1.0);
    let shade = |rgb: [f64; 3]| -> [u8; 3] {
        let k = 0.30 + 0.70 * lit;
        rgb.map(|c| (c * k).clamp(0.0, 255.0) as u8)
    };
    const WALLS: [[f64; 3]; 8] = [
        [222.0, 196.0, 150.0],
        [190.0, 170.0, 138.0],
        [204.0, 158.0, 112.0],
        [150.0, 162.0, 178.0],
        [232.0, 222.0, 200.0],
        [128.0, 130.0, 138.0],
        [176.0, 150.0, 100.0],
        [96.0, 112.0, 138.0],
    ];
    const ROOFS: [[f64; 3]; 8] = [
        [150.0, 74.0, 58.0],
        [118.0, 84.0, 70.0],
        [96.0, 98.0, 108.0],
        [140.0, 140.0, 142.0],
        [70.0, 92.0, 120.0],
        [112.0, 60.0, 50.0],
        [84.0, 104.0, 84.0],
        [160.0, 128.0, 90.0],
    ];
    match material {
        Material::Wall(k) => shade(WALLS[usize::from(k) & 7]),
        Material::Roof(k) => shade(ROOFS[usize::from(k) & 7]),
        Material::Glass => shade([64.0, 92.0, 128.0]),
        Material::Metal => shade([158.0, 164.0, 172.0]),
        Material::Asphalt => shade([62.0, 62.0, 66.0]),
        Material::Concrete => shade([132.0, 130.0, 124.0]),
        Material::Tarmac => shade([84.0, 84.0, 88.0]),
        Material::Pad => shade([96.0, 96.0, 100.0]),
        Material::Light => [250.0, 232.0, 150.0].map(|c| (c * (0.5 + 0.5 * lit)) as u8),
        Material::Field(k) => {
            let crops: [[f64; 3]; 4] = match climate {
                Climate::Temperate => [
                    [92.0, 138.0, 62.0],
                    [150.0, 160.0, 70.0],
                    [118.0, 98.0, 62.0],
                    [70.0, 110.0, 70.0],
                ],
                Climate::Hot => [
                    [168.0, 136.0, 84.0],
                    [150.0, 118.0, 74.0],
                    [128.0, 140.0, 78.0],
                    [182.0, 156.0, 104.0],
                ],
                Climate::Frozen => [
                    [196.0, 204.0, 210.0],
                    [170.0, 182.0, 192.0],
                    [150.0, 160.0, 150.0],
                    [212.0, 216.0, 222.0],
                ],
                Climate::Airless => [
                    [120.0, 116.0, 110.0],
                    [104.0, 100.0, 96.0],
                    [132.0, 126.0, 118.0],
                    [96.0, 94.0, 92.0],
                ],
            };
            shade(crops[usize::from(k) & 3])
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(band: u8, hub: bool) -> Profile {
        Profile::new(band, hub, Climate::Temperate, 0x1234_5678).unwrap()
    }

    #[test]
    fn nobody_lives_where_the_band_is_zero() {
        assert!(Profile::new(0, true, Climate::Temperate, 1).is_none());
        // A body that is not the hub has two bands fewer.
        assert!(Profile::new(2, false, Climate::Temperate, 1).is_none());
        assert_eq!(Profile::new(5, false, Climate::Hot, 1).unwrap().band, 3);
    }

    #[test]
    fn the_climate_follows_the_air_and_the_heat() {
        assert_eq!(climate(290, true), Climate::Temperate);
        assert_eq!(climate(200, true), Climate::Frozen);
        assert_eq!(climate(400, true), Climate::Hot);
        assert_eq!(climate(290, false), Climate::Airless);
    }

    #[test]
    fn a_more_populous_planet_has_more_and_bigger_settlements() {
        let radius = 6_400_000_000;
        let mut last = 0;
        for band in 1..=MAX_BAND {
            let count = profile(band, true).count(radius);
            assert!(count >= last, "band {band}: {count} after {last}");
            last = count;
        }
        assert_eq!(profile(1, true).count(radius), 1);
        assert!(profile(9, true).count(radius) >= 300);
        assert!(profile(9, true).largest() > profile(4, true).largest());
        assert_eq!(profile(1, true).largest(), Class::Outpost);
        assert_eq!(profile(9, true).largest(), Class::Metropolis);
    }

    #[test]
    fn a_small_moon_has_fewer_settlements_than_a_big_planet() {
        let moon = profile(7, true).count(1_700_000_000);
        let planet = profile(7, true).count(6_400_000_000);
        assert!(moon < planet);
    }

    #[test]
    fn settlements_are_the_same_every_time_and_on_the_sphere() {
        let profile = profile(6, true);
        let hubs = [
            Hub {
                direction: normalise([1.0, 0.3, -0.2]),
                heading: None,
            },
            Hub {
                direction: normalise([-0.5, 0.1, 0.8]),
                heading: Some([0.0, 0.0, 1.0]),
            },
        ];
        let first = settlements(&profile, 6_400_000_000, &hubs);
        let second = settlements(&profile, 6_400_000_000, &hubs);
        assert_eq!(first, second);
        assert_eq!(first.len(), profile.count(6_400_000_000));
        for settlement in &first {
            let length: f64 = settlement
                .direction
                .iter()
                .map(|c| c * c)
                .sum::<f64>()
                .sqrt();
            assert!((length - 1.0).abs() < 1e-9);
            assert!(settlement.class <= profile.largest());
        }
        // The first two are the cities beside the starports, of the top class.
        assert_eq!(first[0].class, profile.largest());
        assert_eq!(first[1].class, profile.largest());
        // A different planet seed gives a different arrangement.
        let other = Profile {
            seed: 99,
            ..profile
        };
        assert_ne!(settlements(&other, 6_400_000_000, &hubs), first);
    }

    #[test]
    fn an_airless_world_has_domes_and_no_farms() {
        let profile = Profile::new(6, true, Climate::Airless, 5).unwrap();
        let town = Settlement {
            index: 0,
            direction: [0.0, 1.0, 0.0],
            class: Class::Town,
            seed: 9,
            port: false,
        };
        let ground = crate::town_plan::Ground {
            height: &|_| Some(0.0),
            reserved: &|_| false,
            extent: town.extent(),
        };
        let plan = crate::town_plan::plan(&profile, &Default::default(), &town, &ground);
        let parts = &plan.parts;
        let domes: Vec<&Part> = parts
            .iter()
            .filter(|part| part.shape == Shape::Dome && part.material == Material::Glass)
            .collect();
        // Big domes with their buildings under the glass, and smaller ones beside.
        let widest = domes.iter().map(|d| d.size[0]).fold(0.0, f64::max);
        assert!(domes.iter().any(|d| d.size[0] < widest * 0.45));
        assert!(parts.iter().any(|part| part.shape == Shape::Tube));
        let mut inside = 0;
        for part in parts
            .iter()
            .filter(|part| matches!(part.shape, Shape::Block | Shape::Gable))
        {
            let dome = domes
                .iter()
                .find(|d| (d.at[0] - part.at[0]).hypot(d.at[1] - part.at[1]) < d.size[0] * 0.5)
                .unwrap_or_else(|| panic!("a building in the vacuum: {part:?}"));
            let out = (dome.at[0] - part.at[0]).hypot(dome.at[1] - part.at[1]);
            let half = dome.size[0] * 0.5;
            let ceiling = dome.size[1] * (1.0 - (out / half).powi(2)).sqrt();
            assert!(part.size[1] < ceiling, "{part:?} through {dome:?}");
            inside += 1;
        }
        assert!(inside > 20, "{inside}");
        assert!(plan
            .fittings
            .iter()
            .any(|fitting| fitting.kind == crate::town_plan::FittingKind::LandingZone));
        assert!(!parts
            .iter()
            .any(|part| matches!(part.material, Material::Field(_))));
    }

    #[test]
    fn a_more_populous_system_builds_fuller_colonies() {
        let count = |band| {
            let profile = Profile::new(band, true, Climate::Airless, 5).unwrap();
            let settlement = Settlement {
                index: 0,
                direction: [0.0, 1.0, 0.0],
                class: Class::City,
                seed: 9,
                port: false,
            };
            let parts = layout(&profile, &settlement);
            assert!(parts.len() < 9_000, "{}", parts.len());
            parts
                .iter()
                .filter(|part| matches!(part.shape, Shape::Block | Shape::Gable))
                .count()
        };
        assert!(count(9) > count(4) * 2, "{} {}", count(9), count(4));
    }

    #[test]
    fn the_ring_round_a_sealed_port_has_furnished_domes() {
        let profile = Profile::new(7, true, Climate::Airless, 5).unwrap();
        let hub = Hub {
            direction: normalise([0.2, 0.9, 0.1]),
            heading: None,
        };
        let city = settlements(&profile, 1_700_000_000, &[hub])[0];
        assert!(city.port);
        let ground = crate::town_plan::Ground {
            height: &|_| Some(0.0),
            // The port's own ground, in the middle.
            reserved: &|at| at[0].abs() < 330.0 && at[1].abs() < 330.0,
            extent: city.extent(),
        };
        let plan = crate::town_plan::plan(&profile, &Default::default(), &city, &ground);
        let domes: Vec<&Part> = plan
            .parts
            .iter()
            .filter(|part| part.shape == Shape::Dome)
            .collect();
        assert!(domes.len() > 20, "{}", domes.len());
        for dome in &domes {
            let under =
                |at: [f64; 2]| (at[0] - dome.at[0]).hypot(at[1] - dome.at[1]) < dome.size[0] * 0.5;
            assert!(
                plan.parts
                    .iter()
                    .any(|part| matches!(part.shape, Shape::Block | Shape::Gable) && under(part.at))
                    || plan.fittings.iter().any(|fitting| under(fitting.at))
                    || plan.containers.iter().any(|container| under(container.at)),
                "an empty dome: {dome:?}"
            );
            assert!(
                dome.at[0].abs() > 330.0 || dome.at[1].abs() > 330.0,
                "a dome on the port: {dome:?}"
            );
        }
    }

    #[test]
    fn every_part_has_outward_facing_faces() {
        let profile = profile(9, true);
        for class in Class::ALL {
            let settlement = Settlement {
                index: 0,
                direction: [0.0, 1.0, 0.0],
                class,
                seed: 31,
                port: false,
            };
            for part in layout(&profile, &settlement).iter().take(60) {
                let all = faces(part);
                assert!(!all.is_empty());
                // The part's middle, at half its height.
                let middle = [part.at[0], part.size[1] * 0.5, part.at[1]];
                for face in &all {
                    assert!(face.points.len() >= 3);
                    let length: f64 = face.normal.iter().map(|c| c * c).sum::<f64>().sqrt();
                    assert!((length - 1.0).abs() < 1e-6, "{part:?}");
                    // A solid part's faces point away from its middle; a flat patch
                    // only upwards.
                    if matches!(part.shape, Shape::Flat | Shape::Disc) {
                        assert!(face.normal[1] > 0.99, "{part:?}");
                    } else if face.normal[1].abs() < 0.99 && part.shape != Shape::Gable {
                        let to_face = sub(face.points[0], middle);
                        let outward: f64 = (0..3).map(|k| to_face[k] * face.normal[k]).sum();
                        assert!(outward > 0.0, "{:?} face {:?}", part.shape, face);
                    }
                }
            }
        }
    }

    #[test]
    fn parts_follow_the_ground_and_leave_the_water() {
        let profile = profile(7, true);
        let settlement = Settlement {
            index: 0,
            direction: [0.0, 1.0, 0.0],
            class: Class::City,
            seed: 12,
            port: false,
        };
        let all = build(&profile, &settlement);
        let total = all.len();
        // Water east of the anchor, a rise of five metres in the north.
        let fitted = fit(all, |at| {
            if at[0] > 600.0 {
                None
            } else {
                Some(if at[1] > 0.0 { 5.0 } else { 0.0 })
            }
        });
        assert!(!fitted.is_empty() && fitted.len() < total);
        for built in &fitted {
            assert!(built.part.at[0] <= 600.0);
            let lowest = built
                .faces
                .iter()
                .flat_map(|face| face.points.iter())
                .map(|p| p[1])
                .fold(f64::MAX, f64::min);
            // A part wholly on the rise stands on it; one straddling the step
            // stands on the lower side, so no corner hangs in the air.
            let [width, _, depth] = built.part.size;
            let clear = built.part.at[1] > width.hypot(depth) * 0.5;
            if clear && !matches!(built.part.shape, Shape::Flat | Shape::Disc) {
                assert!(lowest > -FOUNDATION + 4.9, "{lowest}");
            }
        }
    }

    #[test]
    fn colours_are_lighter_in_the_sun() {
        let dark = colour(Material::Wall(0), Climate::Temperate, 0.0);
        let bright = colour(Material::Wall(0), Climate::Temperate, 1.0);
        assert!(bright[0] > dark[0]);
        assert_eq!(
            colour(Material::Light, Climate::Temperate, 1.0),
            [250, 232, 150]
        );
    }
}
