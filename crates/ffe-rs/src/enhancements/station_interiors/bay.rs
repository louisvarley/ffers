//! The bay: a ribbed hall with a landing pad, pipes, roof trusses, stacked freight and a
//! gallery under two screens on the end wall.
//!
//! In the object's units the hall runs from z = -95,000, where the lift opens into it, to
//! the end wall at 100,000. Its floor is the lift's, and the cockpit's path is kept clear.

use super::kit::{scaled, Finish, Kit, Trim, Wall, CAST, DECK, PAINT, PLATE, STEEL};
use super::lift::{self, CEILING, FLOOR, HALF};
use super::style::{drawn, Goods, Shape};
use super::{effects, garden, signs};

pub(super) const NEAR: f32 = -95_000.0;
pub(super) const FAR: f32 = 100_000.0;
const BAYS: usize = 8;

/// Where the floor's slopes meet the walls.
const LOW: f32 = -5_000.0;

/// A hall's measures: half the width between its walls, where they turn into the roof,
/// half the flat of the roof and its height; and its cross-section, round from the left
/// end of the floor.
pub(super) struct Hull {
    pub wall: f32,
    pub shoulder: f32,
    pub roof: f32,
    pub top: f32,
    pub section: [[f32; 2]; 8],
}

const fn hull(floor: f32, wall: f32, shoulder: f32, roof: f32, top: f32) -> Hull {
    Hull {
        wall,
        shoulder,
        roof,
        top,
        section: [
            [-floor, FLOOR],
            [floor, FLOOR],
            [wall, LOW],
            [wall, shoulder],
            [roof, top],
            [-roof, top],
            [-wall, shoulder],
            [-wall, LOW],
        ],
    }
}

static HALL: Hull = hull(45_000.0, 62_000.0, 36_000.0, 46_000.0, 54_000.0);
static HANGAR: Hull = hull(59_000.0, 76_000.0, 30_000.0, 62_000.0, 46_000.0);
static VAULT: Hull = hull(45_000.0, 62_000.0, 20_000.0, 22_000.0, 62_000.0);
static TOWER: Hull = hull(45_000.0, 60_000.0, 52_000.0, 48_000.0, 68_000.0);
static COMPACT: Hull = hull(45_000.0, 58_000.0, 28_000.0, 40_000.0, 43_000.0);

impl Hull {
    pub(super) fn of(shape: Shape) -> &'static Self {
        match shape {
            Shape::Hall => &HALL,
            Shape::Hangar => &HANGAR,
            Shape::Vault => &VAULT,
            Shape::Tower => &TOWER,
            Shape::Compact => &COMPACT,
        }
    }

    /// Half the hall's width at a height above the floor's slopes.
    pub(super) fn half_at(&self, y: f32) -> f32 {
        let up = ((y - self.shoulder) / (self.top - self.shoulder)).clamp(0.0, 1.0);
        self.wall + (self.roof - self.wall) * up
    }

    /// The roof's height over a place across the hall.
    pub(super) fn height_at(&self, x: f32) -> f32 {
        let out = ((x.abs() - self.roof) / (self.wall - self.roof)).clamp(0.0, 1.0);
        self.top + (self.shoulder - self.top) * out
    }

    /// The section drawn in by about `by` units.
    fn within(&self, by: f32) -> [[f32; 2]; 8] {
        let middle = (FLOOR + self.top) * 0.5;
        let half = (self.top - FLOOR) * 0.5;
        self.section.map(|[x, y]| {
            // Ribs lie flush with the deck: nothing to hide the pad.
            let high = if y == FLOOR {
                FLOOR + 150.0
            } else {
                middle + (y - middle) * (half - by) / half
            };
            [x * (self.wall - by) / self.wall, high]
        })
    }
}

/// The length of one bay between ribs.
pub(super) const RIB: f32 = (FAR - NEAR) / BAYS as f32;

/// Where the roof's lamps hang, each its centre and half its size across and along.
pub(super) fn lamps(shape: Shape) -> Vec<([f32; 3], [f32; 2])> {
    let hull = Hull::of(shape);
    let (across, y, size): (&[f32], f32, [f32; 2]) = match shape {
        Shape::Hall | Shape::Tower => (&[-1.0, 1.0], hull.top - 10_700.0, [4_100.0, 2_600.0]),
        Shape::Hangar => (
            &[-2.2, -1.0, 1.0, 2.2],
            hull.top - 8_000.0,
            [3_300.0, 2_200.0],
        ),
        Shape::Vault => (&[0.0], hull.top - 15_000.0, [5_200.0, 3_200.0]),
        Shape::Compact => (&[-1.0, 1.0], hull.top - 3_200.0, [5_000.0, 3_600.0]),
    };
    let apart = match shape {
        Shape::Hangar => 20_000.0,
        Shape::Compact => 22_000.0,
        _ => hull.roof - 16_000.0,
    };
    (0..BAYS)
        .flat_map(|bay| {
            let z = NEAR + RIB * (bay as f32 + 0.5);
            across.iter().map(move |side| ([side * apart, y, z], size))
        })
        .collect()
}

pub(super) fn draw(kit: &mut Kit<'_>, alone: bool) {
    let hull = Hull::of(kit.style.shape);
    kit.hollow(&hull.section, 22_000.0);
    shell(kit);
    entrance(kit);
    pad(kit);
    pipes(kit);
    roof(kit);
    fittings(kit);
    freight(kit);
    end_wall(kit);
    signage(kit);
    garden::draw(kit);
    effects::marks(kit);
    if alone {
        // No lift object is drawn: stand its walls behind the doorway ourselves.
        let theme = kit.theme;
        let back = NEAR - 200_000.0;
        lift::shell(kit, back, NEAR - 2_000.0, 8, false, 0);
        kit.frame(
            &lift::SECTION,
            &[[0.0, 13_000.0]; 8],
            [back; 2],
            theme.wall,
            PLATE,
        );
        kit.light([0.0, 30_000.0, NEAR - 40_000.0], 100_000.0, 0.6);
    }
}

