//! The way in and out: the lift's tunnel carried on to a station's outer door, so that a
//! launch and a docking are each one scene between the lift and open space.
//!
//! The original shows the lift, then the station's own model from inside while the outer
//! door opens, then flight. Here one tunnel is drawn through all three. It is measured in
//! the cage's units and stands on the station's docking axis. The lift stages carry the
//! cockpit [`ADVANCE`] along it while the ship itself stays at the launch seat. On a large
//! station flight makes that up evenly, so the cockpit passes the door as the ship passes
//! the station's docking face. Most stations' faces are only a short way past the seat;
//! their tunnel is [`SHORTEST`] long and is flown at the ship's own speed.
//!
//! Docking, the station catches the ship just short of its entrance and holds it for the
//! original's aligning time ([`Align`]), shown there from outside. Here the cockpit has
//! just passed the tunnel's outer door: over that time the view comes level with the lift
//! and glides in to the lift's first pose.

use super::kit::{scaled, Finish, Kit, Wall, PLATE};
use super::lift::{self, CEILING, FLOOR, HALF, MOUTH, SECTION};
use crate::navigation::{Kind, Navigator, LAUNCH_SEAT};
use ffe_core::traffic::{state, STAGE_TIMEOUT};

/// How far past the cage's origin the last lift stage leaves the cockpit.
pub const ADVANCE: f32 = 196_608.0;

/// The shortest tunnel, which leaves the outer door well ahead of the lift.
const SHORTEST: f32 = 650_000.0;

/// The length of a bay of the tunnel, near enough.
const BAY: f32 = 26_000.0;

/// How far ahead of the cockpit, and behind it, the tunnel is built in full.
const NEAR: [f32; 2] = [-150_000.0, 450_000.0];

/// The tunnel of one frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WayOut {
    /// The outer door's distance along the cage's axis.
    pub length: f32,
    /// How far the outer door is shut: 1 shut, 0 open.
    pub shut: f32,
    /// The cockpit's distance along the same axis.
    pub eye: f32,
}

/// One station's tunnel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Run {
    /// The outer door's distance along the cage's axis.
    pub length: f32,
    /// How far the ship flies from the launch seat as the cockpit reaches that door.
    pub flight: f32,
}

/// The tunnel of a station whose docking face is `front` from its centre.
pub fn run(front: f64) -> Run {
    let beyond = (front - f64::from(LAUNCH_SEAT)) as f32;
    let length = beyond.max(SHORTEST);
    Run {
        length,
        flight: beyond.max(length - ADVANCE),
    }
}

/// A station model's docking face as [`crate::docking::Port`] takes it.
pub fn face(front: Option<f64>, radius: f64) -> f64 {
    front
        .filter(|front| *front > 0.1 * radius)
        .unwrap_or(0.25 * radius)
}

/// The tunnel of this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Passage {
    pub station: usize,
    /// How far its outer door is shown shut: 1 shut, 0 open.
    pub shut: f32,
    /// Docking, rather than launching.
    pub arriving: bool,
}

/// The station whose tunnel the ship is in this frame, from the touch of a docking until
/// the lift's door shuts, and from the lift's door opening on a launch until the ship is
/// out. `left` keeps the station between frames once a launch is over. `ship` is the
/// player's place in millimetres.
pub fn passage(
    nav: &Navigator,
    left: &mut Option<usize>,
    flying: bool,
    ship: [i64; 3],
) -> Option<Passage> {
    // Thargoid stations keep their own look.
    let built = |index: usize| {
        let body = nav.bodies.get(index)?;
        let port = nav.port(index)?;
        (body.kind == Kind::Station && !matches!(body.model, 0x45 | 0x4f)).then_some((body, port))
    };
    let open = |index: usize| f32::from(nav.door(index)) / 65_535.0;
    if let Some(sequence) = nav.sequence {
        *left = None;
        let station = sequence.station;
        built(station)?;
        let arriving = !sequence.launching;
        let shut = if arriving {
            // Open as the ship comes through it, then shutting behind.
            if sequence.stages.state == state::ALIGN {
                0.0
            } else {
                match sequence.stages.drawn? {
                    (state::OPEN_DOOR, left) => 1.0 - left as f32 / STAGE_TIMEOUT as f32,
                    (state::INTO_LIFT | state::TURN | state::CLOSE_DOOR, _) => 1.0,
                    _ => return None,
                }
            }
        } else if sequence.stages.state == state::LAUNCHING_STATION {
            // The door opens as the game opens it.
            open(station)
        } else {
            let stage = sequence.stages.drawn?.0;
            matches!(stage, state::LAUNCH_OPEN | state::LAUNCH_OUT).then_some(1.0)?
        };
        if !arriving {
            *left = Some(station);
        }
        return Some(Passage {
            station,
            shut,
            arriving,
        });
    }
    let station = (*left)?;
    let near = flying
        && built(station).is_some_and(|(body, port)| {
            let from: [f64; 3] = std::array::from_fn(|k| (ship[k] - body.position[k]) as f64);
            let along: f64 = (0..3).map(|k| from[k] * port.axis[k]).sum();
            let range = from.iter().map(|v| v * v).sum::<f64>().sqrt();
            let end = f64::from(LAUNCH_SEAT) + f64::from(run(port.front).flight);
            along < end * 1.05 && range < end * 2.0
        });
    if !near {
        *left = None;
        return None;
    }
    // The door stays open for as long as the ship is in the tunnel. The game lets its own
    // door go once the ship is clear of the station's model, which is sooner than this
    // longer way out is flown.
    Some(Passage {
        station,
        shut: 0.0,
        arriving: false,
    })
}

