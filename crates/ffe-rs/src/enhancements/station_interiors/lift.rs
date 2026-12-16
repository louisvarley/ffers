//! The lift: its cabin, the door at its far end, and the tunnel to space beyond it.
//!
//! In the object's units the cabin runs from z = -91,000 to the door at 92,000, and the
//! tunnel from there to 327,000, where its mouth stays open for the world to show, or
//! runs on to the station's outer door on the way out (`super::exit`).

use super::bay;
use super::exit::WayOut;
use super::kit::{scaled, Finish, Kit, Trim, Wall, CAST, DECK, PAINT, PLATE, STEEL};

pub(super) const FLOOR: f32 = -16_000.0;
pub(super) const CEILING: f32 = 42_000.0;
pub(super) const HALF: f32 = 41_000.0;
const BACK: f32 = -91_000.0;
const DOOR: f32 = 92_000.0;
pub(super) const MOUTH: f32 = 327_000.0;

/// The cross-section, round from the left end of the floor.
pub(super) const SECTION: [[f32; 2]; 8] = [
    [-35_000.0, FLOOR],
    [35_000.0, FLOOR],
    [HALF, FLOOR + 6_000.0],
    [HALF, CEILING - 7_000.0],
    [34_000.0, CEILING],
    [-34_000.0, CEILING],
    [-HALF, CEILING - 7_000.0],
    [-HALF, FLOOR + 6_000.0],
];

/// The section drawn in by `by` units on every side.
fn within(by: f32) -> [[f32; 2]; 8] {
    let middle = (FLOOR + CEILING) * 0.5;
    let half = (CEILING - FLOOR) * 0.5;
    SECTION.map(|[x, y]| {
        // Frames lie flush with the floor: nothing to step over.
        let high = if y == FLOOR {
            FLOOR + 150.0
        } else {
            middle + (y - middle) * (half - by) / half
        };
        [x * (HALF - by) / HALF, high]
    })
}

/// A rib round the shell at `z`.
pub(super) fn rib(kit: &mut Kit<'_>, z: f32) {
    let theme = kit.theme;
    kit.frame(
        &SECTION,
        &within(3_600.0),
        [z - 1_500.0, z + 1_500.0],
        theme.frame,
        CAST,
    );
}

/// A recessed ceiling fixture, with separate lenses held inside a dark tray.
pub(super) fn ceiling_light(kit: &mut Kit<'_>, z: f32) {
    kit.block(
        [-8_200.0, CEILING - 1_100.0, z - 4_900.0],
        [8_200.0, CEILING, z + 4_900.0],
        scaled(kit.theme.frame, 0.68),
        CAST,
    );
    for x in [-3_750.0, 3_750.0] {
        let y = CEILING - 1_180.0;
        kit.quad(
            [
                [x - 2_650.0, y, z - 3_400.0],
                [x + 2_650.0, y, z - 3_400.0],
                [x + 2_650.0, y, z + 3_400.0],
                [x - 2_650.0, y, z + 3_400.0],
            ],
            [0.94, 1.02, 1.13],
            Finish::Glow,
        );
    }
}

