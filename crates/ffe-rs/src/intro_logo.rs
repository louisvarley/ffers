//! Modern's drawing of the Elite II intro's title: the word, the ringed planet behind it and the
//! lights that gather into them.
//!
//! Where everything is, and how it moves, is still the player's own intro: this takes its frame
//! and draws the same things smoothly. The planet is not drawn here: the game's own planet
//! renderer puts one where the intro has its circle ([`limb`]). The ring's outline is curved
//! through its points; the letters keep their facets and are shaded as polished metal; the lights
//! are soft glows. Nothing of the intro is stored here.

use super::{fill_outline, normal, Solid};
use crate::model_viewer::{Frame, Shape, ELITE_II_BANK};
use ffe_render::{Batch, Triangle};

type Point = [f32; 3];

/// The intro models of the planet with its ring, and of the letters.
const PLANET: u16 = ELITE_II_BANK as u16 + 7;
const LETTERS: std::ops::RangeInclusive<u16> =
    ELITE_II_BANK as u16 + 10..=ELITE_II_BANK as u16 + 16;

/// The view's centre on the 320-pixel screen and its focal length in those pixels.
const CENTRE: [f32; 2] = [160.0, 79.0];
const FOCAL: f32 = 256.0;
/// The light on the title, toward the light, in view space (up and to the left, nearer).
const LIGHT: Point = [-0.48, 0.60, -0.64];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Shadow,
    Ring,
    Letter,
    Glow,
}

fn dot(a: Point, b: Point) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn unit(v: Point) -> Point {
    let length = dot(v, v).sqrt().max(1e-9);
    v.map(|value| value / length)
}

fn mix(a: Point, b: Point, t: f32) -> Point {
    std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t)
}

fn linear(rgb: [u8; 3]) -> Point {
    rgb.map(|c| f32::from(c) / 255.0)
}

fn triangle(corners: [(Point, [f32; 4]); 3]) -> Triangle {
    Triangle {
        positions: corners.map(|c| c.0),
        colours: corners.map(|c| c.1.map(|v| v.clamp(0.0, 1.0))),
        texture: None,
        fire: None,
        normals: None,
    }
}

fn opaque(rgb: Point) -> [f32; 4] {
    [rgb[0], rgb[1], rgb[2], 1.0]
}

/// A screen point of the intro, put out into the view.
fn from_screen([x, y]: [f32; 2]) -> Point {
    const DEPTH: f32 = 4096.0;
    [
        (x - CENTRE[0]) * DEPTH / FOCAL,
        (CENTRE[1] - y) * DEPTH / FOCAL,
        DEPTH,
    ]
}

/// The circle through `points` by least squares: its centre and radius.
fn circle(points: &[[f32; 2]]) -> Option<([f32; 2], f32)> {
    if points.len() < 3 {
        return None;
    }
    let n = points.len() as f64;
    let mean: [f64; 2] =
        std::array::from_fn(|k| points.iter().map(|p| f64::from(p[k])).sum::<f64>() / n);
    let (mut uu, mut uv, mut vv, mut a, mut b) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for p in points {
        let u = f64::from(p[0]) - mean[0];
        let v = f64::from(p[1]) - mean[1];
        uu += u * u;
        uv += u * v;
        vv += v * v;
        a += 0.5 * (u * u * u + u * v * v);
        b += 0.5 * (v * v * v + v * u * u);
    }
    let det = uu * vv - uv * uv;
    if det.abs() < 1e-6 {
        return None;
    }
    let u = (a * vv - b * uv) / det;
    let v = (b * uu - a * uv) / det;
    let radius = (u * u + v * v + (uu + vv) / n).sqrt();
    Some(([(mean[0] + u) as f32, (mean[1] + v) as f32], radius as f32))
}