/// The length of the tunnel a docking comes in by.
pub const ARRIVAL: f32 = 450_000.0;

/// Where the cockpit starts it, just inside the outer door.
const ENTRY: f32 = ARRIVAL - 20_000.0;

/// Where a docking took hold of the ship, in the station's own frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Touch {
    /// The station's right, up and docking axes, each in the cockpit's view.
    pub rows: [[f64; 3]; 3],
    /// How far off the docking axis the ship was, across and up.
    pub aside: [f64; 2],
}

impl Touch {
    /// A ship with axes `ship` standing `from` the station's centre, whose rows are
    /// `station`.
    pub fn read(ship: [[f64; 3]; 3], station: [[f64; 3]; 3], from: [f64; 3]) -> Self {
        let dot = |a: [f64; 3], b: [f64; 3]| (0..3).map(|k| a[k] * b[k]).sum::<f64>();
        // No further aside than keeps the view inside the tunnel.
        Self {
            rows: station.map(|axis| ship.map(|own| dot(own, axis))),
            aside: [
                dot(from, station[0]).clamp(-28_000.0, 28_000.0),
                dot(from, station[1]).clamp(-8_000.0, 20_000.0),
            ],
        }
    }
}

/// The aligning time, `done` from 0 at the touch to 1 at the lift's first pose.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Align {
    pub touch: Touch,
    pub done: f64,
}

impl Align {
    /// The cage's depth: from the outer door in to the lift's first pose, coming to rest.
    pub fn depth(&self) -> i32 {
        let ease = 1.0 - (1.0 - self.done.clamp(0.0, 1.0)).powi(2);
        (f64::from(ENTRY) + (f64::from(ADVANCE) - f64::from(ENTRY)) * ease) as i32
    }

    /// The cage's rows and place in view space, from those it has once the ship is in
    /// line. The view comes level over the first third of the time.
    pub fn pose(&self, rows: [[f64; 3]; 3], origin: [f64; 3]) -> ([[f64; 3]; 3], [f64; 3]) {
        let t = (self.done / 0.35).clamp(0.0, 1.0);
        let level = t * t * (3.0 - 2.0 * t);
        // The cockpit in the cage's units, set as far aside as the ship still is.
        let mut cockpit: [f64; 3] =
            std::array::from_fn(|a| -(0..3).map(|k| rows[a][k] * origin[k]).sum::<f64>());
        for (axis, aside) in self.touch.aside.into_iter().enumerate() {
            cockpit[axis] += aside * (1.0 - level);
        }
        // The cage's axes are the station's own: turn from the touch's to the lift's.
        let now = slerp(self.touch.rows, rows, level);
        let place = std::array::from_fn(|k| -(0..3).map(|a| now[a][k] * cockpit[a]).sum::<f64>());
        (now, place)
    }
}

/// `from` turned toward `to` (both rotations, their rows the axes), `t` of the way.
fn slerp(from: [[f64; 3]; 3], to: [[f64; 3]; 3], t: f64) -> [[f64; 3]; 3] {
    let (a, mut b) = (quaternion(from), quaternion(to));
    let mut dot: f64 = (0..4).map(|k| a[k] * b[k]).sum();
    // The short way round.
    if dot < 0.0 {
        b = b.map(|v| -v);
        dot = -dot;
    }
    let angle = dot.min(1.0).acos();
    let (x, y) = if angle < 1.0e-4 {
        (1.0 - t, t)
    } else {
        (
            ((1.0 - t) * angle).sin() / angle.sin(),
            (t * angle).sin() / angle.sin(),
        )
    };
    let q: [f64; 4] = std::array::from_fn(|k| a[k] * x + b[k] * y);
    let length = q.iter().map(|v| v * v).sum::<f64>().sqrt().max(1.0e-12);
    let [w, i, j, k] = q.map(|v| v / length);
    [
        [
            1.0 - 2.0 * (j * j + k * k),
            2.0 * (i * j - k * w),
            2.0 * (i * k + j * w),
        ],
        [
            2.0 * (i * j + k * w),
            1.0 - 2.0 * (i * i + k * k),
            2.0 * (j * k - i * w),
        ],
        [
            2.0 * (i * k - j * w),
            2.0 * (j * k + i * w),
            1.0 - 2.0 * (i * i + j * j),
        ],
    ]
}

