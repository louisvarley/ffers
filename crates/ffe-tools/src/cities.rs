//! `cities.bin`: the baked city models a release ships beside the game. It holds
//! only what the game draws, converted: the baked meshes, each piece's facade
//! texture, and the baked vehicle, drone and street models with their textures.
//! The bought source files never go in it.

use ffe_content::art_pack;
use std::collections::BTreeMap;
use std::path::Path;

/// The baked meshes under `assets`, each with its distant version: the modular
/// base pieces, the only bought models the game draws.
const MESHES: [&str; 2] = ["Cities/pieces.bin", "Cities/pieces-distant.bin"];
/// The vehicle, drone and street models (`tools/bake-props.py`), when baked.
const PROPS: &str = "Cities/props.bin";

/// How many textures a baked prop file names.
fn prop_textures(baked: &[u8]) -> Option<usize> {
    let mut data = baked.strip_prefix(b"FFEPROP1")?;
    let (count, rest) = data.split_first_chunk()?;
    data = rest;
    let mut textures = 0;
    for _ in 0..u32::from_le_bytes(*count).min(256) {
        let (&length, rest) = data.split_first()?;
        data = rest.get(usize::from(length)..)?;
        let mut words = [0; 3];
        for word in &mut words {
            let (bytes, rest) = data.split_first_chunk()?;
            *word = u32::from_le_bytes(*bytes) as usize;
            data = rest;
        }
        let [first, variants, triangles] = words;
        if first > 0 {
            textures = textures.max(first.checked_add(variants)? - 1);
        }
        data = data.get(triangles.checked_mul(96)?..)?;
    }
    (data.is_empty() && textures <= 64).then_some(textures)
}

/// How many pieces a baked mesh file holds.
fn pieces(baked: &[u8]) -> Option<usize> {
    let count = baked.strip_prefix(b"FFECITY3")?.first_chunk()?;
    Some(u32::from_le_bytes(*count) as usize).filter(|count| (1..=64).contains(count))
}

/// Write `out` from the baked files in `assets`; says what went in. Only the
/// pieces the game draws go in: the baked meshes and one facade each, however
/// many other files lie beside them.
pub fn pack_cities(assets: &Path, out: &Path) -> Result<String, String> {
    let read = |path: &str| {
        std::fs::read(assets.join(path)).map_err(|error| {
            let baker = if path.starts_with("Cities/prop") {
                "python -I tools/bake-props.py"
            } else {
                "node tools/bake-city-packs.cjs"
            };
            format!(
                "{}: {error} (run {baker} first)",
                assets.join(path).display()
            )
        })
    };
    let mut files = BTreeMap::new();
    for path in MESHES {
        files.insert(path.to_owned(), read(path)?);
    }
    let count = pieces(&files[MESHES[0]]).ok_or_else(|| {
        format!(
            "{}: not a baked mesh file",
            assets.join(MESHES[0]).display()
        )
    })?;
    for index in 0..count {
        let path = format!("Cities/piece-{index:02}.png");
        let bytes = read(&path)?;
        files.insert(path, bytes);
    }
    if assets.join(PROPS).is_file() {
        let props = read(PROPS)?;
        let textures = prop_textures(&props)
            .ok_or_else(|| format!("{}: not a baked prop file", assets.join(PROPS).display()))?;
        files.insert(PROPS.to_owned(), props);
        for index in 0..textures {
            let path = format!("Cities/prop-{index:02}.png");
            let bytes = read(&path)?;
            files.insert(path, bytes);
        }
    }
    let (bytes, manifest) = art_pack::pack(files)?;
    std::fs::write(out, &bytes).map_err(|error| format!("{}: {error}", out.display()))?;
    Ok(format!(
        "{}: {} files, {} bytes",
        out.display(),
        manifest.files.len(),
        bytes.len()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pack_holds_the_meshes_and_their_facades_only() {
        let assets = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(assets.path().join("Cities")).unwrap();
        let mut baked = b"FFECITY3".to_vec();
        baked.extend(2_u32.to_le_bytes());
        for path in MESHES {
            std::fs::write(assets.path().join(path), &baked).unwrap();
        }
        let out = assets.path().join("cities.bin");
        let write =
            |name: &str| std::fs::write(assets.path().join("Cities").join(name), b"baked").unwrap();
        write("piece-00.png");
        assert!(pack_cities(assets.path(), &out).is_err());
        // A facade left over from an older bake, and other files, stay out.
        for name in ["piece-01.png", "piece-02.png", "style-2.bin", "source.fbx"] {
            write(name);
        }
        pack_cities(assets.path(), &out).unwrap();
        let pack = art_pack::read_pack(&std::fs::read(out).unwrap()).unwrap();
        assert_eq!(pack.files.len(), MESHES.len() + 2);
        assert!(pack.files.contains_key("Cities/piece-01.png"));
        assert!(!pack.files.contains_key("Cities/piece-02.png"));

        // Baked props go in with exactly the textures they name.
        let mut props = b"FFEPROP1".to_vec();
        props.extend(1_u32.to_le_bytes());
        props.push(3);
        props.extend(b"car");
        for word in [1_u32, 2, 1] {
            props.extend(word.to_le_bytes());
        }
        props.extend([0; 96]);
        std::fs::write(assets.path().join(PROPS), &props).unwrap();
        write("prop-00.png");
        let out = assets.path().join("cities.bin");
        assert!(pack_cities(assets.path(), &out).is_err());
        write("prop-01.png");
        write("prop-02.png");
        pack_cities(assets.path(), &out).unwrap();
        let pack = art_pack::read_pack(&std::fs::read(out).unwrap()).unwrap();
        assert!(pack.files.contains_key(PROPS));
        assert!(pack.files.contains_key("Cities/prop-01.png"));
        assert!(!pack.files.contains_key("Cities/prop-02.png"));
    }
}
