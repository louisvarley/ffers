//! What the ground of each kind of world is made of, and how it changes from the
//! equator to the poles. Presentation only: the terrain, the cover blown over a
//! town's paving and the scattered rocks all read it, so they agree.

use crate::modern_weather::smooth;
use crate::modern_world::{pcg, Kind, WorldProfile};

/// The loose stuff lying on the ground at a place: what drifts over paving there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cover {
    Snow = 1,
    RedDust = 2,
    Soil = 3,
    Grit = 4,
    Sand = 5,
    Sulphur = 6,
    Stain = 7,
}

/// One place's ground.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ground {
    /// The level ground.
    pub colour: [f32; 3],
    /// Where it is too steep to hold anything loose.
    pub stone: [f32; 3],
    /// How thickly plants grow, 0 to 1.
    pub canopy: f32,
    pub cover: Cover,
}

/// What grass-like cover at a place looks like: the colour of one blade, its size,
/// how thickly it grows, how much light passes through it, and whether it is a low
/// mat (moss, lichen) rather than upright blades. A world may have none.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grass {
    pub colour: [f32; 3],
    /// Height of a full tuft, metres.
    pub height: f32,
    /// Width of one blade, metres.
    pub width: f32,
    /// How thickly it grows, 0 to 1 (0: none here).
    pub density: f32,
    /// How much sunlight passes through a blade, 0 to 1.
    pub translucency: f32,
    /// A low mat rather than upright blades.
    pub mat: bool,
}

impl Grass {
    pub const NONE: Self = Self {
        colour: [0.0; 3],
        height: 0.0,
        width: 0.0,
        density: 0.0,
        translucency: 0.0,
        mat: false,
    };
}

/// The grass-like cover of `kind` at `direction` (body-local, unit), where the
/// climate gives `wet` (0 to 1), `warm` says the world is warm and `key` is the
/// world's own seed. Barren ground has none; an ice world's is a tundra mat, a
/// dust world's straw, and living worlds turn from green to straw as they dry.
pub fn grass(kind: Kind, direction: [f32; 3], wet: f32, warm: bool, key: u32) -> Grass {
    let latitude = direction[1].abs();
    let wet = wet.clamp(0.0, 1.0);
    let dry = 1.0 - wet;
    let mut grass = match kind {
        Kind::Other => Grass::NONE,
        // Cold ground holds moss and lichen, not blades.
        Kind::Ice => Grass {
            colour: [0.40, 0.45, 0.33],
            height: 0.09,
            width: 0.012,
            density: 0.40,
            translucency: 0.22,
            mat: true,
        },
        // Only some deserts keep a straw grass, in their damper hollows.
        Kind::Dust => Grass {
            colour: [0.52, 0.41, 0.17],
            height: 0.26,
            width: 0.016,
            density: if pcg(key) % 4 == 0 {
                0.0
            } else {
                0.05 + 0.24 * wet
            },
            translucency: 0.40,
            mat: false,
        },
        Kind::Corrosive => Grass {
            colour: [0.33, 0.31, 0.11],
            height: 0.14,
            width: 0.014,
            density: 0.08 + 0.20 * wet,
            translucency: 0.18,
            mat: true,
        },
        Kind::Polluted => Grass {
            colour: [0.17, 0.19, 0.12],
            height: 0.16,
            width: 0.015,
            density: 0.05 + 0.22 * wet,
            translucency: 0.22,
            mat: true,
        },
        Kind::Oxygen | Kind::Wet | Kind::Terraformed => {
            let lush = kind == Kind::Wet;
            let green = if lush {
                [0.09, 0.29, 0.07]
            } else if kind == Kind::Terraformed {
                [0.16, 0.30, 0.09]
            } else {
                [0.14, 0.30, 0.10]
            };
            let straw = [0.47, 0.39, 0.16];
            let t = (dry * 1.1).clamp(0.0, 1.0);
            Grass {
                colour: mix(green, straw, t),
                height: (0.30 + 0.42 * wet) * if warm { 1.15 } else { 0.85 },
                width: 0.020,
                density: ((wet - 0.28) / 0.37).clamp(0.0, 1.0) * 0.92,
                translucency: 0.62,
                mat: false,
            }
        }
    };
    // High and cold ground is short moss, whatever the world's own cover.
    let alpine = smooth(0.72, 0.92, latitude);
    if grass.density > 0.0 && alpine > 0.0 {
        grass.colour = mix(grass.colour, [0.44, 0.47, 0.36], alpine * 0.8);
        grass.height *= 1.0 - 0.7 * alpine;
        grass.density *= 1.0 - 0.55 * alpine;
        grass.mat |= alpine > 0.5;
    }
    grass
}

