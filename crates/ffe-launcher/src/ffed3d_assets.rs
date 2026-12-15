//! Installs only the FFED3D art files used by Modern graphics. The upstream zip
//! also contains executable files; those are deliberately never extracted.

use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// Unofficial SourceForge mirror; the original Internet Archive item is
/// https://archive.org/details/ffed-3-daj.
const DOWNLOAD_URL: &str = "https://sourceforge.net/projects/ffe3d/files/FFED3DAJ.zip/download";
pub const ARCHIVE_SIZE_BYTES: u64 = 1_128_944_113;
/// SHA-256 of that archive. A download that differs is not installed.
const ARCHIVE_SHA256: &str = "2dd9a4560704625bcc888ae244d8bee2b06bb3a1aeab4c87ea1309512457f08f";
pub const ARCHIVE_NAME: &str = "FFED3DAJ.zip";
const PARTIAL_ARCHIVE_NAME: &str = "FFED3DAJ.zip.part";
const INSTALLED_MARKER: &str = ".ffers-ffed3d-art-installed";
/// What the marker holds. An install marked with anything else was made with
/// the archive's optional mods merged over the base art, and is rebuilt.
const MARKER_TEXT: &[u8] = b"FFED3D-AJ base art installed, v2\n";
/// Where such an install is moved; nothing in it is deleted.
const PREVIOUS_NAME: &str = "ffed3d-previous";
const MAX_EXTRACTED_BYTES: u64 = 3 * 1024 * 1024 * 1024;
const MAX_FILES: usize = 200_000;

pub enum InstallEvent {
    Downloading(f32),
    Extracting,
    Installing,
    Finished(Result<usize, String>),
}

/// Where the art is installed.
pub fn folder(root: &Path) -> PathBuf {
    root.join("ffed3d")
}

/// The size of a completed download kept beside the art.
pub fn archive_bytes(root: &Path) -> Option<u64> {
    let meta = std::fs::metadata(root.join(ARCHIVE_NAME)).ok()?;
    meta.is_file().then_some(meta.len())
}

pub fn has_archive(root: &Path) -> bool {
    archive_bytes(root).is_some()
}

/// How much of an interrupted download there is.
pub fn partial_bytes(root: &Path) -> Option<u64> {
    let meta = std::fs::metadata(root.join(PARTIAL_ARCHIVE_NAME)).ok()?;
    (meta.is_file() && meta.len() > 0).then_some(meta.len())
}

/// The files and bytes under `folder`, links not followed.
pub fn measure(folder: &Path) -> (usize, u64) {
    let mut total = (0, 0);
    let mut pending = vec![folder.to_path_buf()];
    while let Some(folder) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(folder) else {
            continue;
        };
        for entry in entries.filter_map(Result::ok) {
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.is_dir() {
                pending.push(entry.path());
            } else if meta.is_file() {
                total = (total.0 + 1, total.1 + meta.len());
            }
        }
    }
    total
}

/// Download FFED3D-AJ and stage its model/texture content under `root/ffed3d`.
/// Setting `cancel` stops it; what was downloaded is kept to resume.
pub fn install(
    root: &Path,
    events: std::sync::mpsc::Sender<InstallEvent>,
    cancel: &AtomicBool,
) -> Result<usize, String> {
    let work = std::env::temp_dir().join(format!("ffers-ffed3d-{}", std::process::id()));
    if work.exists() {
        std::fs::remove_dir_all(&work)
            .map_err(|e| format!("Cannot clear download staging: {e}"))?;
    }
    std::fs::create_dir_all(&work).map_err(|e| format!("Cannot create download staging: {e}"))?;
    let outcome = (|| {
        std::fs::create_dir_all(root)
            .map_err(|e| format!("Cannot access the game folder for FFED3D art: {e}"))?;
        let archive_path = root.join(ARCHIVE_NAME);
        let partial_path = root.join(PARTIAL_ARCHIVE_NAME);

        if !is_zip(&archive_path) {
            if archive_path.exists() {
                let invalid_archive = root.join("FFED3DAJ.invalid.zip");
                if invalid_archive.exists() {
                    return Err(format!(
                        "{ARCHIVE_NAME} is not a valid ZIP and {invalid_archive:?} already exists. Move one of those files out of the game folder before retrying."
                    ));
                }
                std::fs::rename(&archive_path, &invalid_archive).map_err(|e| {
                    format!("Cannot preserve the invalid {ARCHIVE_NAME} before retrying: {e}")
                })?;
            }
            let _ = events.send(InstallEvent::Downloading(0.0));
            let progress_events = events.clone();
            super::update::download_with_progress(
                DOWNLOAD_URL,
                &partial_path,
                ARCHIVE_SIZE_BYTES,
                move |progress| {
                    let _ = progress_events.send(InstallEvent::Downloading(progress));
                },
                cancel,
            )?;
            if !is_zip(&partial_path) {
                return Err(format!(
                    "The download completed, but {PARTIAL_ARCHIVE_NAME} is not a valid ZIP. It has been kept in the game folder for inspection."
                ));
            }
            check_download(&partial_path, ARCHIVE_SHA256, cancel)?;
            std::fs::rename(&partial_path, &archive_path)
                .map_err(|e| format!("Cannot save {ARCHIVE_NAME} in the game folder: {e}"))?;
        }

        install_archive(root, &archive_path, &work, &events, cancel)
    })();
    let _ = std::fs::remove_dir_all(&work);
    outcome
}

