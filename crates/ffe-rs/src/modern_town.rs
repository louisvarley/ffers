//! Modern only: a surface starport grown into a town with its own buildings.
//!
//! A port is laid out on a grid of ground tiles, most carrying a block of
//! buildings. The town is more of the same: free tiles beside the port take a
//! turned copy of one of its own blocks, so nothing looks out of place. FFED3D
//! has no art for a few of the original's buildings, which would stand as plain
//! black boxes; the nearest building it does have takes their place.
//!
//! The town's ground is generated too ([`floors`]): the flat tiles' own art is
//! not drawn, and paving, streets, yards, tarmac and pads are laid to suit what
//! stands on them.

use ffe_core::settlement::{Material, Part, Shape};

/// A port's part in its own frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Piece {
    pub model: u32,
    pub at: [f32; 3],
    pub rows: [[f32; 3]; 3],
    pub word: u16,
}

/// The side of a ground tile, in the port's units.
const TILE: f32 = 819_200.0;
/// The original's tile of many towers: no art, so its tile is built on instead.
const TOWERS: u32 = 272;
/// Free tiles built on, nearest the port first.
const MOST_BLOCKS: usize = 14;
/// The port's own great building about its origin: no copy stands inside it.
const HALL: [[f32; 2]; 2] = [[-650_000.0, -900_000.0], [650_000.0, 520_000.0]];

/// A part that stands only to hold its ground level: nothing is drawn for it.
pub(crate) const PAVED: u32 = u32::MAX;

/// The original's flat ground tiles, which generated ground replaces.
pub(crate) fn is_floor(model: u32) -> bool {
    (273..=280).contains(&model) || model == 282
}

/// The lamps standing round a landing place.
const PAD_LAMP: u32 = 459;
/// A piece wider than this, in metres, is not a building to lay a yard for.
const LARGEST_BUILDING: f64 = 250.0;
/// Small furniture that wants no yard of its own.
const FURNITURE: [u32; 5] = [235, 373, 458, PAD_LAMP, 460];

/// A model's box in its own units.
type Footprint = [[f32; 3]; 2];

/// Buildings FFED3D has no art for, and what stands in for each.
const STAND_INS: [(u32, u32); 5] = [(394, 393), (395, 390), (398, 370), (402, 263), (408, 399)];

fn is_tile(model: u32) -> bool {
    (271..=282).contains(&model)
}

/// A ground tile that carries an ordinary block of buildings.
fn is_block(model: u32) -> bool {
    model == 273 || (275..=279).contains(&model)
}

/// The parts of a block worth copying: its buildings, not its lamps or pads.
fn is_building(model: u32) -> bool {
    model == 369 || (389..=412).contains(&model) || model == 263 || model == 370
}

fn cell(at: [f32; 3]) -> [i32; 2] {
    [(at[0] / TILE).round() as i32, (at[2] / TILE).round() as i32]
}

/// Turn about the upright axis by `quarters` quarter turns.
fn turn(mut v: [f32; 3], quarters: usize) -> [f32; 3] {
    for _ in 0..quarters % 4 {
        v = [v[2], v[1], -v[0]];
    }
    v
}

