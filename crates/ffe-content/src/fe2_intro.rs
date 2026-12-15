//! The Frontier: Elite II (DOS) intro, read from the player's own copy and
//! restated in the First Encounters model formats so the existing model engine
//! draws it.
//!
//! The intro overlay `EL2M08.OVL` holds a bank of models, 23 scene object
//! records and the intro's strings; `FRONTIER.EXE` holds the colour table the
//! models name. Nothing of either is stored in this repository. The file layout
//! and the Elite II renderer behaviour were learned from Elliot Stirling's
//! FrontierC port (MIT, <https://github.com/Trugath/FrontierC>); the code here
//! is this project's own.
//!
//! Elite II's formats are the First Encounters ones one generation earlier:
//! - vertex and normal records are four bytes with the axes in another order;
//! - drawing commands keep their colour in the command word, where First
//!   Encounters has a colour word of its own, so branches move;
//! - the depth-group command packs its kinds differently.
//!
//! The planet command (31) has no First Encounters counterpart in the stream:
//! its operands are read out as a [`Planet`] for the caller to draw.
//!
//! [`pack`] writes what was read to one file, [`PACK`], which the game can show
//! the intro from without the Elite II folder. That file holds Elite II's own
//! content, so it is the player's, like `data.bin`: never committed.

use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::Path;

/// Intro time units in a second: 994 per fifty-odd-hertz game subtick.
pub const UNITS_PER_SECOND: f64 = 1_193_182.0 / 5_899.0 / 4.0 * 994.0;

const OVERLAY: &str = "EL2M08.OVL";
const EXECUTABLE: &str = "FRONTIER.EXE";
const OVERLAY_SHA256: &str = "9a54088bf20fe6a0d11860a84392772a83914c4fffc75e089ca2ac96aa7fad45";
const EXECUTABLE_SHA256: &str = "0b7c477eb68f43785194f1d489277c7bb10bdeb743a3b9a0a4092b1692456982";

/// A child call's mode bit that has the child keep its parent's view. First
/// Encounters then has no normals for it, so the child is given its own view.
const KEEP_VIEW: u16 = 0x4000;
/// Offsets in the overlay image.
const BANK_DIRECTORY: usize = 0x3b0;
const BANK_END: usize = 0x6ede;
const SLOTS: usize = 240;
const TEXT_START: usize = 0x1d8;
const TEXT_END: usize = 0x3ae;
const TEXTS: usize = 33;
const LIGHT: usize = 0x1c1;
const ORBIT_RECORD: usize = 0x00a3;
const SCENE_RECORDS: [usize; 22] = [
    0x6f4b, 0x7155, 0x72bb, 0x7421, 0x7587, 0x76ed, 0x7853, 0x79b9, 0x7b1f, 0x7c85, 0x7deb, 0x7f51,
    0x80b7, 0x821d, 0x8383, 0x84e9, 0x864f, 0x87b5, 0x891b, 0x8a81, 0x8be7, 0x8d4d,
];
const RECORD_BYTES: usize = 0x11e;
/// The colour table in the executable image: 37 records of a bitmap selector
/// and seven colours.
const COLOURS: usize = 0x25d4;
const COLOUR_RECORDS: usize = 37;

/// Each scene's window of intro time and the divisor and bias of its animation
/// phase. Scene 0 is windowed on the clock itself; the others on the time left
/// after scene 0 and the orbit.
const WINDOWS: [(u32, u32, u32, u16); 22] = [
    (0x000000, 0x05d340, 0x2eb1, 0),
    (0x000000, 0x02e9a0, 0x2ec8, 0),
    (0x02e9a0, 0x08bce0, 0x2eb1, 0),
    (0x08bce0, 0x0e9020, 0x1752, 0),
    (0x0e9020, 0x1d2040, 0x3a4f, 0),
    (0x1d2040, 0x2009e0, 0x3e22, 0),
    (0x2009e0, 0x22f380, 0x3e22, 0),
    (0x22f380, 0x25dd20, 0x3e22, 0),
    (0x25dd20, 0x28c6c0, 0x3e22, 0),
    (0x28c6c0, 0x3183a0, 0x460a, 0),
    (0x3183a0, 0x35e210, 0x3542, 0x70),
    (0x35e210, 0x418890, 0x6ac1, 0x40),
    (0x418890, 0x475bd0, 0x1752, 0),
    (0x475bd0, 0x4d2f10, 0x1752, 0),
    (0x4d2f10, 0x530250, 0x1752, 0),
    (0x530250, 0x58d590, 0x1752, 0),
    (0x58d590, 0x601da0, 0x3a5d, 0),
    (0x601da0, 0x630740, 0x1758, 0),
    (0x630740, 0x6bc420, 0x460a, 0),
    (0x6bc420, 0x702290, 0x2305, 0),
    (0x702290, 0x80e1e8, 0x430e, 0),
    (0x80e1e8, 0x8dfd38, 0x347a, 0x400),
];
/// The turning view between scenes 0 and 1.
const ORBIT_LENGTH: u32 = 0x0f_f800;