/// A curve through the points of a closed outline, leaving its sharp corners sharp.
fn curved(outline: &[[i32; 3]]) -> Vec<[i32; 3]> {
    const STEPS: usize = 8;
    let mut points: Vec<Point> = outline.iter().map(|v| v.map(|c| c as f32)).collect();
    points.dedup();
    if points.len() > 1 && points.first() == points.last() {
        points.pop();
    }
    let n = points.len();
    if n < 4 {
        return outline.to_vec();
    }
    let edge = |a: usize, b: usize| -> Point {
        unit(std::array::from_fn(|k| points[b][k] - points[a][k]))
    };
    let corner: Vec<bool> = (0..n)
        .map(|i| dot(edge((i + n - 1) % n, i), edge(i, (i + 1) % n)) < 0.5)
        .collect();
    let mut out = Vec::with_capacity(n * STEPS);
    for i in 0..n {
        let j = (i + 1) % n;
        let before = if corner[i] { i } else { (i + n - 1) % n };
        let after = if corner[j] { j } else { (j + 1) % n };
        for step in 0..STEPS {
            let t = step as f32 / STEPS as f32;
            let point: [i32; 3] = std::array::from_fn(|k| {
                let (p0, p1, p2, p3) = (
                    points[before][k],
                    points[i][k],
                    points[j][k],
                    points[after][k],
                );
                let value = 0.5
                    * (2.0 * p1
                        + (p2 - p0) * t
                        + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t * t
                        + (3.0 * p1 - p0 - 3.0 * p2 + p3) * t * t * t);
                value.round() as i32
            });
            if out.last() != Some(&point) {
                out.push(point);
            }
        }
    }
    out
}

/// A closed curve's samples between `points`, which run on to `before` and `after`.
fn arc(points: &[[i32; 3]], before: [i32; 3], after: [i32; 3]) -> Vec<[i32; 3]> {
    const STEPS: usize = 10;
    let n = points.len();
    let at = |i: isize| -> [i32; 3] {
        if i < 0 {
            before
        } else {
            points.get(i as usize).copied().unwrap_or(after)
        }
    };
    let mut out = Vec::with_capacity(n * STEPS);
    for i in 0..n.saturating_sub(1) {
        let p = [-1, 0, 1, 2].map(|d| at(i as isize + d).map(|c| c as f32));
        for step in 0..STEPS {
            let t = step as f32 / STEPS as f32;
            out.push(std::array::from_fn(|k| {
                let [p0, p1, p2, p3] = p.map(|v| v[k]);
                (0.5 * (2.0 * p1
                    + (p2 - p0) * t
                    + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t * t
                    + (3.0 * p1 - p0 - 3.0 * p2 + p3) * t * t * t))
                    .round() as i32
            }));
        }
    }
    out.extend(points.last());
    out
}

/// One half of the ring as a smooth strip. The intro gives each half as its outer edge from one
/// join to the other and then its inner edge back; the other half says how the curve goes on
/// past the joins, so the two meet without a kink.
fn half_ring(half: &[[i32; 3]], other: &[[i32; 3]]) -> Option<Vec<[[i32; 3]; 3]>> {
    let n = half.len();
    let side = n / 2;
    if n != other.len() || n % 2 != 0 || side < 3 {
        return None;
    }
    let joined = [0, side - 1, side, n - 1];
    if joined.iter().any(|&i| half[i] != other[i]) {
        return None;
    }
    let outer = arc(&half[..side], other[1], other[side - 2]);
    let inner = arc(&half[side..], other[side + 1], other[n - 2]);
    let last = inner.len() - 1;
    Some(
        (0..outer.len() - 1)
            .flat_map(|k| {
                let (a, b) = (outer[k], outer[k + 1]);
                let (c, d) = (inner[last - k], inner[last - k - 1]);
                [[a, b, d], [a, d, c]]
            })
            .collect(),
    )
}

/// The circle of the planet on the intro's 320-pixel screen: its middle and radius.
type Limb = ([f32; 2], f32);

/// Where a view point falls on that screen.
fn on_screen(p: Point) -> [f32; 2] {
    let z = p[2].max(1.0);
    [CENTRE[0] + p[0] * FOCAL / z, CENTRE[1] - p[1] * FOCAL / z]
}

