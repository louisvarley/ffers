//! The living galaxy's save: `<save>.galaxy.json` beside each save.
//!
//! The top-level save structs refuse unknown fields, so an unmodified build
//! would reject a save that carried the roster. The director therefore lives
//! in this separate file, stamped with the save's game clock:
//!
//! - an unmodified build loads the main save and never reads the sidecar (the
//!   ships' `NpcShip::life` links are ignored and they fly as ordinary traffic);
//! - a build with the enhancement off carries an existing sidecar along by
//!   leaving it in place, and nothing ticks;
//! - a stale sidecar (its stamp does not match the save: an older build saved
//!   over it) or a missing one is discarded and the galaxy is reseeded.

use super::Director;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

/// The most the reader accepts.
const MAX_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Debug, Serialize, Deserialize)]
struct File {
    /// The save's game clock (`Navigator::clock`) when the sidecar was written.
    stamp: f64,
    director: Director,
}

/// `<save>.galaxy.json` for a save at `path` (`saves/mine.json` ->
/// `saves/mine.galaxy.json`).
pub fn path_for(save: &Path) -> PathBuf {
    let stem = save
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    save.with_file_name(format!("{stem}.galaxy.json"))
}

/// Write the director for the save at `save`, stamped with `clock`.
pub fn write(save: &Path, director: &Director, clock: f64) -> Result<(), String> {
    let path = path_for(save);
    let text = serde_json::to_vec(&File {
        stamp: clock,
        director: director.clone(),
    })
    .map_err(|error| format!("living galaxy: {error}"))?;
    let temp = path.with_extension("json.tmp");
    fs::write(&temp, text).map_err(|error| format!("{}: {error}", temp.display()))?;
    fs::rename(&temp, &path).map_err(|error| format!("{}: {error}", path.display()))
}

/// The director saved with the save at `save`, when the sidecar exists, is
/// readable, has this build's version and was written with the save itself
/// (its stamp is the save's `clock`). Anything else is `None`: the caller
/// reseeds.
pub fn read(save: &Path, clock: f64) -> Option<Director> {
    let path = path_for(save);
    let meta = fs::symlink_metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > MAX_BYTES {
        return None;
    }
    let file: File = serde_json::from_slice(&fs::read(&path).ok()?).ok()?;
    ((file.stamp - clock).abs() < 1.0 && file.director.version == super::VERSION)
        .then_some(file.director)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sidecar_round_trips_and_a_stale_one_is_refused() {
        let directory = tempfile::tempdir().unwrap();
        let save = directory.path().join("mine.json");
        assert_eq!(path_for(&save), directory.path().join("mine.galaxy.json"));
        let mut director = Director::new(5, 100.0);
        director.populate(
            3,
            100.0,
            1.0,
            &mut crate::enhancements::living_galaxy::tests::Line,
        );
        write(&save, &director, 100.0).unwrap();
        assert_eq!(read(&save, 100.0), Some(director));
        // An older build saved over the main save: the clocks differ.
        assert_eq!(read(&save, 5_000.0), None);
        assert_eq!(read(&directory.path().join("other.json"), 100.0), None);
    }

    #[test]
    fn an_unmodified_build_still_loads_a_ship_with_a_life_link() {
        // `NpcShip` tolerates unknown fields; a build without the field drops it.
        #[derive(serde::Deserialize)]
        struct OldShip {
            id: u32,
        }
        let text = r#"{"id":7,"life":{"identity":3,"reason":"Arrival"},"last_hit_by":1}"#;
        let old: OldShip = serde_json::from_str(text).unwrap();
        assert_eq!(old.id, 7);
    }
}