/// Refuse a download that is not the archive this installer was written for. A
/// copy the player put in the folder themselves is not checked: that is how to
/// install a different one on purpose.
fn check_download(path: &Path, expected: &str, cancel: &AtomicBool) -> Result<(), String> {
    use sha2::{Digest, Sha256};
    let unreadable = |e: std::io::Error| format!("Cannot check {PARTIAL_ARCHIVE_NAME}: {e}");
    let mut file = std::fs::File::open(path).map_err(unreadable)?;
    let mut hash = Sha256::new();
    let mut block = vec![0; 1 << 20];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(super::update::CANCELLED.to_owned());
        }
        let read = file.read(&mut block).map_err(unreadable)?;
        if read == 0 {
            break;
        }
        hash.update(&block[..read]);
    }
    let found: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if found == expected {
        return Ok(());
    }
    Err(format!(
        "The downloaded FFED3D archive is not the expected file, so nothing was installed. It is kept as {PARTIAL_ARCHIVE_NAME}. If you trust it, rename it to {ARCHIVE_NAME} and install again."
    ))
}

fn is_zip(path: &Path) -> bool {
    std::fs::File::open(path)
        .ok()
        .and_then(|file| zip::ZipArchive::new(file).ok())
        .is_some()
}

fn install_archive(
    root: &Path,
    archive_path: &Path,
    work: &Path,
    events: &std::sync::mpsc::Sender<InstallEvent>,
    cancel: &AtomicBool,
) -> Result<usize, String> {
    let _ = events.send(InstallEvent::Extracting);
    let stage = work.join("art");
    let files = extract_art(archive_path, &stage, cancel)?;
    if files == 0 || !contains_art(&stage) {
        return Err(format!(
            "{ARCHIVE_NAME} is a valid ZIP, but it does not contain usable MODELS and Textures art. The archive has been kept in the game folder."
        ));
    }
    let destination = root.join("ffed3d");
    let _ = events.send(InstallEvent::Installing);
    set_aside_old_install(root, &destination)?;
    std::fs::create_dir_all(&destination)
        .map_err(|e| format!("Cannot create FFED3D art folder: {e}"))?;
    let copied = copy_missing(&stage, &destination)?;
    // The archive's DATA folder holds the game's FMV clips and their stills.
    extract_fmvs(archive_path, &root.join(ffe_rs::fmv::FOLDER), cancel)?;
    if !is_installed(root) {
        return Err(format!(
            "The art files were copied, but the installed MODELS and Textures folders are incomplete. {ARCHIVE_NAME} has been kept in the game folder."
        ));
    }
    let marker = destination.join(INSTALLED_MARKER);
    std::fs::write(&marker, MARKER_TEXT)
        .map_err(|e| format!("Cannot finish FFED3D installation: {e}"))?;
    if !is_installed(root) {
        return Err("The installed FFED3D art could not be verified.".to_owned());
    }
    Ok(copied)
}