/// What a world's ground depends on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct World {
    pub kind: Kind,
    model: u32,
    /// Sine of the latitude where the ground starts to freeze.
    snowline: f32,
    /// The seed of its pattern of rain and growth, where plants grow.
    pub climate: Option<f32>,
    temperature: u16,
    key: u32,
}

const SNOW: [f32; 3] = [0.90, 0.93, 0.97];
const RED: [f32; 3] = [0.43, 0.27, 0.19];
const OCHRE: [f32; 3] = [0.54, 0.39, 0.20];
const SAND: [f32; 3] = [0.56, 0.44, 0.27];
/// Rain-fed country on a world of seas.
const MEADOW: [f32; 3] = [0.29, 0.43, 0.22];
/// Bare ground nobody has planted yet, on a terraformed world.
const NATIVE: [f32; 3] = [0.44, 0.33, 0.22];

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t.clamp(0.0, 1.0))
}

/// Smooth noise over the globe, 0 to 1, `cells` features to a planet's radius.
fn patches(direction: [f32; 3], cells: f32, key: u32) -> f32 {
    let at = direction.map(|v| f64::from(v) * f64::from(cells));
    let low = at.map(f64::floor);
    let t: [f32; 3] = std::array::from_fn(|k| {
        let t = (at[k] - low[k]) as f32;
        t * t * (3.0 - 2.0 * t)
    });
    let corner = |i: usize| {
        let cell: [i32; 3] = std::array::from_fn(|k| low[k] as i32 + ((i >> k) & 1) as i32);
        let hash = cell.iter().fold(key, |h, &v| pcg(h ^ v as u32));
        (hash >> 8) as f32 / 16_777_216.0
    };
    let mut values: [f32; 8] = std::array::from_fn(corner);
    for (axis, step) in [(0, 1), (1, 2), (2, 4)] {
        for i in (0..8).step_by(step * 2) {
            values[i] += (values[i + step] - values[i]) * t[axis];
        }
    }
    values[0]
}

impl World {
    pub fn of(name: &str, model: u32, system_type: u16, seed: u32, temperature: u16) -> Self {
        let profile =
            WorldProfile::from_sim(model, Some(system_type), seed, Some(temperature), 0.1);
        // The original's records call Mars terraformed; Modern shows it as the
        // red desert it is known as.
        let kind = if name.eq_ignore_ascii_case("Mars") {
            Kind::Dust
        } else {
            profile.kind
        };
        let growing = matches!(system_type, 9..=11)
            && !matches!(kind, Kind::Ice | Kind::Dust | Kind::Polluted);
        Self {
            kind,
            model,
            snowline: profile.snowline,
            climate: growing.then(|| (seed.wrapping_mul(0x9e37_79b9) >> 16) as f32 / 1024.0),
            temperature,
            key: profile.key,
        }
    }