/// The pieces of a triangle that show within the planet's circle (`within`) or outside it, cut
/// finely enough along the rim.
fn cut_by_limb(
    corners: [Point; 3],
    limb: Limb,
    within: bool,
    depth: u32,
    out: &mut Vec<[Point; 3]>,
) {
    let inside = |p: Point| {
        let at = on_screen(p);
        (at[0] - limb.0[0]).hypot(at[1] - limb.0[1]) < limb.1
    };
    let [a, b, c] = corners;
    let [ab, bc, ca] = [mix(a, b, 0.5), mix(b, c, 0.5), mix(c, a, 0.5)];
    let found = [a, b, c, ab, bc, ca].map(inside);
    if found.iter().all(|&i| i == within) {
        out.push(corners);
    } else if found.contains(&within) {
        if depth == 0 {
            let middle: Point = std::array::from_fn(|k| (a[k] + b[k] + c[k]) / 3.0);
            if inside(middle) == within {
                out.push(corners);
            }
            return;
        }
        for part in [[a, ab, ca], [ab, b, bc], [ca, bc, c], [ab, bc, ca]] {
            cut_by_limb(part, limb, within, depth - 1, out);
        }
    }
}

/// Part of the ring: its outline curved, pale as ice, and lighter toward the light. The part
/// behind the planet is cut away where `hidden` is its circle; the part in front casts a soft
/// shadow into `shadow`, on the planet only.
fn ring(
    solid: &Solid,
    other: Option<&Solid>,
    batch: &mut Batch,
    hidden: Option<Limb>,
    shadow: Option<(Limb, &mut Batch)>,
) {
    let mut views = Vec::new();
    let mut loops = Vec::new();
    let mut start = 0;
    let whole = [solid.views.len()];
    for &count in solid.outline.as_deref().unwrap_or(&whole) {
        let end = (start + count).min(solid.views.len());
        let smooth = curved(&solid.views[start..end]);
        start = end;
        if smooth.len() >= 3 {
            loops.push(smooth.len());
            views.extend(smooth);
        }
    }
    let base = mix(linear(solid.rgb), [0.82, 0.80, 0.98], 0.62);
    let paint = |p: [i32; 3]| -> (Point, [f32; 4]) {
        let p = p.map(|c| c as f32);
        let z = p[2].max(1.0);
        let toward = (-p[0] * 0.7 + p[1]) / z;
        let shade = (1.04 + toward * 0.9).clamp(0.78, 1.35);
        (p, opaque(base.map(|c| c * shade)))
    };
    let faces: Vec<[[i32; 3]; 3]> = other
        .and_then(|other| half_ring(&solid.views, &other.views))
        .unwrap_or_else(|| {
            fill_outline(&views, &loops)
                .into_iter()
                .map(|(corners, _)| corners)
                .collect()
        });
    let points = |corners: &[[i32; 3]; 3]| corners.map(|v| v.map(|c| c as f32));
    if let Some((limb, shadow)) = shadow {
        // A few pixels down and to the right, in the planet's own plane.
        let mut cast = Vec::new();
        for corners in &faces {
            let moved = points(corners).map(|p| {
                let at = on_screen(p);
                from_screen([at[0] + 2.5, at[1] + 4.0])
            });
            cut_by_limb(moved, limb, true, 4, &mut cast);
        }
        shadow.translucent_faces.extend(
            cast.into_iter()
                .map(|corners| triangle(corners.map(|p| (p, [0.02, 0.02, 0.08, 0.5])))),
        );
    }
    for corners in &faces {
        let mut shown = Vec::new();
        match hidden {
            Some(limb) => cut_by_limb(points(corners), limb, false, 4, &mut shown),
            None => shown.push(points(corners)),
        }
        batch.triangles.extend(
            shown
                .into_iter()
                .map(|part| triangle(part.map(|p| paint(p.map(|c| c.round() as i32))))),
        );
    }
}

