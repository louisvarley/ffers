//! Debug start options (owner request, 2026-12-10): where a new game begins and
//! with what. The game takes them only when started with `--debug`; the
//! launcher, started by `launcher.bat`, offers them and passes them on.

use crate::flight::Flight;
use crate::modern_world;
use crate::navigation::{self, Kind, Navigator};
use crate::original_flight::OriginalFlight;
use ffe_content::VerifiedCache;
use ffe_core::equipment::{equipment, Loadout};
pub use ffe_core::equipment::{Category, Equipment};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;

/// The name of the thread [`catalogue`] is meant to run on: a system that
/// cannot be generated panics there, is left out, and the program's panic hook
/// should say nothing.
pub const CATALOGUE_THREAD: &str = "debug-catalogue";

/// How far from the first start the list of ports reaches, in the galaxy
/// tables' units (hundredths of a light year).
const REACH: i32 = 20_000;

/// A port or station: its system's code and its slot among the system's objects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Place {
    pub system: u32,
    pub slot: usize,
}

/// What to change about a new game. Anything left out stays as the chosen
/// start has it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DebugStart {
    pub place: Option<Place>,
    /// The ship's model number.
    pub ship: Option<u32>,
    pub cash: Option<i32>,
    /// The equipment records to fit, once for each one carried; replaces the
    /// start's equipment.
    pub items: Option<Vec<u8>>,
    /// Tonnes of hydrogen fuel aboard.
    pub fuel: Option<u16>,
}

impl DebugStart {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// One line, `key=value` joined by `;`: the saved form and the argument.
    pub fn to_text(&self) -> String {
        let mut parts = Vec::new();
        if let Some(place) = self.place {
            parts.push(format!("place={}:{}", place.system, place.slot));
        }
        if let Some(ship) = self.ship {
            parts.push(format!("ship={ship}"));
        }
        if let Some(cash) = self.cash {
            parts.push(format!("cash={cash}"));
        }
        if let Some(items) = &self.items {
            let items: Vec<String> = items.iter().map(u8::to_string).collect();
            parts.push(format!("items={}", items.join(",")));
        }
        if let Some(fuel) = self.fuel {
            parts.push(format!("fuel={fuel}"));
        }
        parts.join(";")
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let mut debug = Self::default();
        for part in text.split(';').filter(|part| !part.is_empty()) {
            let bad = || format!("Bad debug start setting `{part}`.");
            let (key, value) = part.split_once('=').ok_or_else(bad)?;
            match key {
                "place" => {
                    let (system, slot) = value.split_once(':').ok_or_else(bad)?;
                    debug.place = Some(Place {
                        system: system.parse().map_err(|_| bad())?,
                        slot: slot.parse().map_err(|_| bad())?,
                    });
                }
                "ship" => debug.ship = Some(value.parse().map_err(|_| bad())?),
                "cash" => {
                    let cash: i32 = value.parse().map_err(|_| bad())?;
                    debug.cash = Some((cash >= 0).then_some(cash).ok_or_else(bad)?);
                }
                "items" => {
                    let items = value
                        .split(',')
                        .filter(|item| !item.is_empty())
                        .map(|item| {
                            item.parse::<u8>()
                                .ok()
                                .filter(|&item| usize::from(item) < equipment().len())
                                .ok_or_else(bad)
                        })
                        .collect::<Result<_, _>>()?;
                    debug.items = Some(items);
                }
                "fuel" => debug.fuel = Some(value.parse().map_err(|_| bad())?),
                _ => return Err(bad()),
            }
        }
        Ok(debug)
    }
}

/// The equipment records, for a list to choose from: without the table's two
/// unfilled rows.
pub fn items() -> impl Iterator<Item = (u8, &'static Equipment)> {
    (0_u8..)
        .zip(equipment().iter())
        .filter(|(_, item)| item.name.len() > 1 && !item.name.starts_with("New Equipment"))
}

/// The records a start is delivered with: where a choice of equipment begins.
pub fn kit_of(start: u8) -> Vec<u8> {
    let Ok(spec) = crate::boot::StartSpec::get(start) else {
        return Vec::new();
    };
    let loadout = spec.loadout();
    let lasers = spec.combat().lasers;
    items()
        .flat_map(|(index, item)| {
            let carried = match item.category {
                Category::Missile => loadout.missiles.iter().filter(|&&c| c == item.code).count(),
                Category::Laser => lasers.iter().filter(|&&c| c == item.code).count(),
                Category::Drive => usize::from(loadout.drive == item.code),
                _ => usize::from(
                    item.category == Category::General
                        && loadout.fitted(usize::from(index), &lasers),
                ),
            };
            std::iter::repeat_n(index, carried)
        })
        .collect()
}