fn is_old_install(folder: &Path) -> bool {
    std::fs::read(folder.join(INSTALLED_MARKER)).is_ok_and(|text| text != MARKER_TEXT)
}

fn set_aside_old_install(root: &Path, destination: &Path) -> Result<(), String> {
    if !is_old_install(destination) {
        return Ok(());
    }
    let free = std::iter::once(PREVIOUS_NAME.to_owned())
        .chain((2..100).map(|n| format!("{PREVIOUS_NAME}-{n}")))
        .map(|name| root.join(name))
        .find(|path| !path.exists())
        .ok_or_else(|| format!("Too many {PREVIOUS_NAME} folders in the game folder."))?;
    std::fs::rename(destination, &free)
        .map_err(|e| format!("Cannot move the old FFED3D art aside to {free:?}: {e}"))
}

pub fn is_installed(root: &Path) -> bool {
    let folder = root.join("ffed3d");
    if is_old_install(&folder) {
        return false;
    }
    let Some(models) = ffe_rs::ffed3d::find(&folder, "MODELS") else {
        return false;
    };
    let Some(textures) = ffe_rs::ffed3d::textures_dir(&folder) else {
        return false;
    };
    let panel_mesh = ffe_rs::ffed3d::find(&models, "panel.X");
    let panel_texture = ffe_rs::ffed3d::find(&textures, "panelicons")
        .and_then(|icons| ffe_rs::ffed3d::find(&icons, "panel.png"));
    // The flight scene's starport is FFED3D model 74. Its replacement mesh
    // without the skin is the untextured white geometry seen in Modern mode.
    let station_skin = models.join("74").join("skin.png");
    has_extension(&models, "x")
        && has_extension(&textures, "png")
        && station_skin.is_file()
        && (folder.join(INSTALLED_MARKER).is_file()
            || panel_mesh.is_some() && panel_texture.is_some())
}

fn has_extension(dir: &Path, extension: &str) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    entries.filter_map(Result::ok).any(|entry| {
        let path = entry.path();
        if path.is_dir() {
            has_extension(&path, extension)
        } else {
            path.extension()
                .is_some_and(|ext| ext.to_string_lossy().eq_ignore_ascii_case(extension))
        }
    })
}

fn extract_art(archive_path: &Path, stage: &Path, cancel: &AtomicBool) -> Result<usize, String> {
    let file =
        std::fs::File::open(archive_path).map_err(|e| format!("Cannot open FFED3D zip: {e}"))?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| format!("Invalid FFED3D zip: {e}"))?;
    std::fs::create_dir_all(stage).map_err(|e| e.to_string())?;
    let mut files = 0usize;
    let mut bytes = 0u64;
    for index in 0..archive.len() {
        if cancel.load(Ordering::Relaxed) {
            return Err(super::update::CANCELLED.to_owned());
        }
        if index >= MAX_FILES {
            return Err("The FFED3D archive contains too many entries.".to_owned());
        }
        let entry = archive.by_index(index).map_err(|e| e.to_string())?;
        if entry.is_dir() {
            continue;
        }
        if entry.is_symlink() {
            continue;
        }
        let Some(path) = entry.enclosed_name() else {
            continue;
        };
        let Some(relative) = art_path(&path) else {
            continue;
        };
        let size = entry.size();
        let remaining = MAX_EXTRACTED_BYTES.saturating_sub(bytes);
        if size > remaining {
            return Err("The FFED3D art exceeds the 3 GB extraction limit.".to_owned());
        }
        if !relative
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
        {
            return Err("The FFED3D archive contains an unsafe art path.".to_owned());
        }
        let target = stage.join(&relative);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let mut output = std::fs::File::create(&target).map_err(|e| e.to_string())?;
        let copied = std::io::copy(&mut entry.take(remaining + 1), &mut output)
            .map_err(|e| format!("Could not extract FFED3D art: {e}"))?;
        if copied > remaining {
            return Err("The FFED3D art exceeds the 3 GB extraction limit.".to_owned());
        }
        bytes += copied;
        files += 1;
    }
    Ok(files)
}

