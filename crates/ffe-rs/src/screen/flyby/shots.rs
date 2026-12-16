//! What happens in each shot of the built-in intro: where the camera and the
//! ships are, who fires, and what blows up or jumps. The order and length of the
//! shots follow the owner's shot list (`docs/notes/frontier-intro-shots.md`);
//! the movements are written here, by eye.

use super::{axes, cross, dot, mix, unit, Point};
use ffe_content::fe2_intro::UNITS_PER_SECOND;

/// The ship the story follows: the Imperial Courier.
pub(super) const COURIER: u32 = 56;
/// Its pursuers.
pub(super) const EAGLE: u32 = 23;
/// The ship they pass.
pub(super) const FREIGHTER: u32 = 71;
/// The suspension bridge and the works that stand by the port.
const BRIDGE: u32 = 246;
const WORKS: u32 = 250;

/// Where each shot ends, in the intro's time units; the first begins at 0.
const ENDS: [u32; 23] = [
    381_760, 1_428_288, 1_619_168, 2_000_928, 2_382_688, 3_337_088, 3_527_968, 3_718_848,
    3_909_728, 4_100_608, 4_673_248, 4_959_568, 5_723_088, 6_104_848, 6_486_608, 6_868_368,
    7_250_128, 7_727_328, 7_918_208, 8_490_848, 8_777_168, 9_874_728, 10_733_688,
];

/// How long the whole intro runs before it begins again.
pub(super) const LENGTH: u32 = ENDS[ENDS.len() - 1];

/// How far from Earth's centre, in its radii, the title is seen and the intro
/// begins, and how long the way in takes.
const TITLE_RANGE: f64 = 4.7;
const FAR_RANGE: f64 = 90.0;
const APPROACH_SECONDS: f64 = 20.0;

/// The two shots that are lettering.
pub(super) const OPENING: usize = 0;
pub(super) const TITLE: usize = 1;

/// The shot at `time`, how far into it that is and how long it runs, in seconds.
pub(super) fn at(time: u32) -> (usize, f64, f64) {
    let time = time % LENGTH;
    let shot = ENDS.iter().position(|&end| time < end).unwrap_or(0);
    let start = if shot == 0 { 0 } else { ENDS[shot - 1] };
    let seconds = |units: u32| f64::from(units) / UNITS_PER_SECOND;
    (shot, seconds(time - start), seconds(ENDS[shot] - start))
}

/// The radii of the things in the shots, in flight units.
#[derive(Clone, Copy)]
pub(super) struct Sizes {
    pub courier: f64,
    pub eagle: f64,
    pub freighter: f64,
    pub station: f64,
    /// How high the Courier's centre stands above its pad when landed.
    pub rest: f64,
    /// The way through the ring station: across and up from its axis, in its
    /// radii. The two graphics engines' stations are open in different places.
    pub gate: [f64; 2],
    /// Whether Modern draws the shot: its ship rolls onto its side to fit the
    /// station's opening, and that shot is lit to suit its art.
    pub modern: bool,
}

/// A frame of reference: an origin and the world directions of x (right),
/// y (up) and z (ahead).
#[derive(Clone, Copy)]
pub(super) struct Place {
    pub origin: Point,
    pub axes: [Point; 3],
}

impl Place {
    pub fn direction(&self, v: Point) -> Point {
        std::array::from_fn(|k| {
            self.axes[0][k] * v[0] + self.axes[1][k] * v[1] + self.axes[2][k] * v[2]
        })
    }

    pub fn world(&self, p: Point) -> Point {
        let d = self.direction(p);
        std::array::from_fn(|k| self.origin[k] + d[k])
    }
}

/// What the shots are placed against.
pub(super) struct Sites {
    /// Earth's centre and radius, and the unit direction from it to the Sun.
    pub earth: Point,
    pub radius: f64,
    pub sun: Point,
    /// The landing pad: x east, y up, z north.
    pub pad: Place,
}

impl Sites {
    /// Open space far from any world, the Sun behind and to one side of the
    /// camera. `roll` turns it, so no two shots have the same sky.
    fn deep(&self, roll: f64) -> Place {
        let side = unit(cross([0.0, 1.0, 0.0], self.sun));
        let origin = std::array::from_fn(|k| self.earth[k] + side[k] * self.radius * 200.0);
        let away = self.sun.map(|v| -v);
        let across = unit(cross([0.0, 1.0, 0.0], away));
        let (sin, cos) = 0.65_f64.sin_cos();
        let z = unit(std::array::from_fn(|k| away[k] * cos + across[k] * sin));
        let x = unit(cross([0.0, 1.0, 0.0], z));
        let y = cross(z, x);
        let (sin, cos) = roll.sin_cos();
        Place {
            origin,
            axes: [
                std::array::from_fn(|k| x[k] * cos + y[k] * sin),
                std::array::from_fn(|k| y[k] * cos - x[k] * sin),
                z,
            ],
        }
    }