/// Replace the art-less buildings and, round a port that has blocks of its own,
/// add more of them. `seed` picks which block goes where.
pub(crate) fn grow(pieces: &mut Vec<Piece>, seed: u32) {
    for piece in pieces.iter_mut() {
        if let Some(&(_, other)) = STAND_INS.iter().find(|(model, _)| *model == piece.model) {
            piece.model = other;
        }
    }
    // Each block is a tile and the buildings listed after it.
    let mut blocks: Vec<(Piece, Vec<Piece>)> = Vec::new();
    let mut open = false;
    for piece in pieces.iter() {
        if is_tile(piece.model) {
            open = is_block(piece.model);
            if open {
                blocks.push((*piece, Vec::new()));
            }
        } else if open && is_building(piece.model) {
            if let Some((_, buildings)) = blocks.last_mut() {
                buildings.push(*piece);
            }
        }
    }
    blocks.retain(|(_, buildings)| !buildings.is_empty());
    if blocks.is_empty() {
        return;
    }
    let taken: Vec<[i32; 2]> = pieces
        .iter()
        .filter(|piece| is_tile(piece.model) && piece.model != TOWERS)
        .map(|piece| cell(piece.at))
        .collect();
    let mut free: Vec<[i32; 2]> = pieces
        .iter()
        .filter(|piece| is_tile(piece.model))
        .flat_map(|piece| {
            let [x, z] = cell(piece.at);
            (-1..=1).flat_map(move |dx| (-1..=1).map(move |dz| [x + dx, z + dz]))
        })
        .filter(|at| !taken.contains(at))
        .collect();
    free.sort_by_key(|&[x, z]| (x * x + z * z, x, z));
    free.dedup();
    pieces.retain(|piece| piece.model != TOWERS);
    for (index, [x, z]) in free.into_iter().take(MOST_BLOCKS).enumerate() {
        let choice = (seed as usize).wrapping_add(index);
        let (tile, buildings) = &blocks[choice % blocks.len()];
        let quarters = (seed as usize >> 8).wrapping_add(index / blocks.len() + index);
        let centre = [x as f32 * TILE, tile.at[1], z as f32 * TILE];
        let placed = |piece: &Piece| {
            let offset = turn(std::array::from_fn(|k| piece.at[k] - tile.at[k]), quarters);
            Piece {
                at: std::array::from_fn(|k| centre[k] + offset[k]),
                rows: piece.rows.map(|row| turn(row, quarters)),
                ..*piece
            }
        };
        pieces.push(placed(tile));
        pieces.extend(buildings.iter().map(placed).filter(|piece| {
            let [low, high] = HALL;
            !((low[0]..high[0]).contains(&piece.at[0]) && (low[1]..high[1]).contains(&piece.at[2]))
        }));
    }
}

/// A rectangle of ground, east and north metres: its low and high corners.
type Rect = [[f64; 2]; 2];

fn flat(material: Material, rect: Rect) -> Option<Part> {
    let size: [f64; 2] = std::array::from_fn(|k| rect[1][k] - rect[0][k]);
    (size[0] > 0.5 && size[1] > 0.5).then(|| Part {
        shape: Shape::Flat,
        material,
        at: std::array::from_fn(|k| (rect[0][k] + rect[1][k]) * 0.5),
        size: [size[0], 0.2, size[1]],
        yaw: 0.0,
    })
}

fn square(centre: [f64; 2], side: f64) -> Rect {
    [
        centre.map(|v| v - side * 0.5),
        centre.map(|v| v + side * 0.5),
    ]
}

/// What is left of `rect` outside `hole`.
fn outside(rect: Rect, hole: Rect) -> Vec<Rect> {
    let [low, high] = rect;
    if (0..2).any(|k| high[k] <= hole[0][k] || low[k] >= hole[1][k]) {
        return vec![rect];
    }
    let (west, east) = (low[0].max(hole[0][0]), high[0].min(hole[1][0]));
    [
        [low, [hole[0][0], high[1]]],
        [[hole[1][0], low[1]], high],
        [[west, low[1]], [east, hole[0][1]]],
        [[west, hole[1][1]], [east, high[1]]],
    ]
    .into_iter()
    .filter(|[low, high]| high[0] - low[0] > 0.5 && high[1] - low[1] > 0.5)
    .collect()
}

/// The ground a piece covers, east and north metres.
fn covers(piece: &Piece, bounds: Footprint) -> Rect {
    let mut rect = [[f64::INFINITY; 2], [f64::NEG_INFINITY; 2]];
    for corner in 0..8 {
        let local: [f32; 3] = std::array::from_fn(|k| bounds[(corner >> k) & 1][k]);
        for (side, axis) in [(0, 0), (1, 2)] {
            let at = f64::from(
                piece.at[axis] + (0..3).map(|k| local[k] * piece.rows[k][axis]).sum::<f32>(),
            ) / 1000.0;
            rect[0][side] = rect[0][side].min(at);
            rect[1][side] = rect[1][side].max(at);
        }
    }
    rect
}

