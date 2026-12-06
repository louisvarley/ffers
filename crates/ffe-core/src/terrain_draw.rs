//! The planet surface in draw mode, ported from `ffe.asm`: F1876 with its mode
//! argument 0 (as F1874 calls it), F1833's set-up, F1834's face preparation,
//! F1835's handler dispatch and the recursive subdivision F1868 (and F1869, its
//! twin for planets with a sea) which hands every triangle fine enough, or far
//! enough off, to the emitter (`DATA_009270`, F1840). Verified against the
//! executed original (`docs/notes/terrain.md`).
//!
//! F1835 keeps three pairs of handlers in `DATA_007843 + 48*mode`; its variant
//! argument selects the pair and the planet type's span selects the sea twin:
//! mode 0 is F1868/F1869 (drawing, what F1874 passes), and modes 1 and 2 are
//! F1870/F1871 and F1872/F1873, the distance queries whose flag F581 and F823
//! pass. Those never emit; the port serves their results from
//! [`Terrain::distance`] (`terrain.rs`), which matches the executed original on
//! 2,048 query cases, and keeps only the drawing pair here. [`handlers`] is that
//! selection, used by every face.
//!
//! The subdivision shares the midpoint routines and the arenas with the distance
//! query (`terrain.rs`); what differs is that the nodes carry screen coordinates
//! (`Projection::Flat`) and the recursion culls against the view.

use crate::model::multiply;
use crate::model_depth;
use crate::model_instance::project;
use crate::model_math::table_root;
use crate::terrain::{
    extent, find_msb, hash, row_length, tables, Abort, Fault, Node, Projection, Slot, Stop,
    Terrain, Tree, LOCAL_NODES, NIL,
};

/// F1835's handler pair for a face of a planet type: `span` is the type's third
/// dword (what F1833 returns). The sea twin runs when the span is odd and at
/// least eight (the types with a sea).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Handlers {
    /// F1868 (mode 0) or F1870/F1872 (the query modes).
    Plain,
    /// F1869 (mode 0) or F1871/F1873 (the query modes).
    Sea,
}

/// F1835's handler selection. The drawing pair (mode 0) is the only one whose
/// handlers emit; the query pairs' results come from [`Terrain::distance`].
pub fn handlers(span: usize) -> Handlers {
    if span & 1 != 0 && span >= 8 {
        Handlers::Sea
    } else {
        Handlers::Plain
    }
}

/// Everything F1874 hands F1876 besides the feature records.
#[derive(Debug, Clone, Copy)]
pub struct Scene {
    /// The object's `+0xa0`.
    pub seed: u32,
    /// The planet centre in view space (record units).
    pub origin: [i32; 3],
    /// The three axis vectors (nine dwords).
    pub axes: [i32; 9],
    /// The planet type (record word `+6`).
    pub kind: usize,
    /// The game's detail setting (`DATA_008812`).
    pub detail: i32,
    /// The instance's `+0x130`, the scale of F1777's depth keys.
    pub zoom: i32,
}

/// What a draw did besides emitting triangles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Drawn {
    /// Bytes of the stream the records took.
    pub consumed: usize,
    /// The arena that overflowed and ended the drawing early, if any.
    pub aborted: Option<u8>,
}

/// One triangle handed to the emitter.
pub struct Emission {
    /// The three nodes (handles into the terrain).
    pub nodes: [usize; 3],
    /// The normal, scaled to 15 bits (F1827).
    pub normal: [i32; 3],
    /// F1777's depth key of the first node, pushed forward by the slack.
    pub key: u32,
    /// The subdivision level (`DATA_009286`).
    pub level: i32,
}

/// F1826: the vector reduced to about 14 bits.
fn reduce(v: [i32; 3]) -> [i32; 3] {
    let shift = extent(v) - 13;
    if shift >= 0 {
        v.map(|c| c >> shift)
    } else {
        v
    }
}