    /// A place `range` radii from Earth's centre, over its day side, with Earth
    /// lying along `toward` in the place's own axes.
    fn orbit(&self, range: f64, toward: Point) -> Place {
        let side = unit(cross([0.0, 1.0, 0.0], self.sun));
        let out = unit(std::array::from_fn(|k| self.sun[k] + side[k] * 0.75));
        let origin = std::array::from_fn(|k| self.earth[k] + out[k] * self.radius * range);
        let down = out.map(|v| -v);
        let basis = |first: Point| -> [Point; 3] {
            let up = [0.0, 1.0, 0.0];
            let second = unit(std::array::from_fn(|k| up[k] - first[k] * dot(first, up)));
            [first, second, cross(first, second)]
        };
        let (ours, theirs) = (basis(unit(toward)), basis(down));
        Place {
            origin,
            axes: std::array::from_fn(|axis| {
                std::array::from_fn(|k| (0..3).map(|i| theirs[i][k] * ours[i][axis]).sum())
            }),
        }
    }
}

/// A ship or other model in a shot, in world terms.
pub(super) struct Actor {
    pub model: u32,
    pub centre: Point,
    pub axes: [Point; 3],
    /// The engines' throttle, 0 to 1: how long their plumes are.
    pub thrust: f64,
    /// The undercarriage: 0 raised, 0xffff down.
    pub gear: u16,
    pub flash: bool,
}

/// A blast, a laser's strike or a jump.
pub(super) enum Effect {
    /// A fighter destroyed `age` seconds ago.
    Blast { at: Point, age: f64 },
    /// A laser's hit, `age` seconds ago.
    Strike { at: Point, age: f64 },
    /// A hyperspace cloud, orange where a ship leaves and blue where it arrives.
    Cloud { at: Point, age: f64, orange: bool },
}

/// One moment of a shot.
pub(super) struct Cut {
    pub eye: Point,
    pub frame: [Point; 3],
    pub actors: Vec<Actor>,
    /// Shots being fired: the actor that fires and how far the beam reaches.
    pub beams: Vec<(usize, f64)>,
    pub effects: Vec<Effect>,
    /// The ring station's centre and rows, in the shot that has it.
    pub station: Option<(Point, [Point; 3])>,
    /// Whether the shot stands on the ground at the port.
    pub ground: bool,
    /// The direction to light the shot from, in place of the Sun's.
    pub light: Option<Point>,
}