/// Copy the FMV clips from the FFED3D archive kept in the game folder, for an
/// installation that predates the copy. Returns how many were copied.
pub fn copy_fmvs(root: &Path) -> Result<usize, String> {
    let archive = root.join(ARCHIVE_NAME);
    if !archive.is_file() {
        return Err(format!("{ARCHIVE_NAME} is not in the game folder."));
    }
    let cancel = AtomicBool::new(false);
    extract_fmvs(&archive, &root.join(ffe_rs::fmv::FOLDER), &cancel)
}

/// Copy the archive's `DATA` clips (`*.avi`) and their stills (`*.bmp`) into
/// the `FMVs` folder. A file already there is kept, never overwritten. Returns
/// how many were copied.
fn extract_fmvs(archive_path: &Path, fmvs: &Path, cancel: &AtomicBool) -> Result<usize, String> {
    let file =
        std::fs::File::open(archive_path).map_err(|e| format!("Cannot open FFED3D zip: {e}"))?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| format!("Invalid FFED3D zip: {e}"))?;
    let mut copied = 0usize;
    for index in 0..archive.len() {
        if cancel.load(Ordering::Relaxed) {
            return Err(super::update::CANCELLED.to_owned());
        }
        let mut entry = archive.by_index(index).map_err(|e| e.to_string())?;
        if entry.is_dir() || entry.is_symlink() {
            continue;
        }
        let Some(path) = entry.enclosed_name() else {
            continue;
        };
        let in_data = path
            .parent()
            .and_then(Path::file_name)
            .is_some_and(|name| name.eq_ignore_ascii_case("DATA"));
        let Some(name) = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
        else {
            continue;
        };
        let lower = name.to_ascii_lowercase();
        if !in_data || !(lower.ends_with(".avi") || lower.ends_with(".bmp")) {
            continue;
        }
        let target = fmvs.join(&name);
        if std::fs::symlink_metadata(&target).is_ok() {
            continue;
        }
        if entry.size() > MAX_EXTRACTED_BYTES {
            return Err(format!("{name} is larger than the extraction limit."));
        }
        std::fs::create_dir_all(fmvs).map_err(|e| format!("Cannot create FMVs: {e}"))?;
        let staging = fmvs.join(format!("{name}.part"));
        {
            let mut output =
                std::fs::File::create(&staging).map_err(|e| format!("Cannot write {name}: {e}"))?;
            std::io::copy(&mut entry, &mut output)
                .map_err(|e| format!("Could not extract {name}: {e}"))?;
        }
        std::fs::rename(&staging, &target).map_err(|e| format!("Cannot save {name}: {e}"))?;
        copied += 1;
    }
    Ok(copied)
}