fn shell(kit: &mut Kit<'_>) {
    let theme = kit.theme;
    let hull = Hull::of(kit.style.shape);
    let length = RIB;
    // The walls' furniture is drawn for a wall 41 m high, and stretched to this one.
    let tall = (hull.shoulder - LOW) / 41_000.0;
    for bay in 0..BAYS {
        let from = NEAR + length * bay as f32;
        let to = from + length;
        for k in 0..hull.section.len() {
            let [a, b] = [hull.section[k], hull.section[(k + 1) % hull.section.len()]];
            let colour = match k {
                0 => theme.deck,
                4 => scaled(theme.wall, 0.7),
                _ => theme.wall,
            };
            kit.sheet(
                [
                    [a[0], a[1], from],
                    [b[0], b[1], from],
                    [b[0], b[1], to],
                    [a[0], a[1], to],
                ],
                if k == 0 { [8, 3] } else { [4, 3] },
                colour,
                if k == 0 { DECK } else { PLATE },
            );
        }
        for side in [-1.0_f32, 1.0] {
            let wall = Wall {
                at: [side * hull.wall, LOW, from],
                across: [0.0, 0.0, 1.0],
                up: [0.0, tall, 0.0],
                out: [-side, 0.0, 0.0],
            };
            let edge = 3_000.0;
            let wide = length - edge;
            // A deep upper panel, with a vent on it.
            kit.panel(
                wall,
                [edge, 19_000.0, wide, 39_000.0],
                2_200.0,
                1_500.0,
                theme.panel,
                PAINT,
            );
            if kit.style.vents > 0 {
                let size = (14_000.0 * tall).min(12_000.0);
                let mut at = wall.point(length / 2.0, 29_000.0, 2_500.0);
                at[1] -= size / 2.0;
                vent(kit, at, [0.0, 0.0, -side], [-side, 0.0, 0.0], size);
            }
            // Lockers along the foot of the wall.
            kit.panel(
                wall,
                [edge, 500.0, wide, 14_500.0],
                1_600.0,
                900.0,
                theme.frame,
                CAST,
            );
            let doors = Wall {
                at: wall.point(0.0, 0.0, 1_660.0),
                ..wall
            };
            let each = (wide - edge - 2_000.0) / 3.0;
            for locker in 0..3 {
                let u = edge + 1_000.0 + each * locker as f32;
                kit.panel(
                    doors,
                    [u + 400.0, 2_000.0, u + each - 400.0, 13_000.0],
                    600.0,
                    400.0,
                    theme.panel,
                    PAINT,
                );
            }
            kit.strip(
                wall,
                [edge + 1_500.0, 16_400.0, wide - 1_500.0, 17_400.0],
                theme.accent,
            );
            // Trim-sheet bands: a kick plate, a rail over the lockers and round the panel.
            kit.trim(wall, [edge, -2_800.0, wide, 500.0], 1_750.0, Trim::RIBS);
            kit.trim(wall, [edge, 14_500.0, wide, 16_300.0], 1_750.0, Trim::RAILS);
            kit.trim(wall, [edge, 19_000.0, wide, 23_500.0], 2_300.0, Trim::VENTS);
            kit.trim(
                wall,
                [edge, 34_500.0, wide, 39_000.0],
                2_300.0,
                Trim::PLATES,
            );
            kit.trim(wall, [edge, 39_600.0, wide, 41_000.0], 400.0, Trim::PIPES);
        }
    }
    // Ribs: a deep frame and a narrower flange standing on it.
    for rib in 0..=BAYS {
        let z = NEAR + length * rib as f32;
        kit.frame(
            &hull.section,
            &hull.within(3_400.0),
            [z - 1_900.0, z + 1_900.0],
            theme.frame,
            CAST,
        );
        kit.frame(
            &hull.within(3_400.0),
            &hull.within(5_200.0),
            [z - 700.0, z + 700.0],
            theme.metal,
            STEEL,
        );
        // Braced feet.
        for side in [-1.0_f32, 1.0] {
            kit.tube(
                [side * 44_000.0, FLOOR, z],
                [side * (hull.wall - 4_000.0), 13_000.0, z],
                1_300.0,
                8,
                theme.frame,
            );
            kit.block(
                [side * 44_000.0 - 2_600.0, FLOOR, z - 2_600.0],
                [side * 44_000.0 + 2_600.0, FLOOR + 1_800.0, z + 2_600.0],
                theme.metal,
                STEEL,
            );
        }
    }
}

/// The wall round the doorway the lift opens into.
fn entrance(kit: &mut Kit<'_>) {
    let theme = kit.theme;
    // The lift's section, point for point with the hall's.
    let hull = Hull::of(kit.style.shape);
    kit.frame(&hull.section, &lift::SECTION, [NEAR; 2], theme.wall, PLATE);
    kit.frame(
        &lift::SECTION,
        &lift::SECTION.map(|[x, y]| [x * 0.97, (y - 13_000.0) * 0.97 + 13_000.0]),
        [NEAR - 5_000.0, NEAR + 2_400.0],
        theme.frame,
        CAST,
    );
    let above = Wall {
        at: [-HALF * 0.7, CEILING + 1_500.0, NEAR + 100.0],
        across: [1.0, 0.0, 0.0],
        up: [0.0, 1.0, 0.0],
        out: [0.0, 0.0, 1.0],
    };
    kit.stripes(above, [0.0, 0.0, HALF * 1.4, 3_600.0], 0.0);
}

/// The landing pad: a low disc with lamps round it and its marks painted on.
fn pad(kit: &mut Kit<'_>) {
    let theme = kit.theme;
    let centre = [0.0_f32, 22_000.0];
    let at = |radius: f32, i: usize, y: f32| {
        let (sin, cos) = (i as f32 / 32.0 * std::f32::consts::TAU).sin_cos();
        [centre[0] + radius * cos, y, centre[1] + radius * sin]
    };
    let top = FLOOR + 1_100.0;
    for i in 0..32 {
        kit.quad(
            [
                at(34_000.0, i, FLOOR),
                at(34_000.0, i + 1, FLOOR),
                at(31_800.0, i + 1, top),
                at(31_800.0, i, top),
            ],
            theme.metal,
            STEEL,
        );
        for [inner, outer] in [[0.0, 13_000.0], [13_000.0, 26_000.0], [26_000.0, 31_800.0]] {
            let colour = if inner == 26_000.0 {
                theme.frame
            } else {
                scaled(theme.deck, 1.35)
            };
            kit.quad(
                [
                    at(inner, i, top),
                    at(outer, i, top),
                    at(outer, i + 1, top),
                    at(inner, i + 1, top),
                ],
                colour,
                DECK,
            );
        }
        if i % 2 == 0 {
            kit.quad(
                [
                    at(27_600.0, i, top + 80.0),
                    at(30_000.0, i, top + 80.0),
                    at(30_000.0, i + 1, top + 80.0),
                    at(27_600.0, i + 1, top + 80.0),
                ],
                theme.accent,
                Finish::Glow,
            );
        }
        // The ring of paint.
        kit.quad(
            [
                at(18_000.0, i, top + 60.0),
                at(20_200.0, i, top + 60.0),
                at(20_200.0, i + 1, top + 60.0),
                at(18_000.0, i + 1, top + 60.0),
            ],
            theme.warning,
            PAINT,
        );
    }
    // The letter in the middle.
    for [x0, z0, x1, z1] in [
        [-9_000.0, -10_000.0, -5_600.0, 10_000.0],
        [5_600.0, -10_000.0, 9_000.0, 10_000.0],
        [-5_600.0, -1_700.0, 5_600.0, 1_700.0],
    ] {
        kit.quad(
            [
                [x0, top + 100.0, centre[1] + z0],
                [x1, top + 100.0, centre[1] + z0],
                [x1, top + 100.0, centre[1] + z1],
                [x0, top + 100.0, centre[1] + z1],
            ],
            [0.72, 0.74, 0.76],
            PAINT,
        );
    }
    // A painted lane from the doorway to the pad.
    for k in 0..6 {
        let z = NEAR + 8_000.0 + 12_000.0 * k as f32;
        for x in [-17_000.0, 17_000.0] {
            kit.quad(
                [
                    [x - 900.0, FLOOR + 90.0, z],
                    [x + 900.0, FLOOR + 90.0, z],
                    [x + 900.0, FLOOR + 90.0, z + 7_000.0],
                    [x - 900.0, FLOOR + 90.0, z + 7_000.0],
                ],
                theme.warning,
                PAINT,
            );
        }
    }
}

