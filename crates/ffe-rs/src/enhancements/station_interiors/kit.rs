//! The pieces the interiors are built from: faces, bevelled panels, frames, tubes, doors
//! and lamps, in a lift object's own units.

use super::art::{Material, HAZARD, LENS};
use super::cargo::Cargo;
use super::style::{Door, Floor, Style, Walls};
use super::Theme;
use crate::modern3d::Replacement;
use ffe_render::{FaceTexture, LocalLight, Triangle};

pub(super) type Point = [f32; 3];

/// How a face is surfaced.
#[derive(Clone, Copy)]
pub(super) enum Finish {
    /// A lit surface of one of the painted materials.
    Surface(Material),
    /// Lit from within: shown as coloured, and blooming above 1.
    Glow,
}

pub(super) const PLATE: Finish = Finish::Surface(Material::Plate);
pub(super) const DECK: Finish = Finish::Surface(Material::Deck);
pub(super) const STEEL: Finish = Finish::Surface(Material::Steel);
pub(super) const CAST: Finish = Finish::Surface(Material::Cast);
pub(super) const PAINT: Finish = Finish::Surface(Material::Paint);

/// A flat place on which relief is built: a corner, the directions across and up it
/// (unit lengths), and the direction out of it.
#[derive(Clone, Copy)]
pub(super) struct Wall {
    pub at: Point,
    pub across: Point,
    pub up: Point,
    pub out: Point,
}

impl Wall {
    pub fn point(&self, u: f32, v: f32, d: f32) -> Point {
        std::array::from_fn(|k| self.at[k] + self.across[k] * u + self.up[k] * v + self.out[k] * d)
    }
}

fn wall_length(v: Point) -> f32 {
    v.iter().map(|c| c * c).sum::<f32>().sqrt()
}

/// One horizontal strip of the trim sheet: its top and bottom, as shares of the sheet's
/// height from the top.
#[derive(Clone, Copy)]
pub(super) struct Trim(pub [f32; 2]);

impl Trim {
    /// Hexagonal vent plates.
    pub const VENTS: Self = Self([0.165, 0.258]);
    /// An open truss.
    pub const TRUSS: Self = Self([0.292, 0.350]);
    /// Armoured plates with handles and slots.
    pub const PLATES: Self = Self([0.465, 0.545]);
    /// Close upright ribs.
    pub const RIBS: Self = Self([0.545, 0.622]);
    /// Rails with long openings.
    pub const RAILS: Self = Self([0.628, 0.698]);
    /// Pipe ends and fittings.
    pub const PIPES: Self = Self([0.902, 0.998]);
}

pub(super) fn scaled(colour: [f32; 3], by: f32) -> [f32; 3] {
    colour.map(|c| c * by)
}

/// The side of one repeat of the moulded floor panels.
const PANEL_TILE: f32 = 15_000.0;

pub(super) struct Kit<'a> {
    pub theme: Theme,
    pub style: Style,
    /// The bay's screens have a picture to show.
    pub live: bool,
    /// The bought boxes and containers, and where their maps start among the frame's.
    pub cargo: Option<(&'a Cargo, u32)>,
    /// Where the station's signs are among the frame's maps.
    pub signs: Option<u32>,
    pose: Replacement,
    door: u32,
    /// Where the surfaces' maps start among the frame's colour maps.
    art: u32,
    /// The lines the room's faces meet along, and how far their shade spreads.
    corners: &'static [[f32; 2]],
    spread: f32,
    triangles: &'a mut Vec<Triangle>,
    lights: &'a mut Vec<LocalLight>,
}

impl<'a> Kit<'a> {
    pub fn new(
        pose: Replacement,
        style: Style,
        [door, art]: [u32; 2],
        triangles: &'a mut Vec<Triangle>,
        lights: &'a mut Vec<LocalLight>,
    ) -> Self {
        Self {
            theme: style.theme,
            style,
            live: false,
            cargo: None,
            signs: None,
            pose,
            door,
            art,
            corners: &[],
            spread: 1.0,
            triangles,
            lights,
        }
    }

    /// Shade the room's corners: `section` is its outline across, along z.
    pub fn hollow(&mut self, section: &'static [[f32; 2]], spread: f32) {
        self.corners = section;
        self.spread = spread;
    }

    /// How much of the room's light reaches a point: less where two faces meet.
    fn open(&self, p: Point) -> f32 {
        let shade = self
            .corners
            .iter()
            .map(|c| 1.0 - (p[0] - c[0]).hypot(p[1] - c[1]) / self.spread)
            .fold(0.0_f32, f32::max);
        1.0 - 0.55 * shade * shade
    }

