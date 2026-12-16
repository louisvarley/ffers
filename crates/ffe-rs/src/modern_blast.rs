//! Modern's ship explosion.
//!
//! The original blows a ship up as a ring of flat discs. Modern builds the blast from the time
//! since the ship went, and from where it happened:
//!
//! * in open space: a hard white flash, a fireball that bursts evenly every way and goes out
//!   fast, a thin shock front, straight-flying sparks and tumbling hull plates;
//! * in air: a fireball that is braked and rises, rolling over into black smoke, with falling
//!   debris that trails smoke, and a ring of dust when the ground is close;
//! * over airless ground: a short flash of fire, then dust and wreckage thrown in arcs.
//!
//! Everything is laid out in the world's axes and then turned into the view, so turning the
//! camera does not turn the blast. Presentation only: nothing in the simulation reads it.

use crate::model_viewer::Solid;
use ffe_render::{Volume, VolumeKind};

/// How long a blast lasts, seconds: the original's explosion timer runs out in 5.3.
pub const LIFE: f64 = 5.3;

type Vec3 = [f32; 3];

/// Where the ship went. Directions are in view space, lengths in view units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Surroundings {
    Space,
    /// Inside an atmosphere, `height` above the ground.
    Air {
        up: Vec3,
        height: f32,
    },
    /// Just over a world with no air.
    Ground {
        up: Vec3,
        height: f32,
    },
}

/// One blast.
#[derive(Clone, Copy, Debug)]
pub struct Blast {
    /// Where it is (view space).
    pub centre: Vec3,
    /// The fireball's radius, in view units.
    pub radius: f32,
    /// Seconds since the ship went.
    pub age: f64,
    /// Makes this blast's shape its own.
    pub seed: u32,
    /// The camera's right, up and forward in world space.
    pub axes: [Vec3; 3],
    /// Towards the sun (view space).
    pub sun: Vec3,
    pub surroundings: Surroundings,
    /// A fall of one metre a second each second, in view units.
    pub metre: f32,
}

/// What a blast is made of: lit hull pieces and the volumes round them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pieces {
    pub solids: Vec<Solid>,
    /// Farthest first.
    pub volumes: Vec<Volume>,
}

/// A number in `0..1` from a seed and an index.
pub(crate) fn rand(seed: u32, i: u32) -> f32 {
    let mut x = u64::from(seed) << 32 | u64::from(i);
    x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^= x >> 31;
    (x >> 40) as f32 / (1u64 << 24) as f32
}

/// A direction, the same every time for a seed and an index.
pub(crate) fn direction(seed: u32, i: u32) -> Vec3 {
    let z = rand(seed, i * 3) * 2.0 - 1.0;
    let angle = rand(seed, i * 3 + 1) * std::f32::consts::TAU;
    let flat = (1.0 - z * z).max(0.0).sqrt();
    [flat * angle.cos(), flat * angle.sin(), z]
}

pub(crate) fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

pub(crate) fn mix(a: Vec3, b: Vec3, t: f32) -> Vec3 {
    std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t)
}

pub(crate) fn add(a: Vec3, b: Vec3) -> Vec3 {
    std::array::from_fn(|k| a[k] + b[k])
}

pub(crate) fn scaled(a: Vec3, k: f32) -> Vec3 {
    a.map(|c| c * k)
}

fn dot(a: Vec3, b: Vec3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

struct Builder<'a> {
    blast: &'a Blast,
    age: f32,
    out: Pieces,
}

