//! Where Modern graphics find art, at FFED3D's paths (`Textures/CABIN0.png`,
//! `Textures/tex450.png`, `MODELS/<n>/...`), names in any letter case: the
//! owner's loose `assets` folder first, or `assets.bin` when no folder exists
//! (`ffe_content::art_pack`), then the release's `cities.bin`, then the FFED3D
//! install. The overlay is file-by-file and case-insensitive.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

#[derive(Clone, Debug)]
pub enum ArtSource {
    /// A packed `assets.bin`: its path and files, keyed by lower-case path.
    Pack {
        path: PathBuf,
        files: Arc<BTreeMap<String, Vec<u8>>>,
    },
    /// The `assets` folder.
    Folder(PathBuf),
    /// File-by-file precedence (owner assets, then the FFED3D install).
    Overlay(Vec<ArtSource>),
}

impl ArtSource {
    /// The owner's art under `root`, over the city models the release ships
    /// beside the program (or in `root`). Says which, or why not.
    pub fn open(root: &Path) -> (Option<Self>, String) {
        let program = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(Path::to_path_buf));
        Self::with_cities(root, program.as_deref())
    }

    fn with_cities(root: &Path, program: Option<&Path>) -> (Option<Self>, String) {
        let (owner, line) = Self::owner(root);
        let found = std::iter::once(root).chain(program).find_map(|dir| {
            let path = dir.join(ffe_content::art_pack::CITY_PACK_FILE);
            let bytes = std::fs::read(&path).ok()?;
            Some((path, ffe_content::art_pack::read_pack(&bytes)))
        });
        match found {
            Some((path, Ok(read))) => {
                let cities = Self::packed(path.clone(), read);
                let line = format!("{line}; city models from {}", path.display());
                let source = match owner {
                    Some(owner) => Self::overlay([owner, cities]),
                    None => cities,
                };
                (Some(source), line)
            }
            Some((path, Err(error))) => (owner, format!("{line}; {}: {error}", path.display())),
            None => (owner, line),
        }
    }

    fn packed(path: PathBuf, read: ffe_content::art_pack::ArtPack) -> Self {
        let files = read
            .files
            .into_iter()
            .map(|(path, bytes)| (path.to_ascii_lowercase(), bytes))
            .collect();
        Self::Pack {
            path,
            files: Arc::new(files),
        }
    }

    /// Loose `root/assets` first; otherwise `root/assets.bin`.
    fn owner(root: &Path) -> (Option<Self>, String) {
        use ffe_content::art_pack::{read_pack, FOLDER, PACK_FILE};
        let pack = root.join(PACK_FILE);
        let folder = root.join(FOLDER);
        let fallback = |why: String| {
            if folder.is_dir() {
                (
                    Some(Self::Folder(folder.clone())),
                    format!("{why}; reading {} directly", folder.display()),
                )
            } else {
                (None, why)
            }
        };
        match std::fs::read(&pack) {
            Ok(bytes) => match read_pack(&bytes) {
                Ok(read) => {
                    let count = read.manifest.files.len();
                    let packed = Self::packed(pack.clone(), read);
                    if folder.is_dir() {
                        (
                            Some(Self::overlay([Self::Folder(folder.clone()), packed])),
                            format!(
                                "reading {} over {count} packed files from {}",
                                folder.display(),
                                pack.display()
                            ),
                        )
                    } else {
                        (
                            Some(packed),
                            format!("{count} files from {}", pack.display()),
                        )
                    }
                }
                Err(error) => fallback(format!("{}: {error}", pack.display())),
            },
            Err(_) => fallback(format!("no {}", pack.display())),
        }
    }

    /// A file of the folder, its parts in any letter case.
    fn folder_file(folder: &Path, path: &str) -> Option<PathBuf> {
        Self::paths(path)
            .iter()
            .find_map(|path| Self::folder_path(folder, path).filter(|p| p.is_file()))
    }

    fn folder_path(folder: &Path, path: &str) -> Option<PathBuf> {
        path.split('/').try_fold(folder.to_path_buf(), |dir, part| {
            crate::ffed3d::find(&dir, part)
        })
    }

    fn paths(path: &str) -> Vec<String> {
        let path = path.replace('\\', "/");
        if path.starts_with('/') || path.contains(':') || path.split('/').any(|part| part == "..") {
            return Vec::new();
        }
        let mut paths = vec![path.clone()];
        // FFED3D keeps panel sheets in panelicons; the owner's Textures folder
        // also accepts these sheets directly, without rearranging their files.
        if path
            .to_ascii_lowercase()
            .starts_with("textures/panelicons/")
        {
            paths.push(format!("Textures/{}", path.rsplit('/').next().unwrap()));
        }
        paths
    }

    pub fn overlay(sources: impl IntoIterator<Item = ArtSource>) -> Self {
        Self::Overlay(sources.into_iter().collect())
    }

    pub fn has_dir(&self, path: &str) -> bool {
        match self {
            Self::Folder(folder) => Self::paths(path)
                .iter()
                .any(|path| Self::folder_path(folder, path).is_some_and(|p| p.is_dir())),
            Self::Pack { files, .. } => files.keys().any(|file| {
                file.starts_with(&format!(
                    "{}/",
                    path.replace('\\', "/").to_ascii_lowercase()
                ))
            }),
            Self::Overlay(sources) => sources.iter().any(|source| source.has_dir(path)),
        }
    }

    pub fn read(&self, path: &str) -> Option<Vec<u8>> {
        match self {
            Self::Pack { files, .. } => Self::paths(path)
                .iter()
                .find_map(|path| files.get(&path.to_ascii_lowercase()).cloned()),
            Self::Folder(folder) => std::fs::read(Self::folder_file(folder, path)?).ok(),
            Self::Overlay(sources) => sources.iter().find_map(|source| source.read(path)),
        }
    }

    pub fn exists(&self, path: &str) -> bool {
        match self {
            Self::Pack { files, .. } => Self::paths(path)
                .iter()
                .any(|path| files.contains_key(&path.to_ascii_lowercase())),
            Self::Folder(folder) => Self::folder_file(folder, path).is_some(),
            Self::Overlay(sources) => sources.iter().any(|source| source.exists(path)),
        }
    }

    /// When the file last changed: a folder's file's time; a pack's files never change.
    pub fn stamp(&self, path: &str) -> Option<SystemTime> {
        match self {
            Self::Pack { .. } => self.exists(path).then_some(SystemTime::UNIX_EPOCH),
            Self::Folder(folder) => std::fs::metadata(Self::folder_file(folder, path)?)
                .and_then(|meta| meta.modified())
                .ok(),
            Self::Overlay(sources) => sources
                .iter()
                .find(|source| source.exists(path))
                .and_then(|source| source.stamp(path)),
        }
    }

    /// The file as the log names it.
    pub fn describe(&self, path: &str) -> String {
        match self {
            Self::Pack { path: pack, .. } => format!("{}:{path}", pack.display()),
            Self::Folder(folder) => Self::folder_file(folder, path)
                .unwrap_or_else(|| folder.join(path))
                .display()
                .to_string(),
            Self::Overlay(sources) => sources
                .iter()
                .find(|source| source.exists(path))
                .map_or_else(|| path.to_owned(), |source| source.describe(path)),
        }
    }

    /// The first of `paths` that exists.
    pub fn first<'a>(&self, paths: &[&'a str]) -> Option<&'a str> {
        paths.iter().copied().find(|path| self.exists(path))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shipped_city_models_load_beside_the_program_under_the_owners_art() {
        let root = tempfile::tempdir().unwrap();
        let program = tempfile::tempdir().unwrap();
        let shipped = BTreeMap::from([
            ("Cities/style-1.bin".to_owned(), b"shipped one".to_vec()),
            ("Cities/style-2.bin".to_owned(), b"shipped two".to_vec()),
        ]);
        let (bytes, _) = ffe_content::art_pack::pack(shipped).unwrap();
        std::fs::write(program.path().join("cities.bin"), bytes).unwrap();
        // A player has no art of their own: the shipped models are enough.
        let (source, line) = ArtSource::with_cities(root.path(), Some(program.path()));
        let source = source.expect("the shipped pack");
        assert_eq!(
            source.read("cities/STYLE-1.bin"),
            Some(b"shipped one".to_vec())
        );
        assert!(line.contains("cities.bin"), "{line}");
        // The owner's own files still win.
        std::fs::create_dir_all(root.path().join("assets/Cities")).unwrap();
        std::fs::write(root.path().join("assets/Cities/style-1.bin"), b"mine").unwrap();
        let (source, _) = ArtSource::with_cities(root.path(), Some(program.path()));
        let source = source.unwrap();
        assert_eq!(source.read("Cities/style-1.bin"), Some(b"mine".to_vec()));
        assert_eq!(
            source.read("Cities/style-2.bin"),
            Some(b"shipped two".to_vec())
        );
    }

    #[test]
    fn a_folder_reads_names_in_any_case() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("assets/Textures")).unwrap();
        std::fs::write(dir.path().join("assets/Textures/CABIN0.png"), b"x").unwrap();
        let (source, line) = ArtSource::open(dir.path());
        let source = source.expect("the folder");
        assert!(line.contains("reading"), "{line}");
        assert_eq!(
            source.read("textures/cabin0.png").as_deref(),
            Some(&b"x"[..])
        );
        assert!(source.exists("Textures/CABIN0.png"));
        assert!(!source.exists("Textures/CABIN1.png"));
        assert_eq!(
            source.first(&["Textures/CABIN1.png", "Textures/cabin0.png"]),
            Some("Textures/cabin0.png")
        );
    }

    #[test]
    fn a_pack_is_used_when_the_loose_folder_is_absent() {
        let dir = tempfile::tempdir().unwrap();
        let assets = dir.path().join("assets");
        std::fs::create_dir_all(assets.join("Textures")).unwrap();
        // A tiny real PNG header is enough for the pack.
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        png.extend(2u32.to_be_bytes());
        png.extend(2u32.to_be_bytes());
        png.extend([8, 2, 0, 0, 0]);
        std::fs::write(assets.join("Textures/tex450.png"), &png).unwrap();
        let (bytes, _) = ffe_content::art_pack::build_pack(&assets).unwrap();
        std::fs::write(dir.path().join("assets.bin"), bytes).unwrap();
        // The folder changes after packing: the pack is what is read.
        std::fs::remove_file(assets.join("Textures/tex450.png")).unwrap();
        std::fs::remove_dir(assets.join("Textures")).unwrap();
        std::fs::remove_dir(&assets).unwrap();
        let (source, line) = ArtSource::open(dir.path());
        let source = source.unwrap();
        assert!(matches!(source, ArtSource::Pack { .. }), "{line}");
        assert_eq!(source.read("TEXTURES/TEX450.PNG"), Some(png));
    }

    #[test]
    fn loose_assets_win_over_a_stale_pack_and_overlay_falls_back_per_file() {
        let dir = tempfile::tempdir().unwrap();
        let assets = dir.path().join("assets");
        std::fs::create_dir_all(assets.join("Textures/panelicons")).unwrap();
        std::fs::write(
            assets.join("Textures/panelicons/navigatepanel.png"),
            b"new loose sheet",
        )
        .unwrap();
        let pack = ArtSource::Pack {
            path: dir.path().join("assets.bin"),
            files: Arc::new(BTreeMap::from([
                (
                    "textures/panelicons/navigatepanel.png".to_owned(),
                    b"stale sheet".to_vec(),
                ),
                ("models/20/skin.png".to_owned(), b"original skin".to_vec()),
            ])),
        };
        std::fs::write(dir.path().join("assets.bin"), b"stale or invalid pack").unwrap();
        let (owner, _) = ArtSource::open(dir.path());
        let combined = ArtSource::overlay([owner.unwrap(), pack]);
        assert_eq!(
            combined.read("textures\\PANELICONS\\NAVIGATEPANEL.PNG"),
            Some(b"new loose sheet".to_vec())
        );
        assert_eq!(
            combined.read("MODELS/20/SKIN.PNG"),
            Some(b"original skin".to_vec())
        );
        assert!(combined.has_dir("MODELS/20"));
        assert!(combined
            .describe("Textures/panelicons/navigatepanel.png")
            .contains("assets"));
    }

    #[test]
    fn loose_files_override_a_valid_pack_without_hiding_other_packed_files() {
        let dir = tempfile::tempdir().unwrap();
        let assets = dir.path().join("assets/Textures");
        std::fs::create_dir_all(&assets).unwrap();
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        png.extend(2u32.to_be_bytes());
        png.extend(2u32.to_be_bytes());
        png.extend([8, 2, 0, 0, 0]);
        for name in ["tex450.png", "tex451.png"] {
            std::fs::write(assets.join(name), &png).unwrap();
        }
        let (bytes, _) = ffe_content::art_pack::build_pack(&dir.path().join("assets")).unwrap();
        std::fs::write(dir.path().join("assets.bin"), bytes).unwrap();
        std::fs::write(assets.join("tex450.png"), b"new loose image").unwrap();
        std::fs::remove_file(assets.join("tex451.png")).unwrap();
        let (source, _) = ArtSource::open(dir.path());
        let source = source.unwrap();
        assert_eq!(
            source.read("Textures/tex450.png"),
            Some(b"new loose image".to_vec())
        );
        assert_eq!(source.read("Textures/tex451.png"), Some(png));
    }
}