/// A great pipe down one side, with flanges, and a bundle of smaller ones on the other.
fn pipes(kit: &mut Kit<'_>) {
    let theme = kit.theme;
    let hull = Hull::of(kit.style.shape);
    let x = -(hull.wall - 9_000.0).max(53_000.0);
    let y = -3_500.0;
    kit.tube(
        [x, y, NEAR],
        [x, y, FAR - 12_000.0],
        4_300.0,
        14,
        theme.metal,
    );
    kit.tube(
        [x, y, FAR - 12_000.0],
        [x - 7_000.0, y, FAR - 4_000.0],
        4_300.0,
        14,
        theme.metal,
    );
    for k in 0..16 {
        let z = NEAR + 12_000.0 * k as f32 + 5_000.0;
        kit.tube(
            [x, y, z - 800.0],
            [x, y, z + 800.0],
            5_100.0,
            14,
            theme.frame,
        );
        if k % 2 == 0 {
            kit.block(
                [x - 1_200.0, FLOOR, z + 2_400.0],
                [x + 1_200.0, y - 3_600.0, z + 4_800.0],
                theme.frame,
                CAST,
            );
        }
    }
    for (height, radius, tone) in [
        (25_000.0, 1_500.0, 1.0),
        (28_400.0, 1_000.0, 0.7),
        (30_800.0, 700.0, 0.55),
    ] {
        kit.tube(
            [hull.wall - 4_500.0, height - 10_000.0, NEAR],
            [hull.wall - 4_500.0, height - 10_000.0, FAR],
            radius,
            8,
            scaled(theme.metal, tone),
        );
    }
}

/// What holds up the lamps, by the hall's form, and the cable hung along one side.
fn roof(kit: &mut Kit<'_>) {
    let theme = kit.theme;
    let shape = kit.style.shape;
    let hull = Hull::of(shape);
    let top = hull.top;
    match shape {
        Shape::Hall | Shape::Tower => trusses(kit, hull),
        Shape::Hangar => {
            // A deep girder at every rib, and rails running the length between them.
            for rib in 0..=BAYS {
                let z = NEAR + RIB * rib as f32;
                kit.block(
                    [-hull.roof, top - 4_800.0, z - 800.0],
                    [hull.roof, top - 3_000.0, z + 800.0],
                    theme.frame,
                    CAST,
                );
                for k in -5..=5 {
                    let x = k as f32 * 11_000.0;
                    kit.tube([x, top - 3_000.0, z], [x, top, z], 420.0, 5, theme.metal);
                }
            }
            for x in [-32_000.0, 0.0, 32_000.0] {
                kit.tube(
                    [x, top - 5_400.0, NEAR],
                    [x, top - 5_400.0, FAR],
                    600.0,
                    6,
                    theme.metal,
                );
            }
        }
        Shape::Vault => {
            kit.tube(
                [0.0, top - 5_000.0, NEAR],
                [0.0, top - 5_000.0, FAR],
                1_700.0,
                10,
                theme.metal,
            );
            for (at, size) in lamps(shape) {
                // Each lamp hangs from the spine on a pair of rods.
                for dx in [-size[0] * 0.7, size[0] * 0.7] {
                    kit.tube(
                        [at[0] + dx, at[1] + 1_700.0, at[2]],
                        [0.0, top - 5_000.0, at[2]],
                        300.0,
                        5,
                        theme.frame,
                    );
                }
            }
            // Panels on the leaning walls, with a lit slot in each.
            for bay in 0..BAYS {
                let from = NEAR + RIB * bay as f32;
                for side in [-1.0_f32, 1.0] {
                    let rise = [hull.roof - hull.wall, top - hull.shoulder];
                    let long = rise[0].hypot(rise[1]);
                    let slope = Wall {
                        at: [side * hull.wall, hull.shoulder, from],
                        across: [0.0, 0.0, 1.0],
                        up: [side * rise[0] / long, rise[1] / long, 0.0],
                        out: [-side * rise[1] / long, rise[0] / long, 0.0],
                    };
                    kit.panel(
                        slope,
                        [3_500.0, 8_000.0, RIB - 3_500.0, long - 12_000.0],
                        1_400.0,
                        1_100.0,
                        theme.panel,
                        PAINT,
                    );
                    let face = Wall {
                        at: slope.point(0.0, 0.0, 1_460.0),
                        ..slope
                    };
                    kit.strip(
                        face,
                        [6_000.0, long * 0.45, RIB - 6_000.0, long * 0.45 + 800.0],
                        theme.accent,
                    );
                }
            }
        }
        Shape::Compact => {
            for x in [-10_000.0, 10_000.0, 33_000.0, -33_000.0] {
                kit.block(
                    [x - 2_600.0, top - 2_800.0, NEAR],
                    [x + 2_600.0, top, FAR],
                    theme.metal,
                    STEEL,
                );
                for k in 0..16 {
                    let z = NEAR + RIB * 0.5 * k as f32 + 3_000.0;
                    kit.block(
                        [x - 2_900.0, top - 3_100.0, z],
                        [x + 2_900.0, top, z + 900.0],
                        theme.frame,
                        CAST,
                    );
                }
            }
        }
    }
    let stuttering = effects::flickering(&kit.style);
    for (index, (at, [wide, long])) in lamps(shape).into_iter().enumerate() {
        let [x, y, z] = at;
        // A stuttering lamp is lit, when it is, over this dull lens.
        let lens = if stuttering.contains(&index) {
            [0.16, 0.18, 0.22]
        } else {
            [1.30, 1.36, 1.50]
        };
        // A hood with its lens underneath.
        kit.block(
            [x - wide - 900.0, y + 100.0, z - long - 800.0],
            [x + wide + 900.0, y + 1_800.0, z + long + 800.0],
            theme.frame,
            CAST,
        );
        kit.quad(
            [
                [x - wide, y, z - long],
                [x + wide, y, z - long],
                [x + wide, y, z + long],
                [x - wide, y, z + long],
            ],
            lens,
            Finish::Glow,
        );
    }
    for bay in (1..BAYS).step_by(2) {
        let middle = NEAR + RIB * (bay as f32 + 0.5);
        for x in [-24_000.0, 24_000.0] {
            kit.light([x, (top - 12_000.0).min(36_000.0), middle], 108_000.0, 0.68);
        }
    }
    // Cable slung from rib to rib.
    for bay in 0..BAYS {
        let from = NEAR + RIB * bay as f32;
        let sag = |t: f32| {
            let drop = 6_000.0 * 4.0 * t * (1.0 - t);
            [5_000.0 - hull.roof, top - 6_000.0 - drop, from + RIB * t]
        };
        for step in 0..6 {
            kit.tube(
                sag(step as f32 / 6.0),
                sag((step + 1) as f32 / 6.0),
                380.0,
                5,
                [0.07, 0.07, 0.08],
            );
        }
    }
}

