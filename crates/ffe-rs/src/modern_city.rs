//! The bought modular base pieces, placed on settlement lots.
use ffe_content::model_art::BuildingArt;
use ffe_render::{MeshVertex, StaticMesh};

const ORIGINAL_FACADE_SLOT: u32 = 65;
use std::sync::Arc;

pub struct CityModels {
    meshes: Vec<Arc<StaticMesh>>,
}

impl CityModels {
    pub fn load(art: &crate::art_source::ArtSource) -> Option<Self> {
        Self::load_with(art, true)
    }

    /// As [`CityModels::load`]; `occlusion` shades each piece where its own shape and the ground
    /// shut out the sky (`ffe_rs::quality::Quality::occlusion`), worked out once here.
    pub fn load_with(art: &crate::art_source::ArtSource, occlusion: bool) -> Option<Self> {
        let bytes = art.read(BuildingArt::MANIFEST)?;
        Self::load_originals(art, &bytes, occlusion)
            .inspect_err(|error| eprintln!("{}: {error}", BuildingArt::MANIFEST))
            .ok()
    }

    fn load_originals(
        art: &crate::art_source::ArtSource,
        bytes: &[u8],
        occlusion: bool,
    ) -> Result<Self, String> {
        let kit = BuildingArt::read(bytes)?;
        for path in kit.dependencies() {
            if !art.exists(&path) {
                return Err(format!("missing {path}"));
            }
        }
        let meshes = kit
            .pieces
            .iter()
            .map(|piece| {
                let path = format!("{}/{piece}/model.obj", BuildingArt::ROOT);
                let mesh = art
                    .read(&path)
                    .and_then(|bytes| original_mesh(&bytes, occlusion));
                mesh.map(Arc::new).ok_or_else(|| format!("invalid {path}"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self { meshes })
    }

    /// The piece for a lot, and the map slot of its facade. `key` picks it, so a
    /// lot always has the same one.
    pub fn mesh(&self, key: u64, _detailed: bool) -> Option<(Arc<StaticMesh>, u32)> {
        let hash = key.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 32;
        let index = hash as usize % self.meshes.len().max(1);
        Some((self.meshes.get(index)?.clone(), ORIGINAL_FACADE_SLOT))
    }
}

fn original_mesh(bytes: &[u8], occlusion: bool) -> Option<StaticMesh> {
    fn vector<const N: usize>(mut fields: std::str::SplitWhitespace<'_>) -> Option<[f32; N]> {
        let mut out = [0.0; N];
        for value in &mut out {
            *value = fields.next()?.parse::<f32>().ok()?;
            if !value.is_finite() {
                return None;
            }
        }
        Some(out)
    }
    let mut positions = Vec::new();
    let mut coords = Vec::new();
    let mut vertices = Vec::new();
    let mut low = [f32::INFINITY; 3];
    let mut high = [f32::NEG_INFINITY; 3];
    for line in std::str::from_utf8(bytes).ok()?.lines() {
        let mut fields = line.split_whitespace();
        match fields.next() {
            Some("v") => positions.push(vector::<3>(fields)?),
            Some("vt") => coords.push(vector::<2>(fields)?),
            Some("f") => {
                let mut points = [[0.0; 3]; 3];
                let mut uvs = [[0.0; 2]; 3];
                for (point, uv) in points.iter_mut().zip(&mut uvs) {
                    let mut index = fields.next()?.split('/');
                    let pos = index.next()?.parse::<usize>().ok()?.checked_sub(1)?;
                    let tex = index.next()?.parse::<usize>().ok()?.checked_sub(1)?;
                    *point = *positions.get(pos)?;
                    let [u, v] = *coords.get(tex)?;
                    *uv = [u, 1.0 - v];
                }
                if fields.next().is_some() {
                    return None;
                }
                let a: [f32; 3] = std::array::from_fn(|k| points[1][k] - points[0][k]);
                let b: [f32; 3] = std::array::from_fn(|k| points[2][k] - points[0][k]);
                let normal = [
                    a[1] * b[2] - a[2] * b[1],
                    a[2] * b[0] - a[0] * b[2],
                    a[0] * b[1] - a[1] * b[0],
                ];
                let length = normal.iter().map(|v| v * v).sum::<f32>().sqrt();
                if length <= 1.0e-8 {
                    continue;
                }
                for (position, uv) in points.into_iter().zip(uvs) {
                    for k in 0..3 {
                        low[k] = low[k].min(position[k]);
                        high[k] = high[k].max(position[k]);
                    }
                    vertices.push(MeshVertex {
                        position,
                        normal: normal.map(|v| v / length),
                        colour: [1.0; 4],
                        landscape: ffe_render::CITY_FACADE,
                        uv,
                        canopy: 0.0,
                        terrain_y: 0.0,
                        relief: [0.0; 3],
                    });
                }
            }
            _ => {}
        }
    }
    if vertices.is_empty() || (0..3).any(|k| high[k] <= low[k]) {
        return None;
    }
    let height = high[1] - low[1];
    let centre = [(low[0] + high[0]) * 0.5, low[1], (low[2] + high[2]) * 0.5];
    let normalize = |point: [f32; 3]| std::array::from_fn(|k| (point[k] - centre[k]) / height);
    let bounds = [normalize(low), normalize(high)];
    for vertex in &mut vertices {
        vertex.position = normalize(vertex.position);
    }
    if occlusion {
        crate::modern_occlusion::bake(&mut vertices, bounds, 0.3);
    }
    Some(StaticMesh { vertices, bounds })
}

/// The original facade texture, or plain white for untextured pieces.
pub fn city_texture(
    slot: u32,
    art: Option<&crate::art_source::ArtSource>,
) -> ffe_render::ColourMap {
    if slot >= crate::modern_props::PROP_SLOT {
        return crate::modern_props::texture(slot, art);
    }
    if slot >= crate::modern_floor::FLOOR_SLOT {
        return crate::modern_floor::texture(slot);
    }
    let facade = art
        .filter(|_| slot == ORIGINAL_FACADE_SLOT)
        .and_then(original_facade);
    let (width, height, rgba) = facade.unwrap_or((1, 1, vec![255; 4]));
    ffe_render::ColourMap {
        id: (17 << 40) | u64::from(slot),
        width,
        height,
        rgba: rgba.into(),
    }
}

fn original_facade(art: &crate::art_source::ArtSource) -> Option<(u32, u32, Vec<u8>)> {
    let kit = BuildingArt::read(&art.read(BuildingArt::MANIFEST)?).ok()?;
    let decode =
        |map| crate::ffed3d::decode_png(&art.read(&format!("{}/{map}", BuildingArt::ROOT))?).ok();
    let (width, height, mut rgba) = decode(&kit.albedo)?;
    if let Some((light_width, light_height, lights)) = decode(&kit.emissive) {
        if (width, height) == (light_width, light_height) {
            for (colour, light) in rgba.chunks_exact_mut(4).zip(lights.chunks_exact(4)) {
                for k in 0..3 {
                    colour[k] = colour[k].max(light[k]);
                }
            }
        }
    }
    Some((width, height, rgba))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "Requires the local modular city source export"]
    fn original_set_loads_without_a_city_bin() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
        let art = std::env::var_os("FFERS_TEST_CITY_ASSET_BIN").map_or_else(
            || crate::art_source::ArtSource::Folder(root),
            |path| {
                let path = std::path::PathBuf::from(path);
                let pack = Arc::new(ffe_content::art_pack::IndexedPack::open(&path).unwrap());
                crate::art_source::ArtSource::Indexed { path, pack }
            },
        );
        let bytes = art.read(BuildingArt::MANIFEST).unwrap();
        let expected = BuildingArt::read(&bytes).unwrap().pieces.len();
        let models = CityModels::load_with(&art, false).unwrap();
        assert_eq!(models.meshes.len(), expected);
        assert_eq!(models.mesh(0, false).unwrap().1, ORIGINAL_FACADE_SLOT);
        assert!(Arc::ptr_eq(
            &models.mesh(0, false).unwrap().0,
            &models.mesh(0, true).unwrap().0
        ));
        let texture = city_texture(ORIGINAL_FACADE_SLOT, Some(&art));
        assert!(texture.width > 1 && texture.height > 1);
    }

    #[test]
    #[ignore = "Needs the local modular city source export"]
    fn shading_dims_the_pieces_gently_and_unevenly() {
        let art = crate::art_source::ArtSource::Folder(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets"),
        );
        let plain = CityModels::load_with(&art, false).unwrap();
        let shaded = CityModels::load_with(&art, true).unwrap();
        for (a, b) in plain.meshes.iter().zip(&shaded.meshes) {
            let mean = |mesh: &StaticMesh| {
                mesh.vertices.iter().map(|v| v.colour[0]).sum::<f32>() / mesh.vertices.len() as f32
            };
            let lowest = b.vertices.iter().map(|v| v.colour[0]).fold(1.0, f32::min);
            let (before, after) = (mean(a), mean(b));
            eprintln!("piece: mean {before:.3} -> {after:.3}, darkest {lowest:.3}");
            // Never below the strength allows, dimmer on the whole, but not by much.
            assert!(after < before && after > before * 0.7, "{before} {after}");
            let spread = b.vertices.iter().map(|v| v.colour[0]).fold(0.0, f32::max)
                - b.vertices.iter().map(|v| v.colour[0]).fold(1.0, f32::min);
            assert!(spread > 0.05, "the shading should vary: {spread}");
        }
    }

    #[test]
    #[ignore = "Needs the local modular city source export"]
    fn the_original_pieces_share_their_facade() {
        let art = crate::art_source::ArtSource::Folder(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets"),
        );
        let models = CityModels::load(&art).unwrap();
        assert_eq!(models.meshes.len(), 10);
        for key in 0..64 {
            let (_, map) = models.mesh(key, true).unwrap();
            let facade = city_texture(map, Some(&art));
            assert!(facade.width > 1 && facade.height > 1);
        }
    }
}