/// F1465: the length of a vector (the sum of its squares through F1467).
pub(crate) fn length(v: [i32; 3]) -> i32 {
    let sum = v
        .iter()
        .fold(0i32, |sum, c| sum.wrapping_add(c.wrapping_mul(*c)));
    table_root(sum as u32) as i32
}

/// F1827: the unit normal (15 bits) of the triangle of three view positions.
fn normal(a: [i32; 3], b: [i32; 3], c: [i32; 3]) -> Result<[i32; 3], Fault> {
    let mut first: [i32; 3] = std::array::from_fn(|k| b[k].wrapping_sub(a[k]));
    let mut second: [i32; 3] = std::array::from_fn(|k| c[k].wrapping_sub(a[k]));
    for v in [&mut first, &mut second] {
        let shift = extent(*v) - 6;
        if shift > 0 {
            *v = v.map(|c| c >> shift);
        }
    }
    let cross = [
        first[1]
            .wrapping_mul(second[2])
            .wrapping_sub(first[2].wrapping_mul(second[1])),
        first[2]
            .wrapping_mul(second[0])
            .wrapping_sub(first[0].wrapping_mul(second[2])),
        first[0]
            .wrapping_mul(second[1])
            .wrapping_sub(first[1].wrapping_mul(second[0])),
    ];
    let divisor = length(cross).wrapping_add(1);
    let mut out = [0; 3];
    for k in 0..3 {
        let numerator = i64::from(cross[k].wrapping_shl(15));
        if divisor == 0 {
            return Err(Fault::Division);
        }
        let quotient = numerator / i64::from(divisor);
        if quotient != i64::from(quotient as i32) {
            return Err(Fault::Division);
        }
        out[k] = quotient as i32;
    }
    Ok(out)
}

// Modern triangles are clipped by the GPU. Use their actual 3-D coordinates
// for rejection, including triangles that straddle the near plane.
fn visual_face_visible(points: [Position; 3]) -> bool {
    let points = points.map(|point| point.map(f64::from));
    if points.iter().all(|p| p[2] < 64.0) {
        return false;
    }
    for (axis, bound) in [(0, 160.0 / 256.0), (1, 79.0 / 256.0)] {
        if [-1.0, 1.0]
            .into_iter()
            .any(|sign| points.iter().all(|p| sign * p[axis] > bound * p[2]))
        {
            return false;
        }
    }
    let [a, b, c] = points;
    let u: [f64; 3] = std::array::from_fn(|i| b[i] - a[i]);
    let v: [f64; 3] = std::array::from_fn(|i| c[i] - a[i]);
    let cross = [
        u[1] * v[2] - u[2] * v[1],
        u[2] * v[0] - u[0] * v[2],
        u[0] * v[1] - u[1] * v[0],
    ];
    cross.into_iter().zip(a).map(|(n, p)| n * p).sum::<f64>() > 0.0
}

/// The longest edge, in pixels of a 1280-wide picture, a shore triangle may have in the
/// presentation mesh. Halving it roughly doubles the shore's triangles and the draw's cost.
const SHORE_EDGE: i32 = 8;

// Measure size by the rays from the eye, so yaw and pitch change visibility
// without changing the subdivision or displaced heights of visible ground.
fn visual_detail_ready(nodes: [Node; 3], level: i32, shore: bool) -> bool {
    if level > if shore { 16 } else { 14 } {
        return true;
    }
    let lv = level - i32::from(shore);
    let levels_ready = nodes.iter().all(|node| lv > node.level());
    if !shore && (levels_ready || lv <= 8) {
        return levels_ready;
    }
    let [a, b, c] = nodes.map(|node| {
        let length = node.eye_distance().max(64.0);
        position(node).map(|v| f64::from(v) / length)
    });
    let u: [f64; 3] = std::array::from_fn(|k| b[k] - a[k]);
    let v: [f64; 3] = std::array::from_fn(|k| c[k] - a[k]);
    if shore {
        let longest = [u, v, std::array::from_fn(|k| c[k] - b[k])]
            .iter()
            .map(|edge| edge.iter().map(|d| d * d).sum::<f64>())
            .fold(0.0, f64::max);
        if longest > (f64::from(SHORE_EDGE) / 1024.0).powi(2) {
            return false;
        }
    }
    let area = (a[0] * (u[1] * v[2] - u[2] * v[1])
        + a[1] * (u[2] * v[0] - u[0] * v[2])
        + a[2] * (u[0] * v[1] - u[1] * v[0]))
        .abs()
        * 1024.0_f64.powi(2);
    levels_ready || (lv > 8 && area < if shore { 80.0 } else { 448.0 })
}

