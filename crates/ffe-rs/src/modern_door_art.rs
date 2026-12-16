//! The station doors' texture, drawn by the game: two heavy leaves meeting at a seam.
//!
//! A height field is built first and lit from above, so the bevels, braces, slats and
//! bolts read as relief on a flat face. The design is the same either way up.

use std::sync::OnceLock;

const WIDTH: usize = 2048;
const HEIGHT: usize = 1024;
const SEAM: f32 = HEIGHT as f32 / 2.0;
/// An id of its own among the colour maps, kept at full size.
const ID: u64 = (13 << 40) | 1 | ffe_render::LARGE_MAP;
const DIM_ID: u64 = (13 << 40) | 2 | ffe_render::LARGE_MAP;

const PLATE: [f32; 3] = [118.0, 124.0, 130.0];
const FRAME: [f32; 3] = [74.0, 79.0, 86.0];
const BRACE: [f32; 3] = [146.0, 151.0, 156.0];
const HOLLOW: [f32; 3] = [52.0, 57.0, 64.0];
const YELLOW: [f32; 3] = [214.0, 164.0, 36.0];
const BLACK: [f32; 3] = [28.0, 28.0, 30.0];
const BOLT: [f32; 3] = [160.0, 164.0, 170.0];

/// The texture, made on first use.
pub(crate) fn door() -> ffe_render::ColourMap {
    static MAP: OnceLock<ffe_render::ColourMap> = OnceLock::new();
    MAP.get_or_init(paint).clone()
}

/// A darker copy for FFED3D's lift, whose close lamps wash the paint out. Lit art
/// takes no tint from its corners, so the darkening is in the texels.
pub(crate) fn dim_door() -> ffe_render::ColourMap {
    static MAP: OnceLock<ffe_render::ColourMap> = OnceLock::new();
    MAP.get_or_init(|| {
        let full = door();
        let rgba: Vec<u8> = full
            .rgba
            .chunks_exact(4)
            .flat_map(|texel| {
                let [r, g, b] = [0, 1, 2].map(|k| (u16::from(texel[k]) * 3 / 5) as u8);
                [r, g, b, texel[3]]
            })
            .collect();
        ffe_render::ColourMap {
            id: DIM_ID,
            width: full.width,
            height: full.height,
            rgba: rgba.into(),
        }
    })
    .clone()
}

/// Signed distance to a box of half size `half` with corners rounded by `round`.
fn rounded(p: [f32; 2], half: [f32; 2], round: f32) -> f32 {
    let q = [0, 1].map(|k| p[k].abs() - half[k] + round);
    let out = q.map(|v| v.max(0.0));
    out[0].hypot(out[1]) + q[0].max(q[1]).min(0.0) - round
}

/// Signed distance to a thick line from `a` to `b`.
fn bar(p: [f32; 2], a: [f32; 2], b: [f32; 2], half: f32) -> f32 {
    let (to, along) = ([p[0] - a[0], p[1] - a[1]], [b[0] - a[0], b[1] - a[1]]);
    let t = ((to[0] * along[0] + to[1] * along[1])
        / (along[0] * along[0] + along[1] * along[1]).max(1.0))
    .clamp(0.0, 1.0);
    (to[0] - along[0] * t).hypot(to[1] - along[1] * t) - half
}

/// How far inside a shape's edge a point is, 0 outside to 1 past the bevel.
fn inside(distance: f32, bevel: f32) -> f32 {
    (-distance / bevel).clamp(0.0, 1.0)
}

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t)
}

fn hash(x: i32, y: i32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x9e37_79b9) ^ (y as u32).wrapping_mul(0x85eb_ca6b);
    h = (h ^ (h >> 16)).wrapping_mul(0x7feb_352d);
    (h >> 8) as f32 / 16_777_216.0
}

/// Smooth noise in 0..1.
fn noise(x: f32, y: f32) -> f32 {
    let (cx, cy) = (x.floor(), y.floor());
    let smooth = |t: f32| t * t * (3.0 - 2.0 * t);
    let (fx, fy) = (smooth(x - cx), smooth(y - cy));
    let at = |dx: i32, dy: i32| hash(cx as i32 + dx, cy as i32 + dy);
    let top = at(0, 0) + (at(1, 0) - at(0, 0)) * fx;
    let low = at(0, 1) + (at(1, 1) - at(0, 1)) * fx;
    top + (low - top) * fy
}

