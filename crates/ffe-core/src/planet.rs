//! What kind of places people build in a system, for the living planets
//! enhancement (`enhancement-25`). Everything comes from the game's own system
//! record: the population band, the starport technology level, which goods the
//! system exports and imports, its danger and allegiance. Nothing here draws a
//! random number or changes anything the game keeps.

use crate::settlement::{Climate, Settlement};

/// The commodities, by their place in the stock string.
mod good {
    pub const GRAIN: usize = 2;
    pub const FRUIT: usize = 3;
    pub const MEAT: usize = 4;
    pub const SYNTHETIC_MEAT: usize = 5;
    pub const LIQUOR: usize = 6;
    pub const MEDICINES: usize = 8;
    pub const SKINS: usize = 10;
    pub const ANIMALS: usize = 11;
    pub const LUXURIES: usize = 13;
    pub const PLASTICS: usize = 14;
    pub const ALLOYS: usize = 15;
    pub const PRECIOUS: usize = 16;
    pub const GEMS: usize = 17;
    pub const MINERALS: usize = 18;
    pub const HYDROGEN: usize = 19;
    pub const MILITARY_FUEL: usize = 20;
    pub const HAND_WEAPONS: usize = 21;
    pub const BATTLE_WEAPONS: usize = 22;
    pub const PARTS: usize = 24;
    pub const COMPUTERS: usize = 25;
    pub const AIR_PROCESSORS: usize = 26;
    pub const FARM_MACHINERY: usize = 27;
    pub const ROBOTS: usize = 28;
    pub const RADIOACTIVES: usize = 29;
}

/// How strongly a system exports a commodity, 0 to 1: the stock string's supply
/// class (bits 0-2) where bit 3 marks an export and bit 7 an illegal good.
fn export(stock: &[u8], good: usize) -> f32 {
    let flags = stock.get(good).copied().unwrap_or(0);
    if flags & 0x80 != 0 || flags & 0x08 == 0 || flags & 7 < 2 {
        0.0
    } else {
        f32::from(flags & 7) / 7.0
    }
}

/// How strongly a system imports a commodity, 0 to 1.
fn import(stock: &[u8], good: usize) -> f32 {
    let flags = stock.get(good).copied().unwrap_or(0);
    if flags & 0x80 != 0 || flags & 0x08 != 0 || flags & 7 < 2 {
        0.0
    } else {
        f32::from(flags & 7) / 7.0
    }
}

fn exports(stock: &[u8], goods: &[usize]) -> f32 {
    goods.iter().map(|&g| export(stock, g)).sum()
}

/// What a system is like to live in, each 0 to 1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Character {
    /// The starport technology level.
    pub tech: f32,
    /// How well off its people are.
    pub wealth: f32,
    /// How much it farms, mines and manufactures.
    pub agriculture: f32,
    pub mining: f32,
    pub industry: f32,
    /// How closely it is policed.
    pub security: f32,
    /// How dirty its buildings and ground get.
    pub grime: f32,
}

impl Default for Character {
    /// A middling place, for a world with no record.
    fn default() -> Self {
        Self {
            tech: 0.5,
            wealth: 0.5,
            agriculture: 0.4,
            mining: 0.3,
            industry: 0.3,
            security: 0.4,
            grime: 0.3,
        }
    }
}

impl Character {
    /// The character of a system from its record: `tech_level` 0 to 255, the
    /// population `band` 0 to 9, the `stock` string, `danger` (0 to 7) and the
    /// allegiance number (0 is independent of the great powers).
    pub fn new(tech_level: u16, band: u8, stock: &[u8], danger: u32, allegiance: u32) -> Self {
        use good::*;
        let tech = f32::from(tech_level.min(255)) / 255.0;
        let band = f32::from(band.min(9)) / 9.0;
        let squash = |v: f32| (v / (v + 0.7)).clamp(0.0, 1.0);
        let agriculture = squash(
            exports(stock, &[GRAIN, FRUIT, MEAT, ANIMALS, SKINS, LIQUOR])
                + 0.5 * import(stock, FARM_MACHINERY),
        );
        let mining = squash(exports(
            stock,
            &[MINERALS, PRECIOUS, GEMS, ALLOYS, RADIOACTIVES],
        ));
        let industry = squash(
            exports(
                stock,
                &[
                    PLASTICS,
                    ALLOYS,
                    PARTS,
                    FARM_MACHINERY,
                    AIR_PROCESSORS,
                    HYDROGEN,
                    MILITARY_FUEL,
                    HAND_WEAPONS,
                    BATTLE_WEAPONS,
                    ROBOTS,
                ],
            ) * 0.7,
        );
        let refined = squash(exports(
            stock,
            &[COMPUTERS, ROBOTS, MEDICINES, LUXURIES, SYNTHETIC_MEAT],
        ));
        let danger = (danger.min(7) as f32) / 7.0;
        let wealth =
            (0.15 + 0.5 * tech + 0.2 * band + 0.25 * refined - 0.35 * danger).clamp(0.0, 1.0);
        let governed = if allegiance == 0 { 0.0 } else { 1.0 };
        let security = (0.1 + 0.45 * tech + 0.25 * governed + 0.2 * band).clamp(0.0, 1.0);
        let grime = (0.1 + 0.55 * industry + 0.45 * mining - 0.3 * wealth).clamp(0.0, 1.0);
        Self {
            tech,
            wealth,
            agriculture,
            mining,
            industry,
            security,
            grime,
        }
    }