    /// A face of `material`, its corners' texture places in units of the lift.
    fn surface(&self, material: Material, places: [[f32; 2]; 3]) -> FaceTexture {
        let tile = material.tile();
        let first = self.art + u32::from(material.index()) * 2;
        FaceTexture::interior(
            places.map(|p| p.map(|v| v / tile)),
            self.coded(material.index() as u8),
        )
        .with_surface_maps(first as u16, first as u16 + 1)
    }

    /// A surface kind with how worn the station is.
    fn coded(&self, kind: u8) -> u8 {
        kind | self.style.wear << 4
    }

    /// The material this station uses where the room asks for its floor or its walls.
    fn dressed(&self, material: Material, colour: [f32; 3]) -> Material {
        match material {
            Material::Deck if colour == self.theme.deck && self.style.floor == Floor::Plain => {
                Material::Cast
            }
            Material::Plate if colour == self.theme.wall || colour == self.theme.panel => {
                match self.style.walls {
                    Walls::Riveted => Material::Plate,
                    Walls::Smooth => Material::Paint,
                    Walls::Cast => Material::Cast,
                }
            }
            other => other,
        }
    }

    /// Where the moulded floor panels' maps are, if the station's floor is made of them.
    fn panels(&self, material: Material, colour: [f32; 3]) -> Option<u16> {
        let floor = material == Material::Deck && colour == self.theme.deck;
        let (cargo, first) = self.cargo?;
        (floor && self.style.floor == Floor::Panel)
            .then(|| cargo.get("floor-panel"))?
            .map(|model| first as u16 + model.first_map() as u16)
    }

    /// The object's animation word: how far its door is shut.
    pub fn shut(&self) -> f32 {
        f32::from(self.pose.animation_word) / 65_535.0
    }

    fn view(&self, p: Point) -> Point {
        std::array::from_fn(|k| {
            self.pose.origin[k]
                + (0..3)
                    .map(|axis| self.pose.rows[axis][k] * p[axis])
                    .sum::<f32>()
        })
    }

    fn face(&mut self, corners: [Point; 3], colours: [[f32; 3]; 3], texture: FaceTexture) {
        self.shaded(corners, colours.map(|[r, g, b]| [r, g, b, 1.0]), texture);
    }

    /// A face with its own opacity at each corner: less than solid is a glow in the air.
    fn shaded(&mut self, corners: [Point; 3], colours: [[f32; 4]; 3], texture: FaceTexture) {
        self.triangles.push(Triangle {
            positions: corners.map(|p| self.view(p)),
            colours,
            texture: Some(texture),
            fire: None,
            normals: None,
        });
    }

    /// A four-cornered face of one of the whole pictures, its corners in order round it
    /// with their places in the picture.
    fn pictured(
        &mut self,
        corners: [Point; 4],
        places: [[f32; 2]; 4],
        [colour, data]: [u16; 2],
        kind: u8,
        shades: [[f32; 3]; 4],
    ) {
        for face in [[0, 1, 2], [0, 2, 3]] {
            // A lamp's lens does not tarnish.
            let kind = if kind == 7 { kind } else { self.coded(kind) };
            let texture = FaceTexture::interior(face.map(|k| places[k]), kind)
                .with_surface_maps(self.art as u16 + colour, self.art as u16 + data);
            self.face(face.map(|k| corners[k]), face.map(|k| shades[k]), texture);
        }
    }

    /// A lamp's lens over a four-cornered face, shining in `colour`. Its first edge runs
    /// along the lamp, whose ribs repeat every few of its widths.
    pub fn lens(&mut self, corners: [Point; 4], colour: [f32; 3]) {
        let long = |a: usize, b: usize| -> f32 {
            (0..3)
                .map(|k| (corners[a][k] - corners[b][k]).powi(2))
                .sum::<f32>()
                .sqrt()
        };
        let repeats = (long(0, 1) / (long(0, 3) * 4.0).max(1.0)).round().max(1.0);
        self.pictured(
            corners,
            [[0.0, 1.0], [repeats, 1.0], [repeats, 0.0], [0.0, 0.0]],
            [LENS, LENS],
            7,
            [colour; 4],
        );
    }

    /// A face of something thin in the air, unlit: steam, a glare or a stain.
    pub fn veil(&mut self, corners: [Point; 3], [r, g, b]: [f32; 3], alphas: [f32; 3]) {
        self.shaded(
            corners,
            alphas.map(|a| [r, g, b, a.min(0.99)]),
            FaceTexture::lift_strip(),
        );
    }

    /// The sign at `area` of the station's picture on a face, its corners in order from the
    /// bottom left. `lit` signs shine; `cut` ones are only their paint.
    pub fn sign(&mut self, area: [u32; 4], corners: [Point; 4], lit: bool, cut: bool) {
        let Some(map) = self.signs else {
            return;
        };
        let kind = match (lit, cut) {
            (true, _) => 7,
            (_, true) => self.coded(8),
            _ => self.coded(5),
        };
        let places = super::signs::places(area);
        let data = self.art as u16 + Material::Paint.index() * 2 + 1;
        for face in [[0, 1, 2], [0, 2, 3]] {
            let texture = FaceTexture::interior(face.map(|k| places[k]), kind)
                .with_surface_maps(map as u16, data);
            let shades = face.map(|k| [if lit { 0.82 } else { 0.95 } * self.open(corners[k]); 3]);
            self.face(face.map(|k| corners[k]), shades, texture);
        }
    }