/// The ground of a port town, in metres east and north of the port's origin:
/// paving over each block, streets along the blocks' edges, a yard under each
/// building with a lane to the nearest street, marked pads where pad lamps
/// stand, and aprons for the wide flat places. `bounds` gives a model's box.
pub(crate) fn floors(pieces: &[Piece], bounds: impl Fn(u32) -> Option<Footprint>) -> Vec<Part> {
    const SIDE: f64 = TILE as f64 / 1000.0;
    // The hall's own floor, with the pads on it, is left alone.
    let hall: Rect = pieces
        .iter()
        .find(|piece| piece.model == 271)
        .and_then(|piece| Some(covers(piece, bounds(271)?)))
        .unwrap_or([[0.0; 2]; 2]);
    let mut out = Vec::new();
    // The blocks, and the hall's own cell.
    let mut cells: Vec<[i32; 2]> = pieces
        .iter()
        .filter(|piece| (271..=279).contains(&piece.model))
        .map(|piece| cell(piece.at))
        .collect();
    cells.sort_unstable();
    cells.dedup();
    let centre = |at: [i32; 2]| at.map(|v| f64::from(v) * SIDE);
    let lay = |out: &mut Vec<Part>, material, rect| {
        out.extend(
            outside(rect, hall)
                .into_iter()
                .filter_map(|rect| flat(material, rect)),
        );
    };
    for &at in &cells {
        lay(&mut out, Material::Concrete, square(centre(at), SIDE));
    }
    // Quarters of a block nothing stands in become gardens (bare plots under
    // glass or snow take the colour of the ground there).
    let taken: Vec<Rect> = pieces
        .iter()
        .filter(|piece| !is_tile(piece.model) && piece.model != PAVED)
        .filter_map(|piece| Some(covers(piece, bounds(piece.model)?)))
        .filter(|rect| (0..2).all(|k| rect[1][k] - rect[0][k] <= LARGEST_BUILDING))
        .collect();
    for (index, &at) in cells.iter().enumerate() {
        let middle = centre(at);
        for quarter in 0..4 {
            let way = [
                if quarter & 1 == 0 { -0.25 } else { 0.25 },
                if quarter & 2 == 0 { -0.25 } else { 0.25 },
            ];
            let plot = square(
                std::array::from_fn(|k| middle[k] + way[k] * SIDE),
                SIDE * 0.34,
            );
            let clear = taken
                .iter()
                .all(|rect| (0..2).any(|k| rect[1][k] < plot[0][k] || rect[0][k] > plot[1][k]));
            if clear {
                let crop = ((index + quarter) % 4) as u8;
                lay(&mut out, Material::Field(crop), plot);
            }
        }
    }
    // A street along each edge of a block, once.
    const STREET: f64 = 30.0;
    let mut edges: Vec<[i32; 3]> = cells
        .iter()
        .flat_map(|&[x, z]| {
            [
                [x * 2, z * 2 - 1, 0],
                [x * 2, z * 2 + 1, 0],
                [x * 2 - 1, z * 2, 1],
                [x * 2 + 1, z * 2, 1],
            ]
        })
        .collect();
    edges.sort_unstable();
    edges.dedup();
    for [x, z, along] in edges {
        let middle = [f64::from(x) * SIDE * 0.5, f64::from(z) * SIDE * 0.5];
        let half = if along == 0 {
            [(SIDE + STREET) * 0.5, STREET * 0.5]
        } else {
            [STREET * 0.5, (SIDE + STREET) * 0.5]
        };
        lay(
            &mut out,
            Material::Asphalt,
            [
                std::array::from_fn(|k| middle[k] - half[k]),
                std::array::from_fn(|k| middle[k] + half[k]),
            ],
        );
    }
    let mut lamps: Vec<([f64; 2], usize)> = Vec::new();
    for piece in pieces {
        let at = [
            f64::from(piece.at[0]) / 1000.0,
            f64::from(piece.at[2]) / 1000.0,
        ];
        if piece.model == PAD_LAMP {
            match lamps.iter_mut().find(|(sum, count)| {
                (sum[0] / *count as f64 - at[0]).hypot(sum[1] / *count as f64 - at[1]) < 90.0
            }) {
                Some((sum, count)) => {
                    sum[0] += at[0];
                    sum[1] += at[1];
                    *count += 1;
                }
                None => lamps.push((at, 1)),
            }
            continue;
        }
        if piece.model == PAVED || piece.model == 271 || FURNITURE.contains(&piece.model) {
            continue;
        }
        let Some(rect) = bounds(piece.model).map(|bounds| covers(piece, bounds)) else {
            continue;
        };
        let size: [f64; 2] = std::array::from_fn(|k| rect[1][k] - rect[0][k]);
        if piece.model == 280 || piece.model == 282 {
            // A wide flat place, or a long run of road.
            if size[0].min(size[1]) < 16.0 {
                let grown = [
                    std::array::from_fn(|k| rect[0][k] - if size[k] < 16.0 { 8.0 } else { 0.0 }),
                    std::array::from_fn(|k| rect[1][k] + if size[k] < 16.0 { 8.0 } else { 0.0 }),
                ];
                lay(&mut out, Material::Asphalt, grown);
            } else {
                plaza(&mut out, rect, hall);
            }
            continue;
        }
        if is_tile(piece.model) || size[0].max(size[1]) < 10.0 {
            continue;
        }
        // Only buildings get a yard: the port also lists countryside and other
        // pieces kilometres across, which draw their own ground.
        if size[0].max(size[1]) > LARGEST_BUILDING {
            continue;
        }
        let yard = [rect[0].map(|v| v - 12.0), rect[1].map(|v| v + 12.0)];
        lay(&mut out, Material::Tarmac, yard);
        // A lane to the nearest street of its block.
        let home = cell(piece.at);
        if !cells.contains(&home) {
            continue;
        }
        let middle: [f64; 2] = std::array::from_fn(|k| (rect[0][k] + rect[1][k]) * 0.5);
        let from = centre(home);
        let (axis, way) = [(0, -1.0), (0, 1.0), (1, -1.0), (1, 1.0)]
            .into_iter()
            .min_by(|a, b| {
                let gap =
                    |&(axis, way): &(usize, f64)| SIDE * 0.5 - (middle[axis] - from[axis]) * way;
                gap(a).total_cmp(&gap(b))
            })
            .unwrap_or((0, 1.0));
        let edge = from[axis] + way * SIDE * 0.5;
        let start = if way > 0.0 {
            yard[1][axis]
        } else {
            yard[0][axis]
        };
        let (low, high) = (start.min(edge), start.max(edge));
        if (edge - start) * way > 1.0 {
            let mut lane = [middle.map(|v| v - 5.0), middle.map(|v| v + 5.0)];
            lane[0][axis] = low;
            lane[1][axis] = high;
            lay(&mut out, Material::Asphalt, lane);
        }
    }
    for (sum, count) in &lamps {
        let at = sum.map(|v| v / *count as f64);
        lay(&mut out, Material::Tarmac, square(at, 96.0));
        lay(&mut out, Material::Pad, square(at, 58.0));
    }
    // A port with no blocks of its own still stands on laid ground.
    if cells.is_empty() {
        out.extend(flat(Material::Concrete, square([0.0, 0.0], 700.0)));
        out.extend(flat(Material::Tarmac, square([0.0, 0.0], 420.0)));
        out.extend(flat(Material::Asphalt, [[200.0, -9.0], [900.0, 9.0]]));
    }
    out
}

