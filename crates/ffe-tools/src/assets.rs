//! `asset.bin`: project art packed from `assets`. Local FFED3D copies under
//! `assets/ffed3d` are compared with the sibling `ffed3d` install; unchanged
//! files are omitted and changed files are packed at FFED3D's original paths.
//! Numbered manifest directories keep their paths and package authored maps.

use ffe_content::art_pack;
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};

/// Files a release must not go out without.
const REQUIRED: [&str; 18] = [
    "Textures/cabins/CABIN0.png",
    "Sounds/hyperspace/drone.wav",
    "Sounds/alerts/claxon.wav",
    "Textures/interface/npc-targeting.png",
    "Textures/interface/npc-targeting-p.png",
    "Interiors/fixtures/door.png",
    "Interiors/materials/cast/colour.png",
    "Interiors/materials/cast/surface.png",
    "Interiors/materials/deck/colour.png",
    "Interiors/materials/deck/surface.png",
    "Interiors/fixtures/hazard.png",
    "Interiors/fixtures/lamp.png",
    "Interiors/materials/paint/colour.png",
    "Interiors/materials/paint/surface.png",
    "Interiors/materials/plate/colour.png",
    "Interiors/materials/plate/surface.png",
    "Interiors/materials/steel/colour.png",
    "Interiors/materials/steel/surface.png",
];

fn collect(
    folder: &Path,
    prefix: &str,
    files: &mut BTreeMap<String, PathBuf>,
    reference_files: &mut BTreeMap<String, PathBuf>,
) -> Result<(), String> {
    let failed = |error: std::io::Error| format!("{}: {error}", folder.display());
    for entry in std::fs::read_dir(folder).map_err(failed)? {
        let entry = entry.map_err(failed)?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = format!("{prefix}{name}");
        if entry.file_type().map_err(failed)?.is_dir() {
            if prefix.is_empty()
                && ["new", "upscaled", "found_assets"]
                    .iter()
                    .any(|local| name.eq_ignore_ascii_case(local))
            {
                continue;
            }
            if prefix.is_empty() && name.eq_ignore_ascii_case("ffed3d") {
                let reference = folder.parent().unwrap_or(folder).join("ffed3d");
                collect_ffed3d(&entry.path(), &reference, files, reference_files)?;
            } else if prefix == "Dashboard/"
                && name.to_ascii_lowercase().starts_with("glass-before-")
            {
                continue;
            } else {
                collect(&entry.path(), &format!("{path}/"), files, reference_files)?;
            }
        } else if !name.to_ascii_lowercase().ends_with(".md")
            && !(prefix.is_empty() && name.eq_ignore_ascii_case("done.txt"))
            && !(prefix.to_ascii_lowercase().starts_with("models/")
                && name.to_ascii_lowercase().ends_with(".dds"))
        {
            files.insert(path, entry.path());
        }
    }
    Ok(())
}