    /// Light in the air from one edge to another, as strong at `from` as `strength` and
    /// gone at `to`.
    pub fn beam(&mut self, from: [Point; 2], to: [Point; 2], colour: [f32; 3], strength: f32) {
        let corners = [from[0], from[1], to[1], to[0]];
        let [r, g, b] = colour;
        let alphas = [strength, strength, 0.0, 0.0];
        for face in [[0, 1, 2], [0, 2, 3]] {
            self.shaded(
                face.map(|k| corners[k]),
                face.map(|k| [r, g, b, alphas[k]]),
                FaceTexture::lift_strip(),
            );
        }
    }

    /// The glow round the rectangle `[u0, v0, u1, v1]` standing `lift` off a wall,
    /// spreading `spread` and fading out.
    pub fn halo(
        &mut self,
        wall: Wall,
        [u0, v0, u1, v1]: [f32; 4],
        lift: f32,
        spread: f32,
        colour: [f32; 3],
        strength: f32,
    ) {
        let at = |u: f32, v: f32| wall.point(u, v, lift);
        let inner = [at(u0, v0), at(u1, v0), at(u1, v1), at(u0, v1)];
        let outer = [
            at(u0 - spread, v0 - spread),
            at(u1 + spread, v0 - spread),
            at(u1 + spread, v1 + spread),
            at(u0 - spread, v1 + spread),
        ];
        for k in 0..4 {
            let next = (k + 1) % 4;
            self.beam(
                [inner[k], inner[next]],
                [outer[k], outer[next]],
                colour,
                strength,
            );
        }
    }

    /// A lamp strip on a wall: a lens over `[u0, v0, u1, v1]` in a metal channel with end
    /// caps and clips, and the glow round it. Its length is the rectangle's longer side.
    pub fn strip(&mut self, wall: Wall, [u0, v0, u1, v1]: [f32; 4], colour: [f32; 3]) {
        let upright = v1 - v0 > u1 - u0;
        // Turned so that the strip's length runs along `u`.
        let (wall, [u0, v0, u1, v1]) = if upright {
            let turned = Wall {
                across: wall.up,
                up: wall.across,
                ..wall
            };
            (turned, [v0, u0, v1, u1])
        } else {
            (wall, [u0, v0, u1, v1])
        };
        let (width, length) = (v1 - v0, u1 - u0);
        let (frame, metal) = (self.theme.frame, self.theme.metal);
        let lip = width * 0.45;
        self.panel(
            wall,
            [u0 - lip, v0 - lip, u1 + lip, v1 + lip],
            width * 0.3,
            width * 0.2,
            scaled(frame, 0.8),
            CAST,
        );
        let face = width * 0.36;
        let corner = |u: f32, v: f32| wall.point(u, v, face);
        self.lens(
            [
                corner(u0, v0),
                corner(u1, v0),
                corner(u1, v1),
                corner(u0, v1),
            ],
            scaled(colour, 1.2),
        );
        for [a, b] in [[v0 - lip * 0.8, v0], [v1, v1 + lip * 0.8]] {
            self.panel(
                wall,
                [u0 - lip, a, u1 + lip, b],
                width * 0.7,
                width * 0.12,
                metal,
                STEEL,
            );
        }
        let clips = (length / (width * 9.0)).round().clamp(1.0, 8.0) as usize;
        for k in 0..=clips {
            let u = u0 + length * k as f32 / clips as f32;
            let half = width * if k == 0 || k == clips { 0.34 } else { 0.14 };
            self.panel(
                wall,
                [u - half, v0 - lip, u + half, v1 + lip],
                width * 0.78,
                half * 0.5,
                metal,
                STEEL,
            );
        }
        self.halo(
            wall,
            [u0, v0, u1, v1],
            width * 0.82,
            width * 2.6,
            colour,
            0.26,
        );
    }

