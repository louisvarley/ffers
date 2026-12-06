//! The bought modular base pieces, placed on settlement lots.
use ffe_render::{MeshVertex, StaticMesh};
use std::sync::Arc;

pub struct CityModels {
    near: Palette,
    distant: Option<Palette>,
}

struct Palette {
    meshes: Vec<Arc<StaticMesh>>,
}

impl CityModels {
    pub fn load(art: &crate::art_source::ArtSource) -> Option<Self> {
        let load = |path: &str| {
            let data = art.read(path)?;
            let palette = Self::decode(&data);
            match &palette {
                Some(models) => {
                    eprintln!("Living planets: {} models in {path}", models.meshes.len())
                }
                None => eprintln!("Living planets: could not read {path}"),
            }
            palette
        };
        Some(Self {
            near: load("Cities/pieces.bin")?,
            distant: load("Cities/pieces-distant.bin"),
        })
    }

    fn decode(data: &[u8]) -> Option<Palette> {
        let mut data = data.strip_prefix(b"FFECITY3")?;
        fn word(data: &mut &[u8]) -> Option<[u8; 4]> {
            let (head, tail) = data.split_first_chunk()?;
            *data = tail;
            Some(*head)
        }
        let count = u32::from_le_bytes(word(&mut data)?);
        if !(1..=64).contains(&count) {
            return None;
        }
        let mut models = Vec::new();
        for _ in 0..count {
            let count = u32::from_le_bytes(word(&mut data)?) as usize;
            let aspect = f32::from_le_bytes(word(&mut data)?);
            if !(1..=12_000).contains(&count)
                || !(0.05..=30.0).contains(&aspect)
                || data.len() < 63 * count
            {
                return None;
            }
            let mut vertices = Vec::with_capacity(count * 3);
            let mut low = [f32::INFINITY; 3];
            let mut high = [f32::NEG_INFINITY; 3];
            for _ in 0..count {
                let mut points = [[0.0; 3]; 3];
                for point in &mut points {
                    for (axis, value) in point.iter_mut().enumerate() {
                        *value = f32::from_le_bytes(word(&mut data)?);
                        if !value.is_finite() || value.abs() > 16.0 {
                            return None;
                        }
                        low[axis] = low[axis].min(*value);
                        high[axis] = high[axis].max(*value);
                    }
                }
                let mut uvs = [[0.0; 2]; 3];
                for value in uvs.iter_mut().flatten() {
                    *value = f32::from_le_bytes(word(&mut data)?);
                    if !value.is_finite() || value.abs() > 1_024.0 {
                        return None;
                    }
                }
                let (rgb, rest) = data.split_first_chunk::<3>()?;
                data = rest;
                let colour = [
                    f32::from(rgb[0]) / 255.0,
                    f32::from(rgb[1]) / 255.0,
                    f32::from(rgb[2]) / 255.0,
                    1.0,
                ];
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
                vertices.extend(
                    points
                        .into_iter()
                        .zip(uvs)
                        .map(|(position, uv)| MeshVertex {
                            position,
                            normal: normal.map(|v| v / length),
                            colour,
                            landscape: ffe_render::CITY_FACADE,
                            uv,
                            canopy: 0.0,
                            terrain_y: 0.0,
                            relief: [0.0; 3],
                        }),
                );
            }
            if vertices.is_empty() || (0..3).any(|k| high[k] <= low[k]) {
                return None;
            }
            models.push(Arc::new(StaticMesh {
                vertices,
                bounds: [low, high],
            }));
        }
        data.is_empty().then_some(Palette { meshes: models })
    }

    /// The piece for a lot, and the map slot of its facade. `key` picks it, so a
    /// lot always has the same one.
    pub(crate) fn mesh(&self, key: u64, detailed: bool) -> Option<(Arc<StaticMesh>, u32)> {
        let hash = key.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 32;
        let index = hash as usize % self.near.meshes.len().max(1);
        let mesh = self
            .distant
            .as_ref()
            .filter(|_| !detailed)
            .and_then(|lod| lod.meshes.get(index))
            .or_else(|| self.near.meshes.get(index))?;
        Some((mesh.clone(), index as u32 + 1))
    }
}

/// The facade texture a mesh's `map` slot names: each piece has its own, baked
/// from the full-detail model. Slot 0 (and a missing file) is plain white.
pub(crate) fn city_texture(
    slot: u32,
    art: Option<&crate::art_source::ArtSource>,
) -> ffe_render::ColourMap {
    if slot >= crate::modern_props::PROP_SLOT {
        return crate::modern_props::texture(slot, art);
    }
    if slot >= crate::modern_floor::FLOOR_SLOT {
        return crate::modern_floor::texture(slot);
    }
    let facade = slot.checked_sub(1).and_then(|index| {
        let png = art?.read(&format!("Cities/piece-{index:02}.png"))?;
        crate::ffed3d::decode_png(&png).ok()
    });
    let (width, height, rgba) = facade.unwrap_or((1, 1, vec![255; 4]));
    ffe_render::ColourMap {
        id: (17 << 40) | u64::from(slot),
        width,
        height,
        rgba: rgba.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One piece of one triangle.
    fn baked() -> Vec<u8> {
        let mut bytes = b"FFECITY3".to_vec();
        bytes.extend(1_u32.to_le_bytes());
        bytes.extend(1_u32.to_le_bytes());
        bytes.extend(1.0_f32.to_le_bytes());
        for value in [0.0_f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 1.0] {
            bytes.extend(value.to_le_bytes());
        }
        for value in [0.25_f32; 6] {
            bytes.extend(value.to_le_bytes());
        }
        bytes.extend([255; 3]);
        bytes
    }

    #[test]
    fn a_baked_piece_loads_and_a_lot_keeps_its_choice() {
        let models = CityModels {
            near: CityModels::decode(&baked()).unwrap(),
            distant: None,
        };
        let (mesh, map) = models.mesh(42, false).unwrap();
        assert_eq!(map, 1);
        assert_eq!(mesh.vertices[0].uv, [0.25; 2]);
        assert!(Arc::ptr_eq(&mesh, &models.mesh(42, true).unwrap().0));
        assert!(CityModels::decode(b"FFECITY1").is_none());
        assert_eq!(city_texture(0, None).rgba.as_ref(), &[255; 4]);
    }

    #[test]
    #[ignore = "Needs the locally baked base pieces"]
    fn the_baked_base_pieces_load_with_their_facades() {
        let art = crate::art_source::ArtSource::Folder(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets"),
        );
        let models = CityModels::load(&art).unwrap();
        assert_eq!(models.near.meshes.len(), 10);
        for key in 0..64 {
            let (_, map) = models.mesh(key, true).unwrap();
            let facade = city_texture(map, Some(&art));
            assert_eq!([facade.width, facade.height], [512; 2]);
        }
    }
}
