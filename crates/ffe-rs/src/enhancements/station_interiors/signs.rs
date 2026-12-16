//! The station's signs, banners and sprayed paint, lettered into one picture for the
//! station they are for. Display only.

use super::channel::Channel;
use super::style::{drawn, LAWLESS};
use super::welcome::{fitted, width, Canvas, Faction, HEIGHT, WIDTH};
use ffe_render::ColourMap;
use std::hash::{Hash, Hasher};

/// The picture's side.
const SIDE: u32 = 512;
/// Marks the picture's id among the colour maps.
const ID: u64 = 22 << 40;

/// Where each sign is in the picture: left, top, right and bottom.
pub(super) const BANNER: [u32; 4] = [0, 112, 128, 512];
pub(super) const BAY_NUMBER: [u32; 4] = [128, 112, 256, 240];
pub(super) const CAUTION: [u32; 4] = [256, 112, 512, 208];
pub(super) const NOTICE: [u32; 4] = [256, 208, 512, 304];
/// The two sprayed lines, clear but for their paint.
pub(super) const TAGS: [[u32; 4]; 2] = [[128, 304, 512, 408], [128, 408, 512, 512]];

/// The corners' places in the picture for a sign, from the bottom left round.
pub(super) fn places([left, top, right, bottom]: [u32; 4]) -> [[f32; 2]; 4] {
    // Half a texel in, so that a neighbour never shows along an edge.
    let at = |v: u32, inward: f32| (v as f32 + inward) / SIDE as f32;
    let [l, t, r, b] = [
        at(left, 0.5),
        at(top, 0.5),
        at(right, -0.5),
        at(bottom, -0.5),
    ];
    [[l, b], [r, b], [r, t], [l, t]]
}

/// What the picture is lettered from: it is made again when any of it changes.
pub(crate) fn key(channel: &Channel) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (channel.faction as u8, channel.seed, channel.danger).hash(&mut hasher);
    hasher.finish()
}

const WHITE: [f32; 3] = [236.0, 240.0, 244.0];
const DARK: [f32; 3] = [16.0, 20.0, 27.0];
const YELLOW: [f32; 3] = [226.0, 170.0, 24.0];

/// A line centred in a box, as large as fits it.
fn centred(
    canvas: &mut Canvas,
    [left, right]: [u32; 2],
    baseline: u32,
    text: &str,
    size: f32,
    rgb: [f32; 3],
) {
    let room = (right - left) as f32 - 16.0;
    let size = fitted(text, size, 9.0, room);
    let x = left as f32 + ((right - left) as f32 - width(text, size, 0.0)) * 0.5;
    canvas.text([x, baseline as f32], text, size, 0.0, rgb, 1.0);
}

fn filled(canvas: &mut Canvas, [l, t, r, b]: [u32; 4], rgb: [f32; 3]) {
    canvas.fill([l as i32, t as i32, r as i32, b as i32], rgb, 1.0);
}

/// A board with a rim.
fn board(canvas: &mut Canvas, [l, t, r, b]: [u32; 4], rim: [f32; 3], face: [f32; 3]) {
    filled(canvas, [l, t, r, b], rim);
    filled(canvas, [l + 5, t + 5, r - 5, b - 5], face);
}

/// A line sprayed by hand: each letter a little out of true, with spatter round it.
fn sprayed(canvas: &mut Canvas, area: [u32; 4], text: &str, rgb: [f32; 3], seed: u32) {
    let [left, top, right, bottom] = area;
    let size = fitted(text, 62.0, 16.0, (right - left) as f32 - 36.0);
    let mut x = left as f32 + ((right - left) as f32 - width(text, size, 2.0)) * 0.5;
    let baseline = top as f32 + (bottom - top) as f32 * 0.70;
    for (index, letter) in text.chars().enumerate() {
        let letter = letter.to_string();
        let jitter = (drawn(seed, index as u32) % 11) as f32 - 5.0;
        canvas.text([x, baseline + jitter], &letter, size, 0.0, rgb, 1.0);
        x += width(&letter, size, 2.0);
    }
    for k in 0..220 {
        let roll = drawn(seed, 400 + k);
        let x = left + 12 + roll % (right - left - 24);
        let y = top + 12 + (roll >> 12) % (bottom - top - 24);
        filled(canvas, [x, y, x + 2, y + 2], rgb);
    }
}

/// Which side of the bay the caution sign hangs: -1 left, 1 right. The bay's number
/// hangs on the other.
pub(super) fn caution_side(seed: u32) -> f32 {
    if drawn(seed, 34) % 2 == 0 {
        -1.0
    } else {
        1.0
    }
}