impl Builder<'_> {
    /// A direction fixed in the world, in view space.
    fn way(&self, salt: u32, i: u32) -> Vec3 {
        let world = direction(self.blast.seed ^ salt, i);
        self.blast.axes.map(|axis| dot(axis, world))
    }

    fn rand(&self, i: u32) -> f32 {
        rand(self.blast.seed, i)
    }

    #[allow(clippy::too_many_arguments)]
    fn volume(
        &mut self,
        kind: VolumeKind,
        centre: Vec3,
        radius: f32,
        axis: Vec3,
        colour: Vec3,
        params: [f32; 4],
    ) {
        if radius >= 1.0 {
            let mut made = Volume {
                kind,
                centre,
                radius,
                axis,
                up: self.blast.axes.map(|axis| axis[1]),
                colour,
                params,
                quality: match kind {
                    VolumeKind::Fire => 0.8,
                    VolumeKind::Puff => 0.45,
                    _ => 0.0,
                },
                ..Volume::default()
            };
            // Smoke takes the light around the blast: the sun, the sky and, in
            // an air, the ground. In space there is only the sun.
            if matches!(kind, VolumeKind::Fire | VolumeKind::Puff) {
                let (sky, ground) = match self.blast.surroundings {
                    Surroundings::Space => ([0.10, 0.11, 0.14], [0.02, 0.02, 0.03]),
                    Surroundings::Air { .. } => ([0.36, 0.39, 0.46], [0.12, 0.10, 0.08]),
                    Surroundings::Ground { .. } => ([0.08, 0.08, 0.09], [0.05, 0.04, 0.03]),
                };
                made.lit_by([1.0, 0.94, 0.82], sky, ground);
            }
            self.out.volumes.push(made);
        }
    }

    fn fire(&mut self, at: Vec3, radius: f32, i: u32, heat: f32, opacity: f32, smoke: Vec3) {
        if opacity <= 0.01 {
            return;
        }
        let seed = (self.blast.seed.wrapping_add(i * 977) % 4096) as f32;
        let sun = self.blast.sun;
        let params = [self.age, seed, heat, opacity];
        self.volume(VolumeKind::Fire, at, radius, sun, smoke, params);
    }

    fn glow(&mut self, at: Vec3, radius: f32, colour: Vec3, strength: f32, shell: f32) {
        if strength > 0.01 {
            let params = [0.0, 0.0, strength, shell];
            self.volume(VolumeKind::Glow, at, radius, [0.0; 3], colour, params);
        }
    }

    fn puff(&mut self, at: Vec3, radius: f32, i: u32, opacity: f32, colour: Vec3) {
        if opacity > 0.01 {
            let sun = self.blast.sun;
            let params = [self.age, (i % 97) as f32, 0.0, opacity];
            self.volume(VolumeKind::Puff, at, radius, sun, colour, params);
        }
    }

    fn streak(&mut self, from: Vec3, to: Vec3, width: f32, colour: Vec3, strength: f32) {
        if strength > 0.02 {
            let params = [0.0, 0.0, strength, 0.0];
            self.volume(VolumeKind::Bolt, from, width, to, colour, params);
        }
    }

    /// The first instant: a light far bigger than the ship.
    fn flash(&mut self, colour: Vec3, size: f32) {
        let s = self.age / 0.5;
        if s >= 1.0 {
            return;
        }
        let Blast { centre, radius, .. } = *self.blast;
        let k = (1.0 - s) * (1.0 - s);
        self.glow(
            centre,
            radius * (1.6 + 3.2 * s) * size,
            colour,
            5.5 * k,
            0.0,
        );
        self.glow(centre, radius * 8.0 * size, colour, 0.35 * k, 0.0);
    }

    /// The shock front: a thin shell flung outwards.
    fn shock(&mut self, life: f32, reach: f32, colour: Vec3, strength: f32) {
        let s = self.age / life;
        if s >= 1.0 {
            return;
        }
        let Blast { centre, radius, .. } = *self.blast;
        let size = radius * (0.8 + reach * (1.0 - (1.0 - s) * (1.0 - s)));
        let k = (1.0 - s) * (1.0 - s);
        self.glow(centre, size / 0.85, colour, strength * k, 0.85);
    }

    /// A tumbling piece of torn hull plate.
    fn shard(&mut self, at: Vec3, size: f32, i: u32) {
        // Shaped and turned in the world's axes, then brought into the view.
        let axis = direction(self.blast.seed ^ 0x7777, i);
        let axes = self.blast.axes;
        let spin = self.age * (1.5 + 6.0 * self.rand(220 + i)) + self.rand(221 + i) * 6.0;
        let (sin, cos) = spin.sin_cos();
        let turn = |p: Vec3| -> Vec3 {
            // Rodrigues' rotation about `axis` by `spin`.
            let d = dot(axis, p);
            let c = [
                axis[1] * p[2] - axis[2] * p[1],
                axis[2] * p[0] - axis[0] * p[2],
                axis[0] * p[1] - axis[1] * p[0],
            ];
            std::array::from_fn(|k| p[k] * cos + c[k] * sin + axis[k] * d * (1.0 - cos))
        };
        // A ragged, flattened solid: three uneven corners round, one above, one below.
        let ragged = |n: u32| 0.45 + 1.1 * self.rand(1000 + i * 8 + n);
        let corners: [Vec3; 5] = [
            [ragged(0), 0.0, 0.0],
            [-0.5 * ragged(1), 0.0, 0.87 * ragged(2)],
            [-0.5 * ragged(3), 0.0, -0.87 * ragged(4)],
            [0.0, 0.22 * ragged(5), 0.0],
            [0.0, -0.18 * ragged(6), 0.0],
        ]
        .map(|p| {
            let world = turn(scaled(p, size));
            add(at, axes.map(|row| dot(row, world)))
        });
        let grey = 52 + (self.rand(240 + i) * 70.0) as u8;
        let rgb = if self.rand(250 + i) < 0.2 {
            [grey + 30, grey - 8, grey - 14]
        } else {
            [grey, grey + 3, grey + 9]
        };
        for tri in [
            [0, 1, 3],
            [1, 2, 3],
            [2, 0, 3],
            [1, 0, 4],
            [2, 1, 4],
            [0, 2, 4],
        ] {
            self.out.solids.push(Solid {
                views: tri
                    .iter()
                    .map(|&k: &usize| corners[k].map(|c| c.round() as i32))
                    .collect(),
                rgb,
                texture: None,
                sprite: None,
                path: false,
                outline: None,
                flame: None,
            });
        }
    }

    fn space(&mut self) {
        let Blast { centre, radius, .. } = *self.blast;
        let age = self.age;
        let soot = [0.15, 0.115, 0.095];
        self.flash([0.82, 0.9, 1.0], 1.0);
        self.shock(1.1, 7.0, [0.45, 0.62, 1.0], 0.55);

        // Fire burns only on what the ship carried: gone in a few seconds, leaving thin gas.
        let thinning = 1.0 - smooth((age - 0.7) / 2.4);
        let rest = 0.14 * (1.0 - smooth((age - 2.5) / 2.6));
        let burst = 1.0 - (-age * 3.2).exp();
        let core = radius * (0.35 + 0.95 * burst + 0.12 * age);
        self.fire(
            centre,
            core,
            0,
            1.15 * (-age * 1.15).exp(),
            thinning.max(rest),
            soot,
        );
        for i in 1..8 {
            let way = self.way(0x1111, i);
            let out = radius * (0.45 + 0.65 * self.rand(20 + i)) * burst + radius * 0.2 * age;
            let size = radius * (0.22 + 0.4 * self.rand(30 + i) * burst + 0.1 * age);
            let heat = 1.1 * (-age * (1.2 + 1.1 * self.rand(60 + i))).exp();
            let left = 1.0 - smooth((age - 0.5 - 0.8 * self.rand(80 + i)) / 1.8);
            self.fire(
                add(centre, scaled(way, out)),
                size,
                i,
                heat,
                left.max(rest),
                soot,
            );
        }

        // Sparks fly straight: nothing slows them.
        for i in 0..90 {
            let life = 0.5 + 2.6 * self.rand(100 + i) * self.rand(101 + i);
            if age > life {
                continue;
            }
            let way = self.way(0xa11c, i);
            let speed = radius * (1.8 + 6.0 * self.rand(200 + i));
            let k = 1.0 - age / life;
            let head = add(centre, scaled(way, speed * age));
            let tail = add(centre, scaled(way, speed * (age - 0.07).max(0.0)));
            let colour = mix([1.0, 0.28, 0.05], [1.0, 0.82, 0.5], k);
            let width = radius * (0.003 + 0.012 * self.rand(150 + i) * self.rand(151 + i));
            self.streak(
                head,
                tail,
                width,
                colour,
                (1.2 + 1.8 * self.rand(160 + i)) * k,
            );
        }

        // Hull plates, keeping their speed, glowing where they tore.
        for i in 0..48 {
            let way = self.way(0xdeb5, i);
            let speed = radius * (0.35 + 1.9 * self.rand(300 + i) * self.rand(301 + i));
            let at = add(centre, scaled(way, speed * age + radius * 0.2));
            let big = if i < 6 { 2.0 } else { 1.0 };
            let size = radius * (0.012 + 0.04 * self.rand(330 + i)) * big;
            self.shard(at, size, i);
            let ember = (1.0 - age / (1.5 + 3.0 * self.rand(340 + i))).max(0.0);
            self.glow(at, size * 3.2, [1.0, 0.38, 0.08], 1.3 * ember * ember, 0.0);
        }
    }

    fn air(&mut self, up: Vec3, height: f32) {
        let Blast {
            centre,
            radius,
            metre,
            ..
        } = *self.blast;
        let age = self.age;
        let gravity = 9.8 * metre;
        let end = 1.0 - smooth((age - 3.7) / (LIFE as f32 - 3.7));
        self.flash([1.0, 0.82, 0.55], 0.8);
        self.shock(0.45, 5.0, [0.9, 0.92, 0.95], 0.35);

        // The air brakes the fire and lifts it, and it rolls over into black smoke.
        let burst = 1.0 - (-age * 3.4).exp();
        let rise = radius * (0.42 * age - 0.025 * age * age);
        let cooled = smooth((age - 1.0) / 3.5);
        let soot = mix([0.05, 0.043, 0.04], [0.23, 0.22, 0.215], cooled);
        let head = add(centre, scaled(up, rise));
        self.fire(
            head,
            radius * (0.4 + 0.85 * burst + 0.17 * age),
            0,
            1.15 * (-age * 0.55).exp(),
            end,
            soot,
        );
        for i in 1..7 {
            let way = self.way(0x1111, i);
            // Flattened: the cloud spreads sideways more than down.
            let way = add(way, scaled(up, -0.35 * dot(way, up).min(0.0)));
            let out = radius * (0.5 + 0.55 * self.rand(20 + i)) * burst + radius * 0.07 * age;
            let size = radius * (0.25 + 0.38 * self.rand(30 + i) * burst + 0.13 * age);
            let heat = 1.1 * (-age * (0.6 + 0.8 * self.rand(60 + i))).exp();
            let at = add(
                add(centre, scaled(way, out)),
                scaled(up, rise * (0.4 + 0.7 * self.rand(40 + i))),
            );
            self.fire(at, size, i, heat, end, soot);
        }
        // The smoke it leaves standing below the rising head.
        for i in 0..7 {
            let t = (i as f32 + 0.5) / 7.0;
            let at = add(
                add(centre, scaled(up, rise * t * 0.85)),
                scaled(self.way(0x2222, i), radius * 0.16),
            );
            let size = radius * (0.2 + 0.1 * age) * (0.7 + 0.6 * self.rand(50 + i));
            let thick = 0.6 * smooth((age - 0.3) / 0.8) * end;
            self.puff(at, size, i, thick, [0.12, 0.11, 0.105]);
        }

        // Debris slows in the air and falls; the larger pieces drag smoke behind them.
        let place = |way: Vec3, speed: f32, t: f32| -> Vec3 {
            let carried = speed * (1.0 - (-t * 0.75).exp()) / 0.75;
            let mut at = add(centre, scaled(way, carried));
            at = add(at, scaled(up, -0.5 * gravity * t * t));
            let below = dot(
                [at[0] - centre[0], at[1] - centre[1], at[2] - centre[2]],
                up,
            ) + height;
            add(at, scaled(up, (-below).max(0.0)))
        };
        for i in 0..20 {
            let way = self.way(0xdeb5, i);
            let way = add(way, scaled(up, 0.45));
            let speed = radius * (0.7 + 1.8 * self.rand(300 + i));
            let at = place(way, speed, age);
            let big = if i < 7 { 1.8 } else { 1.0 };
            let size = radius * (0.025 + 0.045 * self.rand(330 + i)) * big;
            self.shard(at, size, i);
            if i >= 7 {
                continue;
            }
            let burning = (1.0 - age / (1.8 + 1.6 * self.rand(340 + i))).max(0.0);
            self.glow(at, size * 4.0, [1.0, 0.45, 0.1], 1.6 * burning, 0.0);
            for j in 1..14 {
                let before = age - j as f32 * 0.075;
                if before <= 0.05 {
                    break;
                }
                let old = j as f32 / 14.0;
                self.puff(
                    place(way, speed, before),
                    radius * (0.05 + 0.15 * old),
                    i * 16 + j,
                    0.55 * (1.0 - old) * end,
                    mix([0.09, 0.08, 0.075], [0.27, 0.26, 0.25], old),
                );
            }
        }
        for i in 0..45 {
            let life = 0.4 + 1.6 * self.rand(100 + i);
            if age > life {
                continue;
            }
            let way = add(self.way(0xa11c, i), scaled(up, 0.3));
            let speed = radius * (2.0 + 4.0 * self.rand(200 + i));
            let k = 1.0 - age / life;
            self.streak(
                place(way, speed, age),
                place(way, speed, (age - 0.06).max(0.0)),
                radius * (0.004 + 0.009 * self.rand(150 + i)),
                mix([1.0, 0.25, 0.03], [1.0, 0.75, 0.35], k),
                2.2 * k,
            );
        }
        self.dust_ring(up, height, [0.46, 0.4, 0.31], 0.75);
    }

    /// Dust thrown up where the ground is within reach of the blast.
    fn dust_ring(&mut self, up: Vec3, height: f32, colour: Vec3, opacity: f32) {
        let Blast { centre, radius, .. } = *self.blast;
        if height > radius * 3.0 {
            return;
        }
        let age = self.age;
        let near = 1.0 - smooth(height / (radius * 3.0));
        let ground = add(centre, scaled(up, -height));
        let spread = radius * (0.5 + 3.0 * (1.0 - (-age * 1.3).exp()));
        let left = 1.0 - smooth((age - 2.5) / (LIFE as f32 - 2.5));
        for i in 0..26 {
            let way = self.way(0x3333, i);
            let flat = add(way, scaled(up, -dot(way, up)));
            let length = dot(flat, flat).sqrt().max(0.05);
            let at = add(
                ground,
                add(
                    scaled(flat, spread / length * (0.75 + 0.4 * self.rand(400 + i))),
                    scaled(up, radius * (0.12 + 0.12 * age * self.rand(430 + i))),
                ),
            );
            let size = radius * (0.3 + 0.2 * age) * (0.7 + 0.6 * self.rand(460 + i));
            self.puff(at, size, i + 300, opacity * near * left, colour);
        }
    }

    fn airless(&mut self, up: Vec3, height: f32) {
        let Blast {
            centre,
            radius,
            metre,
            ..
        } = *self.blast;
        let age = self.age;
        let gravity = 2.4 * metre;
        self.flash([0.9, 0.92, 1.0], 0.9);
        let burst = 1.0 - (-age * 3.4).exp();
        let left = 1.0 - smooth((age - 0.5) / 1.7);
        for i in 0..6 {
            let way = if i == 0 {
                [0.0; 3]
            } else {
                self.way(0x1111, i)
            };
            self.fire(
                add(centre, scaled(way, radius * 0.7 * burst)),
                radius * (0.3 + if i == 0 { 0.8 } else { 0.4 } * burst),
                i,
                1.1 * (-age * 1.4).exp(),
                left,
                [0.14, 0.11, 0.09],
            );
        }
        // Ejecta: dust and wreckage on clean arcs, dust leaving no cloud behind.
        let arc = |way: Vec3, speed: f32, t: f32| -> Vec3 {
            let mut at = add(centre, scaled(way, speed * t));
            at = add(at, scaled(up, -0.5 * gravity * t * t));
            let below = dot(
                [at[0] - centre[0], at[1] - centre[1], at[2] - centre[2]],
                up,
            ) + height;
            add(at, scaled(up, (-below).max(0.0)))
        };
        if height < radius * 3.0 {
            for i in 0..60 {
                let way = self.way(0x4444, i);
                let way = add(way, scaled(up, 0.9 - dot(way, up).min(0.0)));
                let speed = radius * (0.4 + 1.1 * self.rand(500 + i));
                let at = add(arc(way, speed, age), scaled(up, -height * (1.0 - burst)));
                let size = radius * (0.05 + 0.07 * age * self.rand(560 + i));
                let fade = 0.6 * (1.0 - smooth((age - 1.5) / 3.0));
                self.puff(at, size, i + 500, fade, [0.42, 0.4, 0.37]);
            }
        }
        for i in 0..24 {
            let way = add(self.way(0xdeb5, i), scaled(up, 0.5));
            let speed = radius * (0.35 + 1.5 * self.rand(300 + i));
            let at = arc(way, speed, age);
            let size = radius * (0.022 + 0.06 * self.rand(330 + i));
            self.shard(at, size, i);
            let ember = (1.0 - age / (1.2 + 2.0 * self.rand(340 + i))).max(0.0);
            self.glow(at, size * 3.0, [1.0, 0.38, 0.08], 1.2 * ember * ember, 0.0);
        }
        for i in 0..60 {
            let life = 0.4 + 1.8 * self.rand(100 + i);
            if age > life {
                continue;
            }
            let way = add(self.way(0xa11c, i), scaled(up, 0.4));
            let speed = radius * (1.5 + 4.0 * self.rand(200 + i));
            let k = 1.0 - age / life;
            self.streak(
                arc(way, speed, age),
                arc(way, speed, (age - 0.06).max(0.0)),
                radius * (0.004 + 0.01 * self.rand(150 + i)),
                mix([1.0, 0.28, 0.05], [1.0, 0.8, 0.45], k),
                2.2 * k,
            );
        }
        self.dust_ring(up, height, [0.4, 0.38, 0.35], 0.45);
    }
}

