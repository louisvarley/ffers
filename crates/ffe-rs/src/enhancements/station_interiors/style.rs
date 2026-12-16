//! What one station looks like inside: its colours, door, floor and walls, how worn it
//! is, its screens and its freight, chosen from the system's allegiance, technology,
//! danger and population, and the station's own seed. Display only.

use super::channel::Channel;
use super::welcome::Faction;
use super::Theme;

/// Which door closes the lift.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Door {
    /// The three bought doors; without their art, the painted two-leaf one.
    First,
    Second,
    Third,
}

/// What is underfoot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Floor {
    Tread,
    /// Moulded floor panels.
    Panel,
    /// Bare cast metal.
    Plain,
}

/// What the walls are made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Walls {
    Riveted,
    Smooth,
    Cast,
}

/// What kind of freight stands about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Goods {
    /// Battered boxes and drums.
    Rough,
    Mixed,
    /// Sealed cases.
    Fine,
    /// Weapons crates among the rest.
    Arms,
}

/// The hall's form.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    /// Eight sides, with trussed beams.
    Hall,
    /// Wide and low, under girders, with a crane.
    Hangar,
    /// Short walls leaning in to a high spine.
    Vault,
    /// Tall, with walkways along both walls.
    Tower,
    /// Small and low, under ducts.
    Compact,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Style {
    pub theme: Theme,
    pub door: Door,
    pub floor: Floor,
    pub walls: Walls,
    /// Dirt and rust: 0, spotless, to 7.
    pub wear: u8,
    /// One screen or two.
    pub screens: u8,
    /// The screens stand in the bought surrounds.
    pub boards: bool,
    /// How full the bay is: 0 to 3.
    pub stock: u8,
    pub goods: Goods,
    /// Vents in each of the end wall's rows: 8, 6 or none, and with none the side
    /// walls have none either.
    pub vents: u8,
    pub shape: Shape,
    /// Pairs of faction banners hung in the bay: 0 to 2.
    pub banners: u8,
    /// Paint sprayed on the walls.
    pub graffiti: bool,
    /// Planters with trees.
    pub garden: bool,
    pub seed: u32,
}

impl Default for Style {
    /// A middling Federation station.
    fn default() -> Self {
        Self {
            theme: Theme::FEDERATION,
            door: Door::First,
            floor: Floor::Tread,
            walls: Walls::Riveted,
            wear: 0,
            screens: 2,
            boards: false,
            stock: 3,
            goods: Goods::Mixed,
            vents: 6,
            shape: Shape::Hall,
            banners: 2,
            graffiti: false,
            garden: false,
            seed: 0,
        }
    }
}

/// Technology below this is backward.
const BACKWARD: u16 = 80;
/// And from this on, advanced.
const ADVANCED: u16 = 170;
/// The danger from which a system is lawless.
pub(super) const LAWLESS: u32 = 5;

/// The `which`th number drawn from a station's seed.
pub(super) fn drawn(seed: u32, which: u32) -> u32 {
    let mut h = seed ^ which.wrapping_mul(0x9e37_79b9);
    h = (h ^ (h >> 16)).wrapping_mul(0x7feb_352d);
    h = (h ^ (h >> 15)).wrapping_mul(0x846c_a68b);
    h ^ (h >> 16)
}

impl Channel {
    /// How this channel's station looks.
    pub fn style(&self) -> Style {
        Style::new(
            self.faction,
            self.tech,
            self.danger,
            self.population,
            self.seed,
        )
    }
}

impl Style {
    pub fn new(faction: Faction, tech: u16, danger: u32, population: u32, seed: u32) -> Self {
        // 0 backward, 1 ordinary, 2 advanced.
        let level = u8::from(tech >= BACKWARD) + u8::from(tech >= ADVANCED);
        let lawless = danger >= LAWLESS;
        let pick = |which: u32, count: u32| drawn(seed, which) % count;
        let door = [Door::First, Door::Second, Door::Third][pick(1, 3) as usize];
        let floor = match level {
            0 if pick(2, 2) == 0 => Floor::Plain,
            2 if pick(2, 4) != 0 => Floor::Panel,
            1 if pick(2, 5) == 0 => Floor::Panel,
            _ => Floor::Tread,
        };
        let walls = match level {
            0 if pick(3, 2) == 0 => Walls::Cast,
            2 if pick(3, 4) != 0 => Walls::Smooth,
            _ => Walls::Riveted,
        };
        // Age and neglect, less of both the better the technology.
        let wear = [5, 2, 0][usize::from(level)]
            + u8::from(danger >= 2)
            + u8::from(lawless)
            + pick(4, 2) as u8;
        let screens = if population <= 2 || (level == 0 && population <= 5) {
            1
        } else {
            2
        };
        let stock = match population {
            0..=2 => 0,
            3..=4 => 1,
            5..=6 => 2,
            _ => 3,
        };
        let goods = match level {
            _ if lawless => Goods::Arms,
            0 => Goods::Rough,
            2 => Goods::Fine,
            _ => Goods::Mixed,
        };
        let wear = wear.min(7);
        let shape = match population {
            // An empire builds in arches where it can.
            _ if faction == Faction::Empire && pick(8, 2) == 0 => Shape::Vault,
            0..=2 => [Shape::Compact, Shape::Compact, Shape::Vault][pick(7, 3) as usize],
            7.. => [Shape::Hangar, Shape::Tower, Shape::Hall][pick(7, 3) as usize],
            _ => [
                Shape::Hall,
                Shape::Hall,
                Shape::Vault,
                Shape::Hangar,
                Shape::Compact,
            ][pick(7, 5) as usize],
        };
        let banners = match faction {
            _ if lawless || level == 0 => 0,
            Faction::Independent => pick(9, 2) as u8,
            _ if population <= 2 => 1,
            _ => 2,
        };
        let graffiti = lawless || (level == 0 && wear >= 5 && pick(10, 2) == 0);
        let garden = !lawless
            && wear < 4
            && match level {
                _ if faction == Faction::Alliance => pick(11, 3) != 0,
                2 => population >= 5 && pick(11, 2) == 0,
                1 => population >= 7 && pick(11, 4) == 0,
                _ => false,
            };
        Self {
            shape,
            banners,
            graffiti,
            garden,
            theme: theme(faction, level, lawless),
            door,
            floor,
            walls,
            wear,
            screens,
            boards: level >= 1 && population >= 4 && pick(5, 3) != 0,
            stock,
            goods,
            vents: [8, 6, 0][pick(6, 3) as usize],
            seed,
        }
    }
}

