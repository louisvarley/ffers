//! Where the original game files come from: an installed folder, or
//! `game.bin`, the packed copy the launcher makes from the shareware release.
//! The importer reads both the same way, through [`Place`]: a folder entry or
//! an entry of the pack. Nothing is unpacked to disk.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The packed game files, beside the launcher (`game.bin`).
pub const BIN_FILE: &str = "game.bin";
/// The largest `game.bin` the importer will open.
const MAX_BIN_BYTES: u64 = 256 * 1024 * 1024;

/// A game installation the importer can read.
#[derive(Clone)]
pub enum GameSource {
    /// An installed or extracted copy of the game files.
    Folder(PathBuf),
    /// The files of a `game.bin` pack, by their relative paths.
    Bin {
        name: PathBuf,
        files: Arc<BTreeMap<String, Vec<u8>>>,
    },
}

impl GameSource {
    /// Open a game folder, or a `game.bin` file.
    pub fn open(path: &Path) -> Result<Self, String> {
        if path.is_dir() {
            return Ok(Self::Folder(path.to_path_buf()));
        }
        if path.is_file() {
            let metadata = fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
            if metadata.len() > MAX_BIN_BYTES {
                return Err(format!(
                    "{}: larger than the {MAX_BIN_BYTES}-byte game pack limit",
                    path.display()
                ));
            }
            let bytes = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
            let pack = ffe_content::art_pack::read_pack(&bytes)
                .map_err(|e| format!("{}: {e}", path.display()))?;
            return Ok(Self::Bin {
                name: path.to_path_buf(),
                files: Arc::new(pack.files),
            });
        }
        Err(format!(
            "{}: not a game folder or {BIN_FILE}; supply an installed/extracted copy, not a disc image or patch installer",
            path.display()
        ))
    }

    /// Wrap the packed files of an already-read `game.bin`.
    pub fn from_pack(name: &Path, files: BTreeMap<String, Vec<u8>>) -> Self {
        Self::Bin {
            name: name.to_path_buf(),
            files: Arc::new(files),
        }
    }

    /// The bytes of the file at `relative` (`/`-separated, any case), or `None`
    /// when it is missing or larger than the game pack limit.
    pub fn read_path(&self, relative: &str) -> Option<Vec<u8>> {
        let mut place = self.place();
        for component in relative.split('/') {
            place = place.child(component).ok()??;
        }
        place.read_file(MAX_BIN_BYTES).ok()
    }

    /// The top of the installation.
    pub(crate) fn place(&self) -> Place {
        match self {
            Self::Folder(path) => Place::Folder(path.clone()),
            Self::Bin { files, .. } => Place::Packed {
                files: Arc::clone(files),
                path: String::new(),
            },
        }
    }

    /// The folder or file name shown in diagnostics.
    pub fn display_name(&self) -> String {
        match self {
            Self::Folder(path) => path.display().to_string(),
            Self::Bin { name, .. } => name.display().to_string(),
        }
    }
}

/// One folder or file of a [`GameSource`].
#[derive(Clone)]
pub(crate) enum Place {
    Folder(PathBuf),
    /// `path` is the entry's relative path inside the pack, empty for the top.
    Packed {
        files: Arc<BTreeMap<String, Vec<u8>>>,
        path: String,
    },
}

impl Place {
    /// The entry called `name` (ignoring case) directly inside this folder.
    pub(crate) fn child(&self, name: &str) -> Result<Option<Place>, String> {
        match self {
            Self::Folder(path) => {
                crate::find_child(path, name).map(|found| found.map(Self::Folder))
            }
            Self::Packed { files, path } => {
                let prefix = if path.is_empty() {
                    String::new()
                } else {
                    format!("{path}/")
                };
                let mut found: Option<String> = None;
                for key in files.keys() {
                    let Some(rest) = key.strip_prefix(&prefix) else {
                        continue;
                    };
                    let first = rest.split('/').next().unwrap_or(rest);
                    if !first.eq_ignore_ascii_case(name) {
                        continue;
                    }
                    match &found {
                        Some(existing) if existing != first => {
                            return Err(format!(
                                "{prefix}: multiple entries match {name} ignoring case; remove the ambiguity"
                            ));
                        }
                        Some(_) => {}
                        None => found = Some(first.to_owned()),
                    }
                }
                Ok(found.map(|first| Self::Packed {
                    files: Arc::clone(files),
                    path: format!("{prefix}{first}"),
                }))
            }
        }
    }