/// Everything the blast is made of at this moment.
pub fn pieces(blast: &Blast) -> Pieces {
    let age = blast.age as f32;
    if !(0.0..=LIFE as f32).contains(&age) || blast.radius < 1.0 {
        return Pieces::default();
    }
    let mut builder = Builder {
        blast,
        age,
        out: Pieces::default(),
    };
    match blast.surroundings {
        Surroundings::Space => builder.space(),
        Surroundings::Air { up, height } => builder.air(up, height),
        Surroundings::Ground { up, height } => builder.airless(up, height),
    }
    let mut out = builder.out;
    // Far to near, so each volume lies over the ones behind it.
    out.volumes
        .sort_by(|a, b| b.centre[2].total_cmp(&a.centre[2]));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blast(age: f64, surroundings: Surroundings) -> Blast {
        Blast {
            centre: [0.0, 0.0, 100_000.0],
            radius: 9_000.0,
            age,
            seed: 7,
            axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            sun: [0.0, 1.0, 0.0],
            surroundings,
            metre: 100.0,
        }
    }

    const AIR: Surroundings = Surroundings::Air {
        up: [0.0, 1.0, 0.0],
        height: 5_000.0,
    };
    const AIRLESS: Surroundings = Surroundings::Ground {
        up: [0.0, 1.0, 0.0],
        height: 5_000.0,
    };

    fn count(pieces: &Pieces, kind: VolumeKind) -> usize {
        pieces.volumes.iter().filter(|v| v.kind == kind).count()
    }

    #[test]
    fn a_blast_has_fire_debris_and_sparks_and_ends_with_its_life() {
        for surroundings in [Surroundings::Space, AIR, AIRLESS] {
            let early = pieces(&blast(0.3, surroundings));
            assert!(!early.solids.is_empty(), "hull pieces");
            assert!(count(&early, VolumeKind::Fire) > 0, "fire");
            assert!(count(&early, VolumeKind::Bolt) > 0, "sparks");
            assert_eq!(pieces(&blast(LIFE + 0.1, surroundings)), Pieces::default());
            assert_eq!(pieces(&blast(-0.1, surroundings)), Pieces::default());
        }
    }

    #[test]
    fn fire_and_soot_carry_six_way_light_and_a_ray_march_quality() {
        let air = pieces(&blast(0.6, AIR));
        let fire: Vec<_> = air
            .volumes
            .iter()
            .filter(|v| v.kind == VolumeKind::Fire)
            .collect();
        assert!(!fire.is_empty());
        assert!(fire.iter().all(|v| v.quality > 0.0));
        assert!(fire.iter().any(|v| v.lights2[2] > 0.0), "ambient light");
        assert!(
            fire.iter().any(|v| v.lights[2] > v.lights[3]),
            "sky over ground"
        );
        let soot: Vec<_> = air
            .volumes
            .iter()
            .filter(|v| v.kind == VolumeKind::Puff)
            .collect();
        assert!(!soot.is_empty());
        assert!(soot.iter().all(|v| v.quality > 0.0));
    }

    #[test]
    fn only_air_holds_smoke_over_open_space() {
        let space = pieces(&blast(2.0, Surroundings::Space));
        let air = pieces(&blast(2.0, AIR));
        assert_eq!(count(&space, VolumeKind::Puff), 0);
        assert!(count(&air, VolumeKind::Puff) > 20, "trails and dust");
        assert!(count(&pieces(&blast(1.0, AIRLESS)), VolumeKind::Puff) > 0);
    }

    #[test]
    fn debris_in_air_falls_and_stays_above_the_ground() {
        let mean = |p: &Pieces| {
            let ys: Vec<f32> = p
                .solids
                .iter()
                .flat_map(|s| s.views.iter().map(|v| v[1] as f32))
                .collect();
            (
                ys.iter().sum::<f32>() / ys.len() as f32,
                ys.iter().copied().fold(f32::MAX, f32::min),
            )
        };
        // The same blast with nothing to pull it down.
        let weightless = Blast {
            metre: 0.0,
            ..blast(4.0, AIR)
        };
        let (floating, _) = mean(&pieces(&weightless));
        let (air, lowest) = mean(&pieces(&blast(4.0, AIR)));
        assert!(air < floating - 1_000.0, "{air} {floating}");
        assert!(lowest > -6_500.0, "{lowest}");
    }

    #[test]
    fn the_blast_is_the_same_for_the_same_seed_and_age() {
        let one = blast(1.2, Surroundings::Space);
        assert_eq!(pieces(&one), pieces(&one));
        assert_ne!(pieces(&one), pieces(&Blast { seed: 8, ..one }));
    }

    #[test]
    fn turning_the_camera_turns_the_blast_with_the_world() {
        // A half turn about the vertical: the same world pieces, mirrored in the view.
        let ahead = blast(1.0, Surroundings::Space);
        let back = Blast {
            axes: [[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, -1.0]],
            ..ahead
        };
        let first = |p: &Pieces| p.solids[0].views[0];
        let (a, b) = (first(&pieces(&ahead)), first(&pieces(&back)));
        assert!((a[0] + b[0]).abs() <= 1);
        assert!((a[1] - b[1]).abs() <= 1);
        assert!(((a[2] - 100_000) + (b[2] - 100_000)).abs() <= 1);
    }
}