/// A faction's colours, brighter the better the technology.
fn theme(faction: Faction, level: u8, lawless: bool) -> Theme {
    let mut theme = match faction {
        Faction::Federation => Theme::FEDERATION,
        // Ivory, bronze and gold.
        Faction::Empire => Theme {
            wall: [0.23, 0.19, 0.16],
            panel: [0.60, 0.53, 0.43],
            frame: [0.36, 0.27, 0.20],
            metal: [0.58, 0.44, 0.27],
            deck: [0.25, 0.21, 0.18],
            accent: [1.35, 0.76, 0.26],
            lamp: [0.92, 0.76, 0.56],
            ..Theme::FEDERATION
        },
        // Green-grey and sea green.
        Faction::Alliance => Theme {
            wall: [0.15, 0.21, 0.18],
            panel: [0.45, 0.55, 0.47],
            frame: [0.24, 0.34, 0.29],
            metal: [0.41, 0.51, 0.45],
            deck: [0.20, 0.25, 0.22],
            accent: [0.30, 1.30, 0.68],
            lamp: [0.65, 0.84, 0.72],
            ..Theme::FEDERATION
        },
        // Bare gunmetal and amber.
        Faction::Independent => Theme {
            wall: [0.20, 0.19, 0.18],
            panel: [0.46, 0.43, 0.39],
            frame: [0.31, 0.29, 0.26],
            metal: [0.45, 0.42, 0.37],
            deck: [0.23, 0.22, 0.21],
            accent: [1.30, 0.80, 0.24],
            lamp: [0.84, 0.76, 0.61],
            ..Theme::FEDERATION
        },
    };
    let (paint, light) = [(0.82, 0.84), (1.0, 1.0), (1.14, 1.06)][usize::from(level)];
    theme.panel = theme.panel.map(|c| c * paint);
    theme.wall = theme.wall.map(|c| c * paint);
    theme.lamp = theme.lamp.map(|c| c * light);
    if lawless {
        theme.accent = [1.40, 0.24, 0.14];
        theme.lamp = [theme.lamp[0], theme.lamp[1] * 0.80, theme.lamp[2] * 0.70];
    }
    theme
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn technology_danger_and_numbers_change_the_station() {
        for seed in 0..40 {
            let poor = Style::new(Faction::Independent, 20, 0, 1, seed);
            let rich = Style::new(Faction::Federation, 220, 0, 8, seed);
            let wild = Style::new(Faction::Independent, 120, 7, 4, seed);
            assert_eq!((poor.screens, poor.stock), (1, 0));
            assert_eq!((rich.screens, rich.stock), (2, 3));
            assert!(poor.wear >= 5 && rich.wear <= 1 && wild.wear >= 4);
            assert_eq!(wild.goods, Goods::Arms);
            assert_eq!((poor.goods, rich.goods), (Goods::Rough, Goods::Fine));
            assert!(!poor.boards);
            // The same station always looks the same.
            assert_eq!(rich, Style::new(Faction::Federation, 220, 0, 8, seed));
        }
        // Stations of one system still differ among themselves.
        let all: Vec<Style> = (0..40)
            .map(|seed| Style::new(Faction::Federation, 120, 0, 6, seed))
            .collect();
        for seed in 0..40 {
            let poor = Style::new(Faction::Independent, 20, 0, 1, seed);
            let rich = Style::new(Faction::Alliance, 220, 0, 8, seed);
            let wild = Style::new(Faction::Federation, 120, 7, 4, seed);
            assert!(matches!(poor.shape, Shape::Compact | Shape::Vault));
            assert!(!poor.garden && !wild.garden);
            assert_eq!((poor.banners, wild.banners, rich.banners), (0, 0, 2));
            assert!(wild.graffiti && !rich.graffiti);
        }
        for shape in [Shape::Hall, Shape::Vault, Shape::Hangar, Shape::Compact] {
            assert!(all.iter().any(|style| style.shape == shape), "{shape:?}");
        }
        let green = |seed| Style::new(Faction::Alliance, 220, 0, 8, seed).garden;
        assert!((0..40).any(green) && !(0..40).all(green));
        for door in [Door::First, Door::Second, Door::Third] {
            assert!(all.iter().any(|style| style.door == door));
        }
        assert!(all.iter().any(|s| s.boards) && all.iter().any(|s| !s.boards));
        assert!(all.iter().any(|s| s.floor == Floor::Panel));
        for vents in [8, 6, 0] {
            assert!(all.iter().any(|s| s.vents == vents), "{vents} vents");
        }
    }

    #[test]
    fn each_faction_has_its_own_colours() {
        let factions = [
            Faction::Federation,
            Faction::Empire,
            Faction::Alliance,
            Faction::Independent,
        ];
        let accents = factions.map(|f| Style::new(f, 120, 0, 5, 1).theme.accent);
        for (i, a) in accents.iter().enumerate() {
            assert!(accents[i + 1..].iter().all(|b| a != b));
        }
    }
}