/// A wide open place: paving, divided into plots by roads no more than about
/// 300 m apart, with one round its edge.
fn plaza(out: &mut Vec<Part>, rect: Rect, hall: Rect) {
    const PLOT: f64 = 300.0;
    const ROAD: f64 = 18.0;
    let mut lay = |material, rect| {
        out.extend(
            outside(rect, hall)
                .into_iter()
                .filter_map(|rect| flat(material, rect)),
        );
    };
    lay(Material::Concrete, rect);
    for axis in 0..2 {
        let size = rect[1][axis] - rect[0][axis];
        let plots = (size / PLOT).ceil().max(1.0) as usize;
        for line in 0..=plots {
            let at = rect[0][axis] + (size - ROAD) * line as f64 / plots as f64;
            let mut road = rect;
            road[0][axis] = at;
            road[1][axis] = at + ROAD;
            lay(Material::Asphalt, road);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn piece(model: u32, x: f32, z: f32) -> Piece {
        Piece {
            model,
            at: [x, 0.0, z],
            rows: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            word: 0,
        }
    }

    #[test]
    fn a_port_with_blocks_grows_copies_of_them() {
        let own = vec![
            piece(271, 0.0, 0.0),
            piece(TOWERS, 2.0 * TILE, 0.0),
            piece(275, 0.0, -TILE),
            piece(394, 100_000.0, -TILE - 50_000.0),
            piece(459, 0.0, -TILE),
        ];
        let mut grown = own.clone();
        grow(&mut grown, 7);
        // The art-less building is replaced, and the towers' tile makes way.
        assert!(grown.iter().all(|p| p.model != 394 && p.model != TOWERS));
        // Only buildings and their tiles are copied.
        assert_eq!(grown.iter().filter(|p| p.model == 459).count(), 1);
        let copies = grown.iter().filter(|p| p.model == 393).count();
        assert!(copies > 5, "{copies}");
        // Every copy stands on its own tile, the same distance from its middle.
        for building in grown.iter().filter(|p| p.model == 393) {
            let [x, z] = cell(building.at);
            let from = [
                building.at[0] - x as f32 * TILE,
                building.at[2] - z as f32 * TILE,
            ];
            assert!((from[0].hypot(from[1]) - 100_000.0_f32.hypot(50_000.0)).abs() < 1.0);
        }
        let mut again = own;
        grow(&mut again, 7);
        assert_eq!(grown, again);
    }

    #[test]
    fn countryside_pieces_get_no_ground() {
        let pieces = [piece(275, 0.0, -TILE), piece(252, 0.0, -TILE)];
        let wide =
            |model| (model == 252).then_some([[-2_000_000.0, 0.0, -1_500_000.0], [2_000_000.0; 3]]);
        assert_eq!(floors(&pieces, wide), floors(&pieces[..1], wide));
    }

    #[test]
    fn a_towns_ground_has_streets_yards_lanes_and_pads() {
        let pieces = [
            piece(275, 0.0, -TILE),
            piece(393, 100_000.0, -TILE),
            piece(459, 200_000.0, -TILE - 200_000.0),
            piece(459, 230_000.0, -TILE - 200_000.0),
        ];
        let parts = floors(&pieces, |model| {
            (model == 393).then_some([[-30_000.0, 0.0, -20_000.0], [30_000.0, 90_000.0, 20_000.0]])
        });
        let of =
            |material| -> Vec<&Part> { parts.iter().filter(|p| p.material == material).collect() };
        assert_eq!(of(Material::Concrete).len(), 1);
        // Four streets round the block and a lane from the building.
        assert_eq!(of(Material::Asphalt).len(), 5);
        let yard = of(Material::Tarmac)[0];
        assert_eq!(yard.at, [100.0, -819.2]);
        assert_eq!([yard.size[0], yard.size[2]], [84.0, 64.0]);
        let pad = of(Material::Pad);
        assert_eq!(pad.len(), 1);
        assert!((pad[0].at[0] - 215.0).abs() < 1.0e-6);
    }

    #[test]
    fn the_hall_keeps_its_own_ground() {
        let hall = |model| {
            (model == 271).then_some([[-500_000.0, 0.0, -600_000.0], [500_000.0, 9.0, 400_000.0]])
        };
        let parts = floors(&[piece(271, 0.0, 0.0), piece(273, TILE, 0.0)], hall);
        assert!(!parts.is_empty());
        for part in parts {
            // Nothing laid reaches into the hall's box.
            let clear = part.at[0] - part.size[0] * 0.5 >= 499.9
                || part.at[0] + part.size[0] * 0.5 <= -499.9
                || part.at[1] - part.size[2] * 0.5 >= 399.9
                || part.at[1] + part.size[2] * 0.5 <= -599.9;
            assert!(clear, "{part:?}");
        }
    }

    #[test]
    fn a_port_without_blocks_is_left_alone() {
        let own = vec![piece(271, 0.0, 0.0), piece(459, 0.0, 0.0)];
        let mut grown = own.clone();
        grow(&mut grown, 1);
        assert_eq!(grown, own);
    }
}
