//! Original folder-based models for station freight and fittings.

use crate::art_source::ArtSource;
use ffe_content::model_art::ObjectArt;
use ffe_render::ColourMap;
use std::sync::Arc;

/// The boxes and containers stacked in the bay and shown on the screens.
pub(crate) const CRATES: &[&str] = &[
    "crate-steel",
    "crate-bronze",
    "crate-blue",
    "container-white",
    "drum",
];
/// The doors a station may have.
pub(crate) const DOORS: &[&str] = &["door-a", "door-b", "door-c"];
/// The planted pots.
pub(crate) const PLANTS: &[&str] = &["plant-aloe-a", "plant-aloe-b"];

/// Marks these colour maps' ids.
const ID: u64 = 21 << 40;

pub(crate) use crate::object_mesh::Corner;

pub(crate) struct Model {
    name: String,
    /// The first of each material's two colour maps (colour, then relief and roughness).
    maps: Vec<usize>,
    pub faces: Vec<[Corner; 3]>,
    pub low: [f32; 3],
    pub high: [f32; 3],
}

impl Model {
    pub fn first_map(&self) -> usize {
        self.maps[0]
    }

    pub fn material_map(&self, corner: Corner) -> usize {
        self.maps[corner.material]
    }

    pub fn size(&self) -> [f32; 3] {
        std::array::from_fn(|k| self.high[k] - self.low[k])
    }
}

pub(crate) struct Cargo {
    models: Vec<Model>,
    pub maps: Vec<ColourMap>,
}

impl Cargo {
    pub fn get(&self, name: &str) -> Option<&Model> {
        self.models.iter().find(|model| model.name == name)
    }

    pub fn load(source: &ArtSource) -> Option<Result<Arc<Self>, String>> {
        let mut models = Vec::new();
        let mut maps = Vec::new();
        let mut names = std::collections::BTreeSet::new();
        source.object_folders("Cargo", &mut names);
        for name in names {
            let folder = format!("Cargo/{name}");
            let path = format!("{folder}/model.toml");
            let Some(manifest) = source.read(&path) else {
                continue;
            };
            let art = match ObjectArt::read(&manifest) {
                Ok(art) => art,
                Err(error) => return Some(Err(format!("{path}: {error}"))),
            };
            match load_original(source, &folder, &art, &name, maps.len()) {
                Ok((mut parts, material_maps)) => {
                    share_swatches(&mut parts, &mut maps, material_maps);
                    models.extend(parts);
                }
                Err(error) => return Some(Err(error)),
            }
        }
        (!models.is_empty()).then(|| Ok(Arc::new(Self { models, maps })))
    }

    /// The textures with the names the owner's replacements of them go by.
    #[cfg(test)]
    pub fn editable(&self) -> impl Iterator<Item = (String, &ColourMap)> {
        file_names(&self.models, self.maps.len())
            .into_iter()
            .zip(&self.maps)
    }
}

fn load_original(
    source: &ArtSource,
    folder: &str,
    art: &ObjectArt,
    name: &str,
    map: usize,
) -> Result<(Vec<Model>, Vec<ColourMap>), String> {
    let mesh_path = format!("{folder}/{}", art.mesh);
    let mesh = source
        .read(&mesh_path)
        .ok_or_else(|| format!("{mesh_path}: missing"))?;
    let diffuse = art
        .materials
        .as_ref()
        .and_then(|path| source.read(&format!("{folder}/{path}")))
        .map_or_else(Default::default, |bytes| {
            crate::object_mesh::diffuse(&bytes)
        });
    let mut materials = Vec::<String>::new();
    // A door's object names say which part each face belongs to.
    let door = name.starts_with("door-");
    let mut parts = Vec::<(String, usize)>::new();
    let mut taken = Vec::<usize>::new();
    let (faces, _, _) = crate::object_mesh::read(&mesh, |object, material| {
        if art.object.as_deref().is_some_and(|name| object != name)
            || (name == "board" && material.starts_with("Dekal"))
        {
            return None;
        }
        let key = if name == "board" { "Skin1" } else { material };
        let index = materials
            .iter()
            .position(|known| known == key)
            .unwrap_or_else(|| {
                materials.push(key.to_owned());
                materials.len() - 1
            });
        if door {
            let part = parts
                .iter()
                .position(|(known, _)| known == object)
                .unwrap_or_else(|| {
                    parts.push((object.to_owned(), parts.len()));
                    parts.len() - 1
                });
            taken.push(part);
        }
        Some(index)
    })
    .ok_or_else(|| format!("{mesh_path}: invalid OBJ"))?;
    let mut maps = Vec::new();
    for material in &materials {
        let colour = diffuse.get(material).copied().unwrap_or([145; 3]);
        let pos = map + maps.len();
        maps.extend(load_material(source, folder, art, material, colour, pos)?);
    }
    let model = |name: String, faces: Vec<[Corner; 3]>| {
        let mut low = [f32::INFINITY; 3];
        let mut high = [f32::NEG_INFINITY; 3];
        for corner in faces.iter().flatten() {
            for axis in 0..3 {
                low[axis] = low[axis].min(corner.at[axis]);
                high[axis] = high[axis].max(corner.at[axis]);
            }
        }
        Model {
            name,
            maps: (0..materials.len()).map(|index| map + index * 2).collect(),
            faces,
            low,
            high,
        }
    };
    if door {
        // `object_mesh::read` gives its triangles in the order it asked about their
        // polygons, and the importer writes triangles only.
        if taken.len() != faces.len() {
            return Err(format!("{mesh_path}: a door's mesh must be triangles"));
        }
        let models = parts
            .into_iter()
            .map(|(part, index)| {
                let own = faces
                    .iter()
                    .zip(&taken)
                    .filter(|(_, &at)| at == index)
                    .map(|(face, _)| *face)
                    .collect();
                model(format!("{name}-{part}"), own)
            })
            .collect();
        return Ok((models, maps));
    }
    Ok((vec![model(name.to_owned(), faces)], maps))
}