    /// The ground in the direction `direction` from the middle of the world, in
    /// its own frame, whose y axis it turns about.
    pub fn ground(&self, direction: [f32; 3]) -> Ground {
        let latitude = direction[1].abs();
        let plain = |colour, stone, cover| Ground {
            colour,
            stone,
            canopy: 0.0,
            cover,
        };
        match self.kind {
            Kind::Dust => {
                let red = self.model == 125 || pcg(self.key) % 3 != 0;
                plain(
                    if red { RED } else { OCHRE },
                    if red {
                        [0.34, 0.20, 0.14]
                    } else {
                        [0.43, 0.29, 0.17]
                    },
                    Cover::RedDust,
                )
            }
            Kind::Ice => plain(SNOW, [0.56, 0.63, 0.72], Cover::Snow),
            Kind::Corrosive => plain(
                if self.model == 124 {
                    [0.45, 0.45, 0.33]
                } else {
                    [0.58, 0.49, 0.27]
                },
                [0.36, 0.31, 0.22],
                Cover::Sulphur,
            ),
            Kind::Polluted => {
                let stain = smooth(0.45, 0.75, patches(direction, 1_800.0, self.key));
                let stone = smooth(0.55, 0.80, patches(direction, 520.0, self.key ^ 0x9f));
                let runoff = smooth(0.72, 0.88, patches(direction, 3_100.0, self.key ^ 0x51f3));
                // Dark spoil and green runoff staining between exposed rock.
                plain(
                    mix(
                        mix(
                            mix([0.20, 0.20, 0.18], [0.115, 0.105, 0.095], stain),
                            [0.19, 0.20, 0.21],
                            stone * 0.6,
                        ),
                        [0.065, 0.115, 0.075],
                        runoff,
                    ),
                    [0.14, 0.15, 0.16],
                    Cover::Stain,
                )
            }
            Kind::Other => plain([0.46, 0.456, 0.452], [0.34, 0.337, 0.334], Cover::Grit),
            Kind::Oxygen | Kind::Wet | Kind::Terraformed => self.living(direction, latitude),
        }
    }