/// A model in the First Encounters formats.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Model {
    pub slot: u16,
    pub vertex_count: u32,
    pub vertices: Vec<u8>,
    pub normal_count: u32,
    pub normals: Vec<u8>,
    pub commands: Vec<u8>,
    pub scale: u32,
    /// Added to the scale when the model is another's child.
    pub scale_offset: i32,
    pub radius: i32,
}

/// One scene object: what is drawn, where, and the words its program reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scene {
    pub model: u16,
    /// Q15 rows: the images of the model's x, y and z axes.
    pub matrix: [i16; 9],
    pub position: [i32; 3],
    /// The record from +0x72: word 0 is the animation phase.
    pub words: [u16; 64],
    /// The name the models can write out.
    pub name: Vec<u8>,
}

/// What to draw at one moment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Moment<'a> {
    pub scene: &'a Scene,
    pub phase: u16,
    /// The light's direction in view space.
    pub light: [i16; 3],
}

/// The planet the surface scenes stand on (command 31).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Planet {
    /// The model that draws it; its origin is the planet's centre.
    pub model: u16,
    /// The radius in 256ths of a model unit.
    pub radius: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Intro {
    pub models: Vec<Model>,
    pub orbit: Scene,
    pub scenes: Vec<Scene>,
    pub strings: Vec<Vec<u8>>,
    pub light: [i16; 3],
    pub planet: Option<Planet>,
}

/// How long the whole intro runs, in time units, before it starts again.
#[must_use]
pub fn length() -> u32 {
    WINDOWS[0].1 + ORBIT_LENGTH + WINDOWS[21].1
}

fn phase(window: usize, time: u32) -> u16 {
    let (start, _, divisor, bias) = WINDOWS[window];
    (((time - start) << 4) / divisor) as u16 + bias
}

impl Intro {
    /// Which of the scenes `time` is in (the turning view between the first two counts as one
    /// past the last), for a presentation that treats each scene's cut alike.
    #[must_use]
    pub fn scene_index(&self, time: u32) -> usize {
        let moment = self.at(time);
        self.scenes
            .iter()
            .position(|scene| std::ptr::eq(scene, moment.scene))
            .unwrap_or(self.scenes.len())
    }

    /// The scene at `time`; past the end the intro starts again.
    #[must_use]
    pub fn at(&self, time: u32) -> Moment<'_> {
        let time = time % length();
        let still = |scene, phase| Moment {
            scene,
            phase,
            light: self.light,
        };
        if time < WINDOWS[0].1 {
            return still(&self.scenes[0], phase(0, time));
        }
        let time = time - WINDOWS[0].1;
        if time < ORBIT_LENGTH {
            let elapsed = time >> 10;
            // Steps 0x140..0x17f of half the phase swing the light.
            let step = ((elapsed >> 1) & 0x1ff).saturating_sub(0x140).min(0x3f);
            let angle = (step as i32 - 0x20) * 0x180;
            let wave = |angle: i32| {
                let turn = f64::from(angle) * std::f64::consts::PI / 32_768.0;
                let sine = (turn.sin() * 32_767.0).round() as i32;
                ((0x5a82 * sine) >> 16) as i16
            };
            return Moment {
                scene: &self.orbit,
                phase: elapsed as u16,
                light: [wave(angle), -23_170, wave(angle + 0x4000)],
            };
        }
        let time = time - ORBIT_LENGTH;
        let window = (1..WINDOWS.len())
            .find(|&at| time >= WINDOWS[at].0 && time < WINDOWS[at].1)
            .unwrap_or(WINDOWS.len() - 1);
        still(&self.scenes[window], phase(window, time))
    }
}