/// The shell between `near` and `far`: floor, slopes, walls and roof, then a rib at each
/// end of every bay with panels between them. `first` numbers the first bay, which sets
/// where the warning bands fall.
pub(super) fn shell(kit: &mut Kit<'_>, near: f32, far: f32, bays: usize, lit: bool, first: usize) {
    let theme = kit.theme;
    kit.hollow(&SECTION, 15_000.0);
    let length = (far - near) / bays as f32;
    for bay in 0..bays {
        let from = near + length * bay as f32;
        let to = from + length;
        for k in 0..SECTION.len() {
            let [a, b] = [SECTION[k], SECTION[(k + 1) % SECTION.len()]];
            let colour = match k {
                0 => theme.deck,
                4 => scaled(theme.wall, 0.8),
                _ => theme.wall,
            };
            kit.sheet(
                [
                    [a[0], a[1], from],
                    [b[0], b[1], from],
                    [b[0], b[1], to],
                    [a[0], a[1], to],
                ],
                // Fine enough across for the corners' shade and the lamps' pools.
                [5, 2],
                colour,
                if k == 0 { DECK } else { PLATE },
            );
        }
        // The pressure shell stays visible around the removable service panels.
        for side in [-1.0_f32, 1.0] {
            let wall = Wall {
                at: [side * HALF, FLOOR, from],
                across: [0.0, 0.0, 1.0],
                up: [0.0, 1.0, 0.0],
                out: [-side, 0.0, 0.0],
            };
            let edge = 3_200.0;
            let end = length - edge;
            let service_side = if (first + bay) % 2 == 0 { -1.0 } else { 1.0 };
            let cut = if side == service_side {
                edge + (end - edge) * 0.64
            } else {
                end
            };
            // Trim-sheet bands: a kick plate, the rails at waist height and a head band.
            kit.trim(wall, [edge, 600.0, end, 4_200.0], 500.0, Trim::RIBS);
            kit.trim(wall, [edge, 17_800.0, end, 19_000.0], 700.0, Trim::PIPES);
            kit.trim(wall, [edge, 44_300.0, end, 48_500.0], 700.0, Trim::VENTS);
            kit.panel(
                wall,
                [edge, 19_000.0, end, 44_000.0],
                650.0,
                500.0,
                scaled(theme.frame, 0.64),
                CAST,
            );
            kit.panel(
                wall,
                [edge + 900.0, 20_100.0, cut - 550.0, 42_900.0],
                1_250.0,
                500.0,
                scaled(theme.panel, 0.82),
                PAINT,
            );
            if side == service_side {
                kit.panel(
                    wall,
                    [cut + 350.0, 20_100.0, end - 900.0, 42_900.0],
                    1_050.0,
                    450.0,
                    scaled(theme.metal, 0.70),
                    STEEL,
                );
                for offset in [0.34, 0.63] {
                    let tab = cut + (end - cut) * offset;
                    kit.panel(
                        wall,
                        [tab - 450.0, 24_000.0, tab + 450.0, 28_000.0],
                        1_550.0,
                        220.0,
                        theme.frame,
                        CAST,
                    );
                }
            }
            kit.panel(
                wall,
                [edge, 7_500.0, end, 17_500.0],
                900.0,
                800.0,
                theme.frame,
                CAST,
            );
            if kit.style.vents > 0 {
                let size = 7_000.0;
                let at = wall.point(length / 2.0, 12_500.0 - size / 2.0, 1_200.0);
                bay::vent(kit, at, [0.0, 0.0, -side], [-side, 0.0, 0.0], size);
            }
            if side == service_side {
                kit.strip(
                    wall,
                    [edge + 1_600.0, 45_200.0, cut - 1_100.0, 46_050.0],
                    scaled(theme.accent, 0.72),
                );
            }
        }
        // Every third bay is marked with a warning band over the roof.
        if (first + bay) % 3 == 1 {
            for side in [-1.0_f32, 1.0] {
                let band = Wall {
                    at: [side * (HALF - 100.0), CEILING - 12_000.0, from],
                    across: [0.0, 0.0, 1.0],
                    up: [0.0, 1.0, 0.0],
                    out: [-side, 0.0, 0.0],
                };
                kit.stripes(band, [3_200.0, 0.0, length - 3_200.0, 3_000.0], 1_600.0);
            }
        }
        // The roof lamp and the guide lights in the floor.
        let middle = (from + to) * 0.5;
        ceiling_light(kit, middle);
        for x in [-24_000.0, 24_000.0] {
            kit.block(
                [x - 700.0, FLOOR, from + length * 0.2],
                [x + 700.0, FLOOR + 260.0, from + length * 0.8],
                theme.accent,
                Finish::Glow,
            );
            // Grating bars across the walkway outside the guide line.
            let (a, b) = (x * 1.12, x * 1.40);
            for bar in 0..7 {
                let z = from + length * (bar as f32 + 0.5) / 7.0;
                kit.block(
                    [a.min(b), FLOOR, z - 550.0],
                    [a.max(b), FLOOR + 600.0, z + 550.0],
                    theme.metal,
                    STEEL,
                );
            }
        }
        if lit && bay % 2 == 0 {
            kit.glow(
                [0.0, CEILING - 2_800.0, middle],
                64_000.0,
                [0.80, 0.87, 1.0],
            );
        }
    }
    // Ribs, and a handrail running through them.
    for k in 0..=bays {
        rib(kit, near + length * k as f32);
    }
    for x in [-HALF + 4_600.0, HALF - 4_600.0] {
        kit.tube(
            [x, -7_000.0, near],
            [x, -7_000.0, far],
            700.0,
            8,
            theme.metal,
        );
        kit.tube(
            [x * 0.985, CEILING - 10_500.0, near],
            [x * 0.985, CEILING - 10_500.0, far],
            1_500.0,
            10,
            scaled(theme.metal, 0.75),
        );
    }
}