fn collect_ffed3d(
    folder: &Path,
    reference: &Path,
    files: &mut BTreeMap<String, PathBuf>,
    legacy: &mut BTreeMap<String, PathBuf>,
) -> Result<(), String> {
    for entry in
        std::fs::read_dir(folder).map_err(|error| format!("{}: {error}", folder.display()))?
    {
        let entry = entry.map_err(|error| error.to_string())?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = entry.path();
        if !entry
            .file_type()
            .map_err(|error| error.to_string())?
            .is_dir()
        {
            if name.to_ascii_lowercase().ends_with(".md") {
                continue;
            }
            return Err(format!(
                "{}: expected a model or reference directory",
                path.display()
            ));
        }
        if name.parse::<u32>().is_ok() {
            let manifest_path = path.join("model.toml");
            let read = |file: &Path| {
                std::fs::read(file).map_err(|error| format!("{}: {error}", file.display()))
            };
            let bytes = read(&manifest_path)?;
            let manifest = ffe_content::model_art::ModelArt::read(&bytes)
                .map_err(|error| format!("{}: {error}", manifest_path.display()))?;
            let prefix = format!("ffed3d/{name}");
            files.insert(format!("{prefix}/model.toml"), manifest_path);
            if let Some(mesh) = crate::find_child(&path, &manifest.mesh)? {
                let original = reference_mesh(reference, &name, &manifest.mesh)?;
                if changed_reference(&mesh, original.as_deref())? {
                    files.insert(format!("{prefix}/{}", manifest.mesh), mesh);
                }
            }
            for skin in manifest.skins.values() {
                for (tier, maps) in &skin.maps {
                    for map in maps.values() {
                        let full_path = path.join(map);
                        let mut header = [0; 24];
                        std::fs::File::open(&full_path)
                            .and_then(|mut file| file.read_exact(&mut header))
                            .map_err(|error| format!("{}: {error}", full_path.display()))?;
                        let [width, height] = art_pack::png_size(&header)
                            .ok_or_else(|| format!("{prefix}/{map}: expected a PNG"))?;
                        if ffe_content::model_art::texture_tier(width, height).to_string() != *tier
                        {
                            return Err(format!(
                                "{prefix}/{map}: {width}x{height} doesn't match tier {tier}"
                            ));
                        }
                        files.insert(format!("{prefix}/{map}"), full_path);
                    }
                }
            }
            if path.join("tris.ini").is_file() {
                files.insert(format!("{prefix}/tris.ini"), path.join("tris.ini"));
            }
        } else {
            if !reference.is_dir() {
                return Err(format!(
                    "{}: sibling FFED3D install is missing",
                    reference.display()
                ));
            }
            collect_changed_reference(&path, reference, &format!("{name}/"), legacy)?;
        }
    }
    Ok(())
}

fn reference_mesh(reference: &Path, slot: &str, mesh: &str) -> Result<Option<PathBuf>, String> {
    let mut directory = reference.to_path_buf();
    for part in ["Models", slot, mesh] {
        if !directory.is_dir() {
            return Ok(None);
        }
        let Some(child) = crate::find_child(&directory, part)? else {
            return Ok(None);
        };
        directory = child;
    }
    Ok(Some(directory))
}

fn changed_reference(source: &Path, reference: Option<&Path>) -> Result<bool, String> {
    let bytes = std::fs::read(source).map_err(|error| crate::contextual_error(source, error))?;
    Ok(!reference
        .and_then(|path| std::fs::read(path).ok())
        .is_some_and(|original| original == bytes))
}

fn collect_changed_reference(
    source: &Path,
    reference: &Path,
    prefix: &str,
    files: &mut BTreeMap<String, PathBuf>,
) -> Result<(), String> {
    let failed = |error: std::io::Error| format!("{}: {error}", source.display());
    for entry in std::fs::read_dir(source).map_err(failed)? {
        let entry = entry.map_err(failed)?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let relative = format!("{prefix}{name}");
        if entry.file_type().map_err(failed)?.is_dir() {
            collect_changed_reference(&entry.path(), reference, &format!("{relative}/"), files)?;
        } else if !name.to_ascii_lowercase().ends_with(".md") {
            let original = reference.join(&relative);
            if changed_reference(&entry.path(), Some(&original))? {
                files.insert(relative.replace('\\', "/"), entry.path());
            }
        }
    }
    Ok(())
}

