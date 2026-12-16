//! The Elite Club shareware, fetched on first run and packed into `game.bin`.
//! The game reads the original files from that pack directly; nothing is
//! unpacked beside the launcher. The pack is written only when the inspection
//! of the downloaded files passes, so a damaged or other download is refused.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::AtomicBool;

use ffe_tools::{GameSource, BIN_FILE};

/// Where the shareware zip is fetched from. Change it here when the host moves.
pub const DOWNLOAD_URL: &str = "https://ffeartpage.com/b2/firstenc.zip";
/// The download is kept beside the game pack until it has been packed.
const ZIP_NAME: &str = "firstenc.zip";
const PARTIAL_NAME: &str = "firstenc.zip.part";
/// Estimates the progress bar only; the real size is not known in advance.
const EXPECTED_BYTES: u64 = 4 * 1024 * 1024;
/// Bounds on what the zip may hold, far above the real release.
const MAX_FILES: usize = 4096;
const MAX_TOTAL_BYTES: u64 = 256 * 1024 * 1024;

/// What the launcher shows while the shareware is fetched.
#[derive(Debug)]
pub enum Event {
    Downloading(f32),
    Packing,
}

/// Download the shareware into `root` and pack it as `game.bin` there. Returns
/// the pack's path. A failure leaves no `game.bin` behind.
pub fn install(
    root: &Path,
    progress: impl Fn(Event) + Send + Clone + 'static,
    cancel: &AtomicBool,
) -> Result<PathBuf, String> {
    std::fs::create_dir_all(root).map_err(|e| format!("Cannot create {}: {e}", root.display()))?;
    let partial = root.join(PARTIAL_NAME);
    let zip = root.join(ZIP_NAME);
    let events = progress.clone();
    super::update::download_with_progress(
        DOWNLOAD_URL,
        &partial,
        EXPECTED_BYTES,
        move |fraction| events(Event::Downloading(fraction)),
        cancel,
    )?;
    std::fs::rename(&partial, &zip).map_err(|e| format!("Cannot keep the download: {e}"))?;
    progress(Event::Packing);
    let bytes = std::fs::read(&zip).map_err(|e| format!("Cannot read the download: {e}"))?;
    let files = game_files(&bytes)?;
    let pack = ffe_tools::source::pack_source(&GameSource::from_pack(Path::new(BIN_FILE), files))
        .map_err(|error| format!("The download is not the shareware release: {error}"))?;
    let destination = root.join(BIN_FILE);
    let staging = root.join(format!("{BIN_FILE}.part"));
    std::fs::write(&staging, &pack).map_err(|e| format!("Cannot write {BIN_FILE}: {e}"))?;
    std::fs::rename(&staging, &destination).map_err(|e| format!("Cannot save {BIN_FILE}: {e}"))?;
    let _ = std::fs::remove_file(&zip);
    Ok(destination)
}

/// The files of the game folder inside the zip: the folder that holds
/// `FIRSTENC.DAT` (or `FIRSTENC.EXE`), with paths relative to it.
pub fn game_files(zip_bytes: &[u8]) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(zip_bytes))
        .map_err(|e| format!("The download is not a ZIP file: {e}"))?;
    let mut names = Vec::new();
    for index in 0..archive.len() {
        let entry = archive.by_index(index).map_err(|e| e.to_string())?;
        if entry.is_dir() {
            continue;
        }
        let Some(path) = entry.enclosed_name() else {
            return Err(format!("The ZIP holds an unsafe path: {}", entry.name()));
        };
        names.push(path);
    }
    let folder = names
        .iter()
        .filter(|path| {
            path.file_name().is_some_and(|name| {
                let name = name.to_string_lossy();
                name.eq_ignore_ascii_case("FIRSTENC.DAT")
                    || name.eq_ignore_ascii_case("FIRSTENC.EXE")
            })
        })
        .filter_map(|path| path.parent().map(Path::to_path_buf))
        .min_by_key(|dir| dir.components().count())
        .ok_or("The download holds no FIRSTENC.DAT or FIRSTENC.EXE")?;
    let mut files = BTreeMap::new();
    let mut total = 0u64;
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).map_err(|e| e.to_string())?;
        if entry.is_dir() {
            continue;
        }
        let Some(path) = entry.enclosed_name() else {
            continue;
        };
        let Ok(relative) = path.strip_prefix(&folder) else {
            continue;
        };
        if relative
            .components()
            .any(|part| !matches!(part, Component::Normal(_)))
        {
            continue;
        }
        if files.len() >= MAX_FILES {
            return Err("The ZIP holds too many files".to_owned());
        }
        total += entry.size();
        if total > MAX_TOTAL_BYTES {
            return Err("The ZIP is larger than the shareware release".to_owned());
        }
        let key = relative
            .components()
            .map(|part| part.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/");
        let mut bytes = Vec::new();
        entry
            .read_to_end(&mut bytes)
            .map_err(|e| format!("{key}: {e}"))?;
        files.insert(key, bytes);
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn zip_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default();
        for (name, bytes) in entries {
            writer.start_file(*name, options).unwrap();
            writer.write_all(bytes).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    #[test]
    fn the_game_folder_is_the_one_holding_firstenc() {
        let zip = zip_of(&[
            ("Shareware/readme.txt", b"r"),
            ("Shareware/game/FIRSTENC.DAT", b"exe"),
            ("Shareware/game/MUSIC/INTRO.HMP", b"hmp"),
            ("Shareware/game/FX/BIP.RAW", b"raw"),
            ("Shareware/other/FIRSTENC.DAT", b"old copy"),
        ]);
        let files = game_files(&zip).unwrap();
        let keys: Vec<_> = files.keys().cloned().collect();
        assert!(keys.contains(&"FIRSTENC.DAT".to_owned()), "{keys:?}");
        assert!(keys.contains(&"MUSIC/INTRO.HMP".to_owned()));
        assert!(keys.contains(&"FX/BIP.RAW".to_owned()));
        assert!(!keys.iter().any(|key| key.starts_with("readme")));
    }

    #[test]
    fn a_zip_without_the_executable_is_refused() {
        let zip = zip_of(&[("readme.txt", b"r")]);
        assert!(game_files(&zip).is_err());
        assert!(game_files(b"not a zip").is_err());
    }
}