    /// A world with air to breathe: green where it rains, sand in its dry belts,
    /// snow towards its poles.
    fn living(&self, direction: [f32; 3], latitude: f32) -> Ground {
        let mut colour = [0.36, 0.47, 0.30];
        let mut canopy = 0.0;
        let mut cover = Cover::Soil;
        if let Some(seed) = self.climate {
            let (tint, wet) = crate::modern3d::land_cover(direction, seed);
            colour = mix(colour, tint, 0.65);
            canopy = wet;
            // Dry country, wider on a hot world.
            let heat = ((f32::from(self.temperature) - 290.0) / 200.0).clamp(0.0, 0.2);
            let mut desert = (1.0 - smooth(0.20 + heat, 0.40 + heat, wet))
                * (1.0 - smooth(0.60, 0.74, latitude));
            // Rain comes in off the seas of a wet world: green country, its
            // deserts small.
            if self.kind == Kind::Wet {
                desert *= 0.35;
                colour = mix(colour, MEADOW, 0.7 * (1.0 - desert));
                canopy = (canopy + 0.2 * (1.0 - desert)).min(1.0);
            }
            colour = mix(colour, SAND, desert);
            canopy *= 1.0 - desert;
            if desert > 0.5 {
                cover = Cover::Sand;
            }
        }
        if self.kind == Kind::Terraformed {
            // Native ground still shows between the planted country.
            let bare = smooth(0.58, 0.74, patches(direction, 1_900.0, self.key ^ 0x51));
            colour = mix(colour, NATIVE, bare * 0.85);
            canopy *= 1.0 - bare;
        }
        let ragged = (patches(direction, 420.0, self.key ^ 0xa7) - 0.5) * 0.08;
        let snow = smooth(self.snowline, self.snowline + 0.09, latitude + ragged);
        if snow > 0.5 {
            cover = Cover::Snow;
        }
        Ground {
            colour: mix(colour, SNOW, snow),
            stone: mix([0.37, 0.34, 0.29], [0.56, 0.62, 0.68], snow),
            canopy: canopy * (1.0 - snow),
            cover,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(latitude: f32) -> [f32; 3] {
        [(1.0 - latitude * latitude).sqrt(), latitude, 0.0]
    }

    #[test]
    fn a_mild_world_freezes_towards_its_poles_only() {
        let world = World::of("Earth", 129, 11, 0x1234, 288);
        assert_ne!(world.ground(at(0.1)).cover, Cover::Snow);
        assert_eq!(world.ground(at(0.99)).cover, Cover::Snow);
    }

    #[test]
    fn mars_is_red_desert_and_an_ice_world_is_snow() {
        let mars = World::of("Mars", 125, 9, 7, 288).ground(at(0.2));
        assert_eq!((mars.cover, mars.canopy), (Cover::RedDust, 0.0));
        assert!(mars.colour[0] > mars.colour[1] * 1.3);
        let ice = World::of("Merlin", 127, 10, 7, 269).ground(at(0.2));
        assert_eq!(ice.cover, Cover::Snow);
        assert!(ice.colour[2] > ice.colour[0]);
    }

    #[test]
    fn a_polluted_world_has_dark_rock_and_no_canopy() {
        let mut world = World::of("Hope", 126, 11, 0x1234, 300);
        world.kind = Kind::Polluted;
        world.climate = None;
        let ground = world.ground(at(0.2));
        assert_eq!(ground.canopy, 0.0);
        assert_eq!(ground.cover, Cover::Stain);
        assert!(ground.colour.iter().all(|channel| *channel <= 0.21));
        assert!(ground.stone.iter().all(|channel| *channel < 0.18));
    }

    #[test]
    fn the_pattern_of_patches_is_the_same_each_time_and_in_range() {
        for i in 0..100 {
            let direction = at(i as f32 / 101.0);
            let value = patches(direction, 900.0, 3);
            assert!((0.0..=1.0).contains(&value));
            assert_eq!(value, patches(direction, 900.0, 3));
        }
    }

    #[test]
    fn grass_follows_the_biome_and_is_not_always_green() {
        let here = at(0.2);
        let meadow = grass(Kind::Oxygen, here, 0.8, true, 7);
        assert!(meadow.density > 0.5);
        assert!(
            meadow.colour[1] > meadow.colour[0] && meadow.colour[1] > meadow.colour[2],
            "green meadow: {:?}",
            meadow.colour
        );
        let desert = (0..64)
            .map(|key| grass(Kind::Dust, here, 0.3, true, key))
            .find(|cover| cover.density > 0.0)
            .expect("a dust world with grass");
        assert!(
            desert.colour[0] > desert.colour[2] * 2.0,
            "straw desert: {:?}",
            desert.colour
        );
        // Only some dust worlds have it.
        assert!((0..64).any(|key| grass(Kind::Dust, here, 0.5, true, key).density == 0.0));
        let ice = grass(Kind::Ice, here, 0.5, false, 7);
        assert!(ice.mat && ice.height < 0.12, "{ice:?}");
        assert_eq!(grass(Kind::Other, here, 0.9, true, 7), Grass::NONE);
    }

    #[test]
    fn living_grass_dries_to_straw_and_thins_towards_the_poles() {
        let here = at(0.2);
        let wet = grass(Kind::Oxygen, here, 0.9, true, 3);
        let dry = grass(Kind::Oxygen, here, 0.4, true, 3);
        assert!(wet.density > dry.density);
        assert!(
            wet.colour[1] - wet.colour[0] > dry.colour[1] - dry.colour[0],
            "greener when wet: {:?} {:?}",
            wet.colour,
            dry.colour
        );
        let pole = grass(Kind::Oxygen, at(0.95), 0.9, true, 3);
        assert!(pole.density < wet.density && pole.height < wet.height && pole.mat);
        // Everything stays in range and repeats.
        for kind in [
            Kind::Oxygen,
            Kind::Wet,
            Kind::Dust,
            Kind::Ice,
            Kind::Corrosive,
            Kind::Polluted,
            Kind::Terraformed,
            Kind::Other,
        ] {
            for wet in [0.0, 0.3, 0.7, 1.0] {
                for latitude in [0.0, 0.4, 0.9, 1.0] {
                    let cover = grass(kind, at(latitude), wet, true, 11);
                    assert!((0.0..=1.0).contains(&cover.density));
                    assert!((0.0..=1.0).contains(&cover.translucency));
                    assert!(cover.height >= 0.0 && cover.width >= 0.0);
                    assert!(
                        cover.colour.iter().all(|c| (0.0..=1.0).contains(c)),
                        "{kind:?} {wet} {latitude}: {:?}",
                        cover.colour
                    );
                    assert_eq!(cover, grass(kind, at(latitude), wet, true, 11));
                }
            }
        }
    }
}