type Position = [i32; 3];

fn position(node: Node) -> Position {
    [node.x(), node.y(), node.z()]
}

fn edge_key(a: Node, b: Node) -> [Position; 2] {
    let mut edge = [position(a), position(b)];
    edge.sort_unstable();
    edge
}

/// Modern keeps the adaptive mesh until both sides of each edge have been
/// visited. A coarse face can then follow any finer edge on its neighbour.
#[derive(Default)]
struct VisualMesh {
    faces: Vec<([Node; 3], Emission)>,
    midpoints: std::collections::HashMap<[Position; 2], Node>,
}

impl VisualMesh {
    fn stitch(
        &self,
        nodes: [Node; 3],
        depth: u8,
        emit: &mut impl FnMut([Node; 3]) -> Result<(), Fault>,
    ) -> Result<(), Fault> {
        if depth < 24 {
            for i in 0..3 {
                let [a, b, c] = [nodes[i], nodes[(i + 1) % 3], nodes[(i + 2) % 3]];
                if let Some(&mid) = self.midpoints.get(&edge_key(a, b)) {
                    if !nodes.iter().any(|&node| position(node) == position(mid)) {
                        self.stitch([a, mid, c], depth + 1, emit)?;
                        return self.stitch([mid, b, c], depth + 1, emit);
                    }
                }
            }
        }
        emit(nodes)
    }
}

/// What the recursion keeps beyond the terrain itself.
struct Pass<'t, 'e> {
    tree: &'t Tree,
    /// The planet has a sea (F1869 rather than F1868).
    sea: bool,
    /// `DATA_009264`: the depth added to a triangle's key position.
    slack: i32,
    zoom: i32,
    /// The midpoint routines for levels below five and from five on.
    coarse: usize,
    fine: usize,
    emit: &'e mut dyn FnMut(&Terrain<'_>, Emission) -> Result<(), Fault>,
    visual: Option<&'e mut VisualMesh>,
}