fn word(bytes: &[u8], at: usize) -> Result<u16, String> {
    bytes
        .get(at..at + 2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .ok_or_else(|| format!("Elite II data ends inside a word at {at:#x}."))
}

fn dword(bytes: &[u8], at: usize) -> Result<u32, String> {
    Ok(u32::from(word(bytes, at)?) | u32::from(word(bytes, at + 2)?) << 16)
}

/// Drop the MZ header; the offsets above are into what follows.
fn image(file: &[u8]) -> Result<&[u8], String> {
    let header = usize::from(word(file, 8)?) * 16;
    if !file.starts_with(b"MZ") || header >= file.len() {
        return Err("Not an Elite II program file.".to_owned());
    }
    Ok(&file[header..])
}

/// A colour selector (12 bits) as a First Encounters material word.
fn material(selector: u16, colours: &[u8]) -> u16 {
    if selector & 0xf00 == 0xe00 {
        // A colour table record: its brightest slot, to which the face's shade
        // is added.
        let record = usize::from((selector & 0xe) >> 1 | (selector & 0xe0) >> 2);
        // Records count from 1; record 0 names none and takes the default grey.
        return record
            .checked_sub(1)
            .and_then(|index| word(colours, index * 16 + 2).ok())
            .map_or(0x444, |colour| colour & 0xfff);
    }
    let unlit = if selector & 0x100 != 0 { 0x2000 } else { 0 };
    let inherited = if selector & 0x10 != 0 { 0x1000 } else { 0 };
    selector & 0xeef | unlit | inherited
}

/// One Elite II instruction: where it was and what replaces it.
struct Instruction {
    words: Vec<u16>,
    /// The Elite II offset a branch goes to when taken.
    target: Option<usize>,
    old_size: usize,
}

/// How many words follow the first one of a depth-group command.
fn group_words(mode: u16, bytes: &[u8], at: usize) -> Result<usize, String> {
    if matches!(mode, 0 | 0x7fe | 0x7ff) {
        return Ok(0);
    }
    if mode == 0x7fd {
        return Ok(1);
    }
    if mode & 0x100 == 0 {
        return Ok(0);
    }
    if mode & 0x600 == 0x600 {
        return Ok(1);
    }
    // A list of vertices, going on while the top bit is set.
    let mut count = 1;
    while word(bytes, at + (count - 1) * 2)? & 0x8000 != 0 {
        count += 1;
        if count > 32 {
            return Err("Elite II depth list does not end.".to_owned());
        }
    }
    Ok(count)
}

/// Read the instruction at `at` and restate it. `None` words mean it is dropped.
fn instruction(
    bytes: &[u8],
    at: usize,
    colours: &[u8],
    planet: &mut Option<Planet>,
) -> Result<Instruction, String> {
    let token = word(bytes, at)?;
    let opcode = token & 31;
    let read = |index: usize| word(bytes, at + 2 + index * 2);
    let operands = |count: usize| (0..count).map(read).collect::<Result<Vec<u16>, _>>();
    let colour = material(token >> 4, colours);
    let drawing = |rest: Vec<u16>| {
        let mut words = vec![opcode, colour];
        words.extend(rest);
        words
    };
    let plain = |rest: Vec<u16>| {
        let mut words = vec![token];
        words.extend(rest);
        words
    };
    let mut target = None;
    let (words, count) = match opcode {
        0 => (vec![0], 0),
        1 | 9 => (drawing(operands(2)?), 2),
        2 => (drawing(operands(1)?), 1),
        3 | 7 => (drawing(operands(2)?), 2),
        4 | 8 => {
            let mut rest = operands(3)?;
            rest[2] &= 0x7fff;
            (drawing(rest), 3)
        }
        5 => {
            // The operand holds the face's normal and how many bytes of path
            // follow it.
            let operand = read(0)?;
            let count = 1 + usize::from(operand >> 8) / 2;
            (drawing(operands(count)?), count)
        }
        6 => {
            let mode = token >> 5;
            let count = group_words(mode, bytes, at + 2)?;
            let mut rest = operands(count)?;
            let vertex = mode & 0xff;
            let mode = match mode {
                0 | 0x7fd..=0x7ff => mode,
                _ if mode & 0x100 == 0 => 0x200 | vertex,
                _ if mode & 0x600 == 0x600 => mode,
                _ => {
                    // First Encounters goes on while the high byte is 0xff.
                    let last = rest.len() - 1;
                    for (index, reference) in rest.iter_mut().enumerate() {
                        *reference &= 0xff;
                        if index != last {
                            *reference |= 0xff00;
                        }
                    }
                    mode & 0x300 | vertex
                }
            };
            let mut words = vec![mode << 5 | 6];
            words.extend(rest);
            (words, count)
        }
        10 => (drawing(operands(3)?), 3),
        11 | 12 | 19 | 20 => {
            let skip = usize::from(token >> 5);
            if skip != 0 {
                target = Some(at + 4 + skip * 2);
            }
            (plain(operands(1)?), 1)
        }
        13 | 18 | 28 | 29 => (plain(operands(1)?), 1),
        14 => {
            let count = if read(0)? & 0x8000 != 0 { 3 } else { 1 };
            let mut rest = operands(count)?;
            rest[0] &= !KEEP_VIEW;
            (plain(rest), count)
        }
        15 | 21 | 25 | 30 => (vec![token], 0),
        17 => (drawing(operands(5)?), 5),
        22 => (drawing(operands(3)?), 3),
        24 => {
            // Size, then vertex pairs up to the one holding 0x7f.
            let mut count = 2;
            while read(count - 1)? & 0xff != 0x7f {
                count += 1;
                if count > 128 {
                    return Err("Elite II point list does not end.".to_owned());
                }
            }
            (drawing(operands(count)?), count)
        }
        26 => {
            let mode = read(0)?;
            let count = if mode >> 8 != 0 { 8 } else { 1 };
            let index = token >> 4 & 0xffe;
            let mut words = vec![opcode, material(index, colours), mode];
            for at in 1..count {
                words.push(material(read(at)? & 0xfff, colours));
            }
            (words, count)
        }
        27 => {
            let placement = read(0)?;
            let control = read(1)?;
            let count = if placement & 0x8000 != 0 { 4 } else { 2 };
            let index = (control << 1) & 0xfff;
            let index = if index & 0xf00 == 0xe00 {
                index
            } else {
                index & !0x101
            };
            let mut words = vec![
                token,
                placement & !KEEP_VIEW,
                control,
                material(index, colours),
            ];
            for at in 2..count {
                words.push(read(at)?);
            }
            (words, count)
        }
        31 => {
            let count = 2 + usize::from((token >> 4) & 0xfffe) / 2;
            let body = operands(count)?;
            *planet = sphere(&body);
            (Vec::new(), count)
        }
        other => return Err(format!("Elite II command {other} is not translated.")),
    };
    Ok(Instruction {
        words,
        target,
        old_size: 2 + count * 2,
    })
}

/// Read a planet's operands: its size is all that is used, as the planet is
/// drawn by First Encounters. The forms the intro does not use (variable or
/// unshaded colour sets) give no planet.
fn sphere(words: &[u16]) -> Option<Planet> {
    let radius = *words.first()?;
    (*words.get(2)? & 0x5000 == 0x4000).then_some(Planet { model: 0, radius })
}

fn commands(bytes: &[u8], colours: &[u8], planet: &mut Option<Planet>) -> Result<Vec<u8>, String> {
    let mut found = BTreeMap::new();
    let mut pending = vec![0usize];
    while let Some(mut at) = pending.pop() {
        while !found.contains_key(&at) {
            let next = instruction(bytes, at, colours, planet)?;
            pending.extend(next.target);
            let ends = next.words.first() == Some(&0);
            let size = next.old_size;
            found.insert(at, next);
            if ends {
                break;
            }
            at += size;
        }
    }
    // Where each Elite II offset lands.
    let mut placed = BTreeMap::new();
    let mut size = 0usize;
    let mut end = 0usize;
    for (&at, next) in &found {
        if at < end {
            return Err(format!("Elite II commands overlap at {at:#x}."));
        }
        end = at + next.old_size;
        placed.insert(at, size);
        size += next.words.len() * 2;
    }
    let mut out = Vec::with_capacity(size + 2);
    for (at, next) in &found {
        let mut words = next.words.clone();
        if let Some(target) = next.target {
            let to = *placed
                .get(&target)
                .ok_or_else(|| format!("Elite II branch to {target:#x} lands nowhere."))?;
            let skip = (to as i64 - (placed[at] as i64 + 4)) / 2;
            if !(1..1024).contains(&skip) {
                return Err("Elite II branch no longer fits.".to_owned());
            }
            words[0] = words[0] & 31 | (skip as u16) << 5;
        }
        out.extend(words.iter().flat_map(|w| w.to_le_bytes()));
    }
    if out.len() < 2 || out[out.len() - 2..] != [0, 0] {
        out.extend([0, 0]);
    }
    Ok(out)
}

/// Translate one model record.
fn model(
    slot: u16,
    bytes: &[u8],
    colours: &[u8],
    planet: &mut Option<Planet>,
) -> Result<Model, String> {
    let header: [u16; 8] = {
        let mut header = [0; 8];
        for (index, value) in header.iter_mut().enumerate() {
            *value = word(bytes, index * 2)?;
        }
        header
    };
    let [program, vertices_at, vertex_work, normals_at, normal_work, scale, scale_offset, radius] =
        header;
    let outside = || format!("Elite II model {slot} runs past its record.");
    let section = |at: u16, size: usize| {
        let at = usize::from(at);
        bytes.get(at..at + size).ok_or_else(outside)
    };
    let packed = section(vertices_at, usize::from(vertex_work) / 16)?;
    // [x, kind, z, y] becomes [kind, -, x, y, z, -]; kinds built from other
    // vertices keep their references in the places the engine reads.
    let vertices = packed
        .chunks_exact(4)
        .flat_map(|op| {
            let [low, kind, first, second] = [op[0], op[1], op[2], op[3]];
            match kind {
                0..=2 | 9 | 10 => [kind, 0, low, second, first, 0],
                3 | 4 | 11..=14 | 17 | 18 => [kind, 0, 0, first, second, 0],
                5 | 6 => [kind, 0, 0, 0, first, 0],
                7 | 8 => [kind, 0, low, 0, first, 0],
                15 | 16 => [kind, 0, low, second, first, 0],
                19 | 20 => [kind, 0, low, second, first, 0],
                _ => [kind, 0, low, second, first, 0],
            }
        })
        .collect::<Vec<u8>>();
    let normal_bytes = section(normals_at, usize::from(normal_work).saturating_sub(4))?;
    // [x, anchor, z, y] becomes [anchor, -, x, y, z, -].
    let normals = normal_bytes
        .chunks_exact(4)
        .flat_map(|n| [n[1], 0, n[0], n[3], n[2], 0])
        .collect::<Vec<u8>>();
    let stream = bytes.get(usize::from(program)..).ok_or_else(outside)?;
    let mut found = None;
    let commands = commands(stream, colours, &mut found)
        .map_err(|error| format!("Elite II model {slot}: {error}"))?;
    if let Some(mut found) = found {
        found.model = slot;
        planet.get_or_insert(found);
    }
    Ok(Model {
        slot,
        vertex_count: (vertices.len() / 6 * 2) as u32,
        normal_count: (normals.len() / 6 * 2 + 2) as u32,
        vertices,
        normals,
        commands,
        scale: u32::from(scale),
        scale_offset: i32::from(scale_offset as i16),
        radius: i32::from(radius),
    })
}

fn scene(overlay: &[u8], at: usize) -> Result<Scene, String> {
    let record = overlay
        .get(at..at + RECORD_BYTES)
        .ok_or("Elite II scene record is missing.")?;
    let mut matrix = [0; 9];
    for (index, value) in matrix.iter_mut().enumerate() {
        *value = word(record, index * 2)? as i16;
    }
    let mut position = [0; 3];
    for (index, value) in position.iter_mut().enumerate() {
        *value = dword(record, 0x14 + index * 4)? as i32;
    }
    let mut words = [0; 64];
    for (index, value) in words.iter_mut().enumerate() {
        *value = word(record, 0x72 + index * 2)?;
    }
    Ok(Scene {
        model: word(record, 0x5a)? / 2,
        matrix,
        position,
        words,
        name: record[0xf6..]
            .iter()
            .copied()
            .take_while(|&b| b != 0)
            .collect(),
    })
}

/// Build the intro from the two files' contents.
pub fn parse(overlay: &[u8], executable: &[u8]) -> Result<Intro, String> {
    let overlay = image(overlay)?;
    let executable = image(executable)?;
    let colours = executable
        .get(COLOURS..COLOURS + COLOUR_RECORDS * 16)
        .ok_or("Elite II colour table is missing.")?;
    let mut planet = None;
    let offsets = (0..SLOTS)
        .map(|slot| word(overlay, BANK_DIRECTORY + slot * 2).map(usize::from))
        .collect::<Result<Vec<_>, _>>()?;
    let mut models = Vec::new();
    for (slot, &offset) in offsets.iter().enumerate() {
        if offset == 0 {
            continue;
        }
        let start = BANK_DIRECTORY + offset;
        let end = offsets
            .iter()
            .map(|&other| BANK_DIRECTORY + other)
            .filter(|&other| other > start)
            .min()
            .unwrap_or(BANK_END);
        let bytes = overlay
            .get(start..end)
            .ok_or("Elite II model bank is cut short.")?;
        models.push(model(slot as u16, bytes, colours, &mut planet)?);
    }
    let block = overlay
        .get(TEXT_START..TEXT_END)
        .ok_or("Elite II strings are missing.")?;
    let strings = (0..TEXTS)
        .map(|index| {
            let start = usize::from(word(block, index * 2)?);
            let text = block.get(start..).ok_or("Elite II string is missing.")?;
            Ok(text.iter().copied().take_while(|&b| b != 0).collect())
        })
        .collect::<Result<Vec<_>, String>>()?;
    let mut light = [0; 3];
    for (index, value) in light.iter_mut().enumerate() {
        *value = word(overlay, LIGHT + index * 2)? as i16;
    }
    Ok(Intro {
        models,
        orbit: scene(overlay, ORBIT_RECORD)?,
        scenes: SCENE_RECORDS
            .iter()
            .map(|&at| scene(overlay, at))
            .collect::<Result<_, _>>()?,
        strings,
        light,
        planet,
    })
}

fn matches(bytes: &[u8], digest: &str) -> bool {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>()
        == digest
}

/// The two files from an installed folder, by name in any case.
fn loose(folder: &Path, name: &str, digest: &str) -> Option<Vec<u8>> {
    std::fs::read_dir(folder)
        .ok()?
        .filter_map(Result::ok)
        .find(|entry| entry.file_name().eq_ignore_ascii_case(name))
        .and_then(|entry| std::fs::read(entry.path()).ok())
        .filter(|bytes| matches(bytes, digest))
}

/// A file inside a raw (2352-byte sector) CD image's `ENGLISH` folder.
fn from_disc(disc: &[u8], name: &str) -> Option<Vec<u8>> {
    const RAW: usize = 2352;
    let sector = |number: u32| {
        let at = (number as usize).checked_mul(RAW)?.checked_add(16)?;
        disc.get(at..at + 2048)
    };
    let extent = |record: &[u8]| {
        Some((
            u32::from_le_bytes(record.get(2..6)?.try_into().ok()?),
            u32::from_le_bytes(record.get(10..14)?.try_into().ok()?),
        ))
    };
    let find = |(start, length): (u32, u32), wanted: &str| {
        for number in 0..length.div_ceil(2048).min(64) {
            let block = sector(start.checked_add(number)?)?;
            let mut at = 0;
            while at < block.len() && block[at] != 0 {
                let record = block.get(at..at + usize::from(block[at]))?;
                let found = record.get(33..33 + usize::from(*record.get(32)?))?;
                let found = found.split(|&b| b == b';').next()?;
                if found.eq_ignore_ascii_case(wanted.as_bytes()) {
                    return extent(record);
                }
                at += record.len();
            }
        }
        None
    };
    let volume = sector(16)?;
    if volume.get(1..6)? != b"CD001" {
        return None;
    }
    let root = extent(volume.get(156..190)?)?;
    let (start, length) = find(find(root, "ENGLISH")?, name)?;
    if length > 2 << 20 {
        return None;
    }
    let mut file = Vec::new();
    for number in 0..length.div_ceil(2048) {
        file.extend_from_slice(sector(start.checked_add(number)?)?);
    }
    file.truncate(length as usize);
    Some(file)
}

/// Read the intro from the player's Elite II folder: installed files, their
/// `ENGLISH` folder, or a raw CD image (`.mdf`, `.bin`) holding them.
pub fn load(folder: &Path) -> Result<Intro, String> {
    let pair = |folder: &Path| {
        Some((
            loose(folder, OVERLAY, OVERLAY_SHA256)?,
            loose(folder, EXECUTABLE, EXECUTABLE_SHA256)?,
        ))
    };
    let disc = || {
        std::fs::read_dir(folder)
            .ok()?
            .filter_map(Result::ok)
            .filter(|entry| {
                entry.path().extension().is_some_and(|extension| {
                    extension.eq_ignore_ascii_case("mdf") || extension.eq_ignore_ascii_case("bin")
                })
            })
            .filter_map(|entry| std::fs::read(entry.path()).ok())
            .find_map(|disc| {
                let overlay = from_disc(&disc, OVERLAY).filter(|b| matches(b, OVERLAY_SHA256))?;
                let executable =
                    from_disc(&disc, EXECUTABLE).filter(|b| matches(b, EXECUTABLE_SHA256))?;
                Some((overlay, executable))
            })
    };
    let (overlay, executable) = pair(folder)
        .or_else(|| pair(&folder.join("ENGLISH")))
        .or_else(disc)
        .ok_or_else(|| {
            format!(
                "{} holds no supported Frontier: Elite II (the English DOS release).",
                folder.display()
            )
        })?;
    parse(&overlay, &executable)
}

/// The intro's own file, beside the game.
pub const PACK: &str = "frontier-intro.bin";
const MAGIC: &[u8; 8] = b"FFEFE2I1";
/// Far above what the intro comes to.
const PACK_LIMIT: u64 = 1 << 20;
const DIGEST: usize = 32;

fn put_bytes(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend((bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(bytes);
}

fn put_scene(out: &mut Vec<u8>, scene: &Scene) {
    out.extend(scene.model.to_le_bytes());
    out.extend(scene.matrix.iter().flat_map(|v| v.to_le_bytes()));
    out.extend(scene.position.iter().flat_map(|v| v.to_le_bytes()));
    out.extend(scene.words.iter().flat_map(|v| v.to_le_bytes()));
    put_bytes(out, &scene.name);
}

/// The intro as the bytes of [`PACK`].
#[must_use]
pub fn pack(intro: &Intro) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    out.extend((intro.models.len() as u32).to_le_bytes());
    for model in &intro.models {
        out.extend(model.slot.to_le_bytes());
        out.extend(model.vertex_count.to_le_bytes());
        out.extend(model.normal_count.to_le_bytes());
        out.extend(model.scale.to_le_bytes());
        out.extend(model.scale_offset.to_le_bytes());
        out.extend(model.radius.to_le_bytes());
        put_bytes(&mut out, &model.vertices);
        put_bytes(&mut out, &model.normals);
        put_bytes(&mut out, &model.commands);
    }
    put_scene(&mut out, &intro.orbit);
    for scene in &intro.scenes {
        put_scene(&mut out, scene);
    }
    for text in &intro.strings {
        put_bytes(&mut out, text);
    }
    out.extend(intro.light.iter().flat_map(|v| v.to_le_bytes()));
    let planet = intro.planet.as_ref();
    out.push(u8::from(planet.is_some()));
    out.extend(planet.map_or(0, |p| p.model).to_le_bytes());
    out.extend(planet.map_or(0, |p| p.radius).to_le_bytes());
    let digest = Sha256::digest(&out);
    out.extend_from_slice(&digest);
    out
}

/// What is left of a pack to read.
struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Result<&'a [u8], String> {
        if count > self.0.len() {
            return Err("The Frontier intro file is cut short.".to_owned());
        }
        let (taken, rest) = self.0.split_at(count);
        self.0 = rest;
        Ok(taken)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], String> {
        let mut out = [0; N];
        out.copy_from_slice(self.take(N)?);
        Ok(out)
    }

    fn u16(&mut self) -> Result<u16, String> {
        self.array().map(u16::from_le_bytes)
    }

    fn i16(&mut self) -> Result<i16, String> {
        self.array().map(i16::from_le_bytes)
    }

    fn u32(&mut self) -> Result<u32, String> {
        self.array().map(u32::from_le_bytes)
    }

    fn i32(&mut self) -> Result<i32, String> {
        self.array().map(i32::from_le_bytes)
    }

    fn bytes(&mut self) -> Result<Vec<u8>, String> {
        let count = self.u32()? as usize;
        self.take(count).map(<[u8]>::to_vec)
    }

    fn scene(&mut self) -> Result<Scene, String> {
        let model = self.u16()?;
        let mut matrix = [0; 9];
        for value in &mut matrix {
            *value = self.i16()?;
        }
        let mut position = [0; 3];
        for value in &mut position {
            *value = self.i32()?;
        }
        let mut words = [0; 64];
        for value in &mut words {
            *value = self.u16()?;
        }
        Ok(Scene {
            model,
            matrix,
            position,
            words,
            name: self.bytes()?,
        })
    }
}