/// Keep the base game's `textures.cfg` and the files beneath its MODELS or
/// Textures, but only formats the Rust reader consumes. The archive's `MODS`
/// folder holds optional, mutually exclusive replacements and is left alone.
fn art_path(path: &Path) -> Option<PathBuf> {
    let components: Vec<_> = path
        .components()
        .filter_map(|part| match part {
            Component::Normal(name) => Some(name.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect();
    if components
        .iter()
        .any(|name| name.eq_ignore_ascii_case("mods"))
    {
        return None;
    }
    let in_art_folder = components
        .iter()
        .any(|name| name.eq_ignore_ascii_case("models") || name.eq_ignore_ascii_case("textures"));
    if !in_art_folder {
        // The planet and star skins are assigned by this file beside them.
        return components
            .last()
            .is_some_and(|name| name.eq_ignore_ascii_case("textures.cfg"))
            .then(|| PathBuf::from("textures.cfg"));
    }
    let (index, folder) = components.iter().enumerate().find_map(|(index, name)| {
        if name.eq_ignore_ascii_case("models") {
            Some((index, "MODELS"))
        } else if name.eq_ignore_ascii_case("textures") {
            Some((index, "Textures"))
        } else {
            None
        }
    })?;
    let rest = &components[index + 1..];
    if rest.is_empty() {
        return None;
    }
    let extension = rest
        .last()?
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())?;
    let accepted = match folder {
        "MODELS" => matches!(
            extension.as_str(),
            "x" | "png" | "cfg" | "ini" | "txt" | "lua"
        ),
        _ => matches!(
            extension.as_str(),
            "png" | "dds" | "tga" | "bmp" | "cfg" | "ini" | "txt"
        ),
    };
    if !accepted {
        return None;
    }
    Some(
        std::iter::once(folder.to_owned())
            .chain(rest.iter().cloned())
            .collect(),
    )
}

fn contains_art(stage: &Path) -> bool {
    let Some(models) = ffe_rs::ffed3d::find(stage, "MODELS") else {
        return false;
    };
    let Some(textures) = ffe_rs::ffed3d::textures_dir(stage) else {
        return false;
    };
    has_extension(&models, "x")
        && has_extension(&textures, "png")
        && models.join("74").join("skin.png").is_file()
}

fn copy_missing(source: &Path, destination: &Path) -> Result<usize, String> {
    let mut copied = 0;
    for entry in std::fs::read_dir(source).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let from = entry.path();
        let to = destination.join(entry.file_name());
        if from.is_dir() {
            if std::fs::symlink_metadata(&to).is_ok_and(|meta| meta.file_type().is_symlink()) {
                continue;
            }
            std::fs::create_dir_all(&to).map_err(|e| e.to_string())?;
            copied += copy_missing(&from, &to)?;
        } else if std::fs::symlink_metadata(&to).is_err() {
            std::fs::copy(&from, &to).map_err(|e| format!("Could not install FFED3D art: {e}"))?;
            copied += 1;
        }
    }
    Ok(copied)
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_data_clips_and_stills_go_to_fmvs_and_existing_files_stay() {
        use std::io::Write;
        let folder = tempfile::tempdir().unwrap();
        let archive = folder.path().join("art.zip");
        {
            let mut writer = zip::ZipWriter::new(std::fs::File::create(&archive).unwrap());
            let options = zip::write::SimpleFileOptions::default();
            for (name, bytes) in [
                ("FFED3DAJ/DATA/bb1.avi", &b"clip"[..]),
                ("FFED3DAJ/DATA/BB1.BMP", &b"still"[..]),
                ("FFED3DAJ/DATA/keep.avi", &b"new"[..]),
                ("FFED3DAJ/Other/other.avi", &b"elsewhere"[..]),
                ("FFED3DAJ/DATA/notes.txt", &b"text"[..]),
            ] {
                writer.start_file(name, options).unwrap();
                writer.write_all(bytes).unwrap();
            }
            writer.finish().unwrap();
        }
        let fmvs = folder.path().join("FMVs");
        std::fs::create_dir_all(&fmvs).unwrap();
        std::fs::write(fmvs.join("keep.avi"), b"mine").unwrap();
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let copied = super::extract_fmvs(&archive, &fmvs, &cancel).unwrap();
        assert_eq!(copied, 2);
        assert_eq!(std::fs::read(fmvs.join("bb1.avi")).unwrap(), b"clip");
        assert_eq!(std::fs::read(fmvs.join("BB1.BMP")).unwrap(), b"still");
        assert_eq!(std::fs::read(fmvs.join("keep.avi")).unwrap(), b"mine");
        assert!(!fmvs.join("other.avi").exists());
        assert!(!fmvs.join("notes.txt").exists());
    }

    #[test]
    fn a_download_that_differs_from_the_known_archive_is_refused_and_kept() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join(super::PARTIAL_ARCHIVE_NAME);
        std::fs::write(&path, b"abc").unwrap();
        let go = std::sync::atomic::AtomicBool::new(false);
        // SHA-256 of "abc".
        let abc = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert_eq!(super::check_download(&path, abc, &go), Ok(()));
        let refused = super::check_download(&path, super::ARCHIVE_SHA256, &go).unwrap_err();
        assert!(refused.contains("not the expected file"), "{refused}");
        assert!(path.is_file());
    }

    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    fn art_archive(path: &Path) {
        let file = std::fs::File::create(path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let options = SimpleFileOptions::default();
        zip.start_file("FFED3DAJ/MODELS/panel.X", options).unwrap();
        zip.write_all(b"model").unwrap();
        zip.start_file("FFED3DAJ/MODELS/74/model.X", options)
            .unwrap();
        zip.write_all(b"station model").unwrap();
        zip.start_file("FFED3DAJ/MODELS/74/skin.png", options)
            .unwrap();
        zip.write_all(b"station skin").unwrap();
        zip.start_file("FFED3DAJ/Textures/panelicons/panel.png", options)
            .unwrap();
        zip.write_all(b"texture").unwrap();
        zip.finish().unwrap();
    }

    #[test]
    fn completed_archive_is_kept_and_install_is_detectable_on_retry() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let archive = root.join(ARCHIVE_NAME);
        art_archive(&archive);
        let work = root.join("work");
        std::fs::create_dir_all(&work).unwrap();
        let (events, _) = std::sync::mpsc::channel();

        let first_install =
            install_archive(root, &archive, &work, &events, &AtomicBool::new(false)).unwrap();
        let second_install =
            install_archive(root, &archive, &work, &events, &AtomicBool::new(false)).unwrap();

        assert_eq!(first_install, 4);
        assert_eq!(second_install, 0);
        assert!(archive.is_file());
        assert!(is_installed(root));
    }

    #[test]
    fn a_cancelled_install_stops_and_keeps_the_download() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let archive = root.join(ARCHIVE_NAME);
        art_archive(&archive);
        let (events, _) = std::sync::mpsc::channel();
        let stop = AtomicBool::new(true);
        let outcome = install_archive(root, &archive, &root.join("work"), &events, &stop);
        assert_eq!(outcome.unwrap_err(), super::super::update::CANCELLED);
        assert!(has_archive(root));
        assert!(!is_installed(root));
        assert_eq!(measure(root).0, 1);
    }

    #[test]
    fn optional_mods_are_left_out_and_the_skin_table_is_kept() {
        let keep = |path: &str| art_path(Path::new(path));
        assert_eq!(
            keep("AJ/AJ/MODELS/15/model.x"),
            Some(["MODELS", "15", "model.x"].iter().collect())
        );
        assert_eq!(
            keep("AJ/AJ/textures.cfg"),
            Some(PathBuf::from("textures.cfg"))
        );
        assert_eq!(keep("AJ/AJ/MODS/Some mod/Models/15/model.x"), None);
        assert_eq!(keep("AJ/AJ/MODS/!BACKUP/Textures/tex699.png"), None);
        assert_eq!(keep("AJ/AJ/textures_skins.cfg"), None);
        assert_eq!(keep("AJ/AJ/FFED3DAJ.exe"), None);
    }

    #[test]
    fn retained_archive_repairs_an_incomplete_marked_install() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let models = root.join("ffed3d/MODELS");
        let textures = root.join("ffed3d/Textures/panelicons");
        std::fs::create_dir_all(models.join("74")).unwrap();
        std::fs::create_dir_all(&textures).unwrap();
        std::fs::write(models.join("74/model.X"), b"station model").unwrap();
        std::fs::write(textures.join("panel.png"), b"panel").unwrap();
        std::fs::write(root.join("ffed3d").join(INSTALLED_MARKER), b"old marker").unwrap();
        assert!(!is_installed(root));

        let archive = root.join(ARCHIVE_NAME);
        art_archive(&archive);
        let work = root.join("work");
        std::fs::create_dir_all(&work).unwrap();
        let (events, _) = std::sync::mpsc::channel();
        install_archive(root, &archive, &work, &events, &AtomicBool::new(false)).unwrap();

        assert!(models.join("74/skin.png").is_file());
        assert!(is_installed(root));
        // The old install is moved, not deleted.
        assert!(root.join(PREVIOUS_NAME).join("MODELS/74/model.X").is_file());
    }

    /// Run the installer on a copy-free scratch root holding the real archive:
    /// `FFE_FFED3D_ROOT=<folder with FFED3DAJ.zip>`.
    #[test]
    #[ignore = "Local-only: needs the downloaded FFED3DAJ.zip (FFE_FFED3D_ROOT)"]
    fn install_from_the_retained_archive() {
        let root = PathBuf::from(std::env::var_os("FFE_FFED3D_ROOT").unwrap());
        let work = std::env::temp_dir().join(format!("ffers-ffed3d-test-{}", std::process::id()));
        std::fs::create_dir_all(&work).unwrap();
        let (events, _) = std::sync::mpsc::channel();
        let stop = AtomicBool::new(false);
        let copied = install_archive(&root, &root.join(ARCHIVE_NAME), &work, &events, &stop);
        let _ = std::fs::remove_dir_all(&work);
        println!("installed {} files", copied.unwrap());
        assert!(is_installed(&root));
    }
}