impl Terrain<'_> {
    /// F1876 in draw mode: subdivide the planet for the view and hand every
    /// triangle to `emit`. `stream` holds the model's feature records (after the
    /// surface command's operands).
    pub fn draw(
        &mut self,
        scene: &Scene,
        stream: &[u8],
        emit: &mut dyn FnMut(&Terrain<'_>, Emission) -> Result<(), Fault>,
    ) -> Result<Drawn, Fault> {
        self.projection = Projection::Flat;
        let (tree, consumed) = Tree::build(stream)?;
        let rows = [
            [scene.axes[0], scene.axes[1], scene.axes[2]],
            [scene.axes[3], scene.axes[4], scene.axes[5]],
            [scene.axes[6], scene.axes[7], scene.axes[8]],
        ];
        let longest = rows.iter().map(|r| row_length(*r)).fold(i32::MIN, i32::max);
        let bound = multiply(longest, 0x5400_0000).wrapping_mul(2);
        // DATA_007837: the detail, one more for each step the view is away.
        let distance = row_length(scene.origin) as u32;
        let near_surface = distance < longest.saturating_add(longest / 12) as u32;
        let mut adjust = scene.detail - 1 + i32::from(self.visual_detail && near_surface);
        if (longest.wrapping_add(longest >> 4) as u32) < distance {
            adjust += 1;
            if (longest.wrapping_add(longest >> 3) as u32) < distance {
                adjust += 1;
            }
        }
        self.earth = crate::earth::applies(scene.seed);
        // The real Earth's coasts need the planet cut finer than the original cuts a
        // rock at this size, or its continents are a few triangles.
        if self.earth && !self.visual_detail {
            adjust += crate::earth::EXTRA_LEVELS;
        }
        self.level_base = find_msb(bound as u32) + adjust;
        self.reset();
        let mut seed = scene.seed;
        let polar = self.type_dword(scene.kind, 0) == 2;
        for corner in 0..LOCAL_NODES {
            let at = tables::CORNERS + 12 * corner;
            let direction = [
                self.table_dword(at),
                self.table_dword(at + 4),
                self.table_dword(at + 8),
            ];
            let mut node = Node::default();
            for axis in 0..3 {
                let position = if self.radial_detail {
                    let sum = (0..3)
                        .map(|row| {
                            i64::from(direction[row]) * i64::from(scene.axes[3 * row + axis])
                        })
                        .sum::<i64>();
                    ((sum + (1 << 30)) >> 31) as i32
                } else {
                    (0..3).fold(0i32, |sum, row| {
                        sum.wrapping_add(multiply(direction[row], scene.axes[3 * row + axis]))
                    })
                };
                node.set_dword(0x28 + 4 * axis, position);
                node.set_dword(4 + 4 * axis, position.wrapping_add(scene.origin[axis]));
            }
            if let Some([x, y]) = project(self.to_view([node.x(), node.y(), node.z()])) {
                node.set_word(0, x);
                node.set_word(2, y);
            }
            seed = hash(seed);
            node.set_dword(
                0x3c,
                if polar {
                    (direction[1] >> 5).wrapping_add(0x400_0000)
                } else {
                    seed as i32 >> 4
                },
            );
            if self.earth {
                self.set_earth_corner(&mut node, direction);
            }
            self.nodes[corner] = node;
        }
        let far = if self.radial_detail {
            distance > (longest as u32).saturating_mul(2)
        } else {
            scene.origin[2] > longest.wrapping_mul(2)
        };
        let span = self.type_dword(scene.kind, 8) as usize;
        let slack = 0x1dcd_6500_i32 >> (scene.zoom & 31);
        let mut aborted = None;
        let mut visual = self.visual_detail.then(VisualMesh::default);
        let result = self.draw_faces(scene, &tree, far, span, bound, slack, emit, visual.as_mut());
        if let Err(stop) = result {
            match stop {
                Stop::Abort(Abort(code)) => aborted = Some(code),
                Stop::Fault(fault) => return Err(fault),
            }
        }
        if let Some(mut mesh) = visual {
            // The traversal is finished. Its first three nodes are scratch
            // slots for the existing material emitter, including sea clipping.
            for (nodes, face) in std::mem::take(&mut mesh.faces) {
                mesh.stitch(nodes, 0, &mut |triangle| {
                    if !visual_face_visible(triangle.map(|node| self.node_view(&node))) {
                        return Ok(());
                    }
                    self.nodes[..3].copy_from_slice(&triangle);
                    emit(
                        self,
                        Emission {
                            nodes: [0, 1, 2],
                            normal: face.normal,
                            key: face.key,
                            level: face.level,
                        },
                    )
                })?;
            }
        }
        Ok(Drawn { consumed, aborted })
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_faces(
        &mut self,
        scene: &Scene,
        tree: &Tree,
        far: bool,
        span: usize,
        bound: i32,
        slack: i32,
        emit: &mut dyn FnMut(&Terrain<'_>, Emission) -> Result<(), Fault>,
        mut visual: Option<&mut VisualMesh>,
    ) -> Result<(), Stop> {
        // F1835: the drawing pair for this planet type (mode 0).
        let handlers = handlers(span);
        let mut edges = [NIL; 30];
        for (k, edge) in edges.iter_mut().enumerate() {
            let record = self.alloc_edge()?;
            self.edges[record].head = self.table_dword(tables::EDGES + 8 * k) as usize;
            *edge = record;
        }
        for face in 0..20 {
            let entry = tables::FACES + 24 * face;
            let word = |t: &Self, k: usize| t.table_dword(entry + 4 * k) as usize;
            let corners = [word(self, 0), word(self, 1), word(self, 2)];
            let sides = [
                edges[word(self, 3)],
                edges[word(self, 4)],
                edges[word(self, 5)],
            ];
            let face_tree = Some(tree.nodes[0].children[face]).filter(|t| *t != NIL);
            // F1834.
            let slot = span + 8 * usize::from(face_tree.is_some()) + 2 * usize::from(!far);
            let routine =
                |t: &Self, k: usize| t.table_dword(tables::MIDPOINTS + 4 * (slot + k)) as usize - 1;
            let (coarse, fine) = (routine(self, 4), routine(self, 0));
            self.prepare_face(corners, face_tree, tree);
            let mut pass = Pass {
                tree,
                sea: handlers == Handlers::Sea,
                slack,
                zoom: scene.zoom,
                coarse,
                fine,
                emit,
                visual: visual.as_deref_mut(),
            };
            self.descend(&mut pass, corners, sides, 0, bound, face_tree)?;
        }
        Ok(())
    }

    /// F1868 (F1869 with a sea): one triangle of the subdivision.
    fn descend(
        &mut self,
        pass: &mut Pass,
        [a, b, c]: [usize; 3],
        [e3, e4, e5]: [usize; 3],
        level: i32,
        bound: i32,
        tree: Option<usize>,
    ) -> Result<(), Stop> {
        let pos = |t: &Self, n: usize| [t.nodes[n].x(), t.nodes[n].y(), t.nodes[n].z()];
        let (na, nb, nc) = (self.nodes[a], self.nodes[b], self.nodes[c]);
        // The slack: how far the surface can lie from the triangle.
        let slack = if level < 10 {
            bound
        } else {
            let (low, high) = {
                let (x, y) = (na.clamped(), nb.clamped());
                let (mut low, mut high) = if y > x { (x, y) } else { (y, x) };
                let z = nc.clamped();
                if z < low {
                    low = z;
                } else if high < z {
                    high = z;
                }
                (low, high)
            };
            let sum = na
                .dword(0x28)
                .wrapping_abs()
                .wrapping_add(na.dword(0x2c).wrapping_abs())
                .wrapping_add(na.dword(0x30).wrapping_abs());
            multiply(sum, high.wrapping_sub(low) >> 3).wrapping_add(bound)
        };
        if self.radial_detail {
            // Keep a guard band while subdividing so a turn does not prune
            // the neighbours of visible faces before edges are stitched.
            let points = [na, nb, nc].map(|node| self.node_view(&node).map(f64::from));
            let margin = f64::from(slack.max(bound).max(0));
            if points.iter().all(|p| p[2] + margin < 64.0)
                || (0..2).any(|axis| {
                    [-1.0, 1.0]
                        .into_iter()
                        .any(|sign| points.iter().all(|p| sign * p[axis] > p[2] + margin * 2.0))
                })
            {
                return Ok(());
            }
        } else {
            let limit = na.z().wrapping_add(slack);
            if limit < 0x40
                || na.x().wrapping_abs().wrapping_sub(slack) > limit
                || na.y().wrapping_abs().wrapping_sub(slack) > limit
            {
                return Ok(());
            }
        }
        let across = pass.sea && {
            let below = [na, nb, nc].iter().filter(|n| n.height() <= 0).count();
            below == 1 || below == 2
        };
        let lv = if across { level - 1 } else { level };
        // With the planet-fixed frame, the view's own depths.
        let [va, vb, vc] = [na, nb, nc].map(|node| self.node_view(&node));
        let in_front = va[2] >= 0x40 && vb[2] >= 0x40 && vc[2] >= 0x40;
        let max_level = if self.visual_detail && across {
            16
        } else if self.visual_detail {
            14
        } else {
            13
        };
        let nodes = [na, nb, nc];
        let visual_ready = if self.radial_detail {
            visual_detail_ready(nodes, level, across)
        } else {
            self.visual_detail
                && level > max_level
                && !in_front
                && visual_face_visible([va, vb, vc])
        };
        if visual_ready {
            let key = model_depth::key([va[0], va[1], va[2].wrapping_add(pass.slack)], pass.zoom);
            let vector = normal(pos(self, a), pos(self, b), pos(self, c)).map_err(Stop::Fault)?;
            if let Some(mesh) = pass.visual.as_deref_mut() {
                mesh.faces.push((
                    nodes,
                    Emission {
                        nodes: [a, b, c],
                        normal: vector,
                        key,
                        level,
                    },
                ));
            }
            return Ok(());
        }
        if self.visual_detail && level > max_level && !in_front {
            return Ok(());
        }
        if in_front {
            if !self.radial_detail {
                let screen = |n: &Node| {
                    if self.visual_detail {
                        (
                            (f64::from(n.x()) * 1024.0 / f64::from(n.z())).clamp(-4.0e6, 4.0e6)
                                as i32,
                            (-f64::from(n.y()) * 1024.0 / f64::from(n.z())).clamp(-4.0e6, 4.0e6)
                                as i32,
                        )
                    } else {
                        (i32::from(n.word(0)), i32::from(n.word(2)))
                    }
                };
                let ((ax, ay), (bx, by), (cx, cy)) = (screen(&na), screen(&nb), screen(&nc));
                let area = (i64::from(cx) - i64::from(ax)) * (i64::from(by) - i64::from(ay))
                    - (i64::from(cy) - i64::from(ay)) * (i64::from(bx) - i64::from(ax));
                let pixel_area = if self.visual_detail && across {
                    5 * 16
                } else if self.visual_detail {
                    28 * 16
                } else {
                    0x96
                };
                let edge = (ax - bx)
                    .abs()
                    .max((ax - cx).abs())
                    .max((bx - cx).abs())
                    .max((ay - by).abs())
                    .max((ay - cy).abs())
                    .max((by - cy).abs());
                let shoreline_ready = !self.visual_detail || !across || edge <= SHORE_EDGE;
                let fine_enough = level > max_level
                    || (shoreline_ready && lv > na.level() && lv > nb.level() && lv > nc.level())
                    || (shoreline_ready
                        && (0..pixel_area).contains(&if self.visual_detail {
                            area
                        } else {
                            i64::from(area as i32)
                        })
                        && lv > 8);
                if fine_enough {
                    let outside = |at: usize| {
                        let code = na.word(at) | nb.word(at) | nc.word(at);
                        self.table_dword(tables::OUTCODES + 4 * (code as usize & 0xf)) != 0
                    };
                    if !self.visual_detail
                        && (outside(0x24) || outside(0x26) || (!across && area as i32 <= 0))
                    {
                        return Ok(());
                    }
                    let key =
                        model_depth::key([va[0], va[1], va[2].wrapping_add(pass.slack)], pass.zoom);
                    let vector =
                        normal(pos(self, a), pos(self, b), pos(self, c)).map_err(Stop::Fault)?;
                    let face = Emission {
                        nodes: [a, b, c],
                        normal: vector,
                        key,
                        level,
                    };
                    if let Some(mesh) = pass.visual.as_deref_mut() {
                        mesh.faces.push((nodes, face));
                    } else {
                        (pass.emit)(self, face).map_err(Stop::Fault)?;
                    }
                    return Ok(());
                }
            }
            if level < 2 {
                // F1868/F1869: a triangle wholly beyond the horizon is not drawn.
                let vector =
                    normal(pos(self, a), pos(self, b), pos(self, c)).map_err(Stop::Fault)?;
                let mut beyond = true;
                for n in [&na, &nb, &nc] {
                    let reduced = reduce([n.x(), n.y(), n.z()]);
                    let limit = (-0x5000_i32 >> level).wrapping_mul(length(reduced));
                    let dot = (0..3).fold(0i32, |sum, k| {
                        sum.wrapping_add(vector[k].wrapping_mul(reduced[k]))
                    });
                    if limit <= dot {
                        beyond = false;
                        break;
                    }
                }
                if beyond {
                    return Ok(());
                }
            }
        } else if !self.radial_detail {
            if bound < 0x1f4 {
                return Ok(());
            }
            // Some corner is behind the view: only a triangle wholly to one side of
            // the view's pyramid is dropped.
            let behind = [na, nb, nc].map(|n| n.z().wrapping_abs());
            let beyond = |axis: usize| {
                let v = [na.dword(axis), nb.dword(axis), nc.dword(axis)];
                (behind[0] < v[0] && v[1] > behind[1] && behind[2] < v[2])
                    || (behind[0].wrapping_neg() > v[0]
                        && v[1] < behind[1].wrapping_neg()
                        && behind[2].wrapping_neg() > v[2])
            };
            if beyond(4) || beyond(8) {
                return Ok(());
            }
        }
        self.split(pass, [a, b, c], [e3, e4, e5], level, bound, tree)
    }

    /// The rest of F1868: put the feature layers in place, make the midpoints and
    /// recurse into the four sub-triangles.
    fn split(
        &mut self,
        pass: &mut Pass,
        [a, b, c]: [usize; 3],
        [e3, e4, e5]: [usize; 3],
        level: i32,
        bound: i32,
        tree: Option<usize>,
    ) -> Result<(), Stop> {
        let tree_data = pass.tree;
        let mut saved = [[0i32; 3]; 2];
        if let Some(t) = tree {
            for (layer, saved) in saved.iter_mut().enumerate() {
                let Slot::Record(r) = tree_data.nodes[t].slots[layer] else {
                    continue;
                };
                let record = tree_data.records[r];
                let feature = tables::FEATURES + 12 * record.kind as usize;
                let maps = [
                    self.table_dword(feature) as u8,
                    self.table_dword(feature + 4) as u8,
                ];
                let levels = self.table_dword(feature + 8);
                for l in level..level + levels {
                    if let Some(entry) = self.layers.get_mut(layer) {
                        if let Some(slot) = entry.get_mut(l as usize) {
                            *slot = maps;
                        }
                    }
                }
                for (k, node) in [c, b, a].into_iter().enumerate() {
                    saved[k] = self.nodes[node].dword(0x34 + 4 * layer);
                }
                for (node, [u, v]) in [a, b, c].into_iter().zip(record.corners) {
                    self.nodes[node].set_word(0x34 + 4 * layer, u);
                    self.nodes[node].set_word(0x36 + 4 * layer, v);
                }
            }
        }
        let which = if level < 5 { pass.coarse } else { pass.fine };
        self.midpoint(which, e4, b, c, a, level)?;
        self.midpoint(which, e5, c, a, b, level)?;
        self.midpoint(which, e3, a, b, c, level)?;
        let n_a = self.alloc_edge()?;
        self.edges[n_a].head = self.edges[e4].mid;
        let n_b = self.alloc_edge()?;
        self.edges[n_b].head = self.edges[e5].mid;
        let n_c = self.alloc_edge()?;
        self.edges[n_c].head = self.edges[e3].mid;
        let (m3, m4, m5) = (self.edges[e3].mid, self.edges[e4].mid, self.edges[e5].mid);
        if let Some(mesh) = pass.visual.as_deref_mut() {
            for (a, b, m) in [(a, b, m3), (b, c, m4), (c, a, m5)] {
                mesh.midpoints
                    .insert(edge_key(self.nodes[a], self.nodes[b]), self.nodes[m]);
            }
        }
        let half = |t: &Self, e: usize, end: usize| {
            if t.edges[e].head == end {
                t.edges[e].first
            } else {
                t.edges[e].second
            }
        };
        let child = |k: usize| {
            tree.map(|t| tree_data.nodes[t].children[k])
                .filter(|c| *c != NIL)
        };
        let next = level + 1;
        let bound = bound >> 1;
        let calls = [
            (
                [a, m3, m5],
                [half(self, e3, a), n_c, half(self, e5, a)],
                child(0),
            ),
            (
                [b, m4, m3],
                [half(self, e4, b), n_a, half(self, e3, b)],
                child(1),
            ),
            (
                [c, m5, m4],
                [half(self, e5, c), n_b, half(self, e4, c)],
                child(2),
            ),
            ([m4, m5, m3], [n_b, n_c, n_a], child(3)),
        ];
        for (nodes, edges, sub) in calls {
            self.descend(pass, nodes, edges, next, bound, sub)?;
        }
        if let Some(t) = tree {
            for (layer, saved) in saved.iter().enumerate() {
                let Slot::Record(r) = tree_data.nodes[t].slots[layer] else {
                    continue;
                };
                let record = tree_data.records[r];
                let feature = tables::FEATURES + 12 * record.kind as usize;
                let levels = self.table_dword(feature + 8);
                for l in level..level + levels {
                    if let Some(slot) = self.layers[layer].get_mut(l as usize) {
                        *slot = [0, 0];
                    }
                }
                for (k, node) in [c, b, a].into_iter().enumerate() {
                    self.nodes[node].set_dword(0x34 + 4 * layer, saved[k]);
                }
            }
        }
        for edge in [n_a, n_b, n_c] {
            self.free_edge(edge);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(point: Position, height: i32) -> Node {
        let mut node = Node::default();
        for (k, value) in point.into_iter().enumerate() {
            node.set_dword(4 + 4 * k, value);
        }
        node.set_dword(0x3c, height);
        node
    }

    #[test]
    fn modern_terrain_keeps_faces_that_cross_the_near_plane() {
        let a = [-10, -10, 32];
        let b = [10, -10, 100];
        let c = [0, 10, 100];
        assert!(visual_face_visible([a, b, c]));
        assert!(!visual_face_visible([a, c, b]));
        assert!(!visual_face_visible([
            [100, -10, 100],
            [120, -10, 100],
            [110, 10, 100]
        ]));
    }

    #[test]
    fn planet_frame_positions_are_tested_and_projected_in_view_space() {
        // A quarter turn about y: the planet frame's +x is the view's -z (behind the eye).
        let table = vec![0u8; 4];
        let mut terrain = Terrain::new(&table, &[]);
        let ahead = node([0, 0, 4000], 0);
        assert_eq!(terrain.node_view(&ahead), [0, 0, 4000]);
        terrain.set_view_rotation([[0.0, 0.0, 1.0], [0.0, 1.0, 0.0], [-1.0, 0.0, 0.0]]);
        let turned = node([4000, 0, 0], 0);
        assert_eq!(terrain.node_view(&turned), [0, 0, -4000]);
        assert_eq!(terrain.node_view(&node([0, 0, 4000], 0)), [4000, 0, 0]);
        // Projection reads the view position and leaves the node's own position alone.
        terrain.projection = Projection::Flat;
        terrain.nodes[0] = node([0, 25, 4000], 0);
        terrain.project(0);
        let projected = terrain.nodes[0];
        assert_eq!([projected.x(), projected.y(), projected.z()], [0, 25, 4000]);
        // In the view it lies 4000 to the right at no depth (code 8, too near), where its
        // own position, 4000 ahead, would have put it on the screen (code 2).
        assert_eq!([projected.word(0x24), projected.word(0x26)], [8, 8]);
    }

    #[test]
    fn coarse_terrain_follows_its_neighbours_shoreline_vertices() {
        let a = node([0, 0, 4000], 10);
        let b = node([40, 0, 4000], -10);
        let c = node([0, 40, 4000], 10);
        // Both fine vertices rise away from the original straight edge. The
        // second also shifts the sea crossing because it carries its own height.
        let mid = node([20, 3, 4000], 8);
        let quarter = node([30, 2, 4000], -2);
        let mut mesh = VisualMesh::default();
        mesh.midpoints.insert(edge_key(b, a), mid);
        mesh.midpoints.insert(edge_key(mid, b), quarter);
        let mut stitched = Vec::new();
        mesh.stitch([a, b, c], 0, &mut |face| {
            stitched.push(face);
            Ok(())
        })
        .unwrap();
        assert_eq!(stitched, [[a, mid, c], [mid, quarter, c], [quarter, b, c]]);
    }
}