fn smooth(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Where a thing is at `t` along `(time, place)` keys: a smooth curve through them.
fn spline(keys: &[(f64, Point)], t: f64) -> Point {
    let last = keys.len() - 1;
    let t = t.clamp(keys[0].0, keys[last].0);
    let i = keys
        .windows(2)
        .position(|pair| t <= pair[1].0)
        .unwrap_or(last - 1);
    let tangent = |j: usize| -> Point {
        let (a, b) = (keys[j.saturating_sub(1)], keys[(j + 1).min(last)]);
        let span = (b.0 - a.0).max(1e-6);
        std::array::from_fn(|k| (b.1[k] - a.1[k]) / span)
    };
    let ((t0, p0), (t1, p1)) = (keys[i], keys[i + 1]);
    let h = (t1 - t0).max(1e-6);
    let u = (t - t0) / h;
    let (m0, m1) = (tangent(i), tangent(i + 1));
    let (u2, u3) = (u * u, u * u * u);
    std::array::from_fn(|k| {
        (2.0 * u3 - 3.0 * u2 + 1.0) * p0[k]
            + (u3 - 2.0 * u2 + u) * h * m0[k]
            + (-2.0 * u3 + 3.0 * u2) * p1[k]
            + (u3 - u2) * h * m1[k]
    })
}

/// Which way the thing on `keys` is heading at `t`.
fn heading(keys: &[(f64, Point)], t: f64) -> Point {
    let last = keys[keys.len() - 1].0;
    let t = t.clamp(keys[0].0 + 0.05, last - 0.05);
    let (a, b) = (spline(keys, t - 0.05), spline(keys, t + 0.05));
    unit(std::array::from_fn(|k| b[k] - a[k]))
}

fn minus(a: Point, b: Point) -> Point {
    std::array::from_fn(|k| a[k] - b[k])
}

fn plus(a: Point, b: Point) -> Point {
    std::array::from_fn(|k| a[k] + b[k])
}

fn times(a: Point, s: f64) -> Point {
    a.map(|v| v * s)
}

fn length(a: Point) -> f64 {
    dot(a, a).sqrt()
}

/// A burst of fire: `(from, to)` seconds, lit a quarter second in every 0.55.
fn firing(t: f64, from: f64, to: f64) -> bool {
    t >= from && t <= to && (t - from).rem_euclid(0.55) < 0.28
}

/// The shot being built, in one place's own terms.
struct Set {
    place: Place,
    cut: Cut,
}

impl Set {
    fn new(place: Place) -> Self {
        Self {
            place,
            cut: Cut {
                eye: place.origin,
                frame: place.axes,
                actors: Vec::new(),
                beams: Vec::new(),
                effects: Vec::new(),
                station: None,
                ground: false,
                light: None,
            },
        }
    }

    /// The camera at `eye` looking at `aim`.
    fn camera(&mut self, eye: Point, aim: Point) {
        self.rolled_camera(eye, aim, [0.0, 1.0, 0.0]);
    }

    fn rolled_camera(&mut self, eye: Point, aim: Point, up: Point) {
        self.cut.eye = self.place.world(eye);
        self.cut.frame = axes(
            self.place.direction(minus(aim, eye)),
            self.place.direction(up),
        );
    }

    /// A model at `at` heading along `forward`, rolled so that `up` is above it.
    fn actor(&mut self, model: u32, at: Point, forward: Point, up: Point) -> usize {
        self.cut.actors.push(Actor {
            model,
            centre: self.place.world(at),
            axes: axes(self.place.direction(forward), self.place.direction(up)),
            thrust: 1.0,
            gear: 0,
            flash: false,
        });
        self.cut.actors.len() - 1
    }

    /// A ship flying level along its way.
    fn ship(&mut self, model: u32, at: Point, forward: Point) -> usize {
        self.actor(model, at, forward, [0.0, 1.0, 0.0])
    }

    /// Fire from actor `who` at the place `target`, its nose already on it.
    fn fire(&mut self, who: usize, from: Point, target: Point) {
        self.cut.beams.push((who, length(minus(target, from))));
    }

    fn blast(&mut self, at: Point, age: f64) {
        if (0.0..6.0).contains(&age) {
            self.cut.effects.push(Effect::Blast {
                at: self.place.world(at),
                age,
            });
        }
    }

    fn strike(&mut self, at: Point, age: f64) {
        if (0.0..6.0).contains(&age) {
            self.cut.effects.push(Effect::Strike {
                at: self.place.world(at),
                age,
            });
        }
    }

    fn cloud(&mut self, at: Point, age: f64, orange: bool) {
        if age >= 0.0 {
            self.cut.effects.push(Effect::Cloud {
                at: self.place.world(at),
                age,
                orange,
            });
        }
    }
}

/// The moment `t` seconds into shot `shot`, which runs `long` seconds.
pub(super) fn cut(shot: usize, t: f64, long: f64, sites: &Sites, sizes: Sizes) -> Cut {
    match shot {
        2..=4 => arrival(shot, t, long, sites, sizes),
        5..=12 => port(shot, t, long, sites, sizes),
        13..=18 => chase(shot, t, long, sites, sizes),
        19..=22 => duel(shot, t, long, sites, sizes),
        // The credit and the title are one run in toward Earth. It is in view
        // from the first frame, so its ground is loaded long before it is large.
        _ => {
            let from_start = if shot == TITLE {
                f64::from(ENDS[OPENING]) / UNITS_PER_SECOND + t
            } else {
                t
            };
            let far = 1.0 - smooth(from_start / APPROACH_SECONDS);
            let range = TITLE_RANGE * (FAR_RANGE / TITLE_RANGE).powf(far);
            let mut set = Set::new(sites.orbit(range, [0.0, 0.0, 1.0]));
            set.camera([0.0; 3], [0.0, 0.0, 1.0]);
            set.cut
        }
    }
}

/// Shots 3 to 5: the Courier comes in from space.
fn arrival(shot: usize, t: f64, long: f64, sites: &Sites, sizes: Sizes) -> Cut {
    let s = sizes.courier;
    let p = |x: f64, y: f64, z: f64| [x * s, y * s, z * s];
    match shot {
        // It sweeps past the camera and away.
        2 => {
            let mut set = Set::new(sites.deep(-0.3));
            set.camera([0.0; 3], [0.0, 0.0, 1.0]);
            let keys = [
                (0.0, p(-4.5, 1.6, 4.0)),
                (1.0, p(-1.4, 0.4, 9.0)),
                (2.2, p(1.2, -0.6, 30.0)),
                (long, p(7.0, -3.0, 130.0)),
            ];
            let at = spline(&keys, t);
            set.actor(COURIER, at, heading(&keys, t), [0.25, 1.0, 0.0]);
            set.cut
        }
        // A half turn as it comes nearer.
        3 => {
            let mut set = Set::new(sites.deep(0.5));
            set.camera([0.0; 3], [0.0, 0.0, 1.0]);
            let keys = [
                (0.0, p(17.0, 2.2, 52.0)),
                (4.0, p(8.0, 1.0, 22.0)),
                (long, p(0.5, 0.0, 4.5)),
            ];
            let turn = std::f64::consts::PI * (0.5 + smooth(t / long));
            let forward = [turn.sin(), 0.0, turn.cos()];
            set.actor(COURIER, spline(&keys, t), forward, [0.0, 1.0, -0.15]);
            set.cut
        }
        // It dives for Earth, which rises into view.
        _ => {
            let toward = unit([0.55, -0.42, 0.72]);
            let mut set = Set::new(sites.orbit(2.4, toward));
            let look = unit(mix([0.0, 0.0, 1.0], toward, 0.42 * smooth(t / long)));
            set.camera([0.0; 3], look);
            let run = smooth(t / long);
            let at = plus(
                p(-0.6 * (1.0 - run), 1.5 * (1.0 - run), 3.5),
                times(toward, (t * t * 0.35 + t * 1.2) * s),
            );
            set.actor(
                COURIER,
                at,
                unit(mix([0.0, 0.2, 1.0], toward, run)),
                [0.0, 1.0, 0.0],
            );
            set.cut
        }
    }
}

/// The Courier's landing: its way down to the pad, in the pad's terms, `h`
/// being where its centre rests.
fn landing(h: f64) -> [(f64, Point); 6] {
    [
        (0.0, [90.0, 520.0, -1500.0]),
        (5.0, [40.0, 170.0, -800.0]),
        (9.0, [10.0, 60.0, -280.0]),
        (12.0, [0.0, 16.0, -60.0]),
        (14.5, [0.0, h + 3.0, -3.0]),
        (16.0, [0.0, h, 0.0]),
    ]
}

/// Shots 6 to 13: the port, the Eagles, the attack and the take-off.
fn port(shot: usize, t: f64, long: f64, sites: &Sites, sizes: Sizes) -> Cut {
    // The Eagles' dive is in space.
    if shot == 10 {
        let e = sizes.eagle;
        let toward = unit([0.72, -0.14, 0.68]);
        let mut set = Set::new(sites.orbit(2.6 - 0.5 * smooth(t / long), toward));
        set.camera([0.0; 3], [0.12, -0.02, 1.0]);
        let drift = smooth(t / long);
        for (index, (start, end)) in [
            ([-3.6, 0.9, 5.0], [-0.4, 0.5, 12.0]),
            ([1.4, -1.5, 3.4], [2.6, -0.9, 9.0]),
        ]
        .into_iter()
        .enumerate()
        {
            let at = times(mix(start, end, drift), e);
            let sway = (t * 0.9 + index as f64 * 2.0).sin() * 0.25;
            set.actor(EAGLE, at, unit([0.65, -0.12, 0.7]), [sway, 1.0, 0.0]);
        }
        return set.cut;
    }
    let s = sizes.courier;
    // Where the Courier's centre rests on its legs.
    let h = sizes.rest;
    let mut set = Set::new(sites.pad);
    set.cut.ground = true;
    // The bridge and the works stand off to the north-east of the pads.
    let standing = |set: &mut Set, model: u32, at: Point| {
        let index = set.actor(model, at, [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]);
        set.cut.actors[index].thrust = 0.0;
    };
    standing(&mut set, BRIDGE, [230.0, 0.0, 170.0]);
    standing(&mut set, WORKS, [330.0, 0.0, 330.0]);
    let parked = |set: &mut Set| {
        let index = set.ship(COURIER, [0.0, h, 0.0], [0.0, 0.0, 1.0]);
        set.cut.actors[index].thrust = 0.0;
        set.cut.actors[index].gear = u16::MAX;
    };
    match shot {
        // Down from the sky to the pad.
        5 => {
            let keys = landing(h);
            let at = spline(&keys, t);
            let down = smooth((t - 9.0) / 4.0);
            let way = if t < 15.0 {
                heading(&keys, t)
            } else {
                [0.0, 0.0, 1.0]
            };
            let forward = unit(mix(way, [0.0, 0.0, 1.0], down));
            let index = set.ship(COURIER, at, forward);
            set.cut.actors[index].gear = (smooth((t - 8.0) / 3.0) * 65_535.0) as u16;
            set.cut.actors[index].thrust = if t < 15.5 { 0.3 } else { 0.0 };
            // Behind and above on the way in, then round the landed ship.
            let behind = plus(at, [s * 1.4, s * 1.6, -s * 5.5]);
            let turn = 2.75 - 1.5 * smooth((t - 11.0) / (long - 11.0));
            let round = [turn.sin() * s * 3.8, s * 1.7, turn.cos() * s * 3.8];
            let swing = smooth((t - 10.0) / 4.0);
            let mut eye = mix(behind, round, swing);
            eye[1] = eye[1].max(h + s * 0.5);
            set.camera(eye, at);
        }
        // The bridge, with the works beyond.
        6 => {
            parked(&mut set);
            // The bridge is small: the camera stands just short of it.
            set.camera([223.5 + t * 0.5, 2.4, 159.5 + t * 0.4], [257.0, 5.0, 213.0]);
        }
        // The port from above.
        7 => {
            parked(&mut set);
            set.camera([-75.0 + t * 4.0, 70.0, -120.0], [10.0, 0.0, 30.0]);
        }
        // Among the buildings.
        8 => {
            parked(&mut set);
            set.camera([45.0, 24.0, -85.0 + t * 3.0], [-20.0, 4.0, 30.0]);
        }
        // The works and their chimneys.
        9 => {
            parked(&mut set);
            set.camera([214.0 - t * 2.0, 24.0, 224.0], [330.0, 62.0, 330.0]);
        }
        // The Eagles strafe the port; the Courier gets away from its pad.
        11 => {
            let run = t / long;
            let eye = mix([14.0, 80.0, -230.0], [18.0, 13.0, -62.0], smooth(run));
            set.camera(eye, [0.0, 6.0, 10.0]);
            let lift = smooth((t - 3.2) / 2.5);
            let index = set.ship(
                COURIER,
                [0.0, h + lift * 22.0, lift * 6.0],
                unit([0.0, lift * 0.25, 1.0]),
            );
            set.cut.actors[index].gear = ((1.0 - lift) * 65_535.0) as u16;
            set.cut.actors[index].thrust = if t > 3.0 { 0.45 } else { 0.0 };
            for (n, side) in [(0.0, -1.0), (1.0, 1.0)] {
                let keys = [
                    (0.0, [side * 22.0, 92.0, -215.0 - n * 22.0]),
                    (2.4, [side * 11.0, 32.0, -105.0 - n * 14.0]),
                    (4.0, [side * 10.0, 20.0, -15.0]),
                    (long, [side * 60.0, 80.0, 200.0]),
                ];
                let at = spline(&keys, t);
                // The shots walk up the apron beside the pad.
                let mark = [side * 8.0 - 3.0 * n, 0.0, -40.0 + (t - 0.6) * 18.0];
                let shooting = t < 3.6;
                let forward = if shooting {
                    unit(minus(mark, at))
                } else {
                    heading(&keys, t)
                };
                let who = set.ship(EAGLE, at, forward);
                if firing(t + n * 0.2, 0.6, 3.4) {
                    set.fire(who, at, mark);
                }
                // Where each burst struck.
                for burst in 0..5 {
                    let when = 0.75 + f64::from(burst) * 0.55 - n * 0.2;
                    let struck = [side * 8.0 - 3.0 * n, 0.5, -40.0 + (when - 0.6) * 18.0];
                    if t - when < 0.7 {
                        set.strike(struck, t - when);
                    }
                }
            }
        }
        // Take-off: up from the pad, over and away until it is a speck.
        _ => {
            let keys = [
                (0.0, [0.0, h + 4.0, 0.0]),
                (3.0, [2.0, 24.0, 8.0]),
                (6.0, [35.0, 55.0, 55.0]),
                (10.0, [160.0, 115.0, 190.0]),
                (long, [430.0, 260.0, 520.0]),
            ];
            let at = spline(&keys, t);
            let climbing = smooth((t - 2.0) / 3.0);
            let forward = unit(mix([0.0, 0.1, 1.0], heading(&keys, t), climbing));
            let index = set.ship(COURIER, at, forward);
            set.cut.actors[index].gear = ((1.0 - smooth(t / 2.0)) * 65_535.0) as u16;
            set.cut.actors[index].thrust = 0.3 + 0.7 * smooth((t - 3.0) / 4.0);
            // The camera stays on the ground, tipping up after it without
            // losing the horizon.
            let eye = [-s * 4.0, h + 2.0, -s * 7.0];
            let level = [at[0], at[1] * 0.45, at[2]];
            set.camera(eye, mix(at, level, smooth((t - 6.0) / 5.0)));
        }
    }
    set.cut
}

/// Shots 14 to 19: the escape, the jump, the station and the freighter.
fn chase(shot: usize, t: f64, long: f64, sites: &Sites, sizes: Sizes) -> Cut {
    let (s, e) = (sizes.courier, sizes.eagle);
    match shot {
        // Away from Earth, the Eagles after it, far off.
        13 => {
            let toward = unit([-0.55, -0.12, 0.82]);
            let mut set = Set::new(sites.orbit(1.5 + 0.9 * smooth(t / long), toward));
            set.camera(
                [0.0; 3],
                unit(mix(toward, [0.1, 0.0, 1.0], smooth(t / 4.0))),
            );
            let lead = [
                (0.0, [-5.0 * s, -1.5 * s, 26.0 * s]),
                (long, [7.0 * s, 0.5 * s, 20.0 * s]),
            ];
            let at = spline(&lead, t);
            set.ship(COURIER, at, heading(&lead, t));
            for (n, side) in [(0.0, -1.0), (1.0, 1.0)] {
                let keys = [
                    (0.0, [-12.0 * s, side * 1.5 * s, 28.0 * s]),
                    (
                        long,
                        [2.0 * s, (side * 1.6 + 0.6) * s, (20.0 + n * 2.0) * s],
                    ),
                ];
                let from = spline(&keys, t);
                let who = set.ship(EAGLE, from, unit(minus(at, from)));
                if firing(t + n * 0.27, 3.5, long) {
                    set.fire(who, from, at);
                }
            }
            set.cut
        }
        // Over one Eagle's shoulder; the Courier jumps.
        14 => {
            let mut set = Set::new(sites.deep(-0.55));
            set.camera([0.0; 3], [0.0, 0.0, 1.0]);
            const JUMP: f64 = 4.2;
            let prey = [
                (0.0, [0.5 * s, 0.3 * s, 9.0 * s]),
                (JUMP, [-0.5 * s, 0.1 * s, 13.0 * s]),
            ];
            let at = spline(&prey, t);
            if t < JUMP {
                set.ship(COURIER, at, heading(&prey, t));
            }
            let gone = spline(&prey, JUMP);
            set.cloud(gone, t - JUMP, true);
            // Once it has gone they close on where it was.
            let after = smooth((t - JUMP) / (long - JUMP));
            for (n, from) in [
                (0.0, [-1.1 * e, -0.6 * e, 3.4 * e]),
                (1.0, [2.0 * e, 0.6 * e, 6.0 * e]),
            ] {
                let to = [gone[0] + (n - 0.5) * 3.0 * e, gone[1], gone[2] - 3.0 * e];
                let here = mix(from, to, after * after);
                let aim = unit(minus(if t < JUMP { at } else { gone }, here));
                let who = set.ship(EAGLE, here, aim);
                if t < JUMP && firing(t + n * 0.27, 0.8, JUMP) {
                    set.fire(who, here, at);
                }
            }
            set.cut
        }
        // It comes out of the jump.
        15 => {
            let mut set = Set::new(sites.deep(0.85));
            set.camera([0.0; 3], [0.0, 0.0, 1.0]);
            let mouth = [-3.0 * s, 0.3 * s, 14.0 * s];
            set.cloud(mouth, t - 0.6, false);
            if t > 2.0 {
                let keys = [
                    (2.0, mouth),
                    (4.5, [0.0, -0.3 * s, 11.0 * s]),
                    (long, [6.0 * s, -s, 22.0 * s]),
                ];
                set.ship(COURIER, spline(&keys, t), heading(&keys, t));
            }
            set.cut
        }
        // Through the ring station, which stays in view throughout.
        16 => {
            let mut set = Set::new(sites.deep(0.15));
            let r = sizes.station;
            let centre = [0.0, 0.0, 3.2 * r];
            let set_axes = set.place.axes;
            // Its docking axis lies along the way through, its spokes level.
            set.cut.station = Some((set.place.world(centre), set_axes));
            // Through the open part of the ring, beside the upright spoke, the
            // camera close behind it all the way.
            let [x, y] = sizes.gate.map(|v| v * r);
            let keys = [
                (0.0, [x, y, 1.7 * r]),
                (4.0, [x, y, 3.2 * r]),
                (long, [x, y, 4.8 * r]),
            ];
            let at = spline(&keys, t);
            let roll = if sizes.modern {
                smooth(t / 2.0) * std::f64::consts::FRAC_PI_2
            } else {
                0.0
            };
            // Modern's drum shades its inside: light it down its own length.
            if sizes.modern {
                set.cut.light = Some(set.place.direction(unit([-0.1, 0.12, -1.0])));
            }
            set.actor(
                COURIER,
                at,
                heading(&keys, t),
                [roll.sin(), roll.cos(), 0.0],
            );
            let eye = [x, y + 0.9 * s, at[2] - 5.5 * s];
            let aim = mix(mix(centre, at, 0.65), at, smooth((t - 2.5) / 2.5));
            set.camera(eye, aim);
            set.cut
        }
        // The Eagles come out after it, close by.
        17 => {
            let mut set = Set::new(sites.deep(-0.9));
            set.camera([0.0; 3], [0.0, 0.0, 1.0]);
            let mouth = [6.0 * e, 1.0 * e, 52.0 * e];
            set.cloud(mouth, t - 0.5, false);
            for (n, off) in [(0.0, [-1.7, -0.9, 3.4]), (1.0, [2.8, 0.2, 6.5])] {
                let start = 1.6 + n * 1.6;
                if t > start {
                    let keys = [
                        (start, mouth),
                        (start + 2.4, [off[0] * e, off[1] * e, off[2] * e]),
                        (long, [off[0] * 1.5 * e, off[1] * 1.2 * e, off[2] * 0.5 * e]),
                    ];
                    set.ship(EAGLE, spline(&keys, t), heading(&keys, t));
                }
            }
            set.cut
        }
        // They come up on a freighter.
        _ => {
            let mut set = Set::new(sites.deep(0.35));
            let f = sizes.freighter;
            let hull = [0.9 * f, -0.2 * f, 3.0 * f];
            set.camera([0.0; 3], [0.12, 0.0, 1.0]);
            set.actor(FREIGHTER, hull, [-0.8, 0.0, 0.6], [0.0, 1.0, 0.0]);
            for (n, side) in [(0.0, -1.0), (1.0, 1.0)] {
                let keys = [
                    (
                        0.0,
                        [side * e - 0.3 * e, 0.5 * e - n * e, (3.0 + n * 1.2) * e],
                    ),
                    (long, [(1.2 + side * 1.2) * e, 0.6 * e, 13.0 * e]),
                ];
                set.ship(EAGLE, spline(&keys, t), heading(&keys, t));
            }
            set.cut
        }
    }
}

/// Shots 20 to 23: the ambush, the duel and the Courier alone.
fn duel(shot: usize, t: f64, long: f64, sites: &Sites, sizes: Sizes) -> Cut {
    let (s, e, f) = (sizes.courier, sizes.eagle, sizes.freighter);
    match shot {
        // The Eagles pass in front of the freighter; the Courier, on its far
        // side, comes out behind them and shoots one down.
        19 => {
            // The Eagles fly along +x, past a freighter that lies beyond them.
            let mut set = Set::new(sites.deep(0.35));
            let eagle = |n: f64, t: f64| -> Point {
                [
                    (t - 5.0) * 1.1 * e + n * 2.6 * e,
                    (n - 0.5) * 1.5 * e + (t * 0.8 + n * 2.0).sin() * 0.25 * e,
                    (n - 0.5) * 1.2 * e,
                ]
            };
            let hull = [(t - 5.0) * 0.25 * e, -0.15 * f, 1.35 * f];
            set.actor(FREIGHTER, hull, [1.0, 0.0, 0.05], [0.0, 1.0, 0.0]);
            // The Courier: hidden behind the hull, under it, then astern of them.
            let keys = [
                (0.0, [-2.0 * e, -0.25 * f, 2.1 * f]),
                (2.5, [-4.0 * e, -0.7 * f, 1.1 * f]),
                (4.5, [-5.5 * e, -2.2 * e, 0.2 * f]),
                (6.0, [-4.6 * e, -0.2 * e, 0.0]),
                (long, [0.4 * e, 0.4 * e, -0.2 * e]),
            ];
            let hunter = spline(&keys, t);
            const KILL: f64 = 6.2;
            let prey = eagle(0.0, t.min(KILL));
            let aiming = smooth((t - 4.2) / 0.8) * (1.0 - smooth((t - KILL - 0.4) / 1.0));
            let forward = unit(mix(heading(&keys, t), unit(minus(prey, hunter)), aiming));
            let who = set.ship(COURIER, hunter, forward);
            if firing(t, 4.8, KILL) {
                set.fire(who, hunter, prey);
            }
            if t < KILL {
                let index = set.ship(EAGLE, prey, [1.0, 0.0, 0.0]);
                set.cut.actors[index].flash = firing(t - 0.12, 4.8, KILL);
            }
            set.blast(eagle(0.0, KILL), t - KILL);
            // The other breaks away upward once its mate is gone.
            let mut other = eagle(1.0, t);
            let away = smooth((t - KILL - 0.6) / 4.0);
            other[1] += away * 5.0 * e;
            set.ship(EAGLE, other, unit([1.0, away * 0.8, -away * 0.4]));
            // Ahead of them, looking back past them at the hull.
            let eye = [
                (t - 5.0) * 0.9 * e + 5.0 * e,
                1.2 * e,
                -7.5 * e - smooth((t - 4.0) / 3.0) * 2.0 * e,
            ];
            let aim = [(t - 5.0) * 1.1 * e - 0.5 * e, -0.2 * e, 1.0 * e];
            set.camera(eye, aim);
            set.cut
        }
        // The freighter falls behind; the second Eagle comes past.
        20 => {
            let mut set = Set::new(sites.deep(-0.2));
            set.camera([0.0; 3], [0.0, 0.0, 1.0]);
            set.actor(
                FREIGHTER,
                [-2.2 * f, -0.4 * f, 8.0 * f],
                [1.0, 0.0, 0.2],
                [0.0, 1.0, 0.0],
            );
            let keys = [
                (0.0, [-6.0 * e, -e, 30.0 * e]),
                (3.4, [-2.0 * e, 0.1 * e, 7.0 * e]),
                (long, [2.2 * e, 0.8 * e, 2.4 * e]),
            ];
            set.ship(EAGLE, spline(&keys, t), heading(&keys, t));
            if t > 2.4 {
                let chase = [
                    (2.4, [-5.0 * s, -0.8 * s, 30.0 * s]),
                    (long, [-0.8 * s, 0.0, 10.0 * s]),
                ];
                set.ship(COURIER, spline(&chase, t), heading(&chase, t));
            }
            set.cut
        }
        // The duel, ending with the second Eagle's explosion.
        21 => {
            let mut set = Set::new(sites.deep(0.65));
            const KILL: f64 = 11.5;
            let hunter = [
                (0.0, [-2.0 * s, 0.0, -5.0 * s]),
                (6.0, [0.0, 0.4 * s, 0.0]),
                (KILL, [0.7 * s, 0.0, 3.0 * s]),
                (long, [0.0, 0.0, 20.0 * s]),
            ];
            let prey = [
                (0.0, [4.0 * s, 2.5 * s, 3.0 * s]),
                (3.5, [-3.0 * s, 1.5 * s, 6.0 * s]),
                (7.0, [2.5 * s, -s, 8.0 * s]),
                (KILL, [-0.8 * s, 0.6 * s, 10.0 * s]),
            ];
            let at = spline(&hunter, t);
            let mark = spline(&prey, t.min(KILL));
            let aiming = smooth((t - 7.5) / 1.0) * (1.0 - smooth((t - KILL - 0.5) / 1.5));
            let forward = unit(mix(heading(&hunter, t), unit(minus(mark, at)), aiming));
            let bank = (t * 0.7).sin() * 0.35;
            let who = set.actor(COURIER, at, forward, [bank, 1.0, 0.0]);
            if firing(t, 8.4, KILL) {
                set.fire(who, at, mark);
            }
            if t < KILL {
                let go = heading(&prey, t);
                let index = set.actor(EAGLE, mark, go, [-bank * 1.5, 1.0, 0.0]);
                set.cut.actors[index].flash = firing(t - 0.12, 8.4, KILL);
                // It shoots back before it is run down.
                if firing(t, 4.6, 6.4) {
                    set.cut.actors[index].axes = axes(
                        set.place.direction(unit(minus(at, mark))),
                        set.place.direction([0.0, 1.0, 0.0]),
                    );
                    set.fire(index, mark, at);
                }
            }
            set.blast(spline(&prey, KILL), t - KILL);
            // Off the Courier's quarter.
            let eye = plus(at, [3.0 * s, 1.5 * s, -7.0 * s]);
            let ahead = plus(at, [0.0, 0.0, 9.0 * s]);
            let look = mix(mix(at, mark, 0.55), ahead, smooth((t - KILL - 2.0) / 3.0));
            set.camera(eye, look);
            set.cut
        }
        // The view turns about the Courier. It starts from where the shot before
        // left it, in the same place, so the sky does not jump.
        _ => {
            let mut set = Set::new(sites.deep(0.65));
            set.ship(COURIER, [0.0; 3], [0.0, 0.0, 1.0]);
            // The chase ends this far from the ship, looking past it.
            let from: Point = [3.0 * s, 1.5 * s, -7.0 * s];
            let ahead: Point = [0.0, 0.0, 9.0 * s];
            // The turn gathers speed over its first two seconds.
            let run = if t < 2.0 { t * t / 4.0 } else { t - 1.0 };
            let turn = from[0].atan2(from[2]) + run * std::f64::consts::TAU / 15.0;
            let range = from[0].hypot(from[2]);
            let eye = [
                turn.sin() * range,
                from[1] + s * 1.2 * (run * 0.4).sin(),
                turn.cos() * range,
            ];
            set.camera(eye, mix(ahead, [0.0; 3], smooth(t / 3.0)));
            // Classic's light goes round with the view, a little to one side, so
            // the ship is never only a shadow. Modern lights its art from the
            // real Sun.
            let side = [turn.cos(), 0.7, -turn.sin()];
            set.cut.light = Some(set.place.direction(unit(plus(unit(eye), side))));
            set.cut
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sites() -> Sites {
        Sites {
            earth: [0.0; 3],
            radius: 1000.0,
            sun: [0.6, 0.0, 0.8],
            pad: Place {
                origin: [0.0, 1000.0, 0.0],
                axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            },
        }
    }

    const SIZES: Sizes = Sizes {
        courier: 4.0,
        eagle: 3.0,
        freighter: 20.0,
        station: 90.0,
        rest: 1.7,
        gate: [0.4, 0.3],
        modern: false,
    };

    #[test]
    fn the_shots_follow_one_another_for_the_whole_run() {
        assert!(ENDS.windows(2).all(|pair| pair[0] < pair[1]));
        assert_eq!(at(0).0, OPENING);
        assert_eq!(at(ENDS[0]).0, TITLE);
        assert_eq!(at(LENGTH - 1).0, 22);
        assert_eq!(at(LENGTH).0, OPENING);
        assert!((213.0..214.0).contains(&(f64::from(LENGTH) / UNITS_PER_SECOND)));
    }

    #[test]
    fn every_moment_has_a_level_headed_camera_and_finite_places() {
        let sites = sites();
        for time in (0..LENGTH).step_by(UNITS_PER_SECOND as usize / 10) {
            let (shot, t, long) = at(time);
            let cut = cut(shot, t, long, &sites, SIZES);
            let finite = |p: Point| p.iter().all(|v| v.is_finite());
            assert!(finite(cut.eye), "shot {shot} at {t}");
            for axis in cut.frame {
                assert!((length(axis) - 1.0).abs() < 1e-6, "shot {shot} at {t}");
            }
            for actor in &cut.actors {
                assert!(finite(actor.centre), "shot {shot} at {t}");
                assert!(actor.axes.iter().all(|&axis| finite(axis)));
            }
            for &(who, reach) in &cut.beams {
                assert!(who < cut.actors.len() && reach > 0.0, "shot {shot} at {t}");
            }
        }
    }

    #[test]
    fn both_eagles_are_shot_down_and_the_station_keeps_its_place() {
        let sites = sites();
        let eagles = |shot: usize, t: f64| {
            cut(shot, t, 30.0, &sites, SIZES)
                .actors
                .iter()
                .filter(|a| a.model == EAGLE)
                .count()
        };
        assert_eq!((eagles(19, 5.0), eagles(19, 7.0)), (2, 1));
        assert_eq!((eagles(21, 5.0), eagles(21, 13.0)), (1, 0));
        // The one station, standing still while the camera cuts round it.
        let station = |t: f64| cut(16, t, 7.6, &sites, SIZES).station.map(|s| s.0);
        assert_eq!(station(0.5), station(7.0));
        assert!(station(0.5).is_some());
    }

    #[test]
    fn earth_lies_where_an_orbit_shot_asks_for_it() {
        let sites = sites();
        let toward = unit([0.5, -0.4, 0.7]);
        let place = sites.orbit(2.5, toward);
        let there = unit(minus(sites.earth, place.origin));
        let asked = place.direction(toward);
        assert!(length(minus(there, asked)) < 1e-9);
    }
}