    /// The broad level of technology a place is built to.
    pub fn tier(&self) -> Tier {
        if self.tech < 0.30 {
            Tier::Frontier
        } else if self.tech < 0.68 {
            Tier::Settled
        } else {
            Tier::Advanced
        }
    }
}

/// The broad level of technology a place is built to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tier {
    /// Dirt tracks, prefabricated sheds, few lights.
    Frontier,
    /// Paved streets, lamps, ordinary industry.
    Settled,
    /// Lit roads, dense centres, flying traffic and drones.
    Advanced,
}

/// What a settlement mostly does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    /// A town with homes, shops and a bit of everything: the cities.
    Mixed,
    /// Fields round a small town with barns and silos.
    Farming,
    /// Factories, warehouses and freight yards.
    Industrial,
    /// Extraction, processing and containers.
    Mining,
}

impl Settlement {
    /// What this settlement mostly does, on a planet of this character and
    /// climate. The same settlement always has the same purpose. Ports and the
    /// big cities are mixed; smaller places lean the way the economy does.
    pub fn purpose(&self, character: &Character, climate: Climate) -> Purpose {
        if self.port || self.class >= crate::settlement::Class::City {
            return Purpose::Mixed;
        }
        let farmable = matches!(climate, Climate::Temperate | Climate::Hot);
        let farming = if farmable {
            character.agriculture * 1.4 + 0.1
        } else {
            character.agriculture * 0.3
        };
        let mining = character.mining * if farmable { 0.9 } else { 1.5 } + 0.05;
        let industry = character.industry * 0.9 + 0.05;
        let mixed = 0.45;
        let weights = [
            (Purpose::Farming, farming),
            (Purpose::Mining, mining),
            (Purpose::Industrial, industry),
            (Purpose::Mixed, mixed),
        ];
        let total: f32 = weights.iter().map(|(_, w)| w).sum();
        // A number from the settlement's own seed.
        let mut pick = (self.seed.wrapping_mul(0x9e37_79b9) >> 8) as f32 / (1u32 << 24) as f32;
        pick *= total;
        for (purpose, weight) in weights {
            if pick < weight {
                return purpose;
            }
            pick -= weight;
        }
        Purpose::Mixed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settlement::Class;

    fn stock(exports: &[usize]) -> [u8; 37] {
        let mut stock = [0u8; 37];
        for &good in exports {
            stock[good] = 0x08 | 5;
        }
        stock
    }

    #[test]
    fn the_exports_shape_the_character() {
        let farm = Character::new(90, 5, &stock(&[2, 3, 4, 6]), 0, 1);
        let mine = Character::new(90, 5, &stock(&[16, 17, 18, 29]), 0, 1);
        let works = Character::new(90, 5, &stock(&[14, 24, 21, 26]), 0, 1);
        assert!(farm.agriculture > 0.7 && farm.mining < 0.1);
        assert!(mine.mining > 0.7 && mine.agriculture < 0.1);
        assert!(works.industry > 0.6);
        assert!(mine.grime > farm.grime);
        // An illegal good, or an import, is not an export.
        let mut illegal = stock(&[2]);
        illegal[2] |= 0x80;
        assert_eq!(Character::new(90, 5, &illegal, 0, 1).agriculture, 0.0);
    }

    #[test]
    fn technology_and_danger_set_the_tier_and_the_wealth() {
        let none = [0u8; 37];
        let high = Character::new(240, 8, &none, 0, 1);
        let low = Character::new(23, 2, &none, 7, 0);
        assert_eq!(high.tier(), Tier::Advanced);
        assert_eq!(low.tier(), Tier::Frontier);
        assert!(high.wealth > low.wealth + 0.4);
        assert!(high.security > low.security);
    }

    #[test]
    fn small_places_lean_the_way_the_economy_does() {
        let farm = Character::new(90, 5, &stock(&[2, 3, 4, 6, 11]), 0, 1);
        let mine = Character::new(90, 5, &stock(&[15, 16, 17, 18, 29]), 0, 1);
        let count = |character: &Character, climate, purpose| {
            (0..400u32)
                .filter(|&seed| {
                    Settlement {
                        index: seed,
                        direction: [0.0, 1.0, 0.0],
                        class: Class::Village,
                        seed: seed * 7919,
                        port: false,
                    }
                    .purpose(character, climate)
                        == purpose
                })
                .count()
        };
        assert!(count(&farm, Climate::Temperate, Purpose::Farming) > 160);
        assert!(count(&mine, Climate::Temperate, Purpose::Mining) > 120);
        assert!(
            count(&mine, Climate::Airless, Purpose::Mining)
                > count(&farm, Climate::Airless, Purpose::Mining)
        );
        // A port is a mixed place whatever the economy.
        let port = Settlement {
            index: 0,
            direction: [0.0, 1.0, 0.0],
            class: Class::City,
            seed: 5,
            port: true,
        };
        assert_eq!(port.purpose(&farm, Climate::Temperate), Purpose::Mixed);
    }
}