    /// Whether this entry is a folder (the top of a pack counts as one).
    pub(crate) fn is_dir(&self) -> Result<bool, String> {
        match self {
            Self::Folder(path) => {
                let metadata =
                    fs::symlink_metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
                Ok(metadata.file_type().is_dir())
            }
            Self::Packed { files, path } => {
                if path.is_empty() {
                    return Ok(true);
                }
                let prefix = format!("{path}/");
                Ok(files.keys().any(|key| key.starts_with(&prefix)))
            }
        }
    }

    /// The names of the regular files directly inside this folder.
    pub(crate) fn file_names(&self) -> Result<Vec<String>, String> {
        match self {
            Self::Folder(path) => {
                let entries = fs::read_dir(path).map_err(|e| format!("{}: {e}", path.display()))?;
                let mut names = Vec::new();
                for entry in entries {
                    let entry = entry.map_err(|e| format!("{}: {e}", path.display()))?;
                    let file_type = entry
                        .file_type()
                        .map_err(|e| format!("{}: {e}", entry.path().display()))?;
                    if file_type.is_file() {
                        names.push(entry.file_name().to_string_lossy().into_owned());
                    }
                }
                Ok(names)
            }
            Self::Packed { files, path } => {
                let prefix = if path.is_empty() {
                    String::new()
                } else {
                    format!("{path}/")
                };
                Ok(files
                    .keys()
                    .filter_map(|key| key.strip_prefix(&prefix))
                    .filter(|rest| !rest.contains('/'))
                    .map(str::to_owned)
                    .collect())
            }
        }
    }

    /// The bytes of this file, refusing anything over `limit`.
    pub(crate) fn read_file(&self, limit: u64) -> Result<Vec<u8>, String> {
        match self {
            Self::Folder(path) => crate::read_bounded(path, limit),
            Self::Packed { files, path } => {
                let bytes = files
                    .get(path)
                    .ok_or_else(|| format!("{path}: not a file in {BIN_FILE}"))?;
                if bytes.len() as u64 > limit {
                    return Err(format!(
                        "{path}: file exceeds {limit}-byte inspection limit"
                    ));
                }
                Ok(bytes.clone())
            }
        }
    }
}

/// Pack the verified original files of an installed folder into `game.bin`
/// bytes. Only the files the inspection checked go in, and only when it
/// passes; nothing is guessed or read from elsewhere.
pub fn pack_game(folder: &Path) -> Result<Vec<u8>, String> {
    pack_source(&GameSource::Folder(folder.to_path_buf()))
}

