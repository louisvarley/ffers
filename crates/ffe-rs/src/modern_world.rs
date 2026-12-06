//! The Modern engine's description of a world: what kind of place it is and what its sky is doing.
//!
//! **Modern graphics only.** Classic never calls anything here, and nothing here reaches the
//! simulation: the functions take plain numbers copied from the original's body record and
//! return plain numbers. Visual "randomness" is a hash of the body's seed and a place, never a
//! draw from the game's random stream (`docs/MODERN_WORLDS.md`, rule 2).
//!
//! Two parts:
//!
//! * [`WorldProfile`] turns the original's facts (surface model, type, temperature, seed, air)
//!   into the facts every Modern effect reads (biome, sea, snow line, hash key).
//! * [`tide`], [`solar_hour`] and [`moon_phase`] work out the sky's cycles from the original's
//!   orbits and the game clock, and [`visibility`] fades an effect that would strobe at the
//!   high time-acceleration steps.

use std::f64::consts::TAU;

/// What a body's surface model says it is. Slots follow the original's planet models, as
/// `modern3d::weather` already groups them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// 123, 124: corrosive or methane air.
    Corrosive,
    /// 125, 126: oxygen world.
    Oxygen,
    /// 127: ice world.
    Ice,
    /// 128, 129: wet (Sol's Earth is 129).
    Wet,
    /// 447: polluted. Wet air and cloud, but no plants or clear sea.
    Polluted,
    /// 130, 132, 133: dust world.
    Dust,
    /// 131: terraformed world.
    Terraformed,
    /// Anything else: no air to speak of, or not a planet surface.
    Other,
}

impl Kind {
    pub fn from_model(model: u32) -> Self {
        match model {
            123 | 124 => Self::Corrosive,
            125 | 126 => Self::Oxygen,
            127 => Self::Ice,
            128 | 129 => Self::Wet,
            447 => Self::Polluted,
            130 | 132 | 133 => Self::Dust,
            131 => Self::Terraformed,
            _ => Self::Other,
        }
    }

    /// The kinds whose surface the original draws with a sea.
    pub fn temperate(self) -> bool {
        matches!(self, Self::Oxygen | Self::Wet | Self::Terraformed)
    }

    /// Clear-air skies and water clouds on these models use a blue daylight profile.
    pub(crate) fn blue_daylight(self) -> bool {
        self.temperate() || self == Self::Ice
    }

    pub fn heading_stable(self) -> bool {
        matches!(
            self,
            Self::Ice | Self::Dust | Self::Corrosive | Self::Polluted
        )
    }
}

/// Select surface geology from original solid-world model slots.
pub(crate) fn geology(
    model: u32,
    seed: u32,
    origin: Option<[f32; 3]>,
) -> Option<ffe_render::TerrainGeology> {
    use ffe_render::GeologyKind;
    let kind = match model {
        118..=122 => GeologyKind::Airless,
        130 | 132 | 133 => GeologyKind::Dust,
        127 => GeologyKind::Ice,
        123..=126 | 128 | 129 | 131 => GeologyKind::Layered,
        _ => return None,
    };
    Some(ffe_render::TerrainGeology {
        kind,
        seed: (pcg(seed) >> 16) as u16,
        origin,
    })
}

/// What a sea is made of at this temperature.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sea {
    None,
    Liquid,
    Frozen,
}

/// A world as the Modern engine sees it. Cheap to build; keep one per body.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorldProfile {
    pub kind: Kind,
    /// Plants grow (types 9 to 11, or a temperate model when the type is not known).
    pub vegetation: bool,
    pub sea: Sea,
    /// Temperature in kelvin, if the original gave one.
    pub temperature: Option<u16>,
    /// Sine of the latitude where ground starts to freeze (negative: frozen everywhere).
    pub snowline: f32,
    /// Atmospheric extent as the generator gives it: 0 is airless.
    pub air: f32,
    /// Key for [`hash`]: every procedural choice on this body comes from it.
    pub key: u32,
}

impl WorldProfile {
    /// Build the profile from the original's record for a body.
    pub fn from_sim(
        model: u32,
        system_type: Option<u16>,
        seed: u32,
        temperature: Option<u16>,
        air: f32,
    ) -> Self {
        let kind = Kind::from_model(model);
        let vegetation = system_type.map_or(kind.temperate(), |t| matches!(t, 9..=11));
        let snowline = if kind == Kind::Ice {
            -0.09
        } else {
            temperature.map_or(0.91, |k| {
                (0.82 + (f32::from(k) - 263.0) * 0.004).clamp(0.24, 1.12)
            })
        };
        let cold = temperature.is_some_and(|k| k < 273);
        let sea = if kind == Kind::Ice || (kind.temperate() && cold) {
            Sea::Frozen
        } else if kind.temperate() {
            Sea::Liquid
        } else {
            Sea::None
        };
        Self {
            kind,
            vegetation,
            sea,
            temperature,
            snowline,
            air,
            key: seed.wrapping_mul(0x9e37_79b9),
        }
    }
}