/// Two braced beams running the length of the roof.
fn trusses(kit: &mut Kit<'_>, hull: &Hull) {
    let theme = kit.theme;
    let beam = hull.top - 8_000.0;
    let high = hull.top - 2_000.0;
    let apart = hull.roof - 16_000.0;
    for x in [-apart, apart] {
        kit.tube([x, beam, NEAR], [x, beam, FAR], 1_000.0, 8, theme.frame);
        kit.tube([x, high, NEAR], [x, high, FAR], 700.0, 6, theme.frame);
    }
    for bay in 0..BAYS {
        let from = NEAR + RIB * bay as f32;
        let middle = from + RIB * 0.5;
        for x in [-apart, apart] {
            for [za, zb] in [[from, middle], [middle, from + RIB]] {
                kit.tube([x, beam, za], [x, high, zb], 420.0, 5, theme.metal);
                kit.tube([x, high, za], [x, beam, zb], 420.0, 5, theme.metal);
            }
        }
        kit.tube(
            [-apart, high, from],
            [apart, high, from],
            600.0,
            6,
            theme.frame,
        );
    }
}

/// What only some forms have: the hangar's crane and the tower's walkways.
fn fittings(kit: &mut Kit<'_>) {
    let theme = kit.theme;
    let hull = Hull::of(kit.style.shape);
    match kit.style.shape {
        Shape::Hangar => {
            let (y, z) = (hull.top - 12_000.0, NEAR + RIB * 5.5);
            kit.block(
                [-hull.wall, y, z - 1_600.0],
                [hull.wall, y + 2_600.0, z + 1_600.0],
                theme.frame,
                CAST,
            );
            let face = Wall {
                at: [-hull.wall, y, z - 1_650.0],
                across: [1.0, 0.0, 0.0],
                up: [0.0, 1.0, 0.0],
                out: [0.0, 0.0, -1.0],
            };
            kit.stripes(
                face,
                [12_000.0, 500.0, hull.wall * 2.0 - 12_000.0, 2_100.0],
                0.0,
            );
            // The trolley, its cable and the hook.
            let x = -34_000.0;
            kit.block(
                [x - 3_000.0, y - 1_800.0, z - 2_200.0],
                [x + 3_000.0, y, z + 2_200.0],
                theme.metal,
                STEEL,
            );
            kit.tube(
                [x, y - 1_800.0, z],
                [x, y - 8_000.0, z],
                250.0,
                5,
                theme.metal,
            );
            kit.block(
                [x - 900.0, y - 9_800.0, z - 900.0],
                [x + 900.0, y - 8_000.0, z + 900.0],
                theme.warning,
                PAINT,
            );
        }
        Shape::Tower => {
            let y = 27_000.0;
            for side in [-1.0_f32, 1.0] {
                let [outer, inner] = [side * hull.wall, side * (hull.wall - 8_000.0)];
                kit.block(
                    [outer.min(inner), y, NEAR],
                    [outer.max(inner), y + 900.0, FAR],
                    theme.metal,
                    STEEL,
                );
                for height in [y + 3_000.0, y + 5_000.0] {
                    kit.tube(
                        [inner, height, NEAR],
                        [inner, height, FAR],
                        320.0,
                        6,
                        theme.metal,
                    );
                }
                for k in 0..=32 {
                    let z = NEAR + RIB * 0.25 * k as f32;
                    kit.tube(
                        [inner, y + 900.0, z],
                        [inner, y + 5_000.0, z],
                        240.0,
                        5,
                        theme.metal,
                    );
                    if k % 4 == 2 {
                        kit.tube(
                            [inner, y, z],
                            [outer, y - 6_000.0, z],
                            500.0,
                            6,
                            theme.frame,
                        );
                    }
                }
                kit.glow(
                    [side * (hull.wall - 6_000.0), y - 4_000.0, 20_000.0],
                    40_000.0,
                    scaled(theme.accent, 0.4),
                );
            }
        }
        _ => {}
    }
}

/// A freight box with strengthened edges.
fn crate_box(kit: &mut Kit<'_>, low: [f32; 3], size: [f32; 3], colour: [f32; 3]) {
    let high: [f32; 3] = std::array::from_fn(|k| low[k] + size[k]);
    kit.block(low, high, colour, PAINT);
    let edge = scaled(colour, 0.55);
    let rim = 700.0;
    for x in [low[0], high[0]] {
        for z in [low[2], high[2]] {
            kit.block(
                [x - rim, low[1], z - rim],
                [x + rim, high[1] + rim, z + rim],
                edge,
                PAINT,
            );
        }
        kit.block(
            [x - rim, high[1] - rim, low[2]],
            [x + rim, high[1] + rim, high[2]],
            edge,
            PAINT,
        );
    }
    for z in [low[2], high[2]] {
        kit.block(
            [low[0], high[1] - rim, z - rim],
            [high[0], high[1] + rim, z + rim],
            edge,
            PAINT,
        );
    }
}

