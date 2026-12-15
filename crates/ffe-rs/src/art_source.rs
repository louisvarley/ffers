//! Where Modern graphics find art, at FFED3D's paths (`Textures/CABIN0.png`,
//! `Textures/tex450.png`, `MODELS/<n>/...`), names in any letter case: the
//! Debug builds put editable `assets` and `assets/ffed3d` files first.
//! Release builds use `asset.bin` when it is available. The original FFED3D
//! installation supplies its own assets separately. Paths are case-insensitive.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

#[derive(Clone, Debug)]
pub enum ArtSource {
    /// A packed `asset.bin`: its path and files, keyed by lower-case path.
    Pack {
        path: PathBuf,
        files: Arc<BTreeMap<String, Vec<u8>>>,
    },
    /// A shipped pack whose entries are read on demand.
    Indexed {
        path: PathBuf,
        pack: Arc<ffe_content::art_pack::IndexedPack>,
    },
    /// The `assets` folder.
    Folder(PathBuf),
    /// File-by-file precedence across editable assets and reference art.
    Overlay(Vec<ArtSource>),
}

impl ArtSource {
    /// Find the art in the game directory or beside the program.
    /// Debug builds can override the archive with editable files.
    pub fn open(root: &Path) -> (Option<Self>, String) {
        let program = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(Path::to_path_buf));
        Self::beside(root, program.as_deref())
    }

    fn beside(root: &Path, program: Option<&Path>) -> (Option<Self>, String) {
        use ffe_content::art_pack::{IndexedPack, FOLDER, PACK_FILE};
        let found = std::iter::once(root).chain(program).find_map(|dir| {
            let path = dir.join(PACK_FILE);
            path.is_file()
                .then(|| (path.clone(), IndexedPack::open(&path)))
        });
        let (pack, line) = match found {
            Some((path, Ok(read))) => {
                let count = read.paths().count();
                let line = format!("{count} files from {}", path.display());
                (
                    Some(Self::Indexed {
                        path,
                        pack: Arc::new(read),
                    }),
                    line,
                )
            }
            Some((path, Err(error))) => (None, format!("{}: {error}", path.display())),
            None => (None, format!("no {}", root.join(PACK_FILE).display())),
        };
        if !cfg!(debug_assertions) && pack.is_some() {
            return (pack, line);
        }
        let assets = root.join(FOLDER);
        let folders: Vec<_> = [assets.clone(), assets.join("ffed3d")]
            .into_iter()
            .filter(|folder| folder.is_dir())
            .collect();
        if folders.is_empty() {
            return (pack, line);
        }
        let named: Vec<_> = folders.iter().map(|f| f.display().to_string()).collect();
        let line = format!("{line}; reading {} first", named.join(" then "));
        let mut sources: Vec<_> = folders.into_iter().map(Self::Folder).collect();
        sources.extend(pack);
        let source = if sources.len() == 1 {
            sources.remove(0)
        } else {
            Self::overlay(sources)
        };
        (Some(source), line)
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
        // FFED3D keeps panel sheets in panelicons. The owner's `Dashboard/console`
        // folder comes first for them, and `Textures` also takes them directly.
        if path
            .to_ascii_lowercase()
            .starts_with("textures/panelicons/")
        {
            let name = path.rsplit('/').next().unwrap();
            paths.insert(0, format!("Dashboard/console/{name}"));
            paths.push(format!("Textures/{name}"));
        }
        if let Some((folder, name)) = path.split_once('/') {
            if folder.eq_ignore_ascii_case("Textures") && !name.contains('/') {
                let lower = name.to_ascii_lowercase();
                let group = if lower.starts_with("cabin") && lower.ends_with(".png") {
                    Some("cabins")
                } else if lower.starts_with("tex") && lower.ends_with(".png") {
                    Some("ffed3d")
                } else if matches!(lower.as_str(), "npc-targeting.png" | "npc-targeting-p.png") {
                    Some("interface")
                } else {
                    None
                };
                if let Some(group) = group {
                    paths.insert(0, format!("Textures/{group}/{name}"));
                }
            }
        }
        paths
    }

    pub fn overlay(sources: impl IntoIterator<Item = ArtSource>) -> Self {
        Self::Overlay(sources.into_iter().collect())
    }

    pub(crate) fn scenery_mesh(&self, directory: &str) -> Option<Vec<u8>> {
        let path = format!("{directory}/model.toml");
        let manifest = ffe_content::model_art::ModelArt::read(&self.read(&path)?)
            .map_err(|error| eprintln!("{}: {error}", self.describe(&path)))
            .ok()?;
        self.read(&format!("{directory}/{}", manifest.mesh))
    }

    pub(crate) fn model_slots(&self, slots: &mut Vec<u32>) {
        match self {
            Self::Pack { files, .. } => {
                slots.extend(files.keys().filter_map(|path| model_slot(path)))
            }
            Self::Indexed { pack, .. } => {
                slots.extend(pack.paths().filter_map(|path| model_slot(path)))
            }
            Self::Folder(folder) => {
                for prefix in ["MODELS", "ffed3d"] {
                    if let Some(entries) = Self::folder_path(folder, prefix)
                        .and_then(|path| std::fs::read_dir(path).ok())
                    {
                        slots.extend(entries.flatten().filter_map(|entry| {
                            let slot = entry.file_name().to_str()?.parse::<u32>().ok()?;
                            crate::ffed3d::find(&entry.path(), "model.x")
                                .filter(|path| path.is_file())
                                .map(|_| slot)
                        }));
                    }
                }
            }
            Self::Overlay(sources) => {
                for source in sources {
                    source.model_slots(slots);
                }
            }
        }
    }

    pub(crate) fn object_folders(
        &self,
        category: &str,
        names: &mut std::collections::BTreeSet<String>,
    ) {
        let prefix = format!("{}/", category.to_ascii_lowercase());
        let mut insert = |path: &str| {
            if let Some(name) = path
                .strip_prefix(&prefix)
                .and_then(|path| path.strip_suffix("/model.toml"))
                .filter(|name| !name.contains('/'))
            {
                names.insert(name.to_owned());
            }
        };
        match self {
            Self::Pack { files, .. } => files.keys().for_each(|path| insert(path)),
            Self::Indexed { pack, .. } => pack.paths().for_each(|path| insert(path)),
            Self::Folder(folder) => {
                if let Some(entries) = Self::folder_path(folder, category)
                    .and_then(|path| std::fs::read_dir(path).ok())
                {
                    for entry in entries.flatten() {
                        if entry.path().join("model.toml").is_file() {
                            names.insert(entry.file_name().to_string_lossy().into_owned());
                        }
                    }
                }
            }
            Self::Overlay(sources) => {
                for source in sources {
                    source.object_folders(category, names);
                }
            }
        }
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
            Self::Indexed { pack, .. } => {
                let prefix = format!("{}/", path.replace('\\', "/").to_ascii_lowercase());
                pack.paths().any(|file| file.starts_with(&prefix))
            }
            Self::Overlay(sources) => sources.iter().any(|source| source.has_dir(path)),
        }
    }

    pub fn read(&self, path: &str) -> Option<Vec<u8>> {
        match self {
            Self::Pack { files, .. } => Self::paths(path)
                .iter()
                .find_map(|path| files.get(&path.to_ascii_lowercase()).cloned()),
            Self::Indexed {
                pack,
                path: archive,
            } => Self::paths(path).iter().find_map(|path| {
                match pack.read(&path.to_ascii_lowercase()) {
                    Ok(bytes) => bytes,
                    Err(error) => {
                        eprintln!("{}: {error}", archive.display());
                        None
                    }
                }
            }),
            Self::Folder(folder) => std::fs::read(Self::folder_file(folder, path)?).ok(),
            Self::Overlay(sources) => sources.iter().find_map(|source| source.read(path)),
        }
    }

    pub fn exists(&self, path: &str) -> bool {
        match self {
            Self::Pack { files, .. } => Self::paths(path)
                .iter()
                .any(|path| files.contains_key(&path.to_ascii_lowercase())),
            Self::Indexed { pack, .. } => Self::paths(path)
                .iter()
                .any(|path| pack.contains(&path.to_ascii_lowercase())),
            Self::Folder(folder) => Self::folder_file(folder, path).is_some(),
            Self::Overlay(sources) => sources.iter().any(|source| source.exists(path)),
        }
    }

    /// The path of the smallest generated copy of a texture (`name_512.png`, `name_1024.png`,
    /// `name_2048.png`, from `ffe-tools texture-tiers`) that is still at least `wanted` pixels
    /// on its longest edge, or `path` itself when there is none. The copy is a shrunk version of
    /// the file, so using it for a map that is going to be `wanted` pixels or less loses nothing
    /// and spares decoding and shrinking the full file.
    pub fn smallest_copy(&self, path: &str, wanted: u32) -> String {
        let (stem, _) = path.rsplit_once('.').unwrap_or((path, ""));
        [512, 1024, 2048]
            .into_iter()
            .filter(|&tier| tier >= wanted)
            .map(|tier| format!("{stem}_{tier}.png"))
            .find(|copy| self.exists(copy))
            .unwrap_or_else(|| path.to_owned())
    }

    /// When the file last changed: a folder's file's time; a pack's files never change.
    pub fn stamp(&self, path: &str) -> Option<SystemTime> {
        match self {
            Self::Pack { .. } | Self::Indexed { .. } => {
                self.exists(path).then_some(SystemTime::UNIX_EPOCH)
            }
            Self::Folder(folder) => std::fs::metadata(Self::folder_file(folder, path)?)
                .and_then(|meta| meta.modified())
                .ok(),
            Self::Overlay(sources) => sources
                .iter()
                .find(|source| source.exists(path))
                .and_then(|source| source.stamp(path)),
        }
    }

    /// A short name of where a file is read from, for on-screen notes: the
    /// folder's own name (the reference copies are `assets/ffed3d`), or the
    /// packed file's.
    pub fn origin(&self, path: &str) -> Option<String> {
        match self {
            Self::Pack { path: pack, .. } | Self::Indexed { path: pack, .. } => {
                self.exists(path).then(|| {
                    pack.file_name().map_or_else(
                        || "asset.bin".to_owned(),
                        |name| name.to_string_lossy().into_owned(),
                    )
                })
            }
            Self::Folder(folder) => Self::folder_file(folder, path).map(|_| {
                let name = folder
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let parent = folder
                    .parent()
                    .and_then(Path::file_name)
                    .map(|name| name.to_string_lossy().into_owned());
                match (parent.as_deref(), name.as_str()) {
                    (Some("assets"), "ffed3d") => "assets/ffed3d".to_owned(),
                    _ => name,
                }
            }),
            Self::Overlay(sources) => sources.iter().find_map(|source| source.origin(path)),
        }
    }

    /// The file as the log names it.
    pub fn describe(&self, path: &str) -> String {
        match self {
            Self::Pack { path: pack, .. } | Self::Indexed { path: pack, .. } => {
                format!("{}:{path}", pack.display())
            }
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

fn model_slot(path: &str) -> Option<u32> {
    path.strip_prefix("models/")
        .or_else(|| path.strip_prefix("ffed3d/"))?
        .strip_suffix("/model.x")?
        .parse()
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_dashboard_folder_comes_before_the_other_panel_sheets() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let path = "Textures/panelicons/panel.png";
        std::fs::create_dir_all(root.join("Textures/panelicons")).unwrap();
        std::fs::write(root.join(path), b"older").unwrap();
        let source = ArtSource::Folder(root.to_path_buf());
        assert_eq!(source.read(path), Some(b"older".to_vec()));
        std::fs::create_dir_all(root.join("Dashboard/console")).unwrap();
        std::fs::write(root.join("Dashboard/console/panel.png"), b"mine").unwrap();
        assert_eq!(source.read(path), Some(b"mine".to_vec()));
    }

    #[test]
    fn the_shipped_pack_loads_beside_the_program_under_the_owners_art() {
        let root = tempfile::tempdir().unwrap();
        let program = tempfile::tempdir().unwrap();
        let shipped = BTreeMap::from([
            ("Cities/style-1.bin".to_owned(), b"shipped one".to_vec()),
            ("Cities/style-2.bin".to_owned(), b"shipped two".to_vec()),
        ]);
        let (bytes, _) = ffe_content::art_pack::pack(shipped).unwrap();
        std::fs::write(program.path().join("asset.bin"), bytes).unwrap();
        // A player has no art of their own: the shipped models are enough.
        let (source, line) = ArtSource::beside(root.path(), Some(program.path()));
        let source = source.expect("the shipped pack");
        assert_eq!(
            source.read("cities/STYLE-1.bin"),
            Some(b"shipped one".to_vec())
        );
        assert!(line.contains("asset.bin"), "{line}");
        // The owner's own files still win.
        std::fs::create_dir_all(root.path().join("assets/Cities")).unwrap();
        std::fs::write(root.path().join("assets/Cities/style-1.bin"), b"mine").unwrap();
        let (source, _) = ArtSource::beside(root.path(), Some(program.path()));
        let source = source.unwrap();
        assert_eq!(source.read("Cities/style-1.bin"), Some(b"mine".to_vec()));
        assert_eq!(
            source.read("Cities/style-2.bin"),
            Some(b"shipped two".to_vec())
        );
    }

    #[test]
    fn editable_art_and_ffed3d_reference_folders_are_read_directly() {
        let dir = tempfile::tempdir().unwrap();
        let textures = dir.path().join("assets/Textures");
        std::fs::create_dir_all(&textures).unwrap();
        std::fs::write(textures.join("a.png"), b"editable").unwrap();
        let references = dir.path().join("assets/ffed3d/Textures");
        std::fs::create_dir_all(&references).unwrap();
        std::fs::write(references.join("a.png"), b"reference").unwrap();
        std::fs::write(references.join("c.png"), b"c").unwrap();
        std::fs::write(dir.path().join("assets/Textures/b.png"), b"b").unwrap();
        let source = ArtSource::open(dir.path()).0.unwrap();
        assert_eq!(source.read("Textures/a.png"), Some(b"editable".to_vec()));
        assert_eq!(source.read("Textures/b.png"), Some(b"b".to_vec()));
        assert_eq!(source.read("Textures/c.png"), Some(b"c".to_vec()));
        // Each file says which layer supplied it.
        assert_eq!(source.origin("Textures/a.png").as_deref(), Some("assets"));
        assert_eq!(
            source.origin("Textures/c.png").as_deref(),
            Some("assets/ffed3d")
        );
        assert_eq!(source.origin("Textures/missing.png"), None);
    }

    #[test]
    fn a_folder_reads_names_in_any_case() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("assets/Textures/cabins")).unwrap();
        std::fs::write(dir.path().join("assets/Textures/cabins/CABIN0.png"), b"x").unwrap();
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
        std::fs::create_dir_all(assets.join("Textures/ffed3d")).unwrap();
        // A tiny real PNG header is enough for the pack.
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        png.extend(2u32.to_be_bytes());
        png.extend(2u32.to_be_bytes());
        png.extend([8, 2, 0, 0, 0]);
        std::fs::write(assets.join("Textures/ffed3d/tex450.png"), &png).unwrap();
        let (bytes, _) = ffe_content::art_pack::build_pack(&assets).unwrap();
        std::fs::write(dir.path().join("asset.bin"), bytes).unwrap();
        // The folder changes after packing: the pack is what is read.
        std::fs::remove_file(assets.join("Textures/ffed3d/tex450.png")).unwrap();
        std::fs::remove_dir(assets.join("Textures/ffed3d")).unwrap();
        std::fs::remove_dir(assets.join("Textures")).unwrap();
        std::fs::remove_dir(&assets).unwrap();
        let (source, line) = ArtSource::open(dir.path());
        let source = source.unwrap();
        assert!(matches!(source, ArtSource::Indexed { .. }), "{line}");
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
            path: dir.path().join("asset.bin"),
            files: Arc::new(BTreeMap::from([
                (
                    "textures/panelicons/navigatepanel.png".to_owned(),
                    b"stale sheet".to_vec(),
                ),
                ("models/20/skin.png".to_owned(), b"original skin".to_vec()),
            ])),
        };
        std::fs::write(dir.path().join("asset.bin"), b"stale or invalid pack").unwrap();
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
        std::fs::write(dir.path().join("asset.bin"), bytes).unwrap();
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