    /// A flat or gently twisted four-cornered face, its corners in order round it.
    pub fn quad(&mut self, corners: [Point; 4], colour: [f32; 3], finish: Finish) {
        let edge = |k: usize| -> Point { std::array::from_fn(|i| corners[k][i] - corners[0][i]) };
        let (a, b) = (edge(2), edge(1));
        let normal: Point = std::array::from_fn(|i| {
            (a[(i + 1) % 3] * b[(i + 2) % 3] - a[(i + 2) % 3] * b[(i + 1) % 3]).abs()
        });
        let length = normal.iter().map(|v| v * v).sum::<f32>().sqrt().max(1.0e-6);
        let [x, y, z] = normal.map(|v| v / length);
        // Floors catch the lamps and ceilings do not; the sides sit between.
        let level = corners.iter().map(|p| p[1]).sum::<f32>() / 4.0;
        let flat = if level > 14_000.0 { 0.66 } else { 1.12 };
        let tone = match finish {
            Finish::Glow => 1.0,
            Finish::Surface(_) => x * x * 0.84 + y * y * flat + z * z * 0.98,
        };
        let panels = match finish {
            Finish::Surface(material) => self.panels(material, colour),
            Finish::Glow => None,
        };
        let finish = match finish {
            Finish::Surface(material) => Finish::Surface(self.dressed(material, colour)),
            Finish::Glow => finish,
        };
        // The panels have their own colours, dimmed to sit with the room.
        let colour = if panels.is_some() {
            [0.52, 0.55, 0.60]
        } else {
            colour
        };
        let colour = scaled(colour, tone);
        // The texture lies on the plane the face is most nearly in.
        let (u, v) = if x >= y && x >= z {
            (2, 1)
        } else if y >= z {
            (0, 2)
        } else {
            (0, 1)
        };
        for face in [[0, 1, 2], [0, 2, 3]] {
            let at = face.map(|k| corners[k]);
            let (texture, colours) = match finish {
                _ if panels.is_some() => {
                    let map = panels.unwrap_or_default();
                    let places = at.map(|p| [p[u] / PANEL_TILE, p[v] / PANEL_TILE]);
                    (
                        FaceTexture::interior(places, self.coded(5))
                            .with_surface_maps(map, map + 1),
                        at.map(|p| scaled(colour, self.open(p))),
                    )
                }
                Finish::Glow => (FaceTexture::lift_strip(), [colour; 3]),
                Finish::Surface(material) => (
                    self.surface(material, at.map(|p| [p[u], p[v]])),
                    at.map(|p| scaled(colour, self.open(p))),
                ),
            };
            self.face(at, colours, texture);
        }
    }

