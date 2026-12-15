//! Modern only: a surface starport's own buildings, and the ground they hold.
//!
//! A port is laid out on a grid of ground tiles, most carrying a block of
//! buildings. Those buildings stand where the original put them, as landmarks in
//! the town that `ffe_core::town_plan` plans round them: [`holds`] is the ground
//! the planner keeps off. FFED3D has no art for a few of the original's
//! buildings, which would stand as plain black boxes; the nearest building it
//! does have takes their place.
//!
//! The ground the port holds is generated too ([`floors`]): the flat tiles' own
//! art is not drawn, and a yard is laid under each building and a marked pad
//! where pad lamps stand. The land between is the town's.

use crate::modern_station::GLASS_DOME;
use ffe_core::settlement::{Material, Part, Shape};

/// A port's part in its own frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Piece {
    pub model: u32,
    pub at: [f32; 3],
    pub rows: [[f32; 3]; 3],
    pub word: u16,
}

/// A part that stands only to hold its ground level: nothing is drawn for it.
pub(crate) const PAVED: u32 = u32::MAX;

/// The original's flat ground tiles, which generated ground replaces.
pub(crate) fn is_floor(model: u32) -> bool {
    (273..=280).contains(&model) || model == 282
}

/// The lamps standing round a landing place.
pub(crate) const PAD_LAMP: u32 = 459;
/// A piece wider than this, in metres, is countryside that draws its own ground,
/// not a building.
const LARGEST_BUILDING: f64 = 700.0;
/// A building's yard reaches this far beyond its walls, metres.
const YARD: f64 = 10.0;
/// The tarmac and the marked square of a landing place, metres across.
const PAD_APRON: f64 = 96.0;
const PAD: f64 = 58.0;
/// The apron of a port with no ground tiles of its own, metres across.
const BARE_APRON: f64 = 420.0;
/// Small furniture that wants no yard of its own.
const FURNITURE: [u32; 5] = [235, 373, 458, PAD_LAMP, 460];

/// A model's box in its own units.
type Footprint = [[f32; 3]; 2];

/// Buildings FFED3D has no art for, and what stands in for each.
const STAND_INS: [(u32, u32); 7] = [
    (394, 393),
    (395, 390),
    (398, 370),
    (402, 263),
    (404, 369),
    (408, 399),
    (417, 393),
];
/// Pieces of which nothing is drawn: no ground is laid or held for them.
const UNSEEN: [u32; 1] = [418];

/// The port's own great building.
pub(crate) const HALL: u32 = 271;

fn is_tile(model: u32) -> bool {
    (271..=282).contains(&model)
}

/// Whether a port piece keeps the original's size: ground tiles, furniture,
/// paving and the pads the game docks on are not buildings to fit to a scale.
pub(crate) fn keeps_native_size(model: u32) -> bool {
    (is_tile(model) && model != HALL)
        || FURNITURE.contains(&model)
        || model == PAVED
        || matches!(model, 29 | 83)
}