/// Polished metal by height up a letter: bright above a dark horizon, as chrome shows its sky.
fn chrome(height: f32) -> Point {
    const STOPS: [(f32, Point); 6] = [
        (0.0, [0.72, 0.70, 0.78]),
        (0.28, [0.38, 0.43, 0.60]),
        (0.47, [0.20, 0.25, 0.42]),
        (0.52, [0.95, 0.98, 1.00]),
        (0.74, [0.55, 0.68, 0.92]),
        (1.0, [0.96, 0.98, 1.00]),
    ];
    let height = height.clamp(0.0, 1.0);
    let next = STOPS
        .iter()
        .position(|stop| stop.0 >= height)
        .unwrap_or(STOPS.len() - 1)
        .max(1);
    let (a, b) = (STOPS[next - 1], STOPS[next]);
    mix(a.1, b.1, (height - a.0) / (b.0 - a.0))
}

/// A letter as the intro placed it: its faces, its axes across and up, and where it stands.
struct Letter<'a> {
    solid: &'a Solid,
    across: Point,
    up: Point,
    origin: Point,
}

impl Letter<'_> {
    fn local(&self, p: Point) -> [f32; 2] {
        let from: Point = std::array::from_fn(|k| p[k] - self.origin[k]);
        [dot(from, self.across), dot(from, self.up)]
    }
}

/// The part of a flat convex face where `value` lies between `low` and `high`.
fn slice(face: &[Point], value: &impl Fn(Point) -> f32, low: f32, high: f32) -> Vec<Point> {
    let mut kept = face.to_vec();
    for (limit, sign) in [(low, 1.0), (high, -1.0)] {
        let from = std::mem::take(&mut kept);
        for (i, &a) in from.iter().enumerate() {
            let b = from[(i + 1) % from.len()];
            let (u, v) = ((value(a) - limit) * sign, (value(b) - limit) * sign);
            if u >= 0.0 {
                kept.push(a);
            }
            if (u >= 0.0) != (v >= 0.0) {
                kept.push(mix(a, b, u / (u - v)));
            }
        }
    }
    kept
}

/// One face of a letter, cut along the metal's own bands of height, so its horizon is a clean
/// line, and across the sweep of light.
fn metal(letter: &Letter<'_>, heights: [f32; 2], word: [f32; 3], sweep: f32, batch: &mut Batch) {
    const BANDS: [f32; 12] = [
        -1.0, 0.14, 0.28, 0.38, 0.47, 0.52, 0.63, 0.74, 0.83, 0.92, 1.0, 2.0,
    ];
    let Some(mut facing) = normal(&letter.solid.views) else {
        return;
    };
    let corners: Vec<Point> = letter
        .solid
        .views
        .iter()
        .map(|v| v.map(|c| c as f32))
        .collect();
    if dot(facing, corners[0]) > 0.0 {
        facing = facing.map(|v| -v);
    }
    let light = unit(LIGHT);
    let lit = dot(facing, light).max(0.0);
    let [low, high] = heights;
    let [start, width, across_at] = word;
    let height = |p: Point| (letter.local(p)[1] - low) / (high - low).max(1.0);
    // Where along the word the sweep sees a point, leaning with its height.
    let along =
        |p: Point| (letter.local(p)[0] + across_at - start) / width.max(1.0) + height(p) * 0.12;
    let paint = |p: Point| -> (Point, [f32; 4]) {
        let eye = unit(p.map(|v| -v));
        let mirror: Point =
            std::array::from_fn(|k| 2.0 * dot(facing, light) * facing[k] - light[k]);
        let spark = dot(mirror, eye).max(0.0).powi(18);
        let band = (-((along(p) - sweep) / 0.035).powi(2)).exp();
        let metal = chrome(height(p));
        (
            p,
            opaque(std::array::from_fn(|k| {
                metal[k] * (0.34 + 0.86 * lit) + spark * 0.45 + band * 0.55
            })),
        )
    };
    let mut cuts = vec![-10.0];
    cuts.extend((-5..=5).map(|k| sweep + k as f32 * 0.016));
    cuts.push(10.0);
    for rows in BANDS.windows(2) {
        let strip = slice(&corners, &height, rows[0], rows[1]);
        for columns in cuts.windows(2) {
            let piece = slice(&strip, &along, columns[0], columns[1]);
            for i in 1..piece.len().saturating_sub(1) {
                batch
                    .triangles
                    .push(triangle([piece[0], piece[i], piece[i + 1]].map(paint)));
            }
        }
    }
}