/// A well-mixed 32-bit hash (PCG output function) of `value`.
pub fn pcg(value: u32) -> u32 {
    let state = value.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
    let word = ((state >> ((state >> 28) + 4)) ^ state).wrapping_mul(277_803_737);
    (word >> 22) ^ word
}

/// A repeatable value in `[0, 1)` for `(profile key, place, feature)`. The same inputs always
/// give the same answer, on any machine, whichever way the camera approached.
pub fn hash(key: u32, place: [i32; 3], feature: u32) -> f32 {
    let mut h = pcg(key ^ feature.wrapping_mul(0x85eb_ca6b));
    for coordinate in place {
        h = pcg(h ^ coordinate as u32);
    }
    (h >> 8) as f32 / 16_777_216.0
}

/// A body that raises tides on this one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TidalBody {
    /// The body's mass over this body's mass.
    pub mass_ratio: f64,
    /// The distance between them over this body's radius.
    pub distance_radii: f64,
    /// Its angular rate round this body, radians per game second (negative: retrograde).
    pub angular_rate: f64,
    /// Its angle at game time zero, radians.
    pub phase: f64,
}

/// Equilibrium height in metres from one body at the current observed angle.
pub(crate) fn equilibrium_tide(
    radius: f64,
    mass_ratio: f64,
    distance_radii: f64,
    cosine: f64,
) -> f64 {
    mass_ratio * radius / distance_radii.powi(3) * (3.0 * cosine.powi(2) - 1.0) * 0.5
}

/// Equilibrium tide height in metres at `latitude` and `longitude` (radians) at game time
/// `seconds`, for a body that spins at `rotation_rate` radians per game second and has the
/// bodies `tidal` raising tides, all orbiting in the equatorial plane (the original has no
/// axial tilt). Positive is above the mean level. A body whose angular rate equals the
/// rotation rate (tidal locking) gives a permanent bulge.
///
/// The height under a body is `A (3 cos^2 t - 1) / 2` where `t` is the angle between the point
/// and the body and `A = (m / M) (R / d)^3 R`; the range from the high to the low point is
/// `1.5 A`. Earth's Moon gives about 0.54 m, the Sun about 0.25 m.
pub fn tide(
    radius_m: f64,
    rotation_rate: f64,
    tidal: &[TidalBody],
    latitude: f64,
    longitude: f64,
    seconds: f64,
) -> f64 {
    tidal
        .iter()
        .map(|body| {
            let hour_angle =
                longitude + rotation_rate * seconds - body.angular_rate * seconds - body.phase;
            let cos_t = latitude.cos() * hour_angle.cos();
            equilibrium_tide(radius_m, body.mass_ratio, body.distance_radii, cos_t)
        })
        .sum()
}

/// Fraction of a day (0 midnight, 0.5 noon) at `longitude` (radians, east positive) when the
/// star stands over longitude zero at game time zero and the body turns `rotation_rate`
/// radians per game second relative to the star (its solar day).
pub fn solar_hour(rotation_rate: f64, longitude: f64, seconds: f64) -> f64 {
    ((longitude + rotation_rate * seconds) / TAU + 0.5).rem_euclid(1.0)
}

/// How much of a moon's disc is lit as seen from the body it orbits (0 new, 1 full), for
/// circular coplanar orbits: the moon's angular rate and the body's rate round the star give
/// the synodic cycle.
pub fn moon_phase(moon_rate: f64, year_rate: f64, phase: f64, seconds: f64) -> f64 {
    let elongation = (moon_rate - year_rate) * seconds + phase;
    (1.0 - elongation.cos()) / 2.0
}