/// [`pack_game`] for any source: a folder, or files already read from a
/// download (see [`GameSource::from_pack`]).
pub fn pack_source(source: &GameSource) -> Result<Vec<u8>, String> {
    let inspection = crate::inspect(source)?;
    if !inspection.inspection_passed {
        let errors: Vec<_> = inspection
            .diagnostics
            .iter()
            .filter(|entry| entry.severity == crate::Severity::Error)
            .map(|entry| format!("{} [{}]: {}", entry.path, entry.code, entry.message))
            .collect();
        return Err(format!(
            "source inspection failed; no {BIN_FILE} written:
{}",
            errors.join(
                "
"
            )
        ));
    }
    let place = source.place();
    let mut files = BTreeMap::new();
    for record in &inspection.files {
        let bytes = crate::external::recorded_bytes(&place, record)?;
        files.insert(record.path.clone(), bytes);
    }
    let (bytes, _) = ffe_content::art_pack::pack(files)?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packed(entries: &[(&str, &[u8])]) -> GameSource {
        let files = entries
            .iter()
            .map(|(path, bytes)| ((*path).to_owned(), bytes.to_vec()))
            .collect();
        GameSource::from_pack(Path::new("game.bin"), files)
    }

    #[test]
    fn packed_children_match_ignoring_case_and_keep_the_stored_spelling() {
        let source = packed(&[("FIRSTENC.DAT", b"exe"), ("FX/AIROPEN.RAW", b"pcm")]);
        let top = source.place();
        assert!(top.is_dir().unwrap());
        let exe = top.child("firstenc.dat").unwrap().expect("found");
        assert!(!exe.is_dir().unwrap());
        assert_eq!(exe.read_file(16).unwrap(), b"exe");
        let fx = top.child("fx").unwrap().expect("folder");
        assert!(fx.is_dir().unwrap());
        assert!(fx.child("airopen.raw").unwrap().is_some());
        assert!(top.child("MUSIC").unwrap().is_none());
    }

    #[test]
    fn packed_reads_refuse_files_over_the_limit() {
        let source = packed(&[("MISSION.DAT", b"0123456789")]);
        let file = source.place().child("MISSION.DAT").unwrap().unwrap();
        assert!(file.read_file(4).is_err());
        assert_eq!(file.read_file(10).unwrap().len(), 10);
    }

    #[test]
    fn packed_folders_list_only_their_own_files() {
        let source = packed(&[
            ("DATA/a.avi", b"a"),
            ("DATA/b.bmp", b"b"),
            ("top.txt", b"t"),
        ]);
        let mut names = source
            .place()
            .child("DATA")
            .unwrap()
            .unwrap()
            .file_names()
            .unwrap();
        names.sort();
        assert_eq!(names, ["a.avi", "b.bmp"]);
        let mut top = source.place().file_names().unwrap();
        top.sort();
        assert_eq!(top, ["top.txt"]);
    }

    #[test]
    fn a_folder_or_bin_is_the_only_thing_opened() {
        let dir = tempfile::tempdir().unwrap();
        let folder = GameSource::open(dir.path()).unwrap();
        assert!(matches!(folder, GameSource::Folder(_)));
        let missing = dir.path().join("nothing");
        assert!(GameSource::open(&missing).is_err());
        let junk = dir.path().join("game.bin");
        std::fs::write(&junk, b"not a zip").unwrap();
        assert!(GameSource::open(&junk).is_err());
    }

    /// Local only: `FFE_SHAREWARE_GAME` names an installed shareware `game` folder.
    /// The packed copy must inspect to the same files and build the same cache.
    #[test]
    #[ignore = "Local-only: needs FFE_SHAREWARE_GAME pointing at the shareware game folder"]
    fn a_packed_shareware_builds_the_same_cache_as_its_folder() {
        let folder = std::path::PathBuf::from(std::env::var("FFE_SHAREWARE_GAME").unwrap());
        let bytes = pack_game(&folder).expect("the shareware folder packs");
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join(BIN_FILE);
        std::fs::write(&bin, &bytes).unwrap();
        let from_bin = GameSource::open(&bin).unwrap();
        let from_folder = GameSource::open(&folder).unwrap();
        let bin_inspection = crate::inspect(&from_bin).unwrap();
        let folder_inspection = crate::inspect(&from_folder).unwrap();
        assert!(bin_inspection.inspection_passed);
        assert_eq!(
            bin_inspection
                .files
                .iter()
                .map(|f| (&f.path, f.size, &f.sha256))
                .collect::<Vec<_>>(),
            folder_inspection
                .files
                .iter()
                .map(|f| (&f.path, f.size, &f.sha256))
                .collect::<Vec<_>>()
        );
        let cache_from_bin = crate::cache::build_bytes_from(&from_bin).unwrap();
        let cache_from_folder = crate::cache::build_bytes_from(&from_folder).unwrap();
        assert!(cache_from_bin == cache_from_folder, "caches differ");
    }
}