/// The loadout and the front, rear, top and bottom lasers a list of records
/// fits. Without a drive among them the drive byte stays 0.
pub fn fit(items: &[u8]) -> (Loadout, [u8; 4]) {
    let mut loadout = Loadout::default();
    let mut lasers = [0_u8; 4];
    for item in items
        .iter()
        .filter_map(|&i| equipment().get(usize::from(i)))
    {
        match item.category {
            Category::General => loadout.general |= 1 << ((item.code ^ 0x10) & 0x1f),
            Category::Cabin => loadout.cabins += 1,
            Category::Laser => {
                if let Some(mount) = lasers.iter_mut().find(|mount| **mount == 0) {
                    *mount = item.code;
                }
            }
            Category::Drive => loadout.drive = item.code,
            Category::Shield => {
                loadout.shield_generators = (loadout.shield_generators + 1).min(10);
            }
            Category::Missile => {
                if let Some(pylon) = loadout.missiles.iter_mut().find(|pylon| **pylon == 0) {
                    *pylon = item.code;
                }
            }
            Category::Mining => {
                loadout.add_mining(item.code);
            }
        }
    }
    (loadout, lasers)
}

/// The navigator of a new game from `start`, with the debug changes if any.
pub fn navigator(
    cache: &VerifiedCache,
    start: u8,
    debug: Option<&DebugStart>,
) -> Result<Navigator, String> {
    match debug.filter(|debug| !debug.is_empty()) {
        Some(debug) => Navigator::new_debug_game(cache, start, debug),
        None => Navigator::new_game(cache, start),
    }
}

/// [`crate::boot::new_commander`] for a navigator from [`navigator`]. `start`
/// is the start chosen, whose equipment and fuel are kept unless replaced.
pub fn new_commander(
    cache: &VerifiedCache,
    nav: &Navigator,
    start: u8,
    debug: Option<&DebugStart>,
) -> Result<(Flight, OriginalFlight), String> {
    let (mut state, model) = crate::boot::new_commander(cache, nav)?;
    let Some(debug) = debug else {
        return Ok((state, model));
    };
    if debug.place.is_none()
        && debug.ship.is_none()
        && debug.items.is_none()
        && debug.fuel.is_none()
    {
        return Ok((state, model));
    }
    let spec = crate::boot::StartSpec::get(start)?;
    let (hull_drive, integral) = nav.hull_drive(cache, state.ship);
    let mut combat = spec.combat();
    let loadout = if let Some(items) = &debug.items {
        let (mut loadout, lasers) = fit(items);
        if loadout.drive == 0 || integral {
            loadout.drive = hull_drive;
        }
        combat.lasers = lasers;
        combat.missiles = loadout.missiles;
        loadout
    } else {
        let mut loadout = spec.loadout();
        if debug.ship.is_some() {
            loadout.drive = hull_drive;
        }
        loadout
    };
    combat.drive = loadout.drive;
    state.combat = combat;
    state.loadout = loadout;
    state.hold[ffe_core::hyperspace::HYDROGEN] = debug.fuel.unwrap_or(spec.fuel);
    Ok((state, model))
}

/// A starport or station in the list.
#[derive(Debug, Clone)]
pub struct Port {
    pub place: Place,
    pub name: String,
    pub system: String,
    pub world: String,
    /// The world's type, or `Orbital station`.
    pub biome: &'static str,
    pub tech: u16,
    /// The system's population figure.
    pub population: u32,
}

/// A ship in the list.
#[derive(Debug, Clone)]
pub struct Hull {
    pub model: u32,
    pub name: String,
    pub cargo: i32,
}

#[derive(Debug, Clone, Default)]
pub struct Catalogue {
    pub ports: Vec<Port>,
    pub ships: Vec<Hull>,
    /// Systems left out because they could not be generated.
    pub skipped: Vec<String>,
}

fn biome(world: &str, model: u32, polluted: bool) -> &'static str {
    use modern_world::Kind;
    if polluted {
        return "Polluted";
    }
    if world == "Mars" {
        return "Dust";
    }
    match Kind::from_model(model) {
        Kind::Corrosive => "Corrosive",
        Kind::Oxygen => "Oxygen",
        Kind::Ice => "Ice",
        Kind::Wet => "Wet",
        Kind::Polluted => "Polluted",
        Kind::Dust => "Dust",
        Kind::Terraformed => "Terraformed",
        Kind::Other => "Airless rock",
    }
}

