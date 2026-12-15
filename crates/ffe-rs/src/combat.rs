//! The player's laser installation and its firing state (guide: `docs/notes/combat.md`).
//!
//! The original keeps the four mount lasers at `ship+0xd2..+0xd5`, the refire
//! countdown at `+0xe8`, the heat at `+0xea` and the energy at `+0x11e`. The
//! DOS default start (`F998`'s type-0 arm, `ffe.asm:74159`) gives the Saker
//! Mk III (model `0x1f`) one 1MW pulse laser (`0x88`) in the front mount, two
//! `0x82` missiles, a class-2 drive and 1 t of energy (`0x20000000`). The
//! type-1 Ross 154 arm fits the same four combat words. There is no outfitting
//! or save equipment in this port, so the new-game loadout is kept when the
//! development ship list changes the hull.
use ffe_core::laser::{self, FireError, LaserSpec, State};
use ffe_core::second_events::SecondEvents;
use serde::{Deserialize, Serialize};

use crate::camera::{self, ViewMode};
use crate::flight::Flight;
use crate::original_flight::{TICS_PER_SECOND, UNITS_PER_FLIGHT_UNIT};
use crate::ships::ShipStats;

/// The player's laser installation and the three words F931 gates on.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
pub struct Combat {
    /// The front, rear, top and bottom laser equipment codes (`ship+0xd2..+0xd5`).
    #[serde(default)]
    pub lasers: [u8; 4],
    /// The ten missile pylon words (`ship+0xd6..+0xdf`); the low nibble is the
    /// type (`DATA_007220`), bit 0x40 a mine. Saves from before missiles load
    /// with none.
    #[serde(default)]
    pub missiles: [u8; ffe_core::missile::PYLONS],
    /// The energy pool (`+0x11e`); F929 removes each shot's cost.
    #[serde(default)]
    pub energy: u32,
    /// The heat (`+0xea`); F931 refuses above 0xf000 and F938 cools it.
    #[serde(default)]
    pub heat: u16,
    /// The pulse refire countdown (`+0xe8`).
    #[serde(default)]
    pub refire: u16,
    /// The drive byte (`+0xd0`) F270's energy bar scales by.
    #[serde(default)]
    pub drive: u8,
    /// `ship+0xc8 & 1`, the laser cooling booster (equipment is not otherwise
    /// modelled; always false in the port for now).
    #[serde(default)]
    pub cooling_booster: bool,
    /// F152's undispatched day-fraction advance (`DATA_008804 - DATA_008808`,
    /// [`ffe_core::second_events`]): F938's whole-second events come from it.
    /// It is part of the player block the original saves; saves from before it
    /// load with nothing pending.
    #[serde(default)]
    pub pending_events: u32,
}

impl Combat {
    /// F998's default (type-0) arm and its type-1 arm both fit a 1MW pulse
    /// laser in the front mount, a class-2 drive and `0x20000000` energy (one
    /// tonne); the Saker Mk III's other two mounts stay empty.
    pub fn new_game() -> Self {
        let mut missiles = [0; ffe_core::missile::PYLONS];
        missiles[0] = ffe_core::missile::PLAYER_MISSILE;
        missiles[1] = ffe_core::missile::PLAYER_MISSILE;
        Self {
            lasers: [laser::PULSE_1MW, 0, 0, 0],
            missiles,
            energy: 0x2000_0000,
            heat: 0,
            refire: 0,
            drive: 2,
            cooling_booster: false,
            pending_events: ffe_core::second_events::NEW_GAME_PENDING,
        }
    }

    /// F1054's `M` scan: the first non-zero pylon word and its 1-based index
    /// (`ship+0xc4`). `None` when the ship has no missiles.
    pub fn first_missile(&self) -> Option<(usize, u8)> {
        self.missiles
            .iter()
            .position(|code| *code != 0)
            .map(|index| (index + 1, self.missiles[index]))
    }

    /// F1056's actions 0x10-0x19: the 1-based `pylon` and its missile code
    /// when that pylon is loaded (`ship+0xd5 + pylon`).
    pub fn missile_at(&self, pylon: usize) -> Option<(usize, u8)> {
        let code = *self.missiles.get(pylon.checked_sub(1)?)?;
        (code != 0).then_some((pylon, code))
    }

