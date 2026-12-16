//! What a starport's landing places hold. The original puts a port's docking bays
//! on a ring round it (F650); the port's own model often draws nothing there,
//! so each bay is given a proper landing place: an apron with the marked pad
//! the ship sits on, lamps at its corners, numbered landing decks beside it
//! for the craft waiting their turn, and a row of hangars behind.
//!
//! The port itself now draws its pads and aprons ([`crate::port_plan`] and the
//! Modern renderer), so round a planned port only the furniture is laid
//! ([`equip_bay_extras`]): the decks, hangars, cargo containers and drums of the
//! landing area, all within a bay's reach of its pad.

use super::fittings::{Fitting, FittingKind};
use super::geometry::{Point, Rect};
use super::{Container, Lamp, Plan};
use crate::settlement::{Material, Part, Shape};
use std::f64::consts::FRAC_PI_2;

/// One docking bay of a port, in the settlement's east and north metres.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bay {
    /// Where the ship sits.
    pub at: Point,
    /// The bearing (east towards north) leading away from the port's middle.
    pub outward: f64,
    /// How high the pad lies above the settlement's level plane, metres.
    pub level: f64,
}

/// The tarmac of a landing place reaches this far from the pad's middle, metres.
pub const APRON: f64 = 66.0;
/// The marked pad is this wide, metres.
const PAD: f64 = 58.0;
/// How far the landing decks stand to either side of the pad's middle.
const DECK_OFFSET: f64 = 50.0;
/// How far behind the pad the hangars stand, and the gap between them.
const HANGAR_RANGE: f64 = 78.0;
const HANGAR_SPACING: f64 = 24.0;
/// A landing place's whole reach, hangars included, metres: the town keeps off
/// this much round each bay.
pub const REACH: f64 = 96.0;

/// The apron of a bay, turned the way it faces.
fn apron(bay: &Bay) -> Rect {
    Rect {
        centre: bay.at,
        half: [APRON; 2],
        yaw: bay.outward,
    }
}

fn flat(material: Material, rect: Rect) -> Part {
    Part {
        shape: Shape::Flat,
        material,
        at: rect.centre,
        size: [rect.half[0] * 2.0, 0.2, rect.half[1] * 2.0],
        yaw: rect.yaw,
    }
}

/// Give every bay its full landing place: apron, marked pad and furniture.
pub fn equip_bays(plan: &mut Plan, bays: &[Bay]) {
    for (number, bay) in bays.iter().enumerate() {
        let apron = apron(bay);
        plan.parts.push(flat(Material::Tarmac, apron));
        plan.parts.push(flat(
            Material::Pad,
            Rect {
                half: [PAD * 0.5; 2],
                ..apron
            },
        ));
        furniture(plan, number, &apron);
    }
}

/// The furniture of every bay's landing place, when the port draws its own
/// apron and marked pad: corner lamps, waiting decks, hangars, cargo containers
/// and drums, all within [`REACH`] of the pad's middle.
pub fn equip_bay_extras(plan: &mut Plan, bays: &[Bay]) {
    for (number, bay) in bays.iter().enumerate() {
        furniture(plan, number, &apron(bay));
    }
}