/// Replace the art-less buildings with the nearest one that has art.
pub(crate) fn tidy(pieces: &mut [Piece]) {
    for piece in pieces.iter_mut() {
        if let Some(&(_, other)) = STAND_INS.iter().find(|(model, _)| *model == piece.model) {
            piece.model = other;
        }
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

/// Each building's rectangle, reaching `margin` metres beyond its walls.
fn buildings(
    pieces: &[Piece],
    bounds: &impl Fn(u32) -> Option<Footprint>,
    margin: f64,
) -> Vec<Rect> {
    pieces
        .iter()
        .filter(|piece| {
            !is_tile(piece.model)
                && piece.model != PAVED
                && !FURNITURE.contains(&piece.model)
                && !UNSEEN.contains(&piece.model)
        })
        .filter_map(|piece| Some(covers(piece, bounds(piece.model)?)))
        .filter(|rect| {
            let size: [f64; 2] = std::array::from_fn(|k| rect[1][k] - rect[0][k]);
            (10.0..=LARGEST_BUILDING).contains(&size[0].max(size[1]))
        })
        .map(|rect| [rect[0].map(|v| v - margin), rect[1].map(|v| v + margin)])
        .collect()
}

/// The middle of each landing place: a cluster of pad lamps.
pub(crate) fn pads(pieces: &[Piece]) -> Vec<[f64; 2]> {
    let mut clusters: Vec<([f64; 2], usize)> = Vec::new();
    for piece in pieces.iter().filter(|piece| piece.model == PAD_LAMP) {
        let at = [
            f64::from(piece.at[0]) / 1000.0,
            f64::from(piece.at[2]) / 1000.0,
        ];
        match clusters.iter_mut().find(|(sum, count)| {
            (sum[0] / *count as f64 - at[0]).hypot(sum[1] / *count as f64 - at[1]) < 90.0
        }) {
            Some((sum, count)) => {
                sum[0] += at[0];
                sum[1] += at[1];
                *count += 1;
            }
            None => clusters.push((at, 1)),
        }
    }
    clusters
        .into_iter()
        .map(|(sum, count)| sum.map(|v| v / count as f64))
        .collect()
}

/// The port's own great building, whose floor and pads are its own art.
fn hall(pieces: &[Piece], bounds: &impl Fn(u32) -> Option<Footprint>) -> Option<Rect> {
    pieces
        .iter()
        .find(|piece| piece.model == HALL)
        .and_then(|piece| Some(covers(piece, bounds(HALL)?)))
}

/// A port with no ground tiles of its own stands on one apron.
pub(crate) fn bare(pieces: &[Piece]) -> bool {
    !pieces.iter().any(|piece| is_tile(piece.model))
}

/// The ground the port holds, in metres along its own x and z axes, which the
/// town round it keeps off: its hall, its buildings with their yards, and its
/// landing places. `bounds` gives a model's box.
pub(crate) fn holds(pieces: &[Piece], bounds: impl Fn(u32) -> Option<Footprint>) -> Vec<Rect> {
    let mut out = buildings(pieces, &bounds, YARD + 4.0);
    out.extend(
        pads(pieces)
            .into_iter()
            .map(|at| square(at, PAD_APRON + 8.0)),
    );
    if let Some([low, high]) = hall(pieces, &bounds) {
        out.push([low.map(|v| v - YARD), high.map(|v| v + YARD)]);
    }
    if bare(pieces) {
        out.push(square([0.0, 0.0], BARE_APRON + 40.0));
    }
    // The port's own glass dome, far wider than any building: a town dome
    // built here would stand through its glass.
    out.extend(dome_holds(pieces, bounds));
    out
}

pub(crate) fn dome_holds(pieces: &[Piece], bounds: impl Fn(u32) -> Option<Footprint>) -> Vec<Rect> {
    pieces
        .iter()
        .filter(|piece| piece.model == GLASS_DOME)
        .filter_map(|piece| Some(covers(piece, bounds(piece.model)?)))
        .map(|rect| [rect[0].map(|v| v - YARD), rect[1].map(|v| v + YARD)])
        .collect()
}

/// Structures too wide to count as buildings in [`holds`], such as a port's
/// raised deck (model 268, over 800 m across).
pub(crate) fn decks(
    pieces: &[Piece],
    bounds: impl Fn(u32) -> Option<Footprint>,
    structure: impl Fn(u32) -> bool,
) -> Vec<Rect> {
    pieces
        .iter()
        .filter(|piece| structure(piece.model))
        .filter_map(|piece| Some(covers(piece, bounds(piece.model)?)))
        .filter(|rect| (0..2).any(|k| rect[1][k] - rect[0][k] > LARGEST_BUILDING))
        .map(|rect| [rect[0].map(|v| v - YARD), rect[1].map(|v| v + YARD)])
        .collect()
}

/// The paving of what the port holds, in metres east and north of its origin: a
/// yard under each building and a marked pad where pad lamps stand.
pub(crate) fn floors(pieces: &[Piece], bounds: impl Fn(u32) -> Option<Footprint>) -> Vec<Part> {
    // The hall's own floor, with the pads on it, is left alone.
    let hall = hall(pieces, &bounds).unwrap_or([[0.0; 2]; 2]);
    let mut out = Vec::new();
    let lay = |out: &mut Vec<Part>, material, rect| {
        out.extend(
            outside(rect, hall)
                .into_iter()
                .filter_map(|rect| flat(material, rect)),
        );
    };
    for yard in buildings(pieces, &bounds, YARD) {
        lay(&mut out, Material::Concrete, yard);
    }
    for at in pads(pieces) {
        lay(&mut out, Material::Tarmac, square(at, PAD_APRON));
        lay(&mut out, Material::Pad, square(at, PAD));
    }
    if bare(pieces) {
        out.extend(flat(Material::Tarmac, square([0.0, 0.0], BARE_APRON)));
    }
    out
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

    fn tower(model: u32) -> Option<Footprint> {
        (model == 393).then_some([[-30_000.0, 0.0, -20_000.0], [30_000.0, 90_000.0, 20_000.0]])
    }

    #[test]
    fn a_deck_too_wide_to_be_a_building_is_held_apart() {
        let pieces = [piece(268, 0.0, 0.0), piece(393, 0.0, 0.0)];
        let bounds = |model| match model {
            268 => Some([
                [-418_000.0, 0.0, -418_000.0],
                [418_000.0, 49_000.0, 397_000.0],
            ]),
            other => tower(other),
        };
        let held = decks(&pieces, bounds, |_| true);
        assert_eq!(held, [[[-428.0, -428.0], [428.0, 407.0]]]);
        assert!(decks(&pieces, bounds, |model| model != 268).is_empty());
    }

    #[test]
    fn art_less_buildings_are_replaced_and_the_towers_stay() {
        let mut pieces = vec![
            piece(271, 0.0, 0.0),
            piece(crate::modern_station::TOWER_TILE, 1_638_400.0, 0.0),
            piece(275, 0.0, -819_200.0),
            piece(394, 100_000.0, -869_200.0),
        ];
        tidy(&mut pieces);
        let models: Vec<u32> = pieces.iter().map(|piece| piece.model).collect();
        assert_eq!(models, [271, crate::modern_station::TOWER_TILE, 275, 393]);
    }

    #[test]
    fn the_town_keeps_off_the_whole_of_the_ports_glass_dome() {
        // Model 387 is 47 m by 50 m, laid 32 times its size.
        let mut dome = piece(GLASS_DOME, 0.0, 1_000_000.0);
        dome.rows = dome.rows.map(|row| row.map(|v| v * 32.0));
        let bounds = |model| {
            (model == GLASS_DOME)
                .then_some([[-23_500.0, 0.0, -25_000.0], [23_500.0, 10_000.0, 25_000.0]])
        };
        let held = holds(&[dome], bounds);
        assert!(held.contains(&[[-762.0, 190.0], [762.0, 1810.0]]));
    }

    #[test]
    fn countryside_pieces_get_no_ground() {
        let pieces = [piece(275, 0.0, 0.0), piece(252, 0.0, 0.0)];
        let wide =
            |model| (model == 252).then_some([[-2_000_000.0, 0.0, -1_500_000.0], [2_000_000.0; 3]]);
        assert!(floors(&pieces, wide).is_empty());
        assert!(holds(&pieces, wide).is_empty());
    }

    #[test]
    fn the_ground_is_yards_and_pads_and_the_town_keeps_off_them() {
        let pieces = [
            piece(275, 0.0, -819_200.0),
            piece(393, 100_000.0, -819_200.0),
            piece(459, 200_000.0, -1_019_200.0),
            piece(459, 230_000.0, -1_019_200.0),
        ];
        let parts = floors(&pieces, tower);
        let of =
            |material| -> Vec<&Part> { parts.iter().filter(|p| p.material == material).collect() };
        // One yard, and no tile paved as a whole.
        let yards = of(Material::Concrete);
        assert_eq!(yards.len(), 1);
        assert_eq!(yards[0].at, [100.0, -819.2]);
        assert_eq!([yards[0].size[0], yards[0].size[2]], [80.0, 60.0]);
        assert!(of(Material::Asphalt).is_empty());
        let pad = of(Material::Pad);
        assert_eq!(pad.len(), 1);
        assert!((pad[0].at[0] - 215.0).abs() < 1.0e-6);
        // Every piece of paving lies on ground the town keeps off.
        let held = holds(&pieces, tower);
        for part in &parts {
            let half = [part.size[0] * 0.5, part.size[2] * 0.5];
            assert!(held.iter().any(|rect| (0..2).all(|k| {
                rect[0][k] <= part.at[k] - half[k] && rect[1][k] >= part.at[k] + half[k]
            })));
        }
    }

    #[test]
    fn the_hall_keeps_its_own_ground() {
        let bounds = |model| {
            if model == 271 {
                Some([[-500_000.0, 0.0, -600_000.0], [500_000.0, 9.0, 400_000.0]])
            } else {
                tower(model)
            }
        };
        let pieces = [piece(271, 0.0, 0.0), piece(393, 520_000.0, 0.0)];
        let parts = floors(&pieces, bounds);
        assert!(!parts.is_empty());
        for part in parts {
            // Nothing laid reaches into the hall's box.
            assert!(part.at[0] - part.size[0] * 0.5 >= 499.9, "{part:?}");
        }
        assert!(holds(&pieces, bounds)
            .iter()
            .any(|[low, high]| low[0] <= -500.0 && high[1] >= 400.0));
    }

    #[test]
    fn a_port_without_tiles_stands_on_one_apron() {
        let pieces = [piece(393, 0.0, 0.0)];
        assert!(floors(&pieces, tower)
            .iter()
            .any(|part| part.material == Material::Tarmac));
        assert!(holds(&pieces, tower)
            .iter()
            .any(|[low, high]| high[0] - low[0] > BARE_APRON));
    }
}