/// A light of the intro as a soft glow: a hot middle fading out through its colour.
fn glow(solid: &Solid, batch: &mut Batch) {
    const AROUND: usize = 48;
    let (Some(sprite), Some(view)) = (solid.sprite.as_ref(), solid.views.first()) else {
        return;
    };
    let centre = view.map(|c| c as f32);
    if centre[2] <= 1.0 {
        return;
    }
    let size = sprite
        .halo
        .map_or(sprite.size, |halo| halo.0.max(sprite.size));
    let radius = (size.max(3) as f32) * 0.62 * centre[2] / FOCAL;
    let core = linear(solid.rgb);
    let outer = sprite.halo.map_or(core, |halo| linear(halo.1));
    let layers: [(f32, [f32; 4]); 4] = [
        (0.0, opaque(mix(core, [1.0; 3], 0.85))),
        (
            0.26,
            [
                mix(core, [1.0; 3], 0.35)[0],
                mix(core, [1.0; 3], 0.35)[1],
                mix(core, [1.0; 3], 0.35)[2],
                0.85,
            ],
        ),
        (0.62, [outer[0], outer[1], outer[2], 0.38]),
        (1.0, [outer[0], outer[1], outer[2], 0.0]),
    ];
    let at = |layer: usize, step: usize| -> (Point, [f32; 4]) {
        let (out, colour) = layers[layer];
        let angle = step as f32 / AROUND as f32 * std::f32::consts::TAU;
        (
            [
                centre[0] + angle.cos() * radius * out,
                centre[1] + angle.sin() * radius * out,
                centre[2],
            ],
            colour,
        )
    };
    for layer in 0..layers.len() - 1 {
        for step in 0..AROUND {
            let [a, b] = [at(layer, step), at(layer, step + 1)];
            let [c, d] = [at(layer + 1, step), at(layer + 1, step + 1)];
            batch.translucent_faces.push(triangle([a, c, d]));
            if layer > 0 {
                batch.translucent_faces.push(triangle([a, d, b]));
            }
        }
    }
}

/// First Encounters' two lettered credits, which the intro borrows: "PRESENTS" and
/// "DAVID BRABEN'S".
pub(crate) const CREDITS: [u16; 2] = [362, 363];

/// The credit in `frame`, if it has one, in sharp type where its glyph pictures stand.
pub(crate) fn credit(frame: &Frame) -> Option<Batch> {
    let owner = |index: usize| {
        let child = frame.shape_owners.get(index)?.checked_sub(1)?;
        Some(frame.render_children.get(child)?.model)
    };
    let model = (0..frame.shapes.len())
        .filter_map(owner)
        .find(|model| CREDITS.contains(model))?;
    let quads: Vec<Solid> = (0..frame.shapes.len())
        .filter(|&index| owner(index) == Some(model))
        .filter_map(|index| frame.solids.get(index)?.clone())
        .collect();
    let triangles = super::intro_mesh::animated_credit(u32::from(model), &quads)?;
    Some(Batch {
        triangles,
        ..Batch::default()
    })
}

/// The planet's circle in the intro's title frame: the larger of the two it paints.
pub(crate) fn limb(frame: &Frame) -> Option<([f32; 2], f32)> {
    frame
        .shapes
        .iter()
        .enumerate()
        .filter_map(|(index, shape)| {
            let Shape::Polygon(edges, _) = shape else {
                return None;
            };
            let owner = frame.shape_owners.get(index)?.checked_sub(1)?;
            if frame.render_children.get(owner)?.model != PLANET
                || frame.solids.get(index).is_some_and(Option::is_some)
            {
                return None;
            }
            let points: Vec<[f32; 2]> = edges
                .iter()
                .map(|edge| edge[0].map(f32::from))
                // Where the screen's edge cuts the circle off it says nothing of its shape.
                .filter(|p| p[0] > 0.0 && p[0] < 319.0 && p[1] > 0.0 && p[1] < 157.0)
                .collect();
            circle(&points)
        })
        .max_by(|a, b| a.1.total_cmp(&b.1))
}