/// How fully a cyclic effect (a tide, a cloud deck's drift, a day cycle) should show at the
/// current time acceleration. `cycle_seconds` is its length in game seconds and `rate` the
/// game seconds per real second. A cycle that passes in 30 real seconds or more shows fully;
/// one that passes in 3 real seconds or less is faded out (the caller shows its long-term
/// average instead); in between is smooth. Dust vanished at 10000x for the same reason from
/// the other side: effects must be written for the rate they are shown at.
pub fn visibility(cycle_seconds: f64, rate: f64) -> f32 {
    if cycle_seconds <= 0.0 || rate <= 0.0 {
        return 1.0;
    }
    let real = cycle_seconds / rate;
    let x = ((real - 3.0) / 27.0).clamp(0.0, 1.0);
    (x * x * (3.0 - 2.0 * x)) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    const EARTH_RADIUS: f64 = 6_371_000.0;

    fn moon() -> TidalBody {
        TidalBody {
            mass_ratio: 0.0123,
            distance_radii: 384_400.0 / 6_371.0,
            angular_rate: TAU / (27.32 * 86_400.0),
            phase: 0.0,
        }
    }

    fn sun() -> TidalBody {
        TidalBody {
            mass_ratio: 332_946.0,
            distance_radii: 149_600_000.0 / 6_371.0,
            angular_rate: TAU / (365.25 * 86_400.0),
            phase: 0.0,
        }
    }

    /// Highest minus lowest over a day at the equator.
    fn range(tidal: &[TidalBody], rotation_rate: f64) -> f64 {
        let (mut high, mut low) = (f64::MIN, f64::MAX);
        for step in 0..2880 {
            let h = tide(
                EARTH_RADIUS,
                rotation_rate,
                tidal,
                0.0,
                0.0,
                f64::from(step) * 30.0,
            );
            high = high.max(h);
            low = low.min(h);
        }
        high - low
    }

    const EARTH_SPIN: f64 = TAU / 86_164.1;

    #[test]
    fn the_moon_raises_half_a_metre_and_the_sun_a_quarter() {
        let lunar = range(&[moon()], EARTH_SPIN);
        let solar = range(&[sun()], EARTH_SPIN);
        assert!((lunar - 0.535).abs() < 0.03, "moon {lunar}");
        assert!((solar - 0.246).abs() < 0.03, "sun {solar}");
        assert!(lunar / solar > 2.0 && lunar / solar < 2.4);
    }

    #[test]
    fn a_world_with_no_moon_has_only_the_small_solar_tide() {
        assert!(range(&[sun()], EARTH_SPIN) < range(&[moon(), sun()], EARTH_SPIN));
        assert_eq!(tide(EARTH_RADIUS, EARTH_SPIN, &[], 0.3, 1.0, 1234.0), 0.0);
    }

    #[test]
    fn tides_are_semidiurnal_with_the_moons_longer_period() {
        // High water repeats about every 12 h 25 min.
        // A longitude where the tide is changing fastest, so a wrong period shows.
        let at = |t: f64| tide(EARTH_RADIUS, EARTH_SPIN, &[moon()], 0.0, 0.7, t);
        let period = 12.0 * 3600.0 + 25.0 * 60.0 + 14.0;
        for start in [0.0, 5000.0, 40_000.0] {
            assert!((at(start) - at(start + period)).abs() < 0.01, "{start}");
        }
        // And not after exactly half a solar day.
        assert!((at(0.0) - at(43_200.0)).abs() > 0.02);
    }

    #[test]
    fn spring_tides_are_bigger_than_neap_tides() {
        let both = |sun_phase: f64| {
            let mut s = sun();
            s.phase = sun_phase;
            // Freeze the orbital motion so only the alignment differs.
            s.angular_rate = moon().angular_rate;
            range(&[moon(), s], EARTH_SPIN)
        };
        assert!(both(0.0) > both(std::f64::consts::FRAC_PI_2) + 0.1);
    }

    #[test]
    fn a_locked_world_has_a_permanent_bulge_and_no_cycle() {
        let body = TidalBody {
            mass_ratio: 0.01,
            distance_radii: 20.0,
            angular_rate: 0.00002,
            phase: 0.0,
        };
        let a = tide(EARTH_RADIUS, 0.00002, &[body], 0.0, 0.0, 0.0);
        let b = tide(EARTH_RADIUS, 0.00002, &[body], 0.0, 0.0, 1.0e7);
        assert!((a - b).abs() < 1e-6);
        // The bulge faces the body and the poles sink.
        let pole = tide(
            EARTH_RADIUS,
            0.00002,
            &[body],
            std::f64::consts::FRAC_PI_2,
            0.0,
            0.0,
        );
        assert!(a > 0.0 && pole < 0.0);
    }

    #[test]
    fn the_solar_hour_runs_from_midnight_through_noon() {
        let day = 86_400.0;
        let rate = TAU / day;
        assert!((solar_hour(rate, 0.0, 0.0) - 0.5).abs() < 1e-9);
        assert!(
            (solar_hour(rate, 0.0, day / 2.0) - 0.0).abs() < 1e-9
                || (solar_hour(rate, 0.0, day / 2.0) - 1.0).abs() < 1e-9
        );
        // East of the star's longitude it is later in the day.
        assert!(solar_hour(rate, 0.5, 0.0) > solar_hour(rate, 0.0, 0.0));
        assert!((solar_hour(rate, 0.0, day) - solar_hour(rate, 0.0, 0.0)).abs() < 1e-9);
    }

    #[test]
    fn a_moon_cycles_through_its_phases_in_the_synodic_month() {
        let moon_rate = TAU / (27.32 * 86_400.0);
        let year_rate = TAU / (365.25 * 86_400.0);
        let synodic = TAU / (moon_rate - year_rate) / 86_400.0;
        assert!((synodic - 29.53).abs() < 0.01, "{synodic}");
        let new = moon_phase(moon_rate, year_rate, 0.0, 0.0);
        let full = moon_phase(moon_rate, year_rate, 0.0, synodic * 43_200.0);
        let again = moon_phase(moon_rate, year_rate, 0.0, synodic * 86_400.0);
        assert!(new < 1e-9 && (full - 1.0).abs() < 1e-9 && again < 1e-9);
    }

    #[test]
    fn fast_effects_fade_out_at_high_time_acceleration() {
        let day = 86_400.0;
        // A day passing in 86 400 s of real time (1x) shows fully; at 1000x it passes in
        // 86 s, still fine; at 10 000x it passes in 8.6 s, mostly faded; at 100 000x gone.
        assert_eq!(visibility(day, 1.0), 1.0);
        assert_eq!(visibility(day, 1000.0), 1.0);
        let fast = visibility(day, 10_000.0);
        assert!(fast > 0.0 && fast < 0.6, "{fast}");
        assert_eq!(visibility(day, 100_000.0), 0.0);
        // Monotonic in the rate.
        let mut last = 1.0;
        for rate in [1.0, 100.0, 2000.0, 5000.0, 9000.0, 20_000.0] {
            let v = visibility(day, rate);
            assert!(v <= last);
            last = v;
        }
    }

    #[test]
    fn kinds_follow_the_model_groups() {
        assert_eq!(Kind::from_model(129), Kind::Wet);
        assert_eq!(Kind::from_model(447), Kind::Polluted);
        assert!(!Kind::Polluted.temperate());
        assert_eq!(Kind::from_model(131), Kind::Terraformed);
        assert_eq!(Kind::from_model(127), Kind::Ice);
        assert_eq!(Kind::from_model(130), Kind::Dust);
        assert_eq!(Kind::from_model(3), Kind::Other);
        assert!(Kind::Oxygen.temperate() && !Kind::Dust.temperate());
    }

    #[test]
    fn weather_uses_the_profiles_snowline_and_vegetation() {
        let rows = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        for model in [123, 125, 126, 127, 128, 129, 130, 131, 132, 133, 447] {
            for temp in [None, Some(200), Some(263), Some(290), Some(400)] {
                for kind in [None, Some(5), Some(9), Some(11)] {
                    let climate = crate::modern3d::weather(model, kind, 7, temp, 0.12, 0.0, rows)
                        .expect("a world with air");
                    let profile = WorldProfile::from_sim(model, kind, 7, temp, 0.12);
                    assert_eq!(profile.snowline, climate.snowline, "{model} {temp:?}");
                    assert_eq!(profile.vegetation, climate.vegetation, "{model} {kind:?}");
                }
            }
        }
    }

    #[test]
    fn seas_freeze_with_the_temperature_and_dry_worlds_have_none() {
        let p = |model, temp| WorldProfile::from_sim(model, Some(9), 1, temp, 0.1);
        assert_eq!(p(129, Some(288)).sea, Sea::Liquid);
        assert_eq!(p(129, Some(250)).sea, Sea::Frozen);
        assert_eq!(p(127, Some(288)).sea, Sea::Frozen);
        assert_eq!(p(130, Some(300)).sea, Sea::None);
        assert_eq!(p(129, None).sea, Sea::Liquid);
    }

    #[test]
    fn hashes_repeat_and_spread() {
        let a = hash(5, [10, -3, 7], 1);
        assert_eq!(a, hash(5, [10, -3, 7], 1));
        assert_ne!(a, hash(5, [10, -3, 8], 1));
        assert_ne!(a, hash(5, [10, -3, 7], 2));
        assert_ne!(a, hash(6, [10, -3, 7], 1));
        let mean = (0..4096)
            .map(|i| f64::from(hash(9, [i, i / 3, 0], 4)))
            .sum::<f64>()
            / 4096.0;
        assert!((mean - 0.5).abs() < 0.03, "{mean}");
        assert!((0..4096).all(|i| (0.0..1.0).contains(&hash(9, [i, 0, 0], 4))));
    }
}
