//! The Frontier: Elite II intro's models run through the same model engine, with
//! First Encounters' own models drawn wherever it has the same thing.
//!
//! The viewer holds both banks. The intro's models are numbered from
//! [`ELITE_II_BANK`], and the calls they make are pointed at the First
//! Encounters model where there is one, so that engine, its art and Modern's
//! replacements all apply to it.

use super::*;
use ffe_content::fe2_intro::{Intro, Moment};

/// Where the intro's own models are numbered, above every First Encounters model.
pub const ELITE_II_BANK: u32 = 1024;
/// The intro model that lays out the ground of the surface scenes.
pub const ELITE_II_GROUND: u16 = 1024 + 40;
/// The slots of the intro's model bank.
const SLOTS: u32 = 240;
/// Where the intro's strings start in the string table.
const STRINGS_AT: u16 = 512;
/// The object word First Encounters' ships read as their main engines' thrust.
const THRUST_WORD: usize = 15;
const THRUST: u16 = 0x4000;
/// The scenes in which the ship followed is landing or stands on the pad.
const ENGINES_OFF: [u16; 6] = [20, 21, 22, 23, 24, 26];

/// An intro model slot, the First Encounters model drawn for it, and the power
/// of two its size is raised by. All but the two ships have the same vertices.
const COUNTERPARTS: [(u16, u16, i32); 36] = [
    // Lettering.
    (4, 362, 0),
    (5, 363, 0),
    // Ships: the one followed and the ones after it, and the carrier.
    (38, 56, 0),
    (43, 23, 2),
    (65, 71, 0),
    // The ground: bridge, works, hills, port, city and trees.
    (67, 246, 0),
    (69, 250, 0),
    (70, 254, 0),
    (71, 376, 0),
    (72, 375, 0),
    (73, 338, 0),
    (76, 226, 0),
    (77, 365, 0),
    (78, 248, 0),
    (79, 372, 0),
    (80, 370, 0),
    (81, 371, 0),
    (82, 251, 0),
    (83, 381, 0),
    (84, 380, 0),
    (85, 379, 0),
    (86, 377, 0),
    (87, 378, 0),
    (88, 244, 0),
    (90, 312, 0),
    (91, 367, 0),
    // The ring station, signs, stars and the rest of the port.
    (96, 73, 0),
    (99, 368, 0),
    (100, 374, 0),
    (101, 235, 0),
    (103, 315, 0),
    (108, 373, 0),
    (109, 227, 0),
    (110, 232, 0),
    (111, 231, 0),
    (112, 228, 0),
];

/// Where Modern graphics draw another First Encounters model than Classic does, because FFED3D
/// has art for it: the ring station (slot 96), which FFED3D draws as model 78 rather than 73.
const MODERN_COUNTERPARTS: [(u16, u16, i32); 1] = [(96, 78, 1)];

/// The counterpart of an intro model slot in the graphics in use.
fn counterpart(slot: u16, modern: bool) -> Option<(u16, u16, i32)> {
    let own = |table: &[(u16, u16, i32)]| table.iter().find(|c| c.0 == slot).copied();
    modern
        .then(|| own(&MODERN_COUNTERPARTS))
        .flatten()
        .or_else(|| own(&COUNTERPARTS))
}

/// The number the viewer draws for an intro model slot.
fn number(slot: u16, modern: bool) -> u16 {
    counterpart(slot, modern).map_or(ELITE_II_BANK as u16 + slot, |counterpart| counterpart.1)
}

/// An intro command stream with its calls and strings renumbered.
fn renumbered(commands: &[u8], vertex_count: u32, modern: bool) -> Result<Vec<u8>, String> {
    let program = ffe_core::model_commands::decode(commands, vertex_count)?;
    let mut out = commands.to_vec();
    let mut set = |at: usize, value: u16| {
        if let Some(word) = out.get_mut(at..at + 2) {
            word.copy_from_slice(&value.to_le_bytes());
        }
    };
    for call in &program.submodels {
        let code = u16::from_le_bytes([commands[call.offset], commands[call.offset + 1]]);
        set(call.offset, code & 31 | number(call.model, modern) << 5);
    }
    for text in &program.texts {
        if (0x4000..0x8000 - STRINGS_AT).contains(&text.string) {
            set(text.offset + 8, text.string + STRINGS_AT);
        }
    }
    Ok(out)
}