    /// Screen `index`'s picture on a face, its corners in order from the bottom left.
    pub fn picture(&mut self, index: usize, corners: [Point; 4]) {
        // Its band of the texture, just inside the edges so the other picture never bleeds in.
        let band = |v: f32| (index as f32 + v.clamp(0.003, 0.997)) / ffe_render::SCREENS as f32;
        let uvs = [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]].map(|[u, v]| [u, band(v)]);
        for face in [[0, 1, 2], [0, 2, 3]] {
            self.face(
                face.map(|k| corners[k]),
                [[0.92; 3]; 3],
                FaceTexture::screen(face.map(|k| uvs[k])),
            );
        }
    }

    /// A face cut into `across` by `up` pieces, so that its lamps' light bends over it.
    pub fn sheet(
        &mut self,
        corners: [Point; 4],
        [across, up]: [usize; 2],
        colour: [f32; 3],
        finish: Finish,
    ) {
        let at = |i: usize, j: usize| -> Point {
            let (s, t) = (i as f32 / across as f32, j as f32 / up as f32);
            std::array::from_fn(|k| {
                let low = corners[0][k] + (corners[1][k] - corners[0][k]) * s;
                let high = corners[3][k] + (corners[2][k] - corners[3][k]) * s;
                low + (high - low) * t
            })
        };
        for i in 0..across {
            for j in 0..up {
                self.quad(
                    [at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1)],
                    colour,
                    finish,
                );
            }
        }
    }

    pub fn block(&mut self, low: Point, high: Point, colour: [f32; 3], finish: Finish) {
        let corner = |k: usize| -> Point {
            std::array::from_fn(|axis| {
                if k & (1 << axis) == 0 {
                    low[axis]
                } else {
                    high[axis]
                }
            })
        };
        for side in [
            [0, 4, 6, 2],
            [1, 3, 7, 5],
            [0, 1, 5, 4],
            [2, 6, 7, 3],
            [0, 2, 3, 1],
            [4, 5, 7, 6],
        ] {
            self.quad(side.map(corner), colour, finish);
        }
    }

    /// A raised panel with sloped edges on a wall or, with negative `depth`, a face sunk
    /// inside a rim standing that far out. The edges are toned as though lit from above,
    /// so the relief reads from any side.
    pub fn panel(
        &mut self,
        wall: Wall,
        [u0, v0, u1, v1]: [f32; 4],
        depth: f32,
        bevel: f32,
        colour: [f32; 3],
        finish: Finish,
    ) {
        // A sunken face still has to lie in front of the wall it is on.
        let (edge, face) = if depth > 0.0 {
            (0.0, depth)
        } else {
            (-depth, 60.0)
        };
        let outline = [[u0, v0], [u1, v0], [u1, v1], [u0, v1]];
        let base = outline.map(|[u, v]| wall.point(u, v, edge));
        let top = [
            [u0 + bevel, v0 + bevel],
            [u1 - bevel, v0 + bevel],
            [u1 - bevel, v1 - bevel],
            [u0 + bevel, v1 - bevel],
        ]
        .map(|[u, v]| wall.point(u, v, face));
        if depth < 0.0 {
            // The outer sides of the rim.
            let foot = outline.map(|[u, v]| wall.point(u, v, 0.0));
            for k in 0..4 {
                let next = (k + 1) % 4;
                self.quad(
                    [foot[k], foot[next], base[next], base[k]],
                    scaled(colour, 0.7),
                    PAINT,
                );
            }
        }
        // Below, right, above, left.
        let lit = if depth > 0.0 {
            [0.52, 0.80, 1.38, 0.92]
        } else {
            [1.32, 0.88, 0.55, 0.76]
        };
        for k in 0..4 {
            let next = (k + 1) % 4;
            self.quad(
                [base[k], base[next], top[next], top[k]],
                scaled(colour, lit[k]),
                finish,
            );
        }
        self.quad(top, colour, finish);
    }

    /// The space between two outlines of equal length at `z`, as a flat face, or, given
    /// a second depth, a frame that deep.
    pub fn frame(
        &mut self,
        outer: &[[f32; 2]],
        inner: &[[f32; 2]],
        z: [f32; 2],
        colour: [f32; 3],
        finish: Finish,
    ) {
        let at = |p: [f32; 2], z: f32| [p[0], p[1], z];
        for i in 0..outer.len() {
            let j = (i + 1) % outer.len();
            let [near, far] = z;
            self.quad(
                [
                    at(outer[i], near),
                    at(outer[j], near),
                    at(inner[j], near),
                    at(inner[i], near),
                ],
                colour,
                finish,
            );
            if near == far {
                continue;
            }
            self.quad(
                [
                    at(outer[i], far),
                    at(outer[j], far),
                    at(inner[j], far),
                    at(inner[i], far),
                ],
                colour,
                finish,
            );
            self.quad(
                [
                    at(inner[i], near),
                    at(inner[j], near),
                    at(inner[j], far),
                    at(inner[i], far),
                ],
                scaled(colour, 1.22),
                finish,
            );
        }
    }

    /// A round pipe or rail from `a` to `b`.
    pub fn tube(&mut self, a: Point, b: Point, radius: f32, sides: usize, colour: [f32; 3]) {
        let along: Point = std::array::from_fn(|k| b[k] - a[k]);
        let cross = |p: Point, q: Point| -> Point {
            std::array::from_fn(|i| {
                p[(i + 1) % 3] * q[(i + 2) % 3] - p[(i + 2) % 3] * q[(i + 1) % 3]
            })
        };
        let unit = |p: Point| {
            let length = p.iter().map(|v| v * v).sum::<f32>().sqrt().max(1.0e-6);
            p.map(|v| v / length)
        };
        let axis = unit(along);
        let aside = if axis[1].abs() < 0.9 {
            [0.0, 1.0, 0.0]
        } else {
            [1.0, 0.0, 0.0]
        };
        let u = unit(cross(axis, aside));
        let v = cross(axis, u);
        let ring = |end: Point, i: usize| -> (Point, f32) {
            let (sin, cos) = (i as f32 / sides as f32 * std::f32::consts::TAU).sin_cos();
            let out: Point = std::array::from_fn(|k| u[k] * cos + v[k] * sin);
            (std::array::from_fn(|k| end[k] + out[k] * radius), out[1])
        };
        let length = along.iter().map(|v| v * v).sum::<f32>().sqrt();
        let step = radius * std::f32::consts::TAU / sides as f32;
        for i in 0..sides {
            let (p0, high0) = ring(a, i);
            let (p1, high1) = ring(a, i + 1);
            let (q0, _) = ring(b, i);
            let (q1, _) = ring(b, i + 1);
            // Lit from above, smoothly round the pipe.
            let [c0, c1] = [(p0, high0), (p1, high1)]
                .map(|(p, h)| scaled(colour, (0.78 + 0.42 * h) * self.open(p)));
            let [s0, s1] = [i, i + 1].map(|k| step * k as f32);
            let near = self.surface(Material::Steel, [[0.0, s0], [0.0, s1], [length, s1]]);
            self.face([p0, p1, q1], [c0, c1, c1], near);
            let far = self.surface(Material::Steel, [[0.0, s0], [length, s1], [length, s0]]);
            self.face([p0, q1, q0], [c0, c1, c0], far);
        }
    }

    /// One of the bought boxes or containers standing on `at`, its longest level side
    /// `wide`, turned `yaw` degrees. Returns its height, or nothing without the model.
    pub fn stow(&mut self, name: &str, at: Point, wide: f32, yaw: f32) -> Option<f32> {
        let (cargo, first) = self.cargo?;
        let model = cargo.get(name)?;
        let size = model.size();
        let scale = wide / size[0].max(size[2]).max(1.0e-6);
        let height = size[1] * scale;
        let (sin, cos) = yaw.to_radians().sin_cos();
        for face in &model.faces {
            let map = first as u16 + model.material_map(face[0]) as u16;
            let corners = face.map(|corner| {
                let [x, y, z] = corner.at.map(|v| v * scale);
                // The sources' z comes toward the viewer; the room's goes away.
                [
                    at[0] + x * cos - z * sin,
                    at[1] + y,
                    at[2] - z * cos - x * sin,
                ]
            });
            let kind = self.coded(5);
            let texture = FaceTexture::interior(face.map(|corner| corner.uv), kind)
                .with_surface_maps(map, map + 1);
            let colours = corners.map(|p| {
                // Shaded toward its foot, where little light gets in.
                let up = ((p[1] - at[1]) / (height * 0.3).max(1.0)).clamp(0.0, 1.0);
                [0.92 * (0.6 + 0.4 * up) * self.open(p); 3]
            });
            self.face(corners, colours, texture);
        }
        Some(height)
    }

    /// A bought model fixed in the room, each of its corners put where `place` says, its
    /// picture dimmed to `tone`.
    pub fn mounted(
        &mut self,
        model: &super::cargo::Model,
        first: u32,
        tone: f32,
        place: impl Fn([f32; 3]) -> Point,
    ) {
        self.modelled(model, first, tone, 6, place);
    }

    /// A model as [`Self::mounted`] draws it, taking the light as material `kind`:
    /// 5 for paint, leaf and stone, 6 for metal.
    pub fn modelled(
        &mut self,
        model: &super::cargo::Model,
        first: u32,
        tone: f32,
        kind: u8,
        place: impl Fn([f32; 3]) -> Point,
    ) {
        let kind = self.coded(kind);
        for face in &model.faces {
            let map = first as u16 + model.material_map(face[0]) as u16;
            let corners = face.map(|corner| place(corner.at));
            let texture = FaceTexture::interior(face.map(|corner| corner.uv), kind)
                .with_surface_maps(map, map + 1);
            self.face(corners, corners.map(|p| [tone * self.open(p); 3]), texture);
        }
    }

    /// A band of the trim sheet along `wall`, filling `[u0, v0, u1, v1]` and standing
    /// `lift` out of it, its picture repeated along the wall without being stretched. Nothing
    /// where the art has no trim sheet.
    pub fn trim(&mut self, wall: Wall, [u0, v0, u1, v1]: [f32; 4], lift: f32, strip: Trim) {
        let Some((model, first)) = self
            .cargo
            .and_then(|(cargo, first)| Some((cargo.get("trim")?, first)))
        else {
            return;
        };
        let Some(face) = model.faces.first() else {
            return;
        };
        let map = first as u16 + model.material_map(face[0]) as u16;
        let [top, bottom] = strip.0;
        // How far along the wall one width of the sheet reaches at this band's height.
        let height = v1 - v0;
        let repeat = height * wall_length(wall.up) / (bottom - top) / wall_length(wall.across);
        if !(repeat > 0.0) {
            return;
        }
        let kind = self.coded(5);
        // Dimmed as the vents are: the lamps light the end wall head on.
        let tone = if wall.out[2] != 0.0 { 0.32 } else { 0.55 };
        let mut from = u0;
        while from < u1 - 1.0 {
            let to = (from + repeat).min(u1);
            let part = (to - from) / repeat;
            let corners = [
                wall.point(from, v0, lift),
                wall.point(to, v0, lift),
                wall.point(to, v1, lift),
                wall.point(from, v1, lift),
            ];
            let uv = [[0.0, bottom], [part, bottom], [part, top], [0.0, top]];
            for [a, b, c] in [[0, 1, 2], [0, 2, 3]] {
                let points = [corners[a], corners[b], corners[c]];
                let texture = FaceTexture::interior([uv[a], uv[b], uv[c]], kind)
                    .with_surface_maps(map, map + 1);
                self.face(points, points.map(|p| [tone * self.open(p); 3]), texture);
            }
            from = to;
        }
    }

    /// A lamp's light on what is round it.
    pub fn light(&mut self, at: Point, reach: f32, strength: f32) {
        self.glow(at, reach, scaled(self.theme.lamp, strength));
    }

    /// A light of its own colour.
    pub fn glow(&mut self, at: Point, reach: f32, colour: [f32; 3]) {
        self.lights.push(LocalLight {
            position: self.view(at),
            radius: reach,
            colour,
            direction: None,
        });
    }

    /// Diagonal warning stripes over the rectangle `[u0, v0, u1, v1]` of a wall, from the
    /// picture of one yellow and one black stripe.
    pub fn stripes(&mut self, wall: Wall, [u0, v0, u1, v1]: [f32; 4], lift: f32) {
        let count = ((u1 - u0) / (v1 - v0)).round().max(1.0);
        let corners = [
            wall.point(u0, v0, lift),
            wall.point(u1, v0, lift),
            wall.point(u1, v1, lift),
            wall.point(u0, v1, lift),
        ];
        // Lit as paint on that face would be.
        let [x, y, z] = wall.out.map(|v| v * v);
        let high = corners.iter().map(|p| p[1]).sum::<f32>() / 4.0 > 14_000.0;
        let tone = x * 0.84 + y * if high { 0.66 } else { 1.12 } + z * 0.98;
        let shades = corners.map(|p| [tone * self.open(p); 3]);
        let paint = Material::Paint.index() * 2 + 1;
        self.pictured(
            corners,
            [[0.0, 1.0], [count, 1.0], [count, 0.0], [0.0, 0.0]],
            [HAZARD, paint],
            5,
            shades,
        );
    }

    /// A door of two leaves filling `[left, right]` by `[floor, ceiling]` at `z`: the
    /// upper rises and the lower sinks as `shut` goes from 1 to 0. Each face carries the
    /// door texture, with a frame, a lip at the seam and stiffeners standing out of it.
    pub fn door(&mut self, [left, right]: [f32; 2], [floor, ceiling]: [f32; 2], z: f32, shut: f32) {
        if shut <= 0.0 {
            return;
        }
        let shut = shut.min(1.0);
        let door = super::cargo::DOORS[match self.style.door {
            Door::First => 0,
            Door::Second => 1,
            Door::Third => 2,
        }];
        if self.fitted(door, [left, right], [floor, ceiling], z, shut) {
            return;
        }
        let middle = (floor + ceiling) * 0.5;
        let travel = (ceiling - middle) * shut;
        let height = ceiling - floor;
        // Each leaf: its visible span, and the texture rows now showing there.
        let leaves = [
            // Upper: the seam edge is its lower edge.
            (
                [ceiling - travel, ceiling],
                [0.5, 0.5 * (1.0 - shut)],
                ceiling - travel,
                1.0_f32,
            ),
            (
                [floor, floor + travel],
                [1.0 - 0.5 * (1.0 - shut), 0.5],
                floor + travel,
                -1.0,
            ),
        ];
        let thick = 1_300.0;
        for ([low, high], [v_low, v_high], seam, toward) in leaves {
            for (face_z, out) in [(z - thick, -1.0_f32), (z + thick, 1.0)] {
                let corners = [
                    [left, low, face_z],
                    [right, low, face_z],
                    [right, high, face_z],
                    [left, high, face_z],
                ];
                let uv = [[0.0, v_low], [1.0, v_low], [1.0, v_high], [0.0, v_high]];
                for face in [[0, 1, 2], [0, 2, 3]] {
                    let texture = FaceTexture {
                        map: self.door,
                        palette: 0,
                        uvs: face.map(|k| uv[k]),
                        colour: true,
                        field: [0.0; 3],
                        terrain_z: [0.0; 3],
                    };
                    self.face(face.map(|k| corners[k]), [[0.50; 3]; 3], texture);
                }
                let wall = Wall {
                    at: [left, low, face_z],
                    across: [1.0, 0.0, 0.0],
                    up: [0.0, 1.0, 0.0],
                    out: [0.0, 0.0, out],
                };
                let span = right - left;
                let tall = high - low;
                // The lip along the seam, and the posts down the sides.
                let lip = (height * 0.022).min(tall);
                let from = if toward > 0.0 { 0.0 } else { tall - lip };
                self.panel(
                    wall,
                    [0.0, from, span, from + lip],
                    900.0,
                    350.0,
                    self.theme.metal,
                    STEEL,
                );
                if tall > 2_400.0 {
                    for u in [0.0, span - 2_800.0] {
                        self.panel(
                            wall,
                            [u, 0.0, u + 2_800.0, tall],
                            700.0,
                            450.0,
                            self.theme.frame,
                            CAST,
                        );
                    }
                }
            }
            // The edge that meets the other leaf.
            self.quad(
                [
                    [left, seam, z - thick],
                    [right, seam, z - thick],
                    [right, seam, z + thick],
                    [left, seam, z + thick],
                ],
                self.theme.warning,
                PAINT,
            );
        }
    }

    /// A bought door's two leaves, stretched to the opening, parting as `shut` goes from
    /// 1 to 0; `names` are the upper leaf, the lower and any lit parts. `false` without
    /// the models.
    fn fitted(
        &mut self,
        door: &str,
        [left, right]: [f32; 2],
        [floor, ceiling]: [f32; 2],
        z: f32,
        shut: f32,
    ) -> bool {
        let Some((cargo, first)) = self.cargo else {
            return false;
        };
        let part = |name: &str| cargo.get(&format!("{door}-{name}"));
        let (Some(top), Some(bottom)) = (part("top"), part("bottom")) else {
            return false;
        };
        let bounds = |k: usize| {
            [
                top.low[k].min(bottom.low[k]),
                top.high[k].max(bottom.high[k]),
            ]
        };
        let ([x0, x1], [y0, y1], [z0, z1]) = (bounds(0), bounds(1), bounds(2));
        let scale = [
            (right - left) / (x1 - x0).max(1.0e-6),
            (ceiling - floor) / (y1 - y0).max(1.0e-6),
            1_600.0 / z0.abs().max(z1.abs()).max(1.0e-6),
        ];
        let half = (ceiling - floor) * 0.5;
        let travel = half * (1.0 - shut);
        let place = |at: [f32; 3], toward: f32| -> Point {
            [
                (left + right) * 0.5 + (at[0] - (x0 + x1) * 0.5) * scale[0],
                floor + (at[1] - y0) * scale[1] + toward * travel,
                z - at[2] * scale[2],
            ]
        };
        let lamps = part("lamps");
        // Older and dirtier where the station is neglected.
        let tint = [0.92, 0.89, 0.85].map(|c| c - 0.035 * f32::from(self.style.wear));
        // The frame stands still round the opening, past its edges as it was modelled.
        if let Some(frame) = part("frame") {
            let kind = self.coded(6);
            for face in &frame.faces {
                let map = first as u16 + frame.material_map(face[0]) as u16;
                let corners = face.map(|c| place(c.at, 0.0));
                let texture =
                    FaceTexture::interior(face.map(|c| c.uv), kind).with_surface_maps(map, map + 1);
                self.face(corners, [tint; 3], texture);
            }
        }
        for (model, toward) in [(top, 1.0_f32), (bottom, -1.0)] {
            let kind = self.coded(6);
            for face in &model.faces {
                let map = first as u16 + model.material_map(face[0]) as u16;
                let corners = face.map(|c| (place(c.at, toward), c.uv));
                for [a, b, c] in clipped(corners, [floor, ceiling]) {
                    let texture = FaceTexture::interior([a.1, b.1, c.1], kind)
                        .with_surface_maps(map, map + 1);
                    self.face([a.0, b.0, c.0], [tint; 3], texture);
                }
            }
            // Nothing shows through a leaf's slots, and its meeting edge is painted.
            let seam = floor + half + toward * travel;
            let end = if toward > 0.0 { ceiling } else { floor };
            if (end - seam) * toward > 0.0 {
                self.quad(
                    [
                        [left, seam, z],
                        [right, seam, z],
                        [right, end, z],
                        [left, end, z],
                    ],
                    scaled(self.theme.frame, 0.35),
                    CAST,
                );
                self.quad(
                    [
                        [left, seam, z - 1_300.0],
                        [right, seam, z - 1_300.0],
                        [right, seam, z + 1_300.0],
                        [left, seam, z + 1_300.0],
                    ],
                    self.theme.warning,
                    PAINT,
                );
            }
        }
        for face in lamps.iter().flat_map(|model| &model.faces) {
            let upper = face.iter().map(|c| c.at[1]).sum::<f32>() / 3.0 > (y0 + y1) * 0.5;
            let toward = if upper { 1.0 } else { -1.0 };
            let corners = face.map(|c| (place(c.at, toward), c.uv));
            for [a, b, c] in clipped(corners, [floor, ceiling]) {
                self.face(
                    [a.0, b.0, c.0],
                    [[1.30, 0.50, 0.12]; 3],
                    FaceTexture::lift_strip(),
                );
            }
        }
        true
    }
}

/// A corner's place and its place in its texture.
type Placed = (Point, [f32; 2]);

/// A triangle cut to the heights between `low` and `high`.
fn clipped(corners: [Placed; 3], [low, high]: [f32; 2]) -> Vec<[Placed; 3]> {
    let mut outline = corners.to_vec();
    for (limit, sign) in [(low, 1.0_f32), (high, -1.0)] {
        let inside = |p: &Placed| (p.0[1] - limit) * sign;
        let mut kept = Vec::with_capacity(outline.len() + 1);
        for (i, a) in outline.iter().enumerate() {
            let b = &outline[(i + 1) % outline.len()];
            let (da, db) = (inside(a), inside(b));
            if da >= 0.0 {
                kept.push(*a);
            }
            if (da >= 0.0) != (db >= 0.0) {
                let t = da / (da - db);
                kept.push((
                    std::array::from_fn(|k| a.0[k] + (b.0[k] - a.0[k]) * t),
                    std::array::from_fn(|k| a.1[k] + (b.1[k] - a.1[k]) * t),
                ));
            }
        }
        outline = kept;
    }
    (2..outline.len())
        .map(|k| [outline[0], outline[k - 1], outline[k]])
        .collect()
}
