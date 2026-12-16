//! `enhancement-27`, station interiors (Modern only): the docking lift and the bay built
//! by the game, in place of the FFED3D parts.
//!
//! Display only. The original's lift stages, doors and timing are unchanged: each lift
//! object is drawn where [`ffe_core::lift`] puts it, in that object's own units. The
//! cockpit passes along x = 0 at a height of 0 to 15,000 over the object's origin, which
//! the floors and fittings keep clear of. On the way out the tunnel runs on to the
//! station's outer door ([`exit`]), in place of the original's view of the station's
//! model from inside.

mod adverts;
pub(crate) mod art;
mod bay;
pub(crate) mod cargo;
pub mod channel;
mod effects;
pub mod exit;
pub(crate) mod garden;
mod kit;
mod lift;
pub(crate) mod signs;
pub mod style;
pub mod welcome;

pub use channel::{Channel, Deal, News, ShipSale};
pub use exit::WayOut;
pub use style::Style;
pub use welcome::{Faction, Globe};

use crate::modern3d::Replacement;
use ffe_core::lift::{BAY, CAGE, INTERIOR};

/// The paint and light of one kind of station.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Theme {
    /// The shell behind everything.
    pub wall: [f32; 3],
    /// Panels standing out from the walls.
    pub panel: [f32; 3],
    /// Ribs, beams and frames.
    pub frame: [f32; 3],
    /// Pipes, rails and fittings.
    pub metal: [f32; 3],
    pub deck: [f32; 3],
    /// The station's own colour, lit.
    pub accent: [f32; 3],
    /// Warning paint.
    pub warning: [f32; 3],
    /// The light the lamps throw.
    pub lamp: [f32; 3],
}

impl Theme {
    /// Federation, middle technology: white panels and blue light.
    pub const FEDERATION: Self = Self {
        wall: [0.17, 0.20, 0.24],
        panel: [0.50, 0.53, 0.56],
        frame: [0.30, 0.34, 0.39],
        metal: [0.42, 0.45, 0.50],
        deck: [0.22, 0.24, 0.27],
        accent: [0.35, 0.80, 1.35],
        warning: [0.78, 0.55, 0.08],
        lamp: [0.62, 0.72, 0.86],
    };
}

/// What a room can be furnished with beyond what the game paints and builds itself.
#[derive(Clone, Copy, Default)]
pub(crate) struct Extras<'a> {
    /// The bought models, and where their maps start among the frame's.
    pub cargo: Option<(&'a cargo::Cargo, u32)>,
    /// Where the station's signs are among the frame's maps.
    pub signs: Option<u32>,
    /// The bay's screens have a picture to show.
    pub live: bool,
}

/// What one object's faces depend on, apart from where it is.
#[derive(PartialEq)]
struct Key {
    model: u32,
    animation_word: u16,
    style: Style,
    alone: bool,
    maps: [u32; 2],
    /// Which cargo and plants, and where their maps start.
    cargo: Option<(usize, u32)>,
    signs: Option<u32>,
    live: bool,
    way_out: Option<WayOut>,
}

/// An object as last built, in its own units.
struct Object {
    key: Key,
    triangles: Vec<ffe_render::Triangle>,
    /// The glows in the air, drawn after the solid faces.
    glows: Vec<ffe_render::Triangle>,
    lights: Vec<ffe_render::LocalLight>,
}

/// The objects as last built. A docked room does not change from one frame to the next,
/// so each frame has only to put it where the object is.
#[derive(Default)]
pub(crate) struct Built(Vec<Object>);