/// Write `out` from every file under `folder` but the Markdown; says what went in.
pub fn pack_assets(folder: &Path, out: &Path) -> Result<String, String> {
    let mut files = BTreeMap::new();
    let mut reference_files = BTreeMap::new();
    collect(folder, "", &mut files, &mut reference_files)?;
    for (path, file) in files
        .iter()
        .filter(|(path, _)| path.starts_with("Props/") || path.starts_with("Cargo/"))
    {
        let Some(directory) = path.strip_suffix("/model.toml") else {
            continue;
        };
        let bytes = std::fs::read(file).map_err(|error| format!("{path}: {error}"))?;
        let model = ffe_content::model_art::ObjectArt::read(&bytes)
            .map_err(|error| format!("{path}: {error}"))?;
        for mesh in [model.runtime_mesh.as_ref(), model.low_mesh.as_ref()]
            .into_iter()
            .flatten()
        {
            let mesh = format!("{directory}/{mesh}");
            if !files.contains_key(&mesh) {
                return Err(format!("{path}: missing {mesh}"));
            }
        }
        let source = model
            .library
            .as_ref()
            .map(|name| format!("Props/_sources/{name}"));
        let source = source.as_deref().unwrap_or(directory);
        for dependency in model.dependencies() {
            let shared = format!("{source}/{dependency}");
            if !files.contains_key(&shared)
                && (dependency != model.mesh
                    || !files.contains_key(&format!("{directory}/{dependency}")))
            {
                return Err(format!("{path}: missing {shared}"));
            }
        }
    }
    for (path, file) in files
        .iter()
        .filter(|(path, _)| path.starts_with("Scenery/"))
    {
        let Some(directory) = path.strip_suffix("/model.toml") else {
            continue;
        };
        let bytes = std::fs::read(file).map_err(|error| format!("{path}: {error}"))?;
        let model = ffe_content::model_art::ModelArt::read(&bytes)
            .map_err(|error| format!("{path}: {error}"))?;
        let mesh = format!("{directory}/{}", model.mesh);
        if !files.contains_key(&mesh) {
            return Err(format!("{path}: missing {mesh}"));
        }
    }
    let migrated: Vec<String> = files
        .keys()
        .filter_map(|path| {
            let slot = path.strip_prefix("ffed3d/")?.strip_suffix("/model.toml")?;
            Some(format!("models/{slot}/"))
        })
        .collect();
    files.retain(|path, _| {
        !migrated
            .iter()
            .any(|prefix| path.to_ascii_lowercase().starts_with(prefix))
    });
    let mut packed_paths: std::collections::BTreeSet<_> =
        files.keys().map(|path| path.to_ascii_lowercase()).collect();
    for (path, bytes) in reference_files {
        if migrated
            .iter()
            .any(|prefix| path.to_ascii_lowercase().starts_with(prefix))
        {
            continue;
        }
        if packed_paths.insert(path.to_ascii_lowercase()) {
            files.insert(path, bytes);
        }
    }
    use ffe_content::model_art::BuildingArt;
    if let Some(path) = files.get(BuildingArt::MANIFEST) {
        let manifest =
            std::fs::read(path).map_err(|error| format!("{}: {error}", path.display()))?;
        let kit =
            BuildingArt::read(&manifest).map_err(|error| format!("{}: {error}", path.display()))?;
        if let Some(missing) = kit.dependencies().find(|path| !files.contains_key(path)) {
            return Err(format!("{}: missing {missing}", path.display()));
        };
    }
    files.retain(|path, _| {
        let path = path.to_ascii_lowercase();
        if let Some(path) = path.strip_prefix("cities/") {
            let legacy_mesh = path.ends_with(".bin")
                && (matches!(
                    path,
                    "props.bin"
                        | "cargo.bin"
                        | "buildings.bin"
                        | "pieces.bin"
                        | "pieces-distant.bin"
                ) || path.starts_with("style-"));
            let legacy_texture = path.ends_with(".png")
                && ["prop-", "cargo-", "piece-", "style-"]
                    .iter()
                    .any(|prefix| path.starts_with(prefix));
            return !legacy_mesh && !legacy_texture;
        }
        if let Some(path) = path.strip_prefix("interiors/") {
            return ![
                "box-b",
                "box-d",
                "cases",
                "door-clean",
                "door-heavy",
                "floor-panel",
                "screen-surround",
                "vent",
            ]
            .iter()
            .any(|name| {
                path == format!("{name}-colour.png") || path == format!("{name}-surface.png")
            });
        }
        true
    });
    if let Some(missing) = REQUIRED.iter().find(|path| !files.contains_key(**path)) {
        return Err(format!("{}: {missing} is missing", folder.display()));
    }
    let parent = out
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut temporary = tempfile::NamedTempFile::new_in(parent)
        .map_err(|error| format!("{}: {error}", parent.display()))?;
    let manifest = art_pack::pack_paths(&files, temporary.as_file_mut())?;
    let size = temporary
        .as_file()
        .metadata()
        .map_err(|error| error.to_string())?
        .len();
    temporary
        .persist(out)
        .map_err(|error| format!("{}: {error}", out.display()))?;
    Ok(format!(
        "{}: {} files, {} bytes",
        out.display(),
        manifest.files.len(),
        size
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_file_but_markdown_is_packed_and_a_missing_one_is_refused() {
        let folder = tempfile::tempdir().unwrap();
        let out = folder.path().join("out.bin");
        let source = folder.path().join("assets");
        std::fs::create_dir_all(source.join("Cities")).unwrap();
        std::fs::create_dir_all(source.join("Textures")).unwrap();
        std::fs::create_dir_all(source.join("Sounds/hyperspace")).unwrap();
        std::fs::write(source.join("README.md"), b"notes").unwrap();
        std::fs::write(source.join("Textures/extra.png"), b"extra").unwrap();
        assert!(pack_assets(&source, &out).is_err());
        for path in REQUIRED {
            let file = source.join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, b"x").unwrap();
        }
        pack_assets(&source, &out).unwrap();
        let pack = art_pack::read_pack(&std::fs::read(&out).unwrap()).unwrap();
        assert_eq!(pack.files.len(), REQUIRED.len() + 1);
        assert!(pack.files.contains_key("Textures/extra.png"));
        let prop = source.join("Props/tank");
        std::fs::create_dir_all(prop.join("lod")).unwrap();
        std::fs::write(
            prop.join("model.toml"),
            b"mesh = \"mesh.obj\"\nlow_mesh = \"lod/low.obj\"",
        )
        .unwrap();
        std::fs::write(prop.join("mesh.obj"), b"original").unwrap();
        std::fs::write(source.join("Cities/pieces.bin"), b"old bake").unwrap();
        assert!(pack_assets(&source, &out)
            .unwrap_err()
            .contains("lod/low.obj"));
        std::fs::write(prop.join("lod/low.obj"), b"distant").unwrap();
        pack_assets(&source, &out).unwrap();
        let pack = art_pack::IndexedPack::open(&out).unwrap();
        assert!(pack.contains("props/tank/lod/low.obj"));
        assert!(!pack.contains("cities/pieces.bin"));
    }
    #[test]
    fn manifest_ship_packs_local_mesh_and_declared_maps() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("ffed3d");
        let ship = folder.join("24");
        let map = "skins/skin/4096/albedo.png";
        std::fs::create_dir_all(ship.join(map).parent().unwrap()).unwrap();
        std::fs::write(ship.join("model.x"), b"local original").unwrap();
        std::fs::write(
            ship.join("model.toml"),
            format!("mesh = \"model.x\"\n[skins.skin.maps.\"4096\"]\nalbedo = \"{map}\"\n"),
        )
        .unwrap();
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        png.extend(3762u32.to_be_bytes());
        png.extend(3762u32.to_be_bytes());
        std::fs::write(ship.join(map), &png).unwrap();
        let mut files = BTreeMap::new();
        collect_ffed3d(
            &folder,
            &root.path().join("missing"),
            &mut files,
            &mut BTreeMap::new(),
        )
        .unwrap();
        assert_eq!(files.len(), 3);
        assert_eq!(
            std::fs::read(&files[&format!("ffed3d/24/{map}")]).unwrap(),
            png
        );
        let out = root.path().join("asset.bin");
        let mut output = std::fs::File::options()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&out)
            .unwrap();
        art_pack::pack_paths(&files, &mut output).unwrap();
        let index = art_pack::IndexedPack::open(&out).unwrap();
        assert_eq!(index.read(&format!("ffed3d/24/{map}")).unwrap(), Some(png));
        assert_eq!(
            index.read("ffed3d/24/model.x").unwrap().as_deref(),
            Some(b"local original".as_slice())
        );

        let reference = root.path().join("installed");
        let original = reference.join("MODELS/24");
        std::fs::create_dir_all(&original).unwrap();
        std::fs::write(original.join("Model.X"), b"local original").unwrap();
        files.clear();
        collect_ffed3d(&folder, &reference, &mut files, &mut BTreeMap::new()).unwrap();
        assert_eq!(files.len(), 2);
        assert!(!files.contains_key("ffed3d/24/model.x"));
    }
}