    /// F941: clear the pylon word after a successful launch. `pylon` is the
    /// 1-based index [`Combat::first_missile`] returns.
    pub fn take_missile(&mut self, pylon: usize) -> Option<u8> {
        let slot = self.missiles.get_mut(pylon.checked_sub(1)?)?;
        let code = *slot;
        if code == 0 {
            return None;
        }
        *slot = 0;
        Some(code)
    }

    /// The number of missiles still on the pylons.
    pub fn missile_count(&self) -> usize {
        self.missiles.iter().filter(|code| **code != 0).count()
    }

    /// The original's three mutable words.
    pub fn state(&self) -> State {
        State {
            refire: self.refire,
            heat: self.heat,
            energy: self.energy,
        }
    }

    fn store(&mut self, state: State) {
        self.refire = state.refire;
        self.heat = state.heat;
        self.energy = state.energy;
    }

    /// F931/F930 for one mount. On success the heat, energy and refire words are
    /// updated and the shot's cost and damage returned.
    pub fn fire(&mut self, mount: usize, frame_tics: u32) -> Result<LaserSpec, FireError> {
        let code = *self.lasers.get(mount).unwrap_or(&0);
        let mut state = self.state();
        let result = laser::fire(code, &mut state, frame_tics);
        self.store(state);
        result
    }

    /// F152 for one frame in which the game clock advanced by `tics`: the
    /// whole-second events now due (event 6, F1007/F938). Call it once for
    /// every frame the clock runs, whatever the ship is doing.
    pub fn second_events(&mut self, tics: u32) -> u32 {
        let mut events = SecondEvents::with_pending(self.pending_events);
        let count = events.advance(tics);
        self.pending_events = events.pending();
        count
    }

    /// F208 selecting acceleration step `step`: a 10x..10000x step brings one
    /// whole-second event forward.
    pub fn select_acceleration(&mut self, step: usize) {
        let mut events = SecondEvents::with_pending(self.pending_events);
        events.select_acceleration(step);
        self.pending_events = events.pending();
    }

    /// F730 and F938's laser part for one frame: the refire countdown over the
    /// frame's `frame_tics` and the heat cooling for the `events` whole-second
    /// events F152 dispatched this frame ([`Self::second_events`]).
    pub fn tick(&mut self, frame_tics: u32, events: u32) {
        let mut state = self.state();
        laser::tick_refire(&mut state, frame_tics);
        if events != 0 {
            laser::cool(&mut state, f64::from(events), self.cooling_booster);
        }
        self.store(state);
    }

    /// F270's first gauge value.
    pub fn energy_gauge(&self) -> u32 {
        laser::energy_gauge(self.energy, self.drive)
    }
}

/// F1007's share of F152's `events` for the player in mode `player_mode`
/// (`+0xe8`): the events F938 applies (shield recharge, hull repair, laser
/// cooling and F929's thrust energy). In mode 2, which F1020 sets when the
/// autopilot engages, F1007 runs the autopilot's per-second arrival checks
/// instead of F938 (`ffe.asm:74576`), so none are applied. The hull
/// temperature (`+0x1ec`) cools before that test, in every mode.
pub fn f938_events(events: u32, player_mode: u8) -> u32 {
    if player_mode == ffe_core::traffic::state::AUTOPILOT {
        0
    } else {
        events
    }
}

/// `DATA_009155` for one frame: the elapsed second converted to the original's
/// 1/49710 s tics and scaled by the time-acceleration factor. At 1x a 50 Hz
/// frame is 994 tics and a 60 Hz frame 828. F730 subtracts this word from the
/// refire countdown (`+0xe8`) and F930's beam branch scales by `tics >> 7`, so a
/// frame count or a 50 Hz tick is not a substitute: 0x795c tics is 0.63 s, and
/// 0x795c frames would be ten minutes.
pub fn frame_tics(elapsed: f64, acceleration_factor: f64) -> u32 {
    (elapsed.max(0.0) * TICS_PER_SECOND * acceleration_factor.max(0.0)) as u32
}