/// [`catalogue`] of the game installed in `game`, for the launcher.
pub fn catalogue_of(game: &Path) -> Result<Catalogue, String> {
    // The game itself runs with Sol's real cities (the accurate Earth).
    ffe_core::earth::set_enabled(true);
    let bytes = ffe_tools::cache::build_bytes(game).map_err(|error| error.to_string())?;
    catalogue(&ffe_content::read(&bytes)?)
}

/// Every inhabited port and station near the first start, and every named ship.
/// Run it on a thread named [`CATALOGUE_THREAD`].
pub fn catalogue(cache: &VerifiedCache) -> Result<Catalogue, String> {
    let home = Navigator::new_game(cache, navigation::DEFAULT_START_TYPE)?;
    let entries = navigation::galaxy_around(cache, home.current_system_code(), REACH)?;
    let systems = ffe_core::galaxy::Tables::new(
        cache
            .asset("base:world/system-tables")
            .ok_or("no system tables")?,
    )?;
    let mut list = Catalogue::default();
    for entry in &entries {
        let code = entry.params.code;
        // Nothing is built where nobody lives, and some empty systems never
        // finish generating.
        let population = systems.market(code).population;
        if population == 0 {
            continue;
        }
        let Ok(Ok(bodies)) = catch_unwind(AssertUnwindSafe(|| {
            navigation::bodies(cache, entry, navigation::clock_words(0.0))
        })) else {
            list.skipped.push(entry.name.clone());
            continue;
        };
        let (_, tech) = navigation::allegiance_and_tech(cache, code);
        for body in bodies.iter().filter(|body| body.kind.is_place()) {
            let Some(parent) = body.parent.and_then(|parent| bodies.get(parent)) else {
                continue;
            };
            list.ports.push(Port {
                place: Place {
                    system: code,
                    slot: body.slot,
                },
                name: body.name.clone(),
                system: entry.name.clone(),
                world: parent.name.clone(),
                biome: if body.kind == Kind::Starport {
                    biome(&parent.name, parent.model, parent.polluted)
                } else {
                    "Orbital station"
                },
                tech,
                population,
            });
        }
    }
    list.ports
        .sort_by(|a, b| (&a.system, &a.name).cmp(&(&b.system, &b.name)));
    list.ships = (crate::ships::FIRST_SHIP..=crate::ships::LAST_SHIP)
        .filter_map(|model| {
            let name = crate::ships::model_name(cache, model)?;
            let readable = name.starts_with(char::is_alphabetic) && name != "Unknown";
            readable.then(|| Hull {
                model,
                name,
                cargo: home.cargo_space(cache, model),
            })
        })
        .collect();
    list.ships.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(list)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_settings_line_round_trips() {
        let debug = DebugStart {
            place: Some(Place {
                system: 44_341_016,
                slot: 96,
            }),
            ship: Some(31),
            cash: Some(250_000),
            items: Some(vec![2, 2, 16, 21]),
            fuel: Some(12),
        };
        assert_eq!(DebugStart::parse(&debug.to_text()), Ok(debug));
        assert_eq!(DebugStart::parse(""), Ok(DebugStart::default()));
        // No equipment at all is a choice of its own.
        assert_eq!(DebugStart::parse("items=").unwrap().items, Some(Vec::new()));
        for bad in ["cash=-1", "place=1", "items=66", "colour=red", "ship"] {
            assert!(DebugStart::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_polluted_world_is_named_so_in_the_list() {
        assert_eq!(biome("Hope", 126, true), "Polluted");
        assert_eq!(biome("Hope", 126, false), "Oxygen");
        assert_eq!(biome("Mars", 125, false), "Dust");
    }

    #[test]
    fn records_fill_the_mounts_pylons_and_bits() {
        let find = |name: &str| items().find(|(_, item)| item.name == name).unwrap().0;
        let laser = find("1MW Pulse Laser");
        let missile = find("KL760 Homing Missile");
        let shield = find("Shield Generator");
        let (loadout, lasers) = fit(&[
            find("Navigation computer"),
            laser,
            laser,
            missile,
            missile,
            shield,
            shield,
        ]);
        assert_eq!(loadout.general, crate::boot::NAVIGATION_COMPUTER);
        assert_eq!(lasers, [0x88, 0x88, 0, 0]);
        assert_eq!(loadout.missiles[..3], [0x82, 0x82, 0]);
        assert_eq!(loadout.shield_generators, 2);
        assert!(loadout.validate());
    }
}