/// A rotation matrix as a quaternion `[w, x, y, z]`.
fn quaternion(m: [[f64; 3]; 3]) -> [f64; 4] {
    let trace = m[0][0] + m[1][1] + m[2][2];
    if trace > 0.0 {
        let s = (trace + 1.0).sqrt() * 2.0;
        return [
            0.25 * s,
            (m[2][1] - m[1][2]) / s,
            (m[0][2] - m[2][0]) / s,
            (m[1][0] - m[0][1]) / s,
        ];
    }
    // The largest diagonal term keeps the division well away from zero.
    let i = if m[0][0] > m[1][1] && m[0][0] > m[2][2] {
        0
    } else if m[1][1] > m[2][2] {
        1
    } else {
        2
    };
    let (j, k) = ((i + 1) % 3, (i + 2) % 3);
    let s = (1.0 + m[i][i] - m[j][j] - m[k][k]).max(0.0).sqrt() * 2.0;
    let mut q = [0.0; 4];
    q[0] = (m[k][j] - m[j][k]) / s;
    q[1 + i] = 0.25 * s;
    q[1 + j] = (m[j][i] + m[i][j]) / s;
    q[1 + k] = (m[k][i] + m[i][k]) / s;
    q
}

/// Where the cage's origin stands on the station's axis, and the cockpit in the cage's
/// units, for a cockpit at `eye` in the station's units.
pub fn place(eye: [f32; 3], run: Run) -> (f32, [f32; 3]) {
    let seat = LAUNCH_SEAT as f32;
    let made_up = 1.0 - (run.length - ADVANCE) / run.flight;
    let origin = seat - ADVANCE + (eye[2] - seat) * made_up;
    (origin, [eye[0], eye[1], eye[2] - origin])
}

/// Whether a cockpit there is in the tunnel.
pub fn inside([x, y, z]: [f32; 3], length: f32) -> bool {
    x.abs() < HALF && (FLOOR..CEILING).contains(&y) && (-ADVANCE..length).contains(&z)
}

/// A bay as it looks from a distance: its shell, lamps and rib.
fn plain(kit: &mut Kit<'_>, from: f32, to: f32) {
    let theme = kit.theme;
    for k in 0..SECTION.len() {
        let [a, b] = [SECTION[k], SECTION[(k + 1) % SECTION.len()]];
        let colour = match k {
            0 => theme.deck,
            4 => scaled(theme.wall, 0.8),
            _ => theme.panel,
        };
        kit.quad(
            [
                [a[0], a[1], from],
                [b[0], b[1], from],
                [b[0], b[1], to],
                [a[0], a[1], to],
            ],
            colour,
            PLATE,
        );
    }
    let (near, far) = (from + (to - from) * 0.2, from + (to - from) * 0.8);
    for side in [-1.0_f32, 1.0] {
        let wall = Wall {
            at: [side * HALF, 0.0, 0.0],
            across: [0.0, 0.0, 1.0],
            up: [0.0, 1.0, 0.0],
            out: [-side, 0.0, 0.0],
        };
        kit.strip(wall, [near, 29_200.0, far, 30_300.0], theme.accent);
        let x = side * 24_000.0;
        kit.quad(
            [
                [x - 700.0, FLOOR + 260.0, near],
                [x + 700.0, FLOOR + 260.0, near],
                [x + 700.0, FLOOR + 260.0, far],
                [x - 700.0, FLOOR + 260.0, far],
            ],
            theme.accent,
            Finish::Glow,
        );
    }
    lift::ceiling_light(kit, (from + to) * 0.5);
    lift::rib(kit, to);
}