/// One frame's visible laser beam: model `0x9c` (156) drawn at the gun, with the
/// ship's (or turret's) axes, exactly as F1776 sets up the duplicate object.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LaserBeam {
    /// Gun position in flight units.
    pub origin: [f64; 3],
    /// The axes the beam is drawn along (right, up, forward), flight space.
    pub axes: [[f64; 3]; 3],
    /// The firing mount (index into the ship's four laser bytes).
    pub mount: usize,
    /// The laser equipment code the beam model reads as global 4, when the gun is
    /// not the player's (an NPC's `+0xd2`); `None` takes the player's mount byte.
    pub code: Option<u8>,
    /// F931's `+0xe6`: the hit distance >> 7 in original position units, or
    /// 0xffff for a miss. The beam model reads it as global 37.
    pub length: u16,
}

/// F931's `+0xe6` for a miss.
pub const MISS_LENGTH: u16 = 0xffff;

/// F931's `+0xe6` for a hit `distance` (original position units) away:
/// `DATA_008712 >> 7`, kept to the low word.
pub fn hit_length(distance: f64) -> u16 {
    ((distance.max(0.0) as i64) >> 7) as u16
}

/// The mount a view fires, F1040: the view itself for 0..3, the front mount in
/// the external and combat views (4 and 6), and no firing in the missile view
/// (5). Returns the mount index into `Combat::lasers`.
pub fn mount(view: ViewMode) -> Option<usize> {
    match view {
        ViewMode::Front => Some(0),
        ViewMode::Rear => Some(1),
        ViewMode::TopTurret => Some(2),
        ViewMode::BottomTurret => Some(3),
        ViewMode::External | ViewMode::Combat => Some(0),
        // F1040's first check: the missile view (5) fires nothing.
        ViewMode::Missile => None,
    }
}

/// FUNC_001513 as the camera uses it.
fn rotate(v1: [f64; 3], v2: [f64; 3], angle: u16) -> ([f64; 3], [f64; 3]) {
    let radians = f64::from(angle) / 65536.0 * std::f64::consts::TAU;
    let (s, c) = radians.sin_cos();
    (
        std::array::from_fn(|i| v1[i] * c + v2[i] * s),
        std::array::from_fn(|i| v2[i] * c - v1[i] * s),
    )
}

/// The axes F1776 draws the beam with, and the direction F931 fires along
/// (the third row): the ship's for front, rear and external, the turret's for
/// the two turret mounts (FUNC_001513 by `+0x204`/`+0x206`, as the camera and
/// F1776 do).
///
/// F931 and F1776 negate only the forward row for the rear mount
/// (`ffe.asm:111376-111378`), not the right row as the rear camera does (F1054
/// negates A and C), so the drawn basis is mirrored.
pub fn mount_axes(state: &Flight, view_mode: ViewMode, turret: [i16; 2]) -> [[f64; 3]; 3] {
    let [right, up, forward] = camera::ship_axes(state);
    match view_mode {
        ViewMode::Rear => [right, up, forward.map(|v| -v)],
        ViewMode::TopTurret | ViewMode::BottomTurret => {
            let (forward, right) = rotate(forward, right, turret[0] as u16);
            let (up, forward) = rotate(up, forward, turret[1] as u16);
            [right, up, forward]
        }
        _ => [right, up, forward],
    }
}

/// The gun's position in flight units. F931/F1776 place it at
/// `forward * zoff + up * yoff`, each word in eighths of an original position
/// unit; the ship statistics give the mount's two words.
///
/// The rows are the *ship's own*, for every mount. F931 and F1776 work the
/// position out before they turn the rows for a turret, so a turret's gun stays
/// at its mount on the hull while only the aim swings. For the rear mount F1776
/// negates both the forward row and the word (`ffe.asm:111374-111378`) and F931
/// uses neither negated, so the position is `+forward * word` in both: the
/// rear gun word is not a distance behind the centre.
pub fn gun_origin(state: &Flight, stats: Option<&ShipStats>, view_mode: ViewMode) -> [f64; 3] {
    let [_, up, forward] = camera::ship_axes(state);
    let words = stats.map_or([0, 0], |stats| match view_mode {
        // The missile view fires nothing (F1040); the front gun is only a
        // harmless placeholder for a caller that asks for a gun origin here.
        ViewMode::Front | ViewMode::External | ViewMode::Missile | ViewMode::Combat => {
            stats.front_gun
        }
        ViewMode::Rear => stats.rear_gun,
        ViewMode::TopTurret => stats.top_turret,
        ViewMode::BottomTurret => stats.bottom_turret,
    });
    // The original's `axis * word * 8 >> 12` (the Q31 row's high word is Q15).
    let scale = 8.0 / UNITS_PER_FLIGHT_UNIT;
    let [along, above] = words.map(|word| f64::from(word) * scale);
    std::array::from_fn(|i| state.position[i] + forward[i] * along + up[i] * above)
}