/// The frame round a door, with warning stripes, standing `deep` toward `-z` of it.
pub(super) fn doorway(kit: &mut Kit<'_>, z: f32, deep: f32) {
    let theme = kit.theme;
    kit.frame(
        &SECTION,
        &within(4_200.0),
        [z - deep, z + 1_800.0],
        theme.frame,
        CAST,
    );
    // The guide rails sit inside the jamb and continue past the split in the leaves.
    for side in [-1.0_f32, 1.0] {
        let x = side * (HALF - 2_700.0);
        kit.block(
            [x - 620.0, FLOOR + 6_000.0, z - deep - 500.0],
            [x + 620.0, CEILING - 8_500.0, z - deep + 200.0],
            scaled(theme.frame, 0.52),
            CAST,
        );
        kit.block(
            [x - 180.0, FLOOR + 6_800.0, z - deep - 650.0],
            [x + 180.0, CEILING - 9_300.0, z - deep - 465.0],
            scaled(theme.metal, 0.77),
            STEEL,
        );
    }
    for face in [z - deep - 60.0, z + 1_860.0] {
        let sill = Wall {
            at: [-HALF + 7_000.0, FLOOR, face],
            across: [1.0, 0.0, 0.0],
            up: [0.0, 1.0, 0.0],
            out: [0.0, 0.0, -1.0],
        };
        kit.stripes(sill, [0.0, 300.0, (HALF - 7_000.0) * 2.0, 3_800.0], 0.0);
    }
}

/// The cabin and the door at its far end.
fn cabin_with(kit: &mut Kit<'_>, shut: f32) {
    let theme = kit.theme;
    shell(kit, BACK, DOOR, 8, true, 0);
    // The back wall: a sunken field of panels.
    let middle = [0.0, (FLOOR + CEILING) * 0.5];
    kit.frame(&SECTION, &[middle; 8], [BACK; 2], theme.wall, PLATE);
    let back = Wall {
        at: [-30_000.0, FLOOR, BACK],
        across: [1.0, 0.0, 0.0],
        up: [0.0, 1.0, 0.0],
        out: [0.0, 0.0, 1.0],
    };
    for i in 0..3 {
        let u = 20_200.0 * i as f32;
        kit.panel(
            back,
            [u, 5_000.0, u + 19_000.0, 24_000.0],
            1_500.0,
            1_200.0,
            theme.panel,
            PAINT,
        );
        kit.panel(
            back,
            [u + 1_500.0, 27_000.0, u + 17_500.0, 50_000.0],
            -900.0,
            900.0,
            theme.frame,
            CAST,
        );
    }
    doorway(kit, DOOR, 2_600.0);
    kit.glow(
        [0.0, 6_000.0, DOOR - 13_000.0],
        62_000.0,
        [0.40, 0.25, 0.11],
    );
    kit.door([-HALF, HALF], [FLOOR, CEILING], DOOR, shut);
}

/// The lift's inner door and cabin (the original's interior object).
pub(super) fn cabin(kit: &mut Kit<'_>) {
    let shut = kit.shut();
    cabin_with(kit, shut);
}

/// The cage: the cabin and, past its door, the tunnel to space. With a way out the tunnel
/// runs on to the station's outer door.
pub(super) fn cage(kit: &mut Kit<'_>, way_out: Option<WayOut>) {
    let theme = kit.theme;
    let shut = kit.shut();
    cabin_with(kit, shut);
    shell(kit, DOOR, MOUTH, 9, false, 0);
    for k in 0..5 {
        let z = DOOR + 24_000.0 + 50_000.0 * k as f32;
        kit.light([0.0, CEILING - 9_000.0, z], 105_000.0, 0.7);
    }
    if let Some(way) = way_out {
        super::exit::tunnel(kit, way);
        return;
    }
    // The mouth: a heavy striped collar.
    doorway(kit, MOUTH - 1_800.0, 6_000.0);
    kit.frame(
        &SECTION.map(|[x, y]| [x * 1.8, (y - 13_000.0) * 1.8 + 13_000.0]),
        &SECTION,
        [MOUTH; 2],
        theme.frame,
        PLATE,
    );
}