/// Where freight stands round the deck: the middle of each lot, clear of the pad.
const LOTS: [[f32; 2]; 10] = [
    [38_000.0, -52_000.0],
    [38_500.0, -35_000.0],
    [-38_000.0, -24_000.0],
    [-38_500.0, -10_000.0],
    [38_500.0, 56_000.0],
    [38_000.0, 70_000.0],
    [38_500.0, 84_000.0],
    [-38_000.0, 53_000.0],
    [-38_500.0, 68_000.0],
    [-38_000.0, 82_000.0],
];

/// Each model's width on the deck, so that they keep their sizes beside one another.
fn breadth(name: &str) -> f32 {
    match name {
        "container-white" => 8_600.0,
        "crate-bronze" => 5_600.0,
        "drum" => 3_200.0,
        _ => 4_600.0,
    }
}

/// One thing set down in a lot: its model, its place from the lot's middle, how far it
/// is turned, and whether it stands on the one before it.
type Set = (&'static str, f32, f32, f32, bool);

/// The ways a lot is filled, as dockers leave freight: long loads square to the deck,
/// stacks a little out of true, drums in a huddle.
const ARRANGEMENTS: [&[Set]; 6] = [
    &[
        ("container-white", 0.0, 0.0, 90.0, false),
        ("crate-steel", -600.0, -7_200.0, 8.0, false),
        ("crate-blue", -500.0, -7_100.0, -12.0, true),
    ],
    &[
        ("crate-bronze", 0.0, -3_100.0, 4.0, false),
        ("crate-bronze", 300.0, 3_000.0, -7.0, false),
        ("crate-steel", 100.0, 2_700.0, 17.0, true),
    ],
    &[
        ("drum", -1_700.0, -1_700.0, 0.0, false),
        ("drum", 1_700.0, -1_500.0, 40.0, false),
        ("drum", -1_300.0, 1_800.0, 75.0, false),
        ("drum", 2_100.0, 2_000.0, 15.0, false),
        ("crate-blue", -200.0, 6_200.0, 24.0, false),
    ],
    &[
        ("crate-steel", -200.0, -2_500.0, -3.0, false),
        ("crate-steel", -100.0, -2_500.0, 6.0, true),
        ("crate-blue", 200.0, 2_500.0, 2.0, false),
        ("crate-steel", -2_000.0, 7_300.0, 33.0, false),
    ],
    &[
        ("container-white", 800.0, -1_000.0, 78.0, false),
        ("drum", -3_900.0, 4_800.0, 0.0, false),
        ("drum", -900.0, 6_100.0, 55.0, false),
    ],
    &[
        ("crate-blue", 0.0, -3_800.0, 14.0, false),
        ("crate-bronze", -300.0, 1_800.0, -4.0, false),
        ("crate-blue", -300.0, 1_800.0, 11.0, true),
    ],
];

/// The bought boxes and containers, where there are any: as many of the lots filled as
/// the station is busy, each in an arrangement leaning to the kind of thing it trades in.
fn stowed(kit: &mut Kit<'_>) -> bool {
    if kit.cargo.is_none() {
        return false;
    }
    let style = kit.style;
    let favoured: &[usize] = match style.goods {
        Goods::Mixed => &[0, 1, 2, 3, 4, 5],
        Goods::Rough => &[2, 1, 3],
        Goods::Fine => &[0, 5, 3],
        Goods::Arms => &[1, 4, 2],
    };
    for (lot, [x, z]) in LOTS.into_iter().enumerate() {
        let lot = lot as u32;
        if drawn(style.seed, 100 + lot) % 4 > u32::from(style.stock) {
            continue;
        }
        let roll = drawn(style.seed, 200 + lot) as usize;
        let arrangement = if roll % 4 == 0 {
            (roll / 4) % ARRANGEMENTS.len()
        } else {
            favoured[(roll / 4) % favoured.len()]
        };
        // Those on the far side are set down the other way about.
        let side = if x < 0.0 { -1.0 } else { 1.0 };
        let mut top = FLOOR;
        for (place, &(name, dx, dz, yaw, stacked)) in ARRANGEMENTS[arrangement].iter().enumerate() {
            let shake = drawn(style.seed, 300 + lot * 8 + place as u32) % 13;
            let foot = if stacked { top } else { FLOOR };
            let at = [x + side * dx, foot, z + dz];
            let turn = side * yaw + shake as f32 - 6.0;
            top = foot + kit.stow(name, at, breadth(name), turn).unwrap_or(0.0);
        }
    }
    true
}

/// The freight the game builds itself, where there are no models.
fn freight(kit: &mut Kit<'_>) {
    let theme = kit.theme;
    let colours = [
        scaled(theme.warning, 0.62),
        [0.16, 0.30, 0.40],
        [0.38, 0.17, 0.12],
        theme.frame,
    ];
    // Stacks to the right of the pad and in the far corners.
    let boxes: &[([f32; 3], [f32; 3], usize)] = &[
        (
            [39_000.0, FLOOR, -52_000.0],
            [10_000.0, 9_000.0, 14_000.0],
            1,
        ),
        ([39_500.0, FLOOR, -36_000.0], [9_000.0, 9_000.0, 9_000.0], 0),
        (
            [40_000.0, FLOOR + 9_000.0, -49_000.0],
            [8_000.0, 7_000.0, 9_000.0],
            3,
        ),
        (
            [38_000.0, FLOOR, 56_000.0],
            [11_000.0, 8_000.0, 11_000.0],
            2,
        ),
        (
            [39_000.0, FLOOR + 8_000.0, 58_000.0],
            [9_000.0, 7_000.0, 8_000.0],
            1,
        ),
        (
            [38_500.0, FLOOR, 70_000.0],
            [10_000.0, 10_000.0, 16_000.0],
            3,
        ),
        (
            [-44_000.0, FLOOR, 66_000.0],
            [9_000.0, 8_000.0, 10_000.0],
            0,
        ),
        (
            [-43_000.0, FLOOR, 79_000.0],
            [11_000.0, 11_000.0, 11_000.0],
            2,
        ),
    ];
    if !stowed(kit) {
        for &(low, size, colour) in boxes {
            crate_box(kit, low, size, colours[colour]);
        }
    }
    // Drums standing by the left wall, where things are not kept in sealed cases.
    let drums: &[(f32, f32)] = &[
        (-43_000.0, -56_000.0),
        (-39_500.0, -49_000.0),
        (-43_500.0, -43_000.0),
    ];
    let shown = if kit.style.goods == Goods::Fine {
        0
    } else {
        drums.len().min(usize::from(kit.style.stock) + 1)
    };
    for &(x, z) in &drums[..shown] {
        kit.tube(
            [x, FLOOR, z],
            [x, FLOOR + 8_000.0, z],
            2_800.0,
            12,
            colours[1],
        );
        for y in [FLOOR + 2_200.0, FLOOR + 5_800.0, FLOOR + 7_800.0] {
            kit.tube([x, y, z], [x, y + 500.0, z], 3_050.0, 12, theme.metal);
        }
    }
}

/// The light of the lamps over the screens: warmer than the room's.
const WARM: [f32; 3] = [1.55, 1.27, 0.86];

/// The lamp over the screen centred on `x`: a bar held out from the wall on two arms,
/// shining down and out over the frame.
fn screen_lamp(kit: &mut Kit<'_>, x: f32, top: f32) {
    let theme = kit.theme;
    let (low, high, back, front) = (top + 1_700.0, top + 2_900.0, FAR - 4_900.0, FAR - 6_900.0);
    for arm in [-11_000.0, 11_000.0] {
        let x = x + arm;
        kit.tube(
            [x, low + 2_200.0, FAR],
            [x, low + 800.0, back],
            360.0,
            6,
            theme.metal,
        );
    }
    kit.block(
        [x - 14_500.0, low, front],
        [x + 14_500.0, high, back],
        theme.frame,
        CAST,
    );
    for end in [-1.0_f32, 1.0] {
        let at = x + end * 14_900.0;
        kit.block(
            [at - 400.0, low - 250.0, front - 150.0],
            [at + 400.0, high + 150.0, back + 150.0],
            theme.metal,
            STEEL,
        );
    }
    // The lens underneath, and a slit of it along the front.
    kit.lens(
        [
            [x - 14_000.0, low - 60.0, front + 250.0],
            [x + 14_000.0, low - 60.0, front + 250.0],
            [x + 14_000.0, low - 60.0, back - 250.0],
            [x - 14_000.0, low - 60.0, back - 250.0],
        ],
        WARM,
    );
    kit.lens(
        [
            [x - 14_000.0, low + 80.0, front - 60.0],
            [x + 14_000.0, low + 80.0, front - 60.0],
            [x + 14_000.0, low + 520.0, front - 60.0],
            [x - 14_000.0, low + 520.0, front - 60.0],
        ],
        WARM,
    );
    // The beam it throws down the front of the frame, and the glow round the slit.
    kit.beam(
        [[x - 14_000.0, low, front], [x + 14_000.0, low, front]],
        [
            [x - 17_500.0, low - 4_300.0, front + 1_400.0],
            [x + 17_500.0, low - 4_300.0, front + 1_400.0],
        ],
        WARM,
        0.17,
    );
    kit.beam(
        [
            [x - 14_000.0, low + 520.0, front - 80.0],
            [x + 14_000.0, low + 520.0, front - 80.0],
        ],
        [
            [x - 14_600.0, high + 1_100.0, front - 80.0],
            [x + 14_600.0, high + 1_100.0, front - 80.0],
        ],
        WARM,
        0.22,
    );
    kit.glow(
        [x, low - 2_100.0, FAR - 8_000.0],
        24_000.0,
        scaled(WARM, 0.46),
    );
}

/// The bought surround of the screen centred on `x`, with its picture. `false` where the
/// station has none, or its screens nothing to show.
fn surround(kit: &mut Kit<'_>, x: f32, index: usize, size: f32, foot: f32) -> bool {
    let Some((cargo, first)) = kit.cargo.filter(|_| kit.style.boards && kit.live) else {
        return false;
    };
    let Some(model) = cargo.get("board") else {
        return false;
    };
    let (wide, high) = (36_200.0 * size, 18_200.0 * size);
    // The model's opening, in its own units, and how deep the model is made.
    let scale = [wide / 5.629, high / 3.15, 5_000.0];
    let middle = [x, foot + 11_000.0 * size, FAR - 5_650.0];
    // The frame is as much above its opening as below, so its middle is the opening's.
    // Behind the frame's face, 0.087 in from its front, are the turning slats of a
    // paper billboard: the picture stands just before them.
    let up = (model.low[1] + model.high[1]) / 2.0;
    let plane = model.high[2] - 0.055;
    kit.mounted(model, first, 0.42, |at| {
        [
            middle[0] + at[0] * scale[0],
            middle[1] + (at[1] - up) * scale[1],
            middle[2] - (at[2] - plane) * scale[2],
        ]
    });
    let corner = |u: f32, v: f32| [x + wide * u, middle[1] + high * v, middle[2]];
    kit.picture(
        index,
        [
            corner(-0.5, -0.5),
            corner(0.5, -0.5),
            corner(0.5, 0.5),
            corner(-0.5, 0.5),
        ],
    );
    true
}

/// A screen in a deep frame: the station's picture, or a plain page without one.
fn screen(kit: &mut Kit<'_>, x: f32, index: usize, size: f32, foot: f32) {
    let theme = kit.theme;
    if surround(kit, x, index, size, foot) {
        return;
    }
    let wall = Wall {
        at: [x - 20_000.0 * size, foot, FAR],
        across: [size, 0.0, 0.0],
        up: [0.0, size, 0.0],
        out: [0.0, 0.0, -1.0],
    };
    kit.panel(
        wall,
        [0.0, 0.0, 40_000.0, 22_000.0],
        3_200.0,
        900.0,
        theme.frame,
        CAST,
    );
    let face = Wall {
        at: wall.point(0.0, 0.0, 3_260.0),
        ..wall
    };
    let glass = |kit: &mut Kit<'_>, [u0, v0, u1, v1]: [f32; 4], lift: f32, colour: [f32; 3]| {
        kit.quad(
            [
                face.point(u0, v0, lift),
                face.point(u1, v0, lift),
                face.point(u1, v1, lift),
                face.point(u0, v1, lift),
            ],
            colour,
            Finish::Glow,
        );
    };
    screen_lamp(kit, x, foot + 22_000.0 * size);
    if kit.live {
        kit.picture(
            index,
            [
                face.point(1_900.0, 1_900.0, 0.0),
                face.point(38_100.0, 1_900.0, 0.0),
                face.point(38_100.0, 20_100.0, 0.0),
                face.point(1_900.0, 20_100.0, 0.0),
            ],
        );
        return;
    }
    glass(
        kit,
        [1_900.0, 1_900.0, 38_100.0, 20_100.0],
        0.0,
        [0.025, 0.07, 0.13],
    );
    glass(
        kit,
        [3_200.0, 17_200.0, 36_800.0, 18_400.0],
        60.0,
        theme.accent,
    );
    for (v, wide) in [
        (12_600.0, 26_000.0),
        (9_800.0, 19_000.0),
        (7_000.0, 23_000.0),
    ] {
        glass(
            kit,
            [3_200.0, v, 3_200.0 + wide, v + 1_100.0],
            60.0,
            [0.09, 0.28, 0.46],
        );
    }
    glass(
        kit,
        [3_200.0, 3_200.0, 12_000.0, 4_400.0],
        60.0,
        theme.warning,
    );
}