/// The beam of an NPC's shot (F1776 for any object whose gun fired): the ship's own
/// axes, the gun at its front-gun words (`+0x20`, `+0x22` of the model's statistics)
/// along its forward and up rows, and the laser's code. `centre` is in flight units.
pub fn npc_beam(
    centre: [f64; 3],
    axes: [[f64; 3]; 3],
    stats: Option<&ShipStats>,
    code: u8,
    length: u16,
) -> LaserBeam {
    let [_, up, forward] = axes;
    let words = stats.map_or([0, 0], |stats| stats.front_gun);
    let scale = 8.0 / UNITS_PER_FLIGHT_UNIT;
    let [along, above] = words.map(|word| f64::from(word) * scale);
    LaserBeam {
        origin: std::array::from_fn(|i| centre[i] + forward[i] * along + up[i] * above),
        axes,
        mount: 0,
        code: Some(code),
        length,
    }
}

/// The beam for a shot, ready for `Screen`.
pub fn beam(
    state: &Flight,
    stats: Option<&ShipStats>,
    view_mode: ViewMode,
    turret: [i16; 2],
) -> LaserBeam {
    let axes = mount_axes(state, view_mode, turret);
    LaserBeam {
        origin: gun_origin(state, stats, view_mode),
        axes,
        mount: mount(view_mode).unwrap_or(0),
        code: None,
        length: MISS_LENGTH,
    }
}

/// Re-export the core laser errors for callers that match on them.
pub use ffe_core::laser::FireError as LaserError;

/// F270's three bar bitmap ids (combined table ids; 96 and up are secondary).
pub const GAUGE_BITMAPS: [u32; 3] = [275, 274, 273];

/// The bitmap id of the fixed gunsight, `F1111`'s `0x61` (97).
pub const GUNSIGHT_BITMAP: u32 = 0x61;
/// The bitmap id of the velocity marker, `F1112`'s `0x62` (98).
pub const VELOCITY_MARKER_BITMAP: u32 = 0x62;
/// F1112 draws that bitmap with its top left at the velocity point less this.
pub const VELOCITY_MARKER_OFFSET: (i32, i32) = (-19, -18);
/// F1776's laser-beam model, `0x9c` (156).
pub const BEAM_MODEL: u32 = 0x9c;
/// F1536's shield-hit flash model, `0x9d` (157), drawn at a ship whose shields
/// absorbed a hit (`ship+0x151 & 1`).
pub const SHIELD_FLASH_MODEL: u32 = 0x9d;
/// F942's death object model, `0x9b` (155), created with type 0xb and AI state
/// 0x1c at the destroyed ship. The screen draws it from a
/// `screen::SystemEffect` with global word 4 = `EXPLOSION_MASS`
/// (`ffe_core::effects`); the constant stays here for callers and tests.
pub const DEATH_MODEL: u32 = 0x9b;

/// Screen position of the velocity marker in the front view, F1112: the
/// velocity direction projected as an F1479 point with a small +z offset. A
/// zero velocity sits at the view centre.
pub fn velocity_marker(camera: &camera::Camera, velocity: [f64; 3]) -> Option<(i32, i32)> {
    let [x, y, z] = camera.direction(velocity);
    if x.abs() + y.abs() + z.abs() < 1e-12 {
        return Some((160, 79));
    }
    if z <= 0.0 {
        return None;
    }
    let sx = 160.0 + 256.0 * x / z;
    let sy = 79.0 - 256.0 * y / z;
    // F1112's own bounds, before the -19/-18 draw offset.
    ((15..=0x131).contains(&(sx as i32)) && (15..=0x8f).contains(&(sy as i32)))
        .then_some((sx as i32, sy as i32))
}