/// Add a model's maps to the cargo's, giving a plain swatch already held to it again:
/// the containers have dozens of materials between them and few colours.
fn share_swatches(parts: &mut [Model], maps: &mut Vec<ColourMap>, added: Vec<ColourMap>) {
    let first = maps.len();
    let mut place = Vec::with_capacity(added.len() / 2);
    let mut added = added.into_iter();
    while let (Some(colour), Some(surface)) = (added.next(), added.next()) {
        let plain = colour.width == 1 && surface.width == 1;
        let held = plain.then(|| {
            maps.chunks_exact(2).position(|pair| {
                pair[0].width == 1
                    && pair[1].width == 1
                    && pair[0].rgba == colour.rgba
                    && pair[1].rgba == surface.rgba
            })
        });
        place.push(match held.flatten() {
            Some(pair) => pair * 2,
            None => {
                let at = maps.len();
                maps.extend([colour, surface]);
                at
            }
        });
    }
    for model in parts {
        for at in &mut model.maps {
            *at = place[(*at - first) / 2];
        }
    }
}

/// Write into a surface map's alpha where it wears: above 128 on the edges its relief
/// turns outwards, below in the hollows its occlusion shades.
fn wear_mask(surface: &mut [u8], side: usize, occlusion: Option<&ColourMap>) {
    let shade = occlusion.map(|map| ffe_render::resample_rgba(map, side as u32));
    let relief: Vec<[f32; 2]> = surface
        .chunks_exact(4)
        .map(|p| [f32::from(p[0]) - 128.0, f32::from(p[1]) - 128.0])
        .collect();
    let reach = (side / 256).max(1);
    for y in 0..side {
        for x in 0..side {
            let at = |x: usize, y: usize| relief[y * side + x];
            // The relief leans apart across a raised edge.
            let across = at((x + reach) % side, y)[0] - at((x + side - reach) % side, y)[0];
            let down = at(x, (y + reach) % side)[1] - at(x, (y + side - reach) % side)[1];
            let edge = ((across + down - 14.0) / 90.0).clamp(0.0, 1.0);
            let hollow = shade
                .as_ref()
                .map_or(0.0, |map| 1.0 - f32::from(map[(y * side + x) * 4]) / 255.0);
            surface[(y * side + x) * 4 + 3] =
                (128.0 + 120.0 * edge - 100.0 * hollow.clamp(0.0, 1.0)) as u8;
        }
    }
}