/// A flat sign facing the way in, its middle at `x` and `z` and its foot at `y`.
fn facing(x: f32, y: f32, z: f32, [wide, high]: [f32; 2]) -> [[f32; 3]; 4] {
    [
        [x - wide * 0.5, y, z],
        [x + wide * 0.5, y, z],
        [x + wide * 0.5, y + high, z],
        [x - wide * 0.5, y + high, z],
    ]
}

/// A banner on a rod, hanging in folds, from `top` down, its middle at `x`.
fn banner(kit: &mut Kit<'_>, x: f32, top: f32, z: f32) {
    let theme = kit.theme;
    let (wide, high) = (8_000.0, 25_000.0);
    const FOLDS: u32 = 6;
    let [left, from, right, to] = signs::BANNER;
    for k in 0..FOLDS {
        let [a, b] = [k, k + 1].map(|k| k as f32 / FOLDS as f32);
        let fold = |t: f32| z + 520.0 * (t * std::f32::consts::TAU * 1.5).sin();
        let strip = (right - left) as f32 / FOLDS as f32;
        let area = [
            left + (strip * k as f32) as u32,
            from,
            left + (strip * (k + 1) as f32) as u32,
            to,
        ];
        let at = |s: f32, y: f32| [x + wide * (s - 0.5), y, fold(s)];
        kit.sign(
            area,
            [at(a, top - high), at(b, top - high), at(b, top), at(a, top)],
            false,
            false,
        );
    }
    let end = wide * 0.5 + 700.0;
    for y in [top + 200.0, top - high - 200.0] {
        kit.tube([x - end, y, z], [x + end, y, z], 330.0, 6, theme.metal);
    }
}