impl ModelViewer {
    /// A viewer over First Encounters' models and the Elite II intro's.
    /// With `modern`, the models FFED3D has art for are the ones it has.
    pub fn elite_ii(cache: &VerifiedCache, intro: &Intro, modern: bool) -> Result<Self, String> {
        let mut viewer = Self::new(cache)?;
        if viewer.descriptors.is_empty() || viewer.models.iter().any(|m| m.index >= ELITE_II_BANK) {
            return Err("The content cache cannot take the Elite II intro.".to_owned());
        }
        viewer
            .descriptors
            .resize((ELITE_II_BANK + SLOTS) as usize, [0, 0]);
        for model in &intro.models {
            let at = ELITE_II_BANK + u32::from(model.slot);
            let commands = renumbered(&model.commands, model.vertex_count, modern)
                .map_err(|error| format!("Elite II model {}: {error}", model.slot))?;
            viewer.models.push(ViewerModel::new(
                at,
                model.vertex_count,
                model.scale,
                &model.vertices,
                &commands,
                &model.normals,
                model.normal_count,
            ));
            viewer.descriptors[at as usize] = [model.scale_offset, model.radius];
        }
        for (slot, ..) in COUNTERPARTS {
            if let Some((_, first_encounters, raised)) = counterpart(slot, modern) {
                if let Some(descriptor) = viewer.descriptors.get_mut(usize::from(first_encounters))
                {
                    descriptor[0] += raised;
                }
            }
        }
        viewer
            .model_strings
            .resize(usize::from(STRINGS_AT), Vec::new());
        viewer.model_strings.extend(intro.strings.iter().cloned());
        viewer.inherit_from = Some(ELITE_II_BANK);
        Ok(viewer)
    }

    /// Run and draw the scene of one moment of the intro, lit along `light` in
    /// view space. The ground the original lays is left out: First Encounters'
    /// planet is what stands there.
    pub fn render_elite_ii(
        &self,
        moment: &Moment<'_>,
        light: [f64; 3],
        jitter: [u32; 2],
    ) -> Result<(Frame, ElitePose), String> {
        let scene = moment.scene;
        let pose = ElitePose {
            model: ELITE_II_BANK + u32::from(scene.model),
            rows: std::array::from_fn(|axis| {
                std::array::from_fn(|k| f64::from(scene.matrix[3 * axis + k]) / 32_768.0)
            }),
            origin: scene.position.map(f64::from),
        };
        let model = self
            .find(pose.model)
            .ok_or_else(|| format!("Elite II intro model {} is missing.", scene.model))?;
        let matrix = scene.matrix.map(|value| i32::from(value) << 16);
        let mut inputs = AnimationInputs::original(0, 0, &self.lighting.shades);
        inputs.globals = scene.words;
        inputs.globals[0] = moment.phase;
        // The intro's own flames went with the ships it drew them on.
        if !ENGINES_OFF.contains(&scene.model) {
            inputs.globals[THRUST_WORD] = THRUST;
        }
        inputs.depth_detail = true;
        inputs.jitter = jitter;
        let mut frame = self.render_matrix(
            model,
            matrix,
            pose.rows,
            scene.position,
            light,
            &inputs,
            0,
            None,
        )?;
        remove_ground(&mut frame);
        Ok((frame, pose))
    }
}

/// Where a moment's scene model was drawn.
#[derive(Debug, Clone, Copy)]
pub struct ElitePose {
    pub model: u32,
    pub rows: [[f64; 3]; 3],
    pub origin: [f64; 3],
}

/// Take out what the ground model draws itself, keeping what stands on it.
fn remove_ground(frame: &mut Frame) {
    let kept: Vec<usize> = (0..frame.shapes.len())
        .filter(|&shape| {
            frame
                .shape_owners
                .get(shape)
                .and_then(|owner| owner.checked_sub(1))
                .and_then(|child| frame.render_children.get(child))
                .is_none_or(|child| child.model != ELITE_II_GROUND)
        })
        .collect();
    retain(frame, &kept);
}

/// Take out the shapes drawn for the child models in `models`.
pub fn remove_models(frame: &mut Frame, models: &[u16]) {
    let kept: Vec<usize> = (0..frame.shapes.len())
        .filter(|&shape| {
            frame
                .shape_owners
                .get(shape)
                .and_then(|owner| owner.checked_sub(1))
                .and_then(|child| frame.render_children.get(child))
                .is_none_or(|child| !models.contains(&child.model))
        })
        .collect();
    retain(frame, &kept);
}

/// Take out the generated planet surfaces and their atmospheres, which the caller draws.
pub fn remove_surfaces(frame: &mut Frame) {
    let kept: Vec<usize> = (0..frame.shapes.len())
        .filter(|&shape| frame.surface_faces.get(shape).copied().flatten().is_none())
        .collect();
    retain(frame, &kept);
    frame.surface_poses.clear();
    frame.atmospheres.clear();
}

/// Take out the curved faces of the child models in `models` that have no face in three dimensions.
/// The original's rounded engine mouths are such curves: left in, Modern paints them at 320 x 200
/// behind the model that replaces the ship, where their edges show round it.
pub fn remove_flat_curves(frame: &mut Frame, models: &[u16]) {
    let kept: Vec<usize> = (0..frame.shapes.len())
        .filter(|&shape| {
            !matches!(frame.shapes[shape], Shape::Polygon(..))
                || frame.solids.get(shape).is_some_and(Option::is_some)
                || frame
                    .shape_owners
                    .get(shape)
                    .and_then(|owner| owner.checked_sub(1))
                    .and_then(|child| frame.render_children.get(child))
                    .is_none_or(|child| !models.contains(&child.model))
        })
        .collect();
    retain(frame, &kept);
}