/// The title's layers, back to front as the intro paints them, `seconds` into it.
pub(crate) fn title(frame: &Frame, seconds: f64) -> Vec<Batch> {
    let child = |index: usize| {
        frame
            .shape_owners
            .get(index)
            .and_then(|owner| owner.checked_sub(1))
            .and_then(|child| frame.render_children.get(child))
    };
    let limb = limb(frame);

    let matrix_row = |matrix: [i32; 9], row: usize| -> Point {
        unit(std::array::from_fn(|k| matrix[3 * row + k] as f32))
    };
    let letters: Vec<(usize, Letter<'_>)> = frame
        .solids
        .iter()
        .enumerate()
        .filter_map(|(index, solid)| {
            let solid = solid.as_ref()?;
            let child = child(index).filter(|c| LETTERS.contains(&c.model))?;
            (solid.sprite.is_none() && !solid.path && solid.views.len() >= 3).then(|| {
                (
                    index,
                    Letter {
                        solid,
                        across: matrix_row(child.matrix, 0),
                        // The model's second axis points down the letter.
                        up: matrix_row(child.matrix, 1).map(|v| -v),
                        origin: child.position.map(|v| v as f32),
                    },
                )
            })
        })
        .collect();
    // The letters' height, and the word's extent along the first letter's axis.
    let mut heights = [f32::MAX, f32::MIN];
    let mut extent = [f32::MAX, f32::MIN];
    let reference = letters.first().map(|(_, l)| (l.across, l.origin));
    for (_, letter) in &letters {
        for view in &letter.solid.views {
            let p = view.map(|c| c as f32);
            let [_, up] = letter.local(p);
            heights = [heights[0].min(up), heights[1].max(up)];
            if let Some((across, origin)) = reference {
                let along = dot(std::array::from_fn(|k| p[k] - origin[k]), across);
                extent = [extent[0].min(along), extent[1].max(along)];
            }
        }
    }
    // A band of light crosses the word every few seconds.
    let sweep = (seconds * 0.24).fract() as f32 * 2.2 - 0.5;

    // The ring's two halves, each of which is smoothed with the other's help.
    let halves: Vec<(usize, &Solid)> = (0..frame.shapes.len())
        .filter(|&index| child(index).is_some_and(|c| c.model == PLANET))
        .filter_map(|index| Some((index, frame.solids.get(index)?.as_ref()?)))
        .filter(|(_, s)| s.sprite.is_none() && !s.path && s.views.len() >= 6)
        .collect();
    let mut layers: Vec<(Part, Batch)> = Vec::new();
    // Whether the intro has painted the planet yet: the ring before it lies behind.
    let mut planet_passed = false;
    let into = |layers: &mut Vec<(Part, Batch)>, part: Part| {
        if layers.last().is_none_or(|(last, _)| *last != part) {
            layers.push((part, Batch::default()));
        }
        layers.len() - 1
    };
    for index in 0..frame.shapes.len() {
        let Some(model) = child(index).map(|c| c.model) else {
            continue;
        };
        match frame.solids.get(index).and_then(Option::as_ref) {
            Some(solid) if solid.sprite.is_some() => {
                let at = into(&mut layers, Part::Glow);
                glow(solid, &mut layers[at].1);
            }
            Some(_) if LETTERS.contains(&model) => {
                if let Some((_, letter)) = letters.iter().find(|(shape, _)| *shape == index) {
                    let at = into(&mut layers, Part::Letter);
                    let along = reference.map_or(0.0, |(across, origin)| {
                        dot(
                            std::array::from_fn(|k| letter.origin[k] - origin[k]),
                            across,
                        )
                    });
                    let word = [extent[0], extent[1] - extent[0], along];
                    metal(letter, heights, word, sweep, &mut layers[at].1);
                }
            }
            Some(solid) if solid.views.len() >= 3 && !solid.path => {
                let mut cast = Batch::default();
                let mut faces = Batch::default();
                let other = halves
                    .iter()
                    .find(|(shape, other)| *shape != index && other.views[0] == solid.views[0])
                    .map(|(_, other)| *other);
                ring(
                    solid,
                    other,
                    &mut faces,
                    limb.filter(|_| !planet_passed),
                    limb.filter(|_| planet_passed).map(|limb| (limb, &mut cast)),
                );
                if !cast.translucent_faces.is_empty() {
                    let at = into(&mut layers, Part::Shadow);
                    layers[at]
                        .1
                        .translucent_faces
                        .append(&mut cast.translucent_faces);
                }
                let at = into(&mut layers, Part::Ring);
                layers[at].1.triangles.append(&mut faces.triangles);
            }
            Some(_) => {}
            None => planet_passed |= model == PLANET,
        }
    }
    layers.into_iter().map(|(_, batch)| batch).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ring_halves_join_into_one_smooth_strip() {
        // An annulus as the intro gives it: each half its outer edge, then its inner edge back.
        let half = |turn: f32| -> Vec<[i32; 3]> {
            let at = |radius: f32, i: usize| -> [i32; 3] {
                let angle = turn * i as f32 / 8.0 * std::f32::consts::PI;
                [
                    (radius * angle.cos()).round() as i32,
                    (radius * angle.sin()).round() as i32,
                    5000,
                ]
            };
            (0..9)
                .map(|i| at(1000.0, i))
                .chain((0..9).rev().map(|i| at(900.0, i)))
                .collect()
        };
        let (mut upper, mut lower) = (half(1.0), half(-1.0));
        // Rounding must not part the joins.
        for i in [0, 8, 9, 17] {
            lower[i] = upper[i];
        }
        upper.truncate(18);
        let faces = half_ring(&upper, &lower).unwrap();
        // Every corner stays on the annulus: no chord cuts across it at a join.
        for corner in faces.iter().flatten() {
            let radius = (corner[0] as f32).hypot(corner[1] as f32);
            assert!((897.0..=1003.0).contains(&radius), "{radius}");
        }
        assert!(half_ring(&upper, &upper[..16]).is_none());
    }

    #[test]
    fn a_circle_is_found_from_part_of_its_rim() {
        let points: Vec<[f32; 2]> = (0..20)
            .map(|i| {
                let angle = i as f32 * 0.17;
                [160.0 + 70.0 * angle.cos(), 79.0 + 70.0 * angle.sin()]
            })
            .collect();
        let (centre, radius) = circle(&points).unwrap();
        assert!((centre[0] - 160.0).abs() < 0.1 && (centre[1] - 79.0).abs() < 0.1);
        assert!((radius - 70.0).abs() < 0.1);
        assert!(circle(&points[..2]).is_none());
    }

    #[test]
    fn a_curved_outline_keeps_its_points_and_adds_more_between() {
        let square_ish = [
            [0, 0, 100],
            [700, -200, 100],
            [1400, 0, 100],
            [1600, 700, 100],
            [700, 900, 100],
        ];
        let smooth = curved(&square_ish);
        assert!(smooth.len() > square_ish.len() * 4);
        for point in square_ish {
            assert!(smooth.contains(&point));
        }
    }

    #[test]
    fn a_face_is_cut_into_the_part_between_two_heights() {
        let face = [
            [0.0, 0.0, 1.0],
            [10.0, 0.0, 1.0],
            [10.0, 10.0, 1.0],
            [0.0, 10.0, 1.0],
        ];
        let up = |p: Point| p[1];
        let piece = slice(&face, &up, 2.0, 5.0);
        assert_eq!(piece.len(), 4);
        assert!(piece.iter().all(|p| (2.0..=5.0).contains(&p[1])));
        assert!(slice(&face, &up, 11.0, 12.0).is_empty());
    }

    #[test]
    fn chrome_has_a_dark_horizon_under_a_bright_one() {
        let luma = |c: Point| c.iter().sum::<f32>();
        assert!(luma(chrome(0.47)) < luma(chrome(0.52)) * 0.4);
        assert!(luma(chrome(1.0)) > luma(chrome(0.74)));
    }
}