fn furniture(plan: &mut Plan, number: usize, apron: &Rect) {
    // Lamps at the pad's corners, their arms reaching in.
    for (x, z) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
        let reach = PAD * 0.5 + 3.0;
        plan.lamps.push(Lamp {
            at: apron.point(x * reach, z * reach),
            yaw: apron.yaw + f64::atan2(-z, -x),
            tall: false,
        });
    }
    // The numbered decks the waiting craft stand on, ramps towards the port.
    for (k, side) in [-1.0, 1.0].into_iter().enumerate() {
        plan.fittings.push(Fitting {
            at: apron.point(0.0, side * DECK_OFFSET),
            yaw: apron.yaw + FRAC_PI_2,
            kind: FittingKind::LandingZone,
            paint: ((number * 2 + k) % 4) as u8,
        });
    }
    // Hangars across the back of the apron, open sides to the pad.
    let [wide, _, _] = FittingKind::Hangar.size();
    debug_assert!(wide < HANGAR_SPACING);
    for side in [-1.0, 0.0, 1.0] {
        plan.fittings.push(Fitting {
            at: apron.point(HANGAR_RANGE, side * HANGAR_SPACING),
            yaw: apron.yaw + FRAC_PI_2,
            kind: FittingKind::Hangar,
            paint: ((number + (side + 1.0) as usize) % 4) as u8,
        });
    }
    // Cargo stacked between the hangars and the decks, and drums beside them.
    for k in 0..(2 + number % 3) {
        plan.containers.push(Container {
            at: apron.point(HANGAR_RANGE - 20.0 - 7.0 * k as f64, -HANGAR_SPACING * 1.6),
            yaw: apron.yaw + FRAC_PI_2,
            stack: (k % 3) as u8,
            paint: ((number + k) % 4) as u8,
        });
    }
    for side in [-1.0, 1.0] {
        for k in 0..3 {
            plan.fittings.push(Fitting {
                at: apron.point(
                    HANGAR_RANGE - 6.0 - 2.5 * k as f64,
                    side * (HANGAR_SPACING * 1.5 + 2.0),
                ),
                yaw: apron.yaw,
                kind: FittingKind::Drums,
                paint: ((number + k) % 4) as u8,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::planet::{Purpose, Tier};

    fn empty() -> Plan {
        Plan {
            purpose: Purpose::Mixed,
            tier: Tier::Advanced,
            parts: Vec::new(),
            routes: Vec::new(),
            junctions: Vec::new(),
            lamps: Vec::new(),
            containers: Vec::new(),
            fittings: Vec::new(),
            trees: Vec::new(),
            circuits: Vec::new(),
            vehicles: Vec::new(),
            patrols: Vec::new(),
        }
    }

    fn bays() -> Vec<Bay> {
        (0..6)
            .map(|k| {
                let bearing = f64::from(k) * std::f64::consts::TAU / 6.0;
                Bay {
                    at: [1_140.0 * bearing.cos(), 1_140.0 * bearing.sin()],
                    outward: bearing,
                    level: 4.0,
                }
            })
            .collect()
    }

    #[test]
    fn every_bay_gets_a_pad_lamps_decks_and_hangars() {
        let bays = bays();
        let mut plan = empty();
        equip_bays(&mut plan, &bays);
        let count = |kind| plan.fittings.iter().filter(|f| f.kind == kind).count();
        assert_eq!(count(FittingKind::Hangar), 18);
        assert_eq!(count(FittingKind::LandingZone), 12);
        assert_eq!(plan.lamps.len(), 24);
        let pads = plan
            .parts
            .iter()
            .filter(|part| part.material == Material::Pad)
            .count();
        assert_eq!(pads, 6);
        // Each pad lies on its bay, and every fitting within a bay's reach.
        for bay in &bays {
            assert!(plan
                .parts
                .iter()
                .any(|p| p.material == Material::Pad && p.at == bay.at));
        }
        for fitting in &plan.fittings {
            assert!(bays.iter().any(|bay| {
                (fitting.at[0] - bay.at[0]).hypot(fitting.at[1] - bay.at[1]) < REACH
            }));
        }
    }

    #[test]
    fn the_extras_keep_the_furniture_without_laying_the_apron() {
        let bays = bays();
        let mut plan = empty();
        equip_bay_extras(&mut plan, &bays);
        assert!(plan
            .parts
            .iter()
            .all(|part| !matches!(part.material, Material::Tarmac | Material::Pad)));
        assert_eq!(plan.lamps.len(), 24);
        assert_eq!(
            plan.fittings
                .iter()
                .filter(|f| f.kind == FittingKind::Hangar)
                .count(),
            18
        );
        assert!(!plan.containers.is_empty());
        assert!(plan.fittings.iter().any(|f| f.kind == FittingKind::Drums));
        // Everything stays inside the bay's reach.
        for at in plan
            .containers
            .iter()
            .map(|container| container.at)
            .chain(plan.fittings.iter().map(|fitting| fitting.at))
        {
            assert!(bays
                .iter()
                .any(|bay| { (at[0] - bay.at[0]).hypot(at[1] - bay.at[1]) < REACH }));
        }
    }
}