/// What the caution sign says under its heading, if anything.
const CAUTION_LINES: [Option<&str>; 3] = [
    None,
    Some("APPROACH SLOWLY"),
    Some("PLEASE SWITCH OFF ENGINE"),
];

/// What a lawless station tells those who dock about arms.
const CARRY: [&str; 4] = [
    "PERMITTED CARRY ALLOWED",
    "WEAPON CARRY ALLOWED",
    "WEAPON CARRY ADVISABLE",
    "PROTECTION ADVISABLE",
];

fn notice(channel: &Channel) -> [&'static str; 2] {
    match channel.faction {
        _ if channel.danger >= LAWLESS => [
            CARRY[drawn(channel.seed, 36) as usize % CARRY.len()],
            "NO PATROLS BEYOND THIS DECK",
        ],
        Faction::Federation => ["CUSTOMS CHECK", "HAVE YOUR PAPERS READY"],
        Faction::Empire => ["BY IMPERIAL ORDER", "NO UNLICENSED WEAPONS"],
        Faction::Alliance => ["WELCOME, TRAVELLER", "PLEASE KEEP OUR DECKS CLEAN"],
        Faction::Independent => ["DOCKING FEES APPLY", "NO CREDIT GIVEN"],
    }
}

const SPRAYED: [&str; 7] = [
    "WATCH YOUR CARGO",
    "FUEL IS THEFT",
    "THEY ARE OUT THERE",
    "PAY THE DOCKERS",
    "TRUST NO YARD",
    "WE WERE HERE FIRST",
    "GO HOME",
];

/// The picture of this station's signs.
pub(crate) fn picture(channel: &Channel) -> ColourMap {
    let mut canvas = Canvas(vec![0; (WIDTH * HEIGHT * 4) as usize]);
    let faction = channel.faction;
    let colour = faction.colour();

    // The banner: the faction's colour, its mark and its name.
    let [left, top, right, bottom] = BANNER;
    filled(&mut canvas, BANNER, colour.map(|c| c * 0.30));
    for x in [left + 8, right - 14] {
        filled(&mut canvas, [x, top, x + 6, bottom], colour);
    }
    canvas.emblem(faction, [64.0, 236.0], 44.0, 1.0);
    filled(&mut canvas, [left + 22, 318, right - 22, 322], colour);
    let name = match faction {
        Faction::Federation => "FEDERATION",
        Faction::Empire => "EMPIRE",
        Faction::Alliance => "ALLIANCE",
        Faction::Independent => "FREE PORT",
    };
    centred(&mut canvas, [left + 8, right - 8], 360, name, 24.0, WHITE);
    filled(&mut canvas, [left, bottom - 26, right, bottom - 18], colour);

    board(&mut canvas, BAY_NUMBER, WHITE, DARK);
    centred(&mut canvas, [128, 256], 146, "BAY", 28.0, colour);
    let number = format!("{:02}", 1 + drawn(channel.seed, 31) % 40);
    centred(&mut canvas, [128, 256], 222, &number, 78.0, WHITE);

    board(&mut canvas, CAUTION, DARK, YELLOW);
    match CAUTION_LINES[drawn(channel.seed, 35) as usize % CAUTION_LINES.len()] {
        None => centred(&mut canvas, [256, 512], 178, "CAUTION", 58.0, DARK),
        Some(line) => {
            centred(&mut canvas, [256, 512], 158, "CAUTION", 44.0, DARK);
            centred(&mut canvas, [256, 512], 190, line, 22.0, DARK);
        }
    }

    let [line, detail] = notice(channel);
    board(&mut canvas, NOTICE, colour, DARK);
    centred(&mut canvas, [256, 512], 252, line, 30.0, WHITE);
    centred(&mut canvas, [256, 512], 284, detail, 18.0, colour);

    let first = drawn(channel.seed, 32) as usize % SPRAYED.len();
    let step = 1 + drawn(channel.seed, 33) as usize % (SPRAYED.len() - 1);
    for (k, (area, rgb)) in TAGS
        .into_iter()
        .zip([[255.0, 112.0, 84.0], [250.0, 216.0, 76.0]])
        .enumerate()
    {
        let line = SPRAYED[(first + step * k) % SPRAYED.len()];
        sprayed(&mut canvas, area, line, rgb, channel.seed ^ k as u32);
    }

    let rgba: Vec<u8> = canvas
        .0
        .chunks_exact((WIDTH * 4) as usize)
        .take(SIDE as usize)
        .flat_map(|row| &row[..(SIDE * 4) as usize])
        .copied()
        .collect();
    ColourMap {
        id: ID | (key(channel) & 0xff_ffff_ffff),
        width: SIDE,
        height: SIDE,
        rgba: rgba.into(),
    }
}