/// The station's name over the screens, its banners, hanging signs and sprayed paint.
fn signage(kit: &mut Kit<'_>) {
    if kit.signs.is_none() {
        return;
    }
    let theme = kit.theme;
    let style = kit.style;
    let hull = Hull::of(style.shape);
    // The notice on the gallery's rail.
    kit.sign(
        signs::NOTICE,
        facing(0.0, -5_100.0, FAR - 10_600.0, [11_800.0, 4_400.0]),
        true,
        false,
    );
    // Banners before the third and fifth ribs from the way in.
    let top = (hull.shoulder + 8_000.0).min(hull.top - 7_000.0);
    let x = hull.half_at(top) - 8_000.0;
    for pair in 0..style.banners {
        let z = NEAR + RIB * (3.0 + 2.0 * f32::from(pair)) - 2_600.0;
        for side in [-1.0_f32, 1.0] {
            banner(kit, side * x, top, z);
            kit.tube(
                [side * x, top + 200.0, z],
                [side * (x + 8_000.0), top + 200.0, z + 2_000.0],
                280.0,
                5,
                theme.frame,
            );
        }
    }
    // The bay's number and a warning, hung from the second rib.
    // The warning hangs on either side, as the station's seed has it.
    let z = NEAR + RIB * 2.0 - 2_400.0;
    let caution = signs::caution_side(style.seed);
    for (side, area, size) in [
        (-caution, signs::BAY_NUMBER, [8_600.0, 8_600.0]),
        (caution, signs::CAUTION, [14_400.0, 5_400.0]),
    ] {
        let x = side * 40_000.0;
        let y = 24_000.0;
        kit.sign(area, facing(x, y, z, size), false, false);
        for dx in [-size[0] * 0.4, size[0] * 0.4] {
            kit.tube(
                [x + dx, y + size[1], z],
                [x + dx, hull.height_at(x + dx), z],
                180.0,
                4,
                theme.metal,
            );
        }
    }
    if !style.graffiti {
        return;
    }
    let [first, second] = signs::TAGS;
    // Sheets hung where banners would be, sprayed across.
    for (side, area, rib) in [(-1.0_f32, first, 3.0), (1.0, second, 4.0)] {
        let size = [16_000.0, 4_600.0];
        let y = top - 28_000.0;
        let x = side * (hull.half_at(top) - 11_000.0);
        let z = NEAR + RIB * rib - 2_600.0;
        kit.quad(
            facing(x, y - 500.0, z + 80.0, [size[0] + 900.0, size[1] + 1_000.0]),
            [0.23, 0.22, 0.20],
            PAINT,
        );
        kit.sign(area, facing(x, y, z, size), false, true);
        for dx in [-size[0] * 0.48, size[0] * 0.48] {
            kit.tube(
                [x + dx, y + size[1], z],
                [x + dx, hull.height_at(x + dx), z],
                160.0,
                4,
                theme.metal,
            );
        }
    }
    // And across the lockers of both walls.
    for (side, area, bay) in [(-1.0_f32, second, 5), (1.0, first, 4)] {
        let from = NEAR + RIB * bay as f32 + 1_000.0;
        let (near, far) = (from, from + 22_000.0);
        // Read from inside: left to right runs away on the left wall, back on the right.
        let [a, b] = if side < 0.0 { [near, far] } else { [far, near] };
        let x = side * (hull.wall - 2_600.0);
        kit.sign(
            area,
            [
                [x, -2_500.0, a],
                [x, -2_500.0, b],
                [x, 3_500.0, b],
                [x, 3_500.0, a],
            ],
            false,
            true,
        );
    }
}

/// One vent `size` square, the middle of its foot at `at`: `across` runs along its wall
/// and `out` from it. The bought one; without its art, a louvred panel.
pub(super) fn vent(kit: &mut Kit<'_>, at: [f32; 3], across: [f32; 3], out: [f32; 3], size: f32) {
    let model = kit
        .cargo
        .and_then(|(cargo, first)| Some((cargo.get("vent")?, first)));
    if let Some((model, first)) = model {
        // The art may face along its x or its z: its width is the wider of the two, the
        // other is its depth, and its back sits on the wall.
        let [wide, _, deep] = model.size();
        let sideways = wide < deep;
        let scale = size / wide.max(deep).max(1.0e-6);
        let back = model.low[if sideways { 0 } else { 2 }];
        // Dimmed on the end wall, which the lamps light head on.
        let tone = if out[2] != 0.0 { 0.34 } else { 0.62 };
        kit.mounted(model, first, tone, |p| {
            let (along, proud) = if sideways {
                (-p[2], p[0] - back)
            } else {
                (p[0], p[2] - back)
            };
            let mut to: [f32; 3] =
                std::array::from_fn(|i| at[i] + (across[i] * along + out[i] * proud) * scale);
            to[1] += p[1] * scale;
            to
        });
        return;
    }
    let theme = kit.theme;
    let wall = Wall {
        at: std::array::from_fn(|i| at[i] - across[i] * size / 2.0),
        across,
        up: [0.0, 1.0, 0.0],
        out,
    };
    let dark = scaled(theme.frame, 0.45);
    kit.panel(wall, [0.0, 0.0, size, size], 300.0, 250.0, dark, CAST);
    for slat in 0..4 {
        let v = size * (0.14 + 0.21 * slat as f32);
        let area = [size * 0.12, v, size * 0.88, v + size * 0.09];
        kit.panel(wall, area, 600.0, 150.0, theme.metal, STEEL);
    }
}