/// Take out the shapes Modern cannot hand to the GPU, other than those drawn
/// over the faces, and return them to be painted behind the scene.
///
/// Left in, Modern's layering would treat them as a backdrop and put every face
/// painted before them behind the planet too: the intro's port among them.
pub fn take_backdrop(frame: &mut Frame) -> Vec<Shape> {
    let (kept, taken): (Vec<usize>, Vec<usize>) = (0..frame.shapes.len()).partition(|&at| {
        frame.solids.get(at).is_some_and(Option::is_some)
            || matches!(
                frame.shapes[at],
                Shape::Point(..) | Shape::Spans(..) | Shape::Label(..) | Shape::Line(..)
            )
    });
    let backdrop = taken.iter().map(|&at| frame.shapes[at].clone()).collect();
    retain(frame, &kept);
    backdrop
}

/// Take the shapes at `removed` out of `frame` and put `added` faces (shape and solid) where the
/// first of them stood, at the same depth key.
pub fn swap_shapes(frame: &mut Frame, removed: &[usize], added: Vec<(Shape, Solid)>) {
    let Some(&first) = removed.iter().min() else {
        return;
    };
    let count = frame.shapes.len();
    frame.solids.resize(count, None);
    frame.shape_owners.resize(count, 0);
    frame.surface_faces.resize(count, None);
    frame.keys.resize(count, 0);
    let key = frame.keys[first];
    let kept: Vec<usize> = (0..count).filter(|at| !removed.contains(at)).collect();
    let insert = kept.partition_point(|&at| at < first);
    retain(frame, &kept);
    let number = added.len();
    let (shapes, solids): (Vec<_>, Vec<_>) = added
        .into_iter()
        .map(|(shape, solid)| (shape, Some(solid)))
        .unzip();
    frame.shapes.splice(insert..insert, shapes);
    frame.solids.splice(insert..insert, solids);
    frame
        .shape_owners
        .splice(insert..insert, std::iter::repeat_n(0, number));
    frame
        .surface_faces
        .splice(insert..insert, std::iter::repeat_n(None, number));
    frame
        .keys
        .splice(insert..insert, std::iter::repeat_n(key, number));
}

/// Keep only the shapes at `kept`, with what is recorded about each.
fn retain(frame: &mut Frame, kept: &[usize]) {
    if kept.len() == frame.shapes.len() {
        return;
    }
    fn keep<T: Clone>(list: &mut Vec<T>, kept: &[usize]) {
        *list = kept
            .iter()
            .filter_map(|&at| list.get(at).cloned())
            .collect();
    }
    keep(&mut frame.shapes, kept);
    keep(&mut frame.solids, kept);
    keep(&mut frame.shape_owners, kept);
    keep(&mut frame.surface_faces, kept);
    keep(&mut frame.keys, kept);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_intro_model_has_one_number() {
        for (index, &(slot, first_encounters, _)) in COUNTERPARTS.iter().enumerate() {
            assert!(u32::from(slot) < SLOTS);
            assert!(u32::from(first_encounters) < ELITE_II_BANK);
            assert!(COUNTERPARTS[..index].iter().all(|other| other.0 != slot));
            assert_eq!(number(slot, false), first_encounters);
        }
        // The ground has no counterpart: it is the one left out of the draw.
        assert_eq!(number(40, false), ELITE_II_GROUND);
        assert_eq!(number(40, true), ELITE_II_GROUND);
        // Modern draws the ring station as the model FFED3D has art for, and nothing else
        // differs from Classic.
        assert_eq!(number(96, false), 73);
        assert_eq!(number(96, true), 78);
        for &(slot, first_encounters, _) in &COUNTERPARTS {
            if slot != 96 {
                assert_eq!(number(slot, true), first_encounters);
            }
        }
        // A call has eleven bits for the number.
        const { assert!(ELITE_II_BANK + SLOTS <= 1 << 11) };
    }

    #[test]
    fn shapes_with_nothing_for_the_gpu_are_set_aside() {
        let face = Shape::Fill(vec![(0, 0), (4, 0), (0, 4)], [1; 3]);
        let line = Shape::Line((0, 0), (1, 1), [2; 3]);
        let backdrop = Shape::Fill(vec![(9, 9), (12, 9), (9, 12)], [3; 3]);
        let solid = Solid {
            views: vec![[0, 0, 100], [4, 0, 100], [0, 4, 100]].into(),
            rgb: [1; 3],
            texture: None,
            sprite: None,
            path: false,
            outline: None,
            flame: None,
        };
        let mut frame = Frame {
            shapes: vec![face.clone(), backdrop.clone(), line.clone()],
            solids: vec![Some(solid), None, None],
            shape_owners: vec![1, 2, 3],
            ..Frame::default()
        };
        assert_eq!(take_backdrop(&mut frame), vec![backdrop]);
        assert_eq!(frame.shapes, vec![face, line]);
        assert_eq!(frame.shape_owners, vec![1, 3]);
        assert_eq!(frame.solids.len(), 2);
    }
}