impl Built {
    /// As [`draw`], building the object only when something of it has changed.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn draw(
        &mut self,
        root: Replacement,
        style: &Style,
        alone: bool,
        maps: [u32; 2],
        extras: Extras<'_>,
        way_out: Option<WayOut>,
        time: f32,
        triangles: &mut Vec<ffe_render::Triangle>,
        glows: &mut Vec<ffe_render::Triangle>,
        lights: &mut Vec<ffe_render::LocalLight>,
    ) {
        let key = Key {
            model: root.model,
            animation_word: root.animation_word,
            style: *style,
            alone,
            maps,
            cargo: extras
                .cargo
                .map(|(cargo, first)| (std::ptr::from_ref(cargo) as usize, first)),
            signs: extras.signs,
            live: extras.live,
            way_out,
        };
        let index = match self.0.iter().position(|object| object.key == key) {
            Some(index) => index,
            None => {
                let still = Replacement {
                    rows: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
                    origin: [0.0; 3],
                    ..root
                };
                let mut object = Object {
                    key,
                    triangles: Vec::new(),
                    glows: Vec::new(),
                    lights: Vec::new(),
                };
                draw(
                    still,
                    style,
                    alone,
                    maps,
                    extras,
                    way_out,
                    &mut object.triangles,
                    &mut object.lights,
                );
                (object.glows, object.triangles) = std::mem::take(&mut object.triangles)
                    .into_iter()
                    .partition(|face| face.colours.iter().any(|colour| colour[3] < 1.0));
                self.0.retain(|old| old.key.model != root.model);
                self.0.push(object);
                self.0.len() - 1
            }
        };
        let object = &self.0[index];
        let place = |p: [f32; 3]| -> [f32; 3] {
            std::array::from_fn(|k| {
                root.origin[k]
                    + root.rows[0][k] * p[0]
                    + root.rows[1][k] * p[1]
                    + root.rows[2][k] * p[2]
            })
        };
        let placed = |face: &ffe_render::Triangle| ffe_render::Triangle {
            positions: face.positions.map(place),
            ..*face
        };
        triangles.extend(object.triangles.iter().map(placed));
        glows.extend(object.glows.iter().map(placed));
        lights.extend(object.lights.iter().map(|light| ffe_render::LocalLight {
            position: place(light.position),
            ..*light
        }));
        // What moves in a worn bay is built afresh.
        if root.model == BAY {
            let mut moving = Vec::new();
            effects::moving(
                &mut kit::Kit::new(root, *style, maps, &mut moving, lights),
                time,
            );
            let (thin, solid): (Vec<_>, Vec<_>) = moving
                .into_iter()
                .partition(|face| face.colours.iter().any(|colour| colour[3] < 1.0));
            triangles.extend(solid);
            glows.extend(thin);
        }
    }
}