fn load_material(
    source: &ArtSource,
    folder: &str,
    art: &ObjectArt,
    name: &str,
    swatch: [u8; 3],
    map: usize,
) -> Result<[ColourMap; 2], String> {
    let material = art.material_maps.get(name);
    let path_for = |role: &str| {
        material
            .and_then(|maps| maps.get(role))
            .or_else(|| {
                // The renderer holds these at 2048 at most, so a bigger one is never shown.
                ["2048", "1024", "512", "4096"]
                    .into_iter()
                    .find_map(|tier| art.texture_tiers.get(tier)?.get(role))
            })
            .or_else(|| art.maps.get(role))
    };
    let load = |name| -> Result<Option<ColourMap>, String> {
        let Some(map) = path_for(name) else {
            return Ok(None);
        };
        let path = source.smallest_copy(&format!("{folder}/{map}"), 2048);
        let bytes = source
            .read(&path)
            .ok_or_else(|| format!("{path}: missing"))?;
        let (width, height, rgba) = crate::object_mesh::decode_map(&path, &bytes)
            .map_err(|error| format!("{path}: {error}"))?;
        Ok(Some(ColourMap {
            id: 0,
            width,
            height,
            rgba: rgba.into(),
        }))
    };
    let mut occlusion = None;
    let (width, height, mut colour) = load("albedo")?.map_or_else(
        || (1, 1, vec![swatch[0], swatch[1], swatch[2], 255]),
        |map| (map.width, map.height, map.rgba.to_vec()),
    );
    if let Some(ao) = load("ao")? {
        let sampled = ffe_render::resample_rgba(&ao, width.max(height));
        for (y, row) in colour.chunks_exact_mut(width as usize * 4).enumerate() {
            for (x, pixel) in row.chunks_exact_mut(4).enumerate() {
                let side = width.max(height) as usize;
                let index = ((y * side / height as usize) * side + x * side / width as usize) * 4;
                let light = 0.45 + 0.55 * f32::from(sampled[index]) / 255.0;
                for channel in &mut pixel[..3] {
                    *channel = (f32::from(*channel) * light) as u8;
                }
            }
        }
        occlusion = Some(ao);
    }
    let directx = load("normal_directx")?;
    let flip_green = directx.is_none() && path_for("normal_opengl").is_some();
    let normal = if directx.is_some() {
        directx
    } else if flip_green {
        load("normal_opengl")?
    } else {
        load("normal")?
    };
    let roughness = load("roughness")?;
    let packed = load("metallic_smoothness")?;
    let side = [&normal, &roughness, &packed]
        .into_iter()
        .flatten()
        .map(|map| map.width.max(map.height))
        .max()
        .unwrap_or(1);
    let (normal_width, normal_height) = (side, side);
    let mut surface = normal.map_or_else(
        || [128, 128, 180, 255].repeat(side as usize * side as usize),
        |map| ffe_render::resample_rgba(&map, side),
    );
    let roughness = roughness
        .as_ref()
        .map(|map| ffe_render::resample_rgba(map, side));
    let packed = packed
        .as_ref()
        .map(|map| ffe_render::resample_rgba(map, side));
    for (index, pixel) in surface.chunks_exact_mut(4).enumerate() {
        if flip_green {
            pixel[1] = 255 - pixel[1];
        }
        pixel[2] = roughness
            .as_ref()
            .map(|map| map[index * 4])
            .or_else(|| packed.as_ref().map(|map| 255 - map[index * 4 + 3]))
            .unwrap_or(180)
            .max(40);
        pixel[3] = 255;
    }
    if side > 4 {
        wear_mask(&mut surface, side as usize, occlusion.as_ref());
    }
    let mut index = map;
    let maps = [
        (width, height, colour),
        (normal_width, normal_height, surface),
    ]
    .map(|(width, height, rgba)| {
        // The colour is held fine where there is room; the relief takes an ordinary layer.
        let large = if index % 2 == map % 2 {
            ffe_render::LARGE_MAP
        } else {
            0
        };
        let id = ID | large | index as u64;
        index += 1;
        ColourMap {
            id,
            width,
            height,
            rgba: rgba.into(),
        }
    });
    Ok(maps)
}

/// Test export names for colour and surface maps.
#[cfg(test)]
fn file_names(models: &[Model], count: usize) -> Vec<String> {
    (0..count)
        .map(|index| {
            let worn = models
                .iter()
                .find(|model| model.maps.contains(&(index / 2 * 2)));
            let name = worn.map_or("", |model| model.name.as_str());
            let name = match name {
                "board" => "screen-surround",
                "" => "model",
                other => other,
            };
            let part = ["colour", "surface"][index % 2];
            format!("{name}-{part}")
        })
        .collect()
}

/// A made-up set for tests: every name the bay and the screens ask for, as a single
/// triangle standing a unit high.
#[cfg(test)]
pub(crate) fn stand_in(names: &[&str]) -> Arc<Cargo> {
    let corner = |x: f32, y: f32| Corner {
        at: [x, y, 0.0],
        normal: [0.0, 0.0, -1.0],
        uv: [0.25, 0.25],
        material: 0,
    };
    let models = names
        .iter()
        .map(|name| Model {
            name: (*name).to_owned(),
            maps: vec![0],
            faces: vec![[corner(-0.5, 0.0), corner(0.5, 0.0), corner(0.0, 1.0)]],
            low: [-0.5, 0.0, -0.5],
            high: [0.5, 1.0, 0.5],
        })
        .collect();
    let map = |id| ColourMap {
        id,
        width: 1,
        height: 1,
        rgba: vec![200, 200, 200, 255].into(),
    };
    Arc::new(Cargo {
        models,
        maps: vec![map(ID), map(ID | 1)],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires the local cargo, door and plant folders"]
    fn source_models_load_and_stand_on_their_floor() {
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
        let cargo = Cargo::load(&ArtSource::Folder(folder)).unwrap().unwrap();
        for name in CRATES.iter().chain(PLANTS).copied() {
            let model = cargo.get(name).unwrap();
            assert!(model.low[1].abs() < 1.0e-3, "{name}");
            assert!(
                (model.low[0] + model.high[0]).abs() < model.size()[0] * 0.01,
                "{name}"
            );
        }
        for door in DOORS {
            for part in ["frame", "top", "bottom"] {
                let name = format!("{door}-{part}");
                assert!(!cargo.get(&name).unwrap().faces.is_empty(), "{name}");
            }
        }
    }
}