/// The tunnel from the cage's mouth to the outer door.
pub(super) fn tunnel(kit: &mut Kit<'_>, way: WayOut) {
    let theme = kit.theme;
    let bays = ((way.length - MOUTH) / BAY).round().max(1.0) as usize;
    let step = (way.length - MOUTH) / bays as f32;
    let at = |bay: usize| MOUTH + step * bay as f32;
    let near = |bay: usize| {
        let ahead = at(bay) - way.eye;
        (NEAR[0]..NEAR[1]).contains(&ahead)
    };
    for bay in 0..bays {
        if near(bay) {
            // The cage's own bays are the first nine.
            lift::shell(kit, at(bay), at(bay + 1), 1, false, 9 + bay);
            if bay % 3 == 0 {
                let middle = at(bay) + step * 0.5;
                kit.glow(
                    [0.0, CEILING - 2_800.0, middle],
                    70_000.0,
                    [0.68, 0.75, 0.89],
                );
            }
        } else {
            plain(kit, at(bay), at(bay + 1));
        }
    }
    // The outer door in its striped frame, and a collar round it.
    lift::doorway(kit, way.length, 5_000.0);
    kit.door([-HALF, HALF], [FLOOR, CEILING], way.length, way.shut);
    kit.frame(
        &SECTION.map(|[x, y]| [x * 1.8, (y - 13_000.0) * 1.8 + 13_000.0]),
        &SECTION,
        [way.length + 1_900.0; 2],
        theme.frame,
        PLATE,
    );
    // Lamps over the door, red while it is shut and green once it is open.
    let colour = if way.shut > 0.05 {
        [1.6, 0.18, 0.10]
    } else {
        [0.15, 1.5, 0.35]
    };
    // Their colour falls on the door and the frame round it.
    kit.glow(
        [0.0, CEILING - 11_000.0, way.length - 12_000.0],
        70_000.0,
        scaled(colour, 0.4),
    );
    for x in [-22_000.0, 0.0, 22_000.0] {
        kit.block(
            [x - 3_000.0, CEILING - 4_000.0, way.length - 6_000.0],
            [x + 3_000.0, CEILING - 2_000.0, way.length - 5_200.0],
            colour,
            Finish::Glow,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aligning_runs_from_the_touch_to_the_lifts_first_pose() {
        use ffe_core::traffic::{state, STAGE_TIMEOUT};
        let first = ffe_core::lift::objects(state::OPEN_DOOR, STAGE_TIMEOUT).unwrap();
        assert_eq!(first[0].depth as f32, ADVANCE);
        // The lift's own pose: the cage half turned, its door shut ahead.
        let lift = [[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, -1.0]];
        let place = [0.0, -800.0, f64::from(first[0].depth)];
        // A ship rolled a quarter turn and a little off the axis.
        let station = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let ship = [[0.0, 1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, -1.0]];
        let touch = Touch::read(ship, station, [10_000.0, 4_000.0, 213_000.0]);
        let near = |a: [f64; 3], b: [f64; 3]| (0..3).all(|k| (a[k] - b[k]).abs() < 1.0e-3);
        let at_touch = Align { touch, done: 0.0 };
        let (rows, _) = at_touch.pose(lift, place);
        assert!((0..3).all(|a| near(rows[a], touch.rows[a])), "{rows:?}");
        assert_eq!(at_touch.depth() as f32, ENTRY);
        let done = Align { touch, done: 1.0 };
        let (rows, origin) = done.pose(lift, place);
        assert!((0..3).all(|a| near(rows[a], lift[a])), "{rows:?}");
        assert!(near(origin, place), "{origin:?}");
        assert_eq!(done.depth() as f32, ADVANCE);
        // Half way round it is still a rotation.
        let (rows, _) = Align { touch, done: 0.17 }.pose(lift, place);
        for a in 0..3 {
            for b in 0..3 {
                let dot: f64 = (0..3).map(|k| rows[a][k] * rows[b][k]).sum();
                assert!(
                    (dot - f64::from(u8::from(a == b))).abs() < 1.0e-6,
                    "{rows:?}"
                );
            }
        }
    }

    #[test]
    fn the_seat_is_where_the_lift_leaves_the_cockpit() {
        // ADVANCE is the last lift stage's pose.
        let last = ffe_core::lift::objects(ffe_core::traffic::state::LAUNCH_OUT, 0).unwrap();
        assert_eq!(last[0].depth as f32, -ADVANCE);
        for front in [155_647.0, 1_962_048.0] {
            let (_, cockpit) = place([0.0, 0.0, LAUNCH_SEAT as f32], run(front));
            assert_eq!(cockpit, [0.0, 0.0, ADVANCE]);
        }
    }

    #[test]
    fn the_cockpit_passes_the_door_where_the_tunnel_ends() {
        // A large station: as the ship passes its docking face.
        let front = 1_962_048.0;
        let large = run(front);
        let (_, cockpit) = place([0.0, 0.0, front as f32], large);
        assert!((cockpit[2] - large.length).abs() < 1.0, "{cockpit:?}");
        // A small one: flown at the ship's own speed.
        let small = run(155_647.0);
        assert_eq!(small.length, SHORTEST);
        assert_eq!(small.flight, SHORTEST - ADVANCE);
        let (_, cockpit) = place([0.0, 0.0, LAUNCH_SEAT as f32 + 100_000.0], small);
        assert_eq!(cockpit[2], ADVANCE + 100_000.0);
        let length = large.length;
        assert!(!inside([0.0, 0.0, length + 1.0], length));
        assert!(inside([0.0, 0.0, length - 1.0], length));
        assert!(!inside([HALF + 1.0, 0.0, 500_000.0], length));
    }
}