/// The part of the board picture that shows: the screen is 7 by 1.59.
pub(crate) const BOARD: [u32; 2] = [512, 116];

/// The lit board a surface port stands by its pads.
pub(crate) fn welcome_board(port: &str, system: &str) -> ColourMap {
    let mut canvas = Canvas(vec![0; (WIDTH * HEIGHT * 4) as usize]);
    let seed = port.bytes().fold(2_166_136_261_u32, |h, b| {
        (h ^ u32::from(b)).wrapping_mul(16_777_619)
    });
    let accent = [
        [72.0, 216.0, 232.0],
        [255.0, 176.0, 64.0],
        [128.0, 232.0, 144.0],
        [196.0, 152.0, 255.0],
    ][seed as usize % 4];
    let [wide, high] = BOARD;
    filled(&mut canvas, [0, 0, wide, high], [10.0, 18.0, 34.0]);
    filled(&mut canvas, [0, 0, wide, 7], accent);
    filled(&mut canvas, [0, high - 7, wide, high], accent);
    centred(&mut canvas, [0, wide], 35, "WELCOME TO", 24.0, accent);
    let name = port.to_uppercase();
    centred(&mut canvas, [0, wide], 80, &name, 50.0, WHITE);
    let below = format!("{} SYSTEM", system.to_uppercase());
    centred(
        &mut canvas,
        [0, wide],
        102,
        &below,
        17.0,
        [150.0, 170.0, 196.0],
    );
    let rgba: Vec<u8> = canvas
        .0
        .chunks_exact((WIDTH * 4) as usize)
        .take(high as usize)
        .flat_map(|row| &row[..(wide * 4) as usize])
        .copied()
        .collect();
    ColourMap {
        id: ID | (1 << 39) | u64::from(seed),
        width: wide,
        height: high,
        rgba: rgba.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::enhancements::station_interiors::welcome::Globe;

    #[test]
    fn each_station_has_its_own_signs_with_clear_paint_between_the_sprayed_letters() {
        let sol = Channel::sample("Mars High", "Sol", Faction::Federation, Globe::Living);
        let other = Channel::sample("Gates", "Achenar", Faction::Empire, Globe::Living);
        let [a, b] = [&sol, &other].map(picture);
        assert_eq!((a.width, a.height), (SIDE, SIDE));
        assert_eq!(a.rgba.len(), (SIDE * SIDE * 4) as usize);
        assert!(a.id != b.id && a.rgba != b.rgba);
        assert_eq!(picture(&sol).rgba, a.rgba);
        let alpha = |x: u32, y: u32| a.rgba[((y * SIDE + x) * 4 + 3) as usize];
        // Signs are solid; the sprayed area is mostly clear.
        assert_eq!(alpha(140, 124), 255);
        assert_eq!(alpha(64, 500), 255);
        let [left, top, right, bottom] = TAGS[0];
        let clear = (top..bottom)
            .flat_map(|y| (left..right).map(move |x| (x, y)))
            .filter(|&(x, y)| alpha(x, y) == 0)
            .count();
        let area = ((right - left) * (bottom - top)) as usize;
        assert!(clear > area / 2 && clear < area, "{clear} of {area}");
    }

    #[test]
    fn only_lawless_stations_tell_you_about_arms_and_the_caution_sign_varies() {
        let mut station = Channel::sample("Gates", "Achenar", Faction::Empire, Globe::Living);
        assert!(!CARRY.contains(&notice(&station)[0]));
        station.danger = LAWLESS;
        let mut carried = std::collections::HashSet::new();
        let (mut sides, mut lines) = (std::collections::HashSet::new(), [false; 3]);
        for seed in 0..64 {
            station.seed = seed;
            let [line, _] = notice(&station);
            assert!(CARRY.contains(&line), "{line}");
            carried.insert(line);
            sides.insert(caution_side(seed) as i32);
            lines[drawn(seed, 35) as usize % CAUTION_LINES.len()] = true;
        }
        assert_eq!(carried.len(), CARRY.len());
        assert_eq!(sides.len(), 2);
        assert!(lines.iter().all(|&seen| seen));
        assert!(!SPRAYED.contains(&"NO LAW HERE"));
    }
}
