//! Installs only the FFED3D art files used by Modern graphics. The upstream zip
//! also contains executable files; those are deliberately never extracted.

use std::io::Read;
use std::path::{Component, Path, PathBuf};

/// Unofficial SourceForge mirror; the original Internet Archive item is
/// https://archive.org/details/ffed-3-daj.
const DOWNLOAD_URL: &str = "https://sourceforge.net/projects/ffe3d/files/FFED3DAJ.zip/download";
const ARCHIVE_SIZE_BYTES: u64 = 1_128_944_113;
const ARCHIVE_NAME: &str = "FFED3DAJ.zip";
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

/// Download FFED3D-AJ and stage its model/texture content under `root/ffed3d`.
pub fn install(
    root: &Path,
    events: std::sync::mpsc::Sender<InstallEvent>,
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
            )?;
            if !is_zip(&partial_path) {
                return Err(format!(
                    "The download completed, but {PARTIAL_ARCHIVE_NAME} is not a valid ZIP. It has been kept in the game folder for inspection."
                ));
            }
            std::fs::rename(&partial_path, &archive_path)
                .map_err(|e| format!("Cannot save {ARCHIVE_NAME} in the game folder: {e}"))?;
        }

        install_archive(root, &archive_path, &work, &events)
    })();
    let _ = std::fs::remove_dir_all(&work);
    outcome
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
) -> Result<usize, String> {
    let _ = events.send(InstallEvent::Extracting);
    let stage = work.join("art");
    let files = extract_art(archive_path, &stage)?;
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

fn extract_art(archive_path: &Path, stage: &Path) -> Result<usize, String> {
    let file =
        std::fs::File::open(archive_path).map_err(|e| format!("Cannot open FFED3D zip: {e}"))?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| format!("Invalid FFED3D zip: {e}"))?;
    std::fs::create_dir_all(stage).map_err(|e| e.to_string())?;
    let mut files = 0usize;
    let mut bytes = 0u64;
    for index in 0..archive.len() {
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

        let first_install = install_archive(root, &archive, &work, &events).unwrap();
        let second_install = install_archive(root, &archive, &work, &events).unwrap();

        assert_eq!(first_install, 4);
        assert_eq!(second_install, 0);
        assert!(archive.is_file());
        assert!(is_installed(root));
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
        install_archive(root, &archive, &work, &events).unwrap();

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
        let copied = install_archive(&root, &root.join(ARCHIVE_NAME), &work, &events);
        let _ = std::fs::remove_dir_all(&work);
        println!("installed {} files", copied.unwrap());
        assert!(is_installed(&root));
    }
}