/// The end wall: columns, the screens, and a railed gallery with a control room below.
fn end_wall(kit: &mut Kit<'_>) {
    let theme = kit.theme;
    let hull = Hull::of(kit.style.shape);
    kit.frame(
        &hull.section,
        &[[0.0, 19_000.0]; 8],
        [FAR; 2],
        theme.wall,
        PLATE,
    );
    // With one screen it takes the middle, and its column with it.
    let single = kit.style.screens < 2;
    let outer: &[f32] = if hull.wall > 70_000.0 {
        &[-67_000.0, 67_000.0]
    } else {
        &[]
    };
    for &x in [-53_000.0, -45_000.0, 0.0, 45_000.0, 53_000.0]
        .iter()
        .chain(outer)
    {
        if single && x == 0.0 {
            continue;
        }
        // Each column stops under the roof where it stands.
        let high = (hull.height_at(f32::abs(x) + 2_000.0) - 500.0).min(40_000.0);
        kit.block(
            [x - 2_000.0, FLOOR, FAR - 3_600.0],
            [x + 2_000.0, high, FAR],
            theme.frame,
            CAST,
        );
        let column = Wall {
            at: [x, 0.0, FAR - 3_600.0],
            across: [1.0, 0.0, 0.0],
            up: [0.0, 1.0, 0.0],
            out: [0.0, 0.0, -1.0],
        };
        kit.strip(
            column,
            [-850.0, 4_000.0, 850.0, high - 4_000.0],
            theme.accent,
        );
    }
    let face = Wall {
        at: [0.0, 0.0, FAR],
        across: [1.0, 0.0, 0.0],
        up: [0.0, 1.0, 0.0],
        out: [0.0, 0.0, -1.0],
    };
    let half = hull.wall - 4_000.0;
    kit.trim(face, [-half, 27_000.0, half, 30_500.0], 700.0, Trim::TRUSS);
    kit.trim(
        face,
        [-half, -10_500.0, half, -6_500.0],
        700.0,
        Trim::PLATES,
    );
    // Warm fittings mark the screen wall, while the gallery has its own cooler task lights.
    for x in [-49_000.0, 0.0, 49_000.0] {
        kit.glow(
            [x, 12_000.0, FAR - 8_500.0],
            34_000.0,
            scaled(theme.accent, 0.43),
        );
    }
    if single {
        screen(kit, 0.0, 0, 1.3, 0.0);
    } else {
        screen(kit, -22_500.0, 0, 1.0, 3_000.0);
        screen(kit, 22_500.0, 1, 1.0, 3_000.0);
    }
    // A row of vents high above them, half each side of the middle column.
    let count = kit.style.vents;
    for k in 0..count / 2 {
        let x = 22_500.0 + 9_400.0 * (f32::from(k) - f32::from(count / 2 - 1) / 2.0);
        for side in [-1.0, 1.0] {
            let at = [side * x, 31_200.0, FAR - 600.0];
            vent(kit, at, [1.0, 0.0, 0.0], [0.0, 0.0, -1.0], 7_000.0);
        }
    }
    // The gallery.
    let (deck, front) = (-5_200.0, FAR - 10_000.0);
    let end = hull.wall - 12_000.0;
    kit.block(
        [-end, deck, front],
        [end, deck + 1_400.0, FAR],
        theme.metal,
        STEEL,
    );
    for k in 0..=20 {
        let x = -end + end * 0.1 * k as f32;
        kit.tube(
            [x, deck + 1_400.0, front],
            [x, deck + 5_600.0, front],
            280.0,
            5,
            theme.metal,
        );
    }
    for height in [deck + 3_400.0, deck + 5_600.0] {
        kit.tube(
            [-end, height, front],
            [end, height, front],
            380.0,
            6,
            theme.metal,
        );
    }
    // Brackets carry the gallery into the wall. Short task lights sit behind its front edge.
    for x in [-26_000.0, 26_000.0] {
        kit.block(
            [x - 1_100.0, deck - 2_400.0, front + 800.0],
            [x + 1_100.0, deck, FAR - 200.0],
            scaled(theme.frame, 0.63),
            CAST,
        );
    }
    for x in [-16_500.0, 16_500.0] {
        let light = Wall {
            at: [x, deck - 60.0, front + 2_100.0],
            across: [1.0, 0.0, 0.0],
            up: [0.0, 0.0, 1.0],
            out: [0.0, -1.0, 0.0],
        };
        kit.strip(light, [-3_000.0, 0.0, 3_000.0, 560.0], [0.76, 0.85, 1.0]);
        kit.glow(
            [x, deck - 1_900.0, front + 2_000.0],
            20_000.0,
            [0.26, 0.32, 0.39],
        );
    }
    // The plant room under it, with its vents in a row.
    let room = Wall {
        at: [-30_000.0, FLOOR, FAR - 4_000.0],
        across: [1.0, 0.0, 0.0],
        up: [0.0, 1.0, 0.0],
        out: [0.0, 0.0, -1.0],
    };
    kit.panel(
        room,
        [0.0, 0.0, 60_000.0, 10_800.0],
        2_600.0,
        900.0,
        theme.frame,
        CAST,
    );
    let face = Wall {
        at: room.point(0.0, 0.0, 2_660.0),
        ..room
    };
    let apart = 55_200.0 / f32::from(count.max(1));
    for k in 0..count {
        let x = apart * (f32::from(k) - f32::from(count - 1) / 2.0);
        let size = (apart - 900.0).min(6_200.0);
        let at = [x, FLOOR + 3_500.0, FAR - 6_960.0];
        vent(kit, at, [1.0, 0.0, 0.0], [0.0, 0.0, -1.0], size);
    }
    kit.stripes(face, [1_000.0, 900.0, 59_000.0, 2_600.0], 0.0);
    kit.light([-24_000.0, 30_000.0, FAR - 26_000.0], 80_000.0, 0.17);
    kit.light([24_000.0, 30_000.0, FAR - 26_000.0], 80_000.0, 0.17);
}