/// Read back what [`pack`] wrote, refusing anything altered or incomplete.
pub fn unpack(bytes: &[u8]) -> Result<Intro, String> {
    let damaged = || "The Frontier intro file is damaged or not one.".to_owned();
    let end = bytes.len().checked_sub(DIGEST).ok_or_else(damaged)?;
    let (body, digest) = bytes.split_at(end);
    if !body.starts_with(MAGIC) || Sha256::digest(body).as_slice() != digest {
        return Err(damaged());
    }
    let mut from = Reader(&body[MAGIC.len()..]);
    let count = from.u32()? as usize;
    if count > SLOTS {
        return Err(damaged());
    }
    let mut models = Vec::with_capacity(count);
    for _ in 0..count {
        let slot = from.u16()?;
        if usize::from(slot) >= SLOTS {
            return Err(damaged());
        }
        let vertex_count = from.u32()?;
        let normal_count = from.u32()?;
        let scale = from.u32()?;
        let scale_offset = from.i32()?;
        let radius = from.i32()?;
        models.push(Model {
            slot,
            vertex_count,
            vertices: from.bytes()?,
            normal_count,
            normals: from.bytes()?,
            commands: from.bytes()?,
            scale,
            scale_offset,
            radius,
        });
    }
    let orbit = from.scene()?;
    let scenes = (0..SCENE_RECORDS.len())
        .map(|_| from.scene())
        .collect::<Result<Vec<_>, _>>()?;
    let strings = (0..TEXTS)
        .map(|_| from.bytes())
        .collect::<Result<Vec<_>, _>>()?;
    let light = [from.i16()?, from.i16()?, from.i16()?];
    let has_planet = from.array::<1>()?[0] != 0;
    let planet = Planet {
        model: from.u16()?,
        radius: from.u16()?,
    };
    if !from.0.is_empty() {
        return Err(damaged());
    }
    Ok(Intro {
        models,
        orbit,
        scenes,
        strings,
        light,
        planet: has_planet.then_some(planet),
    })
}