/// The height and colour of the design at a pixel.
fn design(x: f32, y: f32) -> (f32, [f32; 3]) {
    let centre = WIDTH as f32 / 2.0;
    // Mirrored into the upper left quarter: across, and about the seam.
    let u = if x < centre { x } else { WIDTH as f32 - x };
    let v = if y < SEAM { y } else { HEIGHT as f32 - y };
    let (mut height, mut colour) = (0.0_f32, PLATE);
    let mut raise = |distance: f32, bevel: f32, by: f32, paint: [f32; 3]| {
        let t = inside(distance, bevel);
        if t > 0.0 {
            height += by * t;
            colour = mix(colour, paint, (t * 3.0).min(1.0));
        }
    };
    // The frame round the whole door.
    raise(u - 70.0, 14.0, 16.0, FRAME);
    raise(v - 64.0, 14.0, 16.0, FRAME);
    // The side panel, sunk, with louvres across it.
    let panel = rounded([u - 300.0, v - 262.0], [170.0, 140.0], 34.0);
    raise(panel, 20.0, -14.0, HOLLOW);
    if rounded([u - 300.0, v - 262.0], [140.0, 112.0], 14.0) < 0.0 {
        let slat = ((v - 150.0) / 32.0).rem_euclid(1.0);
        raise(((slat - 0.5).abs() - 0.28) * 32.0, 7.0, 9.0, FRAME);
    }
    // A diagonal brace from the corner toward the middle.
    raise(
        bar([u, v], [520.0, 96.0], [690.0, 330.0], 34.0),
        18.0,
        13.0,
        BRACE,
    );
    // The middle plate: a raised surround with a hollow in it.
    let boss = rounded([u - centre, v - 250.0], [260.0, 150.0], 70.0);
    raise(boss, 26.0, 12.0, BRACE);
    raise(
        rounded([u - centre, v - 250.0], [180.0, 86.0], 40.0),
        18.0,
        -16.0,
        HOLLOW,
    );
    raise(
        rounded([u - centre, v - 250.0], [120.0, 34.0], 30.0),
        14.0,
        10.0,
        FRAME,
    );
    // The seam: a deep groove between two lips.
    let from_seam = (y - SEAM).abs();
    raise((from_seam - 30.0).abs() - 13.0, 9.0, 11.0, BRACE);
    raise(from_seam - 9.0, 6.0, -24.0, BLACK);
    // Warning stripes beside the lips.
    if (50.0..116.0).contains(&from_seam) && u > 96.0 {
        let stripe = ((x + from_seam) / 84.0).rem_euclid(1.0);
        colour = if stripe < 0.5 { YELLOW } else { BLACK };
        height += 2.0;
    }
    // Bolts along the frame and round the side panel.
    let along = (u - 96.0).rem_euclid(128.0) - 64.0;
    let down = (v - 96.0).rem_euclid(104.0) - 52.0;
    let top = if u > 80.0 {
        along.hypot(v - 33.0)
    } else {
        f32::MAX
    };
    let side = if v > 70.0 {
        down.hypot(u - 36.0)
    } else {
        f32::MAX
    };
    let mut bolt = top.min(side) - 12.0;
    for corner in [
        [154.0, 148.0],
        [446.0, 148.0],
        [154.0, 376.0],
        [446.0, 376.0],
    ] {
        bolt = bolt.min((u - corner[0]).hypot(v - corner[1]) - 11.0);
    }
    let t = inside(bolt, 7.0);
    if t > 0.0 {
        height += 8.0 * t;
        colour = mix(colour, BOLT, t);
    }
    (height, colour)
}

fn paint() -> ffe_render::ColourMap {
    let mut heights = vec![0.0_f32; WIDTH * HEIGHT];
    let mut colours = vec![[0.0_f32; 3]; WIDTH * HEIGHT];
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let at = y * WIDTH + x;
            (heights[at], colours[at]) = design(x as f32 + 0.5, y as f32 + 0.5);
        }
    }
    let height = |x: usize, y: usize| heights[y.min(HEIGHT - 1) * WIDTH + x.min(WIDTH - 1)];
    let light = {
        let l = [-0.35_f32, -0.72, 0.60];
        let length = l.iter().map(|v| v * v).sum::<f32>().sqrt();
        l.map(|v| v / length)
    };
    let mut rgba = Vec::with_capacity(WIDTH * HEIGHT * 4);
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let at = y * WIDTH + x;
            let slope = [
                (height(x + 2, y) - height(x.saturating_sub(2), y)) / 4.0,
                (height(x, y + 2) - height(x, y.saturating_sub(2))) / 4.0,
            ];
            let normal = [-slope[0], -slope[1], 1.0];
            let length = normal.iter().map(|v| v * v).sum::<f32>().sqrt();
            let facing: f32 = (0..3).map(|k| normal[k] / length * light[k]).sum();
            // Flat faces keep their paint; slopes catch or lose the light.
            let shade = 1.0 + (facing - light[2]) * 0.85;
            // Hollows gather shadow and dirt.
            let around = [[14, 0], [0, 14]]
                .iter()
                .map(|&[dx, dy]: &[usize; 2]| {
                    height(x + dx, y + dy) + height(x.saturating_sub(dx), y.saturating_sub(dy))
                })
                .sum::<f32>()
                / 4.0;
            let cavity = 1.0 - ((around - heights[at]) / 30.0).clamp(0.0, 0.45);
            let (fx, fy) = (x as f32, y as f32);
            let grain = (noise(fx / 2.5, fy / 2.5) - 0.5) * 0.10
                + (noise(fx / 3.0, fy / 90.0) - 0.5) * 0.12;
            let grime = (noise(fx / 150.0, fy / 150.0) * noise(fx / 37.0, fy / 37.0)) * 0.24;
            let tone = shade * cavity * (1.0 + grain - grime);
            rgba.extend(colours[at].map(|c| (c * tone).clamp(0.0, 255.0) as u8));
            rgba.push(255);
        }
    }
    ffe_render::ColourMap {
        id: ID,
        width: WIDTH as u32,
        height: HEIGHT as u32,
        rgba: rgba.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_door_is_opaque_sharp_and_the_same_either_way_up() {
        let map = door();
        assert_eq!(map.rgba.len(), WIDTH * HEIGHT * 4);
        // A transparent texel would be discarded: a hole in the door.
        assert!(map.rgba.chunks_exact(4).all(|t| t[3] == 255));
        assert!(map.id & ffe_render::LARGE_MAP != 0);
        for (x, y) in [
            (36.0, 300.0),
            (300.0, 262.0),
            (1024.0, 450.0),
            (700.0, 80.0),
        ] {
            let upper = design(x, y);
            let lower = design(x, HEIGHT as f32 - y);
            assert_eq!(upper.0, lower.0, "{x} {y}");
            assert_eq!(design(WIDTH as f32 - x, y).0, upper.0, "{x} {y}");
        }
        // The relief is there: the seam is sunk and the frame stands out.
        assert!(design(1024.0, SEAM).0 < -10.0);
        assert!(design(20.0, 300.0).0 > 10.0);
    }
}