/// Draw one lift object. `alone` is true when it is the frame's only one, which the bay
/// then closes off behind itself. `maps` are the places of the door texture and of the
/// first of the surfaces' maps among the frame's colour maps. `way_out`
/// carries the cage's tunnel on to the station's outer door.
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw(
    root: Replacement,
    style: &Style,
    alone: bool,
    maps: [u32; 2],
    extras: Extras<'_>,
    way_out: Option<WayOut>,
    triangles: &mut Vec<ffe_render::Triangle>,
    lights: &mut Vec<ffe_render::LocalLight>,
) {
    let mut kit = kit::Kit::new(root, *style, maps, triangles, lights);
    kit.live = extras.live;
    kit.cargo = extras.cargo;
    kit.signs = extras.signs;
    match root.model {
        BAY => bay::draw(&mut kit, alone),
        CAGE => lift::cage(&mut kit, way_out),
        INTERIOR => lift::cabin(&mut kit),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn built(model: u32, word: u16, alone: bool) -> Vec<ffe_render::Triangle> {
        built_out(model, word, alone, None)
    }

    fn built_out(
        model: u32,
        word: u16,
        alone: bool,
        way_out: Option<WayOut>,
    ) -> Vec<ffe_render::Triangle> {
        let root = Replacement {
            model,
            animation_word: word,
            facility: true,
            rows: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            origin: [0.0; 3],
        };
        let mut triangles = Vec::new();
        draw(
            root,
            &Style::default(),
            alone,
            [0, 1],
            Extras {
                live: true,
                ..Extras::default()
            },
            way_out,
            &mut triangles,
            &mut Vec::new(),
        );
        triangles
    }

    #[test]
    fn the_bays_freight_is_the_bought_models_where_there_are_any() {
        let cargo = cargo::stand_in(cargo::CRATES);
        let root = Replacement {
            model: BAY,
            animation_word: 0,
            facility: true,
            rows: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            origin: [0.0; 3],
        };
        let mut triangles = Vec::new();
        draw(
            root,
            &Style::default(),
            false,
            [0, 1],
            Extras {
                cargo: Some((&cargo, 40)),
                live: true,
                ..Extras::default()
            },
            None,
            &mut triangles,
            &mut Vec::new(),
        );
        // Each stand-in is one face, and its maps are the cargo's.
        let stowed: Vec<_> = triangles
            .iter()
            .filter(|face| {
                face.texture.is_some_and(|texture| {
                    texture.field[0] % 16.0 >= 5.0 && texture.uvs[0] == [0.25; 2]
                })
            })
            .collect();
        assert!(stowed.len() > 8, "{}", stowed.len());
        // Nothing stands in the cockpit's path, below the deck or through the walls.
        for face in stowed {
            for [x, y, _] in face.positions {
                assert!(x.abs() > 25_000.0 && x.abs() < 48_000.0, "{x}");
                assert!(y >= lift::FLOOR, "{y}");
            }
        }
    }

    /// How many faces the straight line from `from` to `to` along z crosses.
    fn crossed(faces: &[ffe_render::Triangle], y: f32, from: f32, to: f32) -> usize {
        faces
            .iter()
            .filter(|face| {
                let [a, b, c] = face.positions;
                // The point (x 0, y) inside the face's shadow on the x-y plane.
                let side = |p: [f32; 3], q: [f32; 3]| {
                    (q[0] - p[0]) * (y - p[1]) - (q[1] - p[1]) * (0.0 - p[0])
                };
                let sides = [side(a, b), side(b, c), side(c, a)];
                if !(sides.iter().all(|&v| v > 0.0) || sides.iter().all(|&v| v < 0.0)) {
                    return false;
                }
                let total: f32 = sides.iter().sum();
                let z = (sides[1] * a[2] + sides[2] * b[2] + sides[0] * c[2]) / total;
                (from..to).contains(&z)
            })
            .count()
    }

    /// The cockpit's heights over an object's origin.
    const HEIGHTS: [f32; 5] = [10.0, 3_100.0, 7_300.0, 11_900.0, 14_990.0];

    #[test]
    fn open_doors_leave_the_cockpit_a_clear_way_and_shut_ones_close_it() {
        for y in HEIGHTS {
            // The lift's way out and the tunnel beyond it.
            let open = built(CAGE, 0, true);
            assert_eq!(crossed(&open, y, -80_000.0, 330_000.0), 0, "cage at {y}");
            let shut = built(CAGE, u16::MAX, true);
            assert!(crossed(&shut, y, 80_000.0, 100_000.0) > 0, "cage at {y}");
            // The inner door, onto the bay.
            let open = built(INTERIOR, 0, false);
            assert_eq!(crossed(&open, y, -80_000.0, 120_000.0), 0, "cabin at {y}");
            let shut = built(INTERIOR, u16::MAX, false);
            assert!(crossed(&shut, y, 80_000.0, 100_000.0) > 0, "cabin at {y}");
            // Through the bay's doorway to short of its end wall.
            for alone in [true, false] {
                let bay = built(BAY, 0, alone);
                assert_eq!(crossed(&bay, y, -270_000.0, 80_000.0), 0, "bay at {y}");
                assert!(crossed(&bay, y, 80_000.0, 120_000.0) > 0, "end wall at {y}");
            }
        }
    }

    #[test]
    fn the_way_out_is_clear_to_its_door_and_the_door_closes_it() {
        let length = 1_896_512.0;
        for eye in [exit::ADVANCE, 900_000.0, 1_800_000.0] {
            for (shut, closed) in [(0.0, false), (1.0, true)] {
                let way = WayOut { length, shut, eye };
                let faces = built_out(CAGE, 0, true, Some(way));
                for y in HEIGHTS {
                    let to_door = crossed(&faces, y, -80_000.0, length - 20_000.0);
                    assert_eq!(to_door, 0, "eye {eye} at {y}");
                    let beyond = crossed(&faces, y, length - 20_000.0, length + 400_000.0);
                    assert_eq!(beyond > 0, closed, "eye {eye} at {y}");
                }
            }
        }
    }

    #[test]
    fn a_kept_object_is_placed_as_a_freshly_built_one() {
        let (sin, cos) = 0.4f32.sin_cos();
        let mut built = Built::default();
        for (turn, word) in [(0.0, 0), (1.0, 0), (1.0, 30_000)] {
            let root = Replacement {
                model: BAY,
                animation_word: word,
                facility: true,
                rows: [
                    [cos, sin * turn, 0.0],
                    [-sin * turn, cos, 0.0],
                    [0.0, 0.0, 1.0],
                ],
                origin: [700.0 * turn, -40.0, 9_000.0],
            };
            let style = Style::default();
            let (mut kept, mut glows, mut kept_lights) = (Vec::new(), Vec::new(), Vec::new());
            let live = Extras {
                live: true,
                ..Extras::default()
            };
            built.draw(
                root,
                &style,
                false,
                [0, 1],
                live,
                None,
                1.0,
                &mut kept,
                &mut glows,
                &mut kept_lights,
            );
            assert!(!glows.is_empty());
            let (mut fresh, mut fresh_lights) = (Vec::new(), Vec::new());
            draw(
                root,
                &style,
                false,
                [0, 1],
                live,
                None,
                &mut fresh,
                &mut fresh_lights,
            );
            assert_eq!(kept.len() + glows.len(), fresh.len());
            fresh.retain(|face| face.colours.iter().all(|colour| colour[3] >= 1.0));
            for (a, b) in kept.iter().zip(&fresh) {
                assert_eq!(a.colours, b.colours);
                assert_eq!(a.texture, b.texture);
                for (a, b) in a.positions.iter().zip(&b.positions) {
                    assert!(a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.2));
                }
            }
            assert_eq!(kept_lights.len(), fresh_lights.len());
        }
        assert_eq!(built.0.len(), 1);
    }

    #[test]
    fn every_hall_clears_the_way_in_and_closes_the_view() {
        use style::Shape;
        for shape in [
            Shape::Hall,
            Shape::Hangar,
            Shape::Vault,
            Shape::Tower,
            Shape::Compact,
        ] {
            let style = Style {
                shape,
                ..Style::default()
            };
            let root = Replacement {
                model: BAY,
                animation_word: 0,
                facility: true,
                rows: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
                origin: [0.0; 3],
            };
            let mut faces = Vec::new();
            draw(
                root,
                &style,
                false,
                [0, 1],
                Extras {
                    live: true,
                    ..Extras::default()
                },
                None,
                &mut faces,
                &mut Vec::new(),
            );
            for y in HEIGHTS {
                assert_eq!(crossed(&faces, y, -270_000.0, 80_000.0), 0, "{shape:?} {y}");
                assert!(crossed(&faces, y, 80_000.0, 120_000.0) > 0, "{shape:?} {y}");
            }
            // The lift's doorway fits within the hall.
            let hull = bay::Hull::of(shape);
            for [x, y] in lift::SECTION {
                assert!(y <= hull.height_at(x) + 1.0, "{shape:?} {x} {y}");
            }
        }
    }

    #[test]
    fn a_dressed_and_worn_bay_keeps_the_way_clear_and_only_a_worn_one_moves() {
        use style::Shape;
        let extras = Extras {
            signs: Some(31),
            live: true,
            ..Extras::default()
        };
        let root = Replacement {
            model: BAY,
            animation_word: 0,
            facility: true,
            rows: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            origin: [0.0; 3],
        };
        for shape in [
            Shape::Hall,
            Shape::Hangar,
            Shape::Vault,
            Shape::Tower,
            Shape::Compact,
        ] {
            for seed in 0..6 {
                let style = Style {
                    shape,
                    wear: 7,
                    banners: 2,
                    graffiti: true,
                    garden: true,
                    seed,
                    ..Style::default()
                };
                let mut kept = Built::default();
                let mut moments = Vec::new();
                for k in 0..40 {
                    let (mut faces, mut glows, mut lights) = (Vec::new(), Vec::new(), Vec::new());
                    kept.draw(
                        root,
                        &style,
                        false,
                        [0, 1],
                        extras,
                        None,
                        k as f32 * 0.31,
                        &mut faces,
                        &mut glows,
                        &mut lights,
                    );
                    faces.extend(glows);
                    for y in HEIGHTS {
                        let crossings = crossed(&faces, y, -270_000.0, 80_000.0);
                        assert_eq!(crossings, 0, "{shape:?} {seed} at {y}");
                    }
                    assert!(faces.iter().all(|face| face
                        .positions
                        .iter()
                        .flatten()
                        .all(|v| v.is_finite())));
                    moments.push(faces.len());
                }
                // Lamps, steam and sparks come and go.
                moments.dedup();
                assert!(moments.len() > 1, "{shape:?} {seed}");
            }
        }
        let still = Style::default();
        let mut kept = Built::default();
        let counts: Vec<usize> = [0.0, 1.7, 5.2]
            .into_iter()
            .map(|time| {
                let (mut faces, mut glows) = (Vec::new(), Vec::new());
                kept.draw(
                    root,
                    &still,
                    false,
                    [0, 1],
                    extras,
                    None,
                    time,
                    &mut faces,
                    &mut glows,
                    &mut Vec::new(),
                );
                faces.len() + glows.len()
            })
            .collect();
        assert!(counts.iter().all(|&count| count == counts[0]));
    }

    #[test]
    fn every_scene_is_detailed_and_every_face_finite() {
        for (model, alone) in [(BAY, true), (BAY, false), (CAGE, true), (INTERIOR, false)] {
            let faces = built(model, 0, alone);
            assert!(faces.len() > 500, "model {model}: {}", faces.len());
            assert!(faces.iter().all(|face| face
                .positions
                .iter()
                .flatten()
                .all(|v| v.is_finite())));
        }
    }
}