/// The intro from the player's Elite II `folder`, or else from the [`PACK`] in
/// the game's own folder `root`. The error is the folder's when there is no pack.
pub fn find(folder: &Path, root: &Path) -> Result<Intro, String> {
    let error = match load(folder) {
        Ok(intro) => return Ok(intro),
        Err(error) => error,
    };
    let path = root.join(PACK);
    let Ok(about) = std::fs::metadata(&path) else {
        return Err(error);
    };
    if about.len() > PACK_LIMIT {
        return Err(format!("{} is too large to be the intro.", path.display()));
    }
    let bytes =
        std::fs::read(&path).map_err(|error| format!("Cannot read {}: {error}", path.display()))?;
    unpack(&bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stream(words: &[u16]) -> Vec<u8> {
        words.iter().flat_map(|w| w.to_le_bytes()).collect()
    }

    #[test]
    fn drawing_commands_gain_a_colour_word_and_branches_follow() {
        // Branch over a line to the return.
        let source = stream(&[19 | 2 << 5, 0x0101, 0xf002, 0x0200, 0]);
        let out = commands(&source, &[], &mut None).unwrap();
        let colour = material(0xf00, &[]);
        assert_eq!(out, stream(&[19 | 3 << 5, 0x0101, 2, colour, 0x0200, 0]));
    }

    #[test]
    fn colours_keep_their_light_and_inheritance_flags() {
        assert_eq!(material(0x0e4, &[]), 0x0e4);
        assert_eq!(material(0x1e4 & 0xdff, &[]) & 0x2000, 0x2000);
        assert_eq!(material(0x01e, &[]) & 0x1000, 0x1000);
        let mut table = vec![0; 32];
        table[18..20].copy_from_slice(&0x0a50u16.to_le_bytes());
        // Selector 0xe04 names record 2.
        assert_eq!(material(0xe04, &table), 0xa50);
        // Selector 0xe00 names record 0, which is no record: the default grey.
        assert_eq!(material(0xe00, &table), 0x444);
    }

    #[test]
    fn depth_lists_end_the_way_the_engine_reads_them() {
        let source = stream(&[6 | 0x100 << 5, 0xe407, 0x000e, 0]);
        let out = commands(&source, &[], &mut None).unwrap();
        assert_eq!(out, stream(&[6 | 0x100 << 5, 0xff07, 0x000e, 0]));
    }

    #[test]
    fn a_planet_gives_its_size() {
        // Made-up words in the command's layout.
        let planet = sphere(&[0x4000, 0, 0x4123]).unwrap();
        assert_eq!(planet.radius, 0x4000);
        // A variable colour set is not one the intro uses.
        assert_eq!(sphere(&[0x4000, 0, 0x5123]), None);
    }

    /// A made-up intro in the layout.
    fn made_up() -> Intro {
        let scene = Scene {
            model: 3,
            matrix: [-1; 9],
            position: [1, -2, 3],
            words: [7; 64],
            name: b"NAME".to_vec(),
        };
        Intro {
            models: vec![Model {
                slot: 5,
                vertex_count: 2,
                vertices: vec![1, 2, 3],
                normal_count: 4,
                normals: vec![4, 5],
                commands: vec![0, 0],
                scale: 6,
                scale_offset: -7,
                radius: 8,
            }],
            orbit: scene.clone(),
            scenes: vec![scene; SCENE_RECORDS.len()],
            strings: vec![b"x".to_vec(); TEXTS],
            light: [1, -2, 3],
            planet: Some(Planet {
                model: 9,
                radius: 10,
            }),
        }
    }

    #[test]
    fn a_pack_reads_back_and_a_damaged_one_is_refused() {
        let intro = made_up();
        let bytes = pack(&intro);
        assert_eq!(unpack(&bytes), Ok(intro));
        let mut altered = bytes.clone();
        altered[20] ^= 1;
        assert!(unpack(&altered).is_err());
        assert!(unpack(&bytes[..bytes.len() - 1]).is_err());
        assert!(unpack(&[]).is_err());
    }

    #[test]
    fn without_an_elite_ii_folder_the_pack_beside_the_game_is_used() {
        let root = std::env::temp_dir().join(format!("ffe-fe2-pack-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let folder = root.join("elite2");
        assert!(find(&folder, &root).is_err());
        std::fs::write(root.join(PACK), pack(&made_up())).unwrap();
        let found = find(&folder, &root);
        std::fs::remove_file(root.join(PACK)).unwrap();
        std::fs::remove_dir(&root).unwrap();
        assert_eq!(found, Ok(made_up()));
    }

    #[test]
    fn the_clock_walks_the_scenes_and_starts_again() {
        assert_eq!(phase(0, WINDOWS[0].1 - 1), 511);
        assert!((190.0..220.0).contains(&(f64::from(length()) / UNITS_PER_SECOND)));
    }
}