/// `DATA_007258`: the F5 page's ship-diagram hot areas (x0, y0, x1, y1 and
/// F1056's action). 0x65 E.C.M., 0x62 Energy Bomb, 0x2f Cloud Analyser
/// display, 0x64 camera/mining, 0x74 target, 0x63 chaff, and 0x10-0x19 the
/// ten missile pylons.
const F5_AREAS: [(i32, i32, i32, i32, u8); 16] = [
    (0x0c, 0xbe, 0x1c, 0xc5, 0x65),
    (0x2c, 0x9c, 0x3f, 0xaa, 0x62),
    (0x12, 0xa9, 0x21, 0xb3, 0x2f),
    (0x00, 0x9d, 0x13, 0xab, 0x64),
    (0x18, 0x9e, 0x29, 0xa6, 0x74),
    (0x11, 0xb3, 0x1b, 0xba, 0x63),
    (0x10, 0xa6, 0x16, 0xae, 0x10),
    (0x23, 0xa6, 0x29, 0xae, 0x11),
    (0x0b, 0xa9, 0x11, 0xb1, 0x12),
    (0x28, 0xa8, 0x2e, 0xb0, 0x13),
    (0x03, 0xaa, 0x09, 0xb2, 0x14),
    (0x2d, 0xab, 0x33, 0xb3, 0x15),
    (0x03, 0xb6, 0x09, 0xbe, 0x16),
    (0x26, 0xb5, 0x2c, 0xbd, 0x17),
    (0x0a, 0xb3, 0x10, 0xbb, 0x18),
    (0x1f, 0xb2, 0x25, 0xba, 0x19),
];

/// The F1056 action of a click at the 320 x 200 point (`x`, `y`) on the F5
/// page. As with `DATA_007259`/`DATA_007684`, a click inside several areas
/// takes the last in the table, so a pylon wins over the system area around it.
pub fn f5_action(x: i32, y: i32) -> Option<u8> {
    F5_AREAS
        .iter()
        .rev()
        .find(|area| (area.0..=area.2).contains(&x) && (area.1..=area.3).contains(&y))
        .map(|area| area.4)
}

/// The 1-based pylon F1056's action 0x10-0x19 selects (`+0xc4 = action - 0xf`).
pub fn f5_pylon(action: u8) -> Option<usize> {
    (0x10..=0x19)
        .contains(&action)
        .then(|| usize::from(action - 0xf))
}

/// The Modern gimbal's cone as the cosine of its half-angle (about 12
/// degrees), and the range it works at (mm, 3 km).
pub const GIMBAL_COS: f64 = 0.978;
pub const GIMBAL_RANGE: f64 = 3_000_000.0;

/// The Modern gimbal: when a target is locked and lies inside the cone and
/// range, the shot bends from `aim` onto it; otherwise it fires straight. The
/// original's laser is fixed - this is a port-only aid.
pub fn gimbal_aim(origin: [i64; 3], aim: [f64; 3], target: Option<[i64; 3]>) -> [f64; 3] {
    let Some(target) = target else {
        return aim;
    };
    let delta: [f64; 3] = std::array::from_fn(|axis| (target[axis] - origin[axis]) as f64);
    let range = delta.iter().map(|value| value * value).sum::<f64>().sqrt();
    if range <= 1.0 || range > GIMBAL_RANGE {
        return aim;
    }
    let unit = delta.map(|value| value / range);
    let alignment = unit.iter().zip(aim).map(|(a, b)| a * b).sum::<f64>();
    if alignment >= GIMBAL_COS {
        unit
    } else {
        aim
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn f5_areas_map_to_f1056_actions() {
        assert_eq!(f5_action(0x13, 0xaa), Some(0x10));
        assert_eq!(f5_pylon(0x10), Some(1));
        assert_eq!(f5_action(0x20, 0xb5), Some(0x19));
        assert_eq!(f5_pylon(0x19), Some(10));
        assert_eq!(f5_action(0x10, 0xc0), Some(0x65));
        assert_eq!(f5_action(0x3a, 0xa0), Some(0x62));
        assert_eq!(f5_action(0x15, 0xb8), Some(0x63));
        assert_eq!(f5_action(200, 100), None);
        assert_eq!(f5_pylon(0x65), None);
        let mut combat = Combat::default();
        combat.missiles[2] = 7;
        assert_eq!(combat.missile_at(3), Some((3, 7)));
        assert_eq!(combat.missile_at(1), None);
        assert_eq!(combat.missile_at(0), None);
    }

    fn flight() -> Flight {
        Flight {
            mode: crate::flight::Mode::Flight,
            position: [0.0; 3],
            axes: Some([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]),
            ..Flight::default()
        }
    }

    #[test]
    fn the_saker_start_has_f998s_front_pulse_laser_and_two_missiles() {
        let combat = Combat::new_game();
        // F998 type 0: front 0x88; the Saker's rear/turret mounts stay empty.
        assert_eq!(combat.lasers, [laser::PULSE_1MW, 0, 0, 0]);
        assert_eq!(
            combat.missiles,
            [
                ffe_core::missile::PLAYER_MISSILE,
                ffe_core::missile::PLAYER_MISSILE,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                0
            ]
        );
        assert_eq!(combat.missile_count(), 2);
        assert_eq!(
            combat.first_missile(),
            Some((1, ffe_core::missile::PLAYER_MISSILE))
        );
        assert_eq!(combat.energy, 0x2000_0000);
        assert_eq!(combat.drive, 2);
        assert_eq!(combat.energy_gauge(), 0xffe0);
    }

    #[test]
    fn frame_tics_are_data_009155_and_clear_the_pulse_refire() {
        // DATA_009155 at 1x: elapsed seconds in 1/49710 s tics.
        assert_eq!(frame_tics(0.02, 1.0), 994);
        assert_eq!(frame_tics(1.0 / 60.0, 1.0), 828);
        assert_eq!(frame_tics(1.0 / 144.0, 1.0), 345);
        // The time-acceleration factor multiplies the frame time (1x = 994).
        assert_eq!(frame_tics(1.0 / 60.0, 10.0), 8283);
        assert_eq!(frame_tics(0.0, 1.0), 0);

        // A 1MW pulse writes 0x795c tics to the refire word. At 60 Hz that is
        // 38 frames (0.63 s), not 0x795c frames (ten minutes); the second shot
        // then succeeds.
        let tics = frame_tics(1.0 / 60.0, 1.0);
        let mut combat = Combat::new_game();
        assert!(combat.fire(0, tics).is_ok());
        let mut frames = 0;
        while combat.refire != 0 {
            combat.tick(tics, 0);
            frames += 1;
            assert!(frames <= 39, "the refire word did not clear");
        }
        assert_eq!(frames, 38);
        assert_eq!(combat.fire(0, tics).unwrap().damage, 50);

        // The same wall time at 10x clears the word ten times sooner: the
        // original's countdown is in accelerated tics.
        let tics = frame_tics(1.0 / 60.0, 10.0);
        combat.refire = ffe_core::laser::PULSE_REFIRE;
        let mut frames = 0;
        while combat.refire != 0 {
            combat.tick(tics, 0);
            frames += 1;
            assert!(frames < 10);
        }
        assert_eq!(frames, 4);
    }

    #[test]
    fn the_autopilot_mode_skips_f938() {
        assert_eq!(f938_events(7, 0), 7);
        assert_eq!(f938_events(7, ffe_core::traffic::state::AUTOPILOT), 0);
        assert_eq!(f938_events(7, 0x26), 7);
    }

    #[test]
    fn the_missile_scan_finds_the_first_pylon_and_clears_it() {
        let mut combat = Combat::new_game();
        assert_eq!(
            combat.take_missile(1),
            Some(ffe_core::missile::PLAYER_MISSILE)
        );
        assert_eq!(combat.missiles[0], 0);
        assert_eq!(combat.missile_count(), 1);
        assert_eq!(
            combat.first_missile(),
            Some((2, ffe_core::missile::PLAYER_MISSILE))
        );
        assert_eq!(combat.take_missile(1), None);
        assert_eq!(
            combat.take_missile(2),
            Some(ffe_core::missile::PLAYER_MISSILE)
        );
        assert_eq!(combat.first_missile(), None);
        assert_eq!(combat.take_missile(0), None);
        assert_eq!(combat.take_missile(99), None);
    }

    #[test]
    fn firing_uses_the_mount_and_updates_the_words() {
        let mut combat = Combat::new_game();
        let shot = combat.fire(0, 994).unwrap();
        assert_eq!((shot.damage, shot.heat, shot.energy), (50, 400, 800));
        assert_eq!(combat.heat, 400);
        assert_eq!(combat.energy, 0x2000_0000 - 800);
        assert_eq!(combat.refire, laser::PULSE_REFIRE);
        assert_eq!(combat.fire(0, 994), Err(ffe_core::laser::FireError::Refire));
        // No rear, turret or bottom laser on the new-game hull.
        for mount in 1..4 {
            assert_eq!(
                combat.fire(mount, 994),
                Err(ffe_core::laser::FireError::NoLaser)
            );
        }
        combat.tick(laser::PULSE_REFIRE as u32, 0);
        assert_eq!(combat.refire, 0);
        assert!(combat.fire(0, 994).is_ok());
    }

    #[test]
    fn mounts_fire_from_the_view_that_is_showing() {
        assert_eq!(mount(ViewMode::Front), Some(0));
        assert_eq!(mount(ViewMode::Rear), Some(1));
        assert_eq!(mount(ViewMode::TopTurret), Some(2));
        assert_eq!(mount(ViewMode::BottomTurret), Some(3));
        assert_eq!(mount(ViewMode::External), Some(0));
        // F1040: view 5 does nothing.
        assert_eq!(mount(ViewMode::Missile), None);
    }

    #[test]
    fn gun_offsets_follow_f931s_word_scale() {
        let state = flight();
        let mut block = [0u8; 48];
        let word = |block: &mut [u8; 48], offset: usize, value: i16| {
            block[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
        };
        word(&mut block, 0x04, 1);
        word(&mut block, 0x06, 25);
        word(&mut block, 0x18, 1500);
        word(&mut block, 0x1a, 30);
        word(&mut block, 0x20, 1300);
        word(&mut block, 0x24, 800);
        word(&mut block, 0x28, 36);
        word(&mut block, 0x2a, 30);
        word(&mut block, 0x2c, 64);
        word(&mut block, 0x2e, 34);
        let stats = ShipStats::from_block(&block).unwrap();
        let origin = gun_origin(&state, Some(&stats), ViewMode::Front);
        let along = 1300.0 * 8.0 / UNITS_PER_FLIGHT_UNIT;
        assert!((origin[2] - along).abs() < 1e-12, "{origin:?}");
        assert!((origin[0]).abs() < 1e-12 && (origin[1]).abs() < 1e-12);
        // F931 and F1776 negate the rear gun word and the forward row together
        // (`ffe.asm:111374-111378`), so the position is +forward * word: ahead of
        // the centre, with the ray going backwards.
        let rear = gun_origin(&state, Some(&stats), ViewMode::Rear);
        assert!((rear[2] - 800.0 * 8.0 / UNITS_PER_FLIGHT_UNIT).abs() < 1e-12);
        assert_eq!(
            mount_axes(&state, ViewMode::Rear, [0, 0])[2],
            [0.0, 0.0, -1.0]
        );
    }

    #[test]
    fn the_modern_gimbal_bends_only_inside_its_cone_and_range() {
        let origin = [0; 3];
        let aim = [0.0, 0.0, 1.0];
        // A target 1 km ahead and a little to the side: inside the cone.
        let target = [100_000, 0, 1_000_000];
        let bent = gimbal_aim(origin, aim, Some(target));
        let length = target
            .iter()
            .map(|value| (*value as f64).powi(2))
            .sum::<f64>()
            .sqrt();
        for axis in 0..3 {
            assert!((bent[axis] - target[axis] as f64 / length).abs() < 1e-12);
        }
        // Outside the cone (45 degrees off) it stays straight.
        assert_eq!(
            gimbal_aim(origin, aim, Some([1_000_000, 0, 1_000_000])),
            aim
        );
        // Beyond the gimbal range it stays straight.
        assert_eq!(
            gimbal_aim(origin, aim, Some([0, 0, GIMBAL_RANGE as i64 + 1])),
            aim
        );
        // No lock, no bend.
        assert_eq!(gimbal_aim(origin, aim, None), aim);
    }

    #[test]
    fn velocity_marker_is_the_prograde_direction_only() {
        let camera = camera::Camera {
            position: [0.0; 3],
            axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        };
        assert_eq!(velocity_marker(&camera, [0.0, 0.0, 100.0]), Some((160, 79)));
        assert_eq!(
            velocity_marker(&camera, [20.0, 0.0, 100.0]),
            Some((211, 79))
        );
        assert_eq!(velocity_marker(&camera, [0.0, 0.0, -100.0]), None);
        assert_eq!(velocity_marker(&camera, [0.0, 0.0, 0.0]), Some((160, 79)));
    }
}
