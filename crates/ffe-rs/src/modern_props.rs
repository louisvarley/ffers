//! Modern only: the standing furniture of a planned settlement (street lamps,
//! cargo containers, storage tanks, colony equipment, planted trees) and the
//! small machines that move through it,
//! coloured from one palette or textured. Everything standing in a square of
//! ground with one texture is one mesh. The owner's bought models
//! are loaded from original asset folders when present; the simple shapes here stand in where it has not.

use crate::modern_floor::{Chunk, Shown, CHUNK};
use ffe_core::planet::Tier;
use ffe_core::settlement::{Material, Part as Lot, Shape as Form};
use ffe_core::town_plan::{
    Container, DroneKind, Fitting, FittingKind, Lamp, Route, Tree, VehicleKind, CABIN_MODELS,
    HOME_MODELS,
};
use ffe_render::{MeshVertex, StaticMesh};
use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};

/// Colour map slots from here name a palette of this module.
pub const PROP_SLOT: u32 = 2_000;
/// The colour map slot of the plants picture the scenery trees of a town wear.
pub const TREE_SLOT: u32 = PROP_SLOT + 1_000;
/// The colour map slot of the skin the scattered rocks wear.
pub const ROCK_SLOT: u32 = PROP_SLOT + 1_001;
pub const TERMINAL_SLOT: u32 = PROP_SLOT + 1_002;
pub const LANDMARK_SLOT: u32 = PROP_SLOT + 1_003;

/// The colours of the palette; the last few give light after dark.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Paint {
    Steel,
    DarkSteel,
    White,
    Rust,
    Blue,
    Green,
    Ochre,
    Trunk,
    Leaf,
    DarkLeaf,
    Pine,
    Glass,
    Black,
    Red,
    /// A lamp's warm light.
    Warm,
    /// A cool light of high technology.
    Cool,
    /// A navigation or tail light.
    Stop,
    /// A security beacon.
    Beacon,
    /// The ground a headlamp lights.
    Beam,
}

impl Paint {
    const ALL: [(Paint, [u8; 3], bool); 19] = [
        (Paint::Steel, [138, 142, 150], false),
        (Paint::DarkSteel, [66, 70, 78], false),
        (Paint::White, [206, 208, 204], false),
        (Paint::Rust, [146, 74, 46], false),
        (Paint::Blue, [52, 92, 132], false),
        (Paint::Green, [76, 108, 82], false),
        (Paint::Ochre, [178, 134, 48], false),
        (Paint::Trunk, [92, 70, 50], false),
        (Paint::Leaf, [78, 114, 50], false),
        (Paint::DarkLeaf, [54, 90, 42], false),
        (Paint::Pine, [38, 76, 52], false),
        (Paint::Glass, [48, 78, 104], false),
        (Paint::Black, [28, 30, 34], false),
        (Paint::Red, [160, 44, 38], false),
        (Paint::Warm, [255, 214, 140], true),
        (Paint::Cool, [150, 220, 255], true),
        (Paint::Stop, [255, 48, 36], true),
        (Paint::Beacon, [60, 120, 255], true),
        (Paint::Beam, [104, 92, 66], true),
    ];

    /// The middle of the paint's square of the palette.
    pub(crate) fn uv(self) -> [f32; 2] {
        let index = self as usize;
        [
            (index % 8) as f32 / 8.0 + 0.0625,
            (index / 8) as f32 / 8.0 + 0.0625,
        ]
    }
}

/// The alpha of a colour that gives light. The upload multiplies colour by
/// alpha, so it cannot be 0; the shader divides it out again.
const LIT: u8 = 160;

/// The colour map of a slot: the palette, whose alpha is [`LIT`] where the
/// colour gives light, or a bought model's texture from `art`.
pub fn texture(slot: u32, art: Option<&crate::art_source::ArtSource>) -> ffe_render::ColourMap {
    texture_at(slot, art, 4096)
}

pub(crate) fn has_authored_texture(slot: u32) -> bool {
    PROP_MAPS.get().is_some_and(|maps| maps.contains_key(&slot))
}

pub(crate) fn texture_at(
    slot: u32,
    art: Option<&crate::art_source::ArtSource>,
    tier: u32,
) -> ffe_render::ColourMap {
    if let Some(materials) = PROP_MAPS.get().and_then(|maps| maps.get(&slot)) {
        return materials.atlas(slot, art, tier);
    }
    if slot == TERMINAL_SLOT {
        let (width, height, rgba) = port_file("terminal/terminal-colour.png")
            .and_then(|png| crate::ffed3d::decode_png(png).ok())
            .unwrap_or((1, 1, vec![255; 4]));
        return ffe_render::ColourMap {
            id: (18 << 40) | u64::from(slot),
            width,
            height,
            rgba: rgba.into(),
        };
    }
    if slot == TREE_SLOT {
        let (width, height, rgba) = art
            .and_then(|art| art.read("Scenery/textures/plants/albedo.png"))
            .and_then(|png| crate::ffed3d::decode_png(&png).ok())
            .unwrap_or((1, 1, vec![255; 4]));
        return ffe_render::ColourMap {
            id: (20 << 40) | u64::from(slot),
            width,
            height,
            rgba: rgba.into(),
        };
    }
    if slot == ROCK_SLOT {
        let (width, height, mut rgba) = art
            .and_then(|art| art.read("Scenery/textures/rocks/albedo.png"))
            .and_then(|png| crate::ffed3d::decode_png(&png).ok())
            .unwrap_or((1, 1, vec![255; 4]));
        // A prop's alpha marks what gives light; no rock does.
        for pixel in rgba.chunks_exact_mut(4) {
            pixel[3] = 255;
        }
        return ffe_render::ColourMap {
            id: (20 << 40) | u64::from(slot),
            width,
            height,
            rgba: rgba.into(),
        };
    }
    const SIDE: usize = 64;
    let mut rgba = Vec::with_capacity(SIDE * SIDE * 4);
    for y in 0..SIDE {
        for x in 0..SIDE {
            let index = (y / 8) * 8 + x / 8;
            let (_, rgb, lit) = Paint::ALL[index.min(Paint::ALL.len() - 1)];
            rgba.extend(rgb);
            rgba.push(if lit { LIT } else { 255 });
        }
    }
    ffe_render::ColourMap {
        id: (18 << 40) | u64::from(slot),
        width: SIDE as u32,
        height: SIDE as u32,
        rgba: rgba.into(),
    }
}

/// A bought model, about its own origin: x right, y up, z forward, metres.
struct Model {
    /// The colour map slot of its first texture, and how many it comes in.
    slot: u32,
    variants: u32,
    corners: Vec<MeshVertex>,
}

impl Model {
    /// The slot of the texture `paint` picks.
    fn painted(&self, paint: u8) -> u32 {
        self.slot + u32::from(paint) % self.variants
    }

    /// The lowest and highest points.
    fn heights(&self) -> [f64; 2] {
        self.corners
            .iter()
            .fold([f64::INFINITY, f64::NEG_INFINITY], |[low, high], v| {
                let y = f64::from(v.position[1]);
                [low.min(y), high.max(y)]
            })
    }
}

static PROP_MAPS: OnceLock<BTreeMap<u32, PropMaterials>> = OnceLock::new();
static MODELS: OnceLock<BTreeMap<String, Model>> = OnceLock::new();
/// The scenery's tree meshes, which a town plants when the art has them.
static TREES: OnceLock<Vec<Arc<StaticMesh>>> = OnceLock::new();
/// The files of the port models, read from `Ports/` in the art. Keyed by their path under `Ports/`.
static PORT_FILES: OnceLock<BTreeMap<&'static str, Vec<u8>>> = OnceLock::new();
/// Every file under `Ports/` that the Modern engine reads.
const PORT_FILE_PATHS: [&str; 7] = [
    "terminal/model.x",
    "terminal/terminal-colour.png",
    "building-107/model.x",
    "eiffel/model.x",
    "westminster/model.x",
    "ivan-bell-tower/model.x",
    "scifi-building/model.x",
];

/// A file under `Ports/` (such as `"eiffel/model.x"`), if the art had it at install.
pub(crate) fn port_file(path: &str) -> Option<&'static [u8]> {
    PORT_FILES.get()?.get(path).map(Vec::as_slice)
}

/// Tests use the shipped `assets/` as the art, as `install` would with the game's folder.
#[cfg(test)]
pub(crate) fn load_port_files_for_tests() {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let _ = PORT_FILES.set(read_port_files(&crate::art_source::ArtSource::Folder(root)));
}

/// Every port file the art has, by its path under `Ports/`.
fn read_port_files(art: &crate::art_source::ArtSource) -> BTreeMap<&'static str, Vec<u8>> {
    PORT_FILE_PATHS
        .iter()
        .filter_map(|&path| Some((path, art.read(&format!("Ports/{path}"))?)))
        .collect()
}

/// Read the bought models from `art`, if it has them. The first read stands.
/// Says what was found.
pub fn install(art: &crate::art_source::ArtSource) -> Option<String> {
    crate::modern_scatter::install(art);
    let _ = PORT_FILES.set(read_port_files(art));
    // The trees of the scenery (FFED3D's own) stand in the towns too, in place of plain cones.
    if let Some((meshes, _)) = crate::modern_flora::Scenery::load(art).trees() {
        let _ = TREES.set(meshes.to_vec());
    }
    let mut names = std::collections::BTreeSet::new();
    art.object_folders("Props", &mut names);
    let mut models = BTreeMap::new();
    let mut maps = BTreeMap::new();
    let mut errors = Vec::new();
    for name in names {
        let original = match name.as_str() {
            "lamp-road" | "lamp-post" | "lamp-kloworks" => {
                let height = match name.as_str() {
                    "lamp-road" => 8.4,
                    "lamp-post" => 5.2,
                    _ => 6.6,
                };
                load_original_lamp(art, &name, height)
                    .map(|result| result.map(|model| (model, None)))
            }
            _ => Some(load_original_prop(
                art,
                &name,
                PROP_SLOT + 1 + maps.len() as u32,
                false,
            )),
        };
        match original {
            Some(Ok((model, texture))) => {
                if let Some(path) = texture {
                    maps.insert(model.slot, path);
                }
                if model.slot != PROP_SLOT {
                    match load_original_prop(art, &name, PROP_SLOT + 1 + maps.len() as u32, true) {
                        Ok((low, Some(texture))) => {
                            maps.insert(low.slot, texture);
                            models.insert(format!("{name}/low"), low);
                        }
                        Err(error) => errors.push(error),
                        _ => {}
                    }
                }
                models.insert(name, model);
            }
            Some(Err(error)) => errors.push(error),
            None => {}
        }
    }
    let _ = PROP_MAPS.set(maps);
    if !errors.is_empty() {
        eprintln!("Prop sources: {}", errors.join("; "));
    }
    if models.is_empty() {
        return None;
    }
    let count = models.len();
    MODELS
        .set(models)
        .ok()
        .map(|()| format!("{count} vehicle, drone and street meshes"))
}

struct PropMaterial {
    colour: [u8; 3],
    albedo: Option<String>,
    ao: Option<String>,
    emissive: Option<String>,
    lit: bool,
}

struct PropMaterials {
    cells: Vec<PropMaterial>,
    shared_maps: ffe_content::model_art::Skin,
}

impl PropMaterials {
    fn grid(&self) -> u32 {
        let count = self.cells.len() as u32;
        let root = count.isqrt();
        (root + u32::from(root * root < count)).max(1)
    }

    fn uv(&self, index: usize, uv: [f32; 2]) -> [f32; 2] {
        let grid = self.grid();
        let index = index as u32;
        let margin = (grid as f32 / 1024.0).clamp(0.005, 0.25);
        let u = uv[0].clamp(0.0, 1.0) * (1.0 - 2.0 * margin) + margin;
        let v = uv[1].clamp(0.0, 1.0) * (1.0 - 2.0 * margin) + margin;
        [
            ((index % grid) as f32 + u) / grid as f32,
            ((index / grid) as f32 + v) / grid as f32,
        ]
    }

    fn atlas(
        &self,
        slot: u32,
        source: Option<&crate::art_source::ArtSource>,
        tier: u32,
    ) -> ffe_render::ColourMap {
        let grid = self.grid();
        let has_textures = !self.shared_maps.maps.is_empty()
            || self
                .cells
                .iter()
                .any(|cell| cell.albedo.is_some() || cell.ao.is_some() || cell.emissive.is_some());
        let side = if has_textures {
            tier
        } else {
            64.max(grid.next_power_of_two())
        };
        let cell_side = side.div_ceil(grid);
        let mut rgba = vec![255; side as usize * side as usize * 4];
        let read_tile = |path: &str| {
            // A generated smaller copy that is still big enough spares decoding the full file.
            let path = &source?.smallest_copy(path, cell_side);
            let (width, height, rgba) =
                crate::object_mesh::decode_map(path, &source?.read(path)?).ok()?;
            Some(ffe_render::resample_rgba(
                &ffe_render::ColourMap {
                    id: 0,
                    width,
                    height,
                    rgba: rgba.into(),
                },
                cell_side,
            ))
        };
        let shared = self
            .shared_maps
            .map_path("albedo", tier)
            .and_then(read_tile);
        let shared_ao = self.shared_maps.map_path("ao", tier).and_then(read_tile);
        let shared_emissive = self
            .shared_maps
            .map_path("emissive", tier)
            .and_then(read_tile);
        for (index, material) in self.cells.iter().enumerate() {
            let ao = material.ao.as_deref().and_then(read_tile);
            let ao = ao.as_ref().or(shared_ao.as_ref());
            let emissive = material.emissive.as_deref().and_then(read_tile);
            let emissive = emissive.as_ref().or(shared_emissive.as_ref());
            let tile = material.albedo.as_deref().and_then(read_tile);
            let tile = tile.as_ref().or(shared.as_ref());
            let swatch = [
                material.colour[0],
                material.colour[1],
                material.colour[2],
                255,
            ];
            let [column, row] = [index as u32 % grid, index as u32 / grid];
            let [x0, y0, x1, y1] =
                [column, row, column + 1, row + 1].map(|edge| (edge * side).div_ceil(grid));
            for y in y0..y1 {
                for x in x0..x1 {
                    let output = ((y * side + x) * 4) as usize;
                    let input = (((y - y0) * cell_side + x - x0) * 4) as usize;
                    rgba[output..output + 4].copy_from_slice(
                        tile.map_or(swatch.as_slice(), |rgba| &rgba[input..input + 4]),
                    );
                    let glows = emissive
                        .is_some_and(|map| map[input..input + 3].iter().any(|&value| value > 16));
                    for channel in 0..3 {
                        let colour = &mut rgba[output + channel];
                        if let Some(ao) = ao {
                            *colour = (u16::from(*colour) * u16::from(ao[input]) / 255) as u8;
                        }
                        if glows {
                            *colour = (*colour).max(emissive.unwrap()[input + channel]);
                        }
                    }
                    rgba[output + 3] = if material.lit || glows { LIT } else { 255 };
                }
            }
        }
        let flags = if side > ffe_render::MAP_SIZE {
            ffe_render::LARGE_MAP
        } else {
            0
        };
        let flags = if side > ffe_render::LARGE_MAP_SIZE {
            flags | ffe_render::SHIP_PREVIEW_MAP
        } else {
            flags
        };
        ffe_render::ColourMap {
            id: (19 << 40) | (u64::from(tier) << 16) | u64::from(slot) | flags,
            width: side,
            height: side,
            rgba: rgba.into(),
        }
    }
}

fn load_original_prop(
    source: &crate::art_source::ArtSource,
    name: &str,
    slot: u32,
    low_detail: bool,
) -> Result<(Model, Option<PropMaterials>), String> {
    let folder = format!("Props/{name}");
    let read = |path: &str| source.read(path).ok_or_else(|| format!("{path}: missing"));
    let path = format!("{folder}/model.toml");
    let art = ffe_content::model_art::ObjectArt::read(&read(&path)?)
        .map_err(|error| format!("{path}: {error}"))?;
    let [width, depth, bottom] = art
        .placement
        .ok_or_else(|| format!("{path}: missing placement"))?;
    let root = art
        .library
        .as_ref()
        .map_or_else(|| folder.clone(), |name| format!("Props/_sources/{name}"));
    let local_mesh = format!("{folder}/{}", art.mesh);
    let override_mesh = if low_detail {
        let Some(low_mesh) = &art.low_mesh else {
            return Ok((
                Model {
                    slot,
                    variants: 1,
                    corners: Vec::new(),
                },
                None,
            ));
        };
        Some(low_mesh)
    } else {
        art.runtime_mesh.as_ref()
    };
    let mesh = if let Some(mesh) = override_mesh {
        format!("{folder}/{mesh}")
    } else if source.exists(&local_mesh) {
        local_mesh
    } else {
        format!("{root}/{}", art.mesh)
    };
    let mtl_path = if override_mesh.is_none() {
        art.materials.as_ref().map(|mtl| format!("{root}/{mtl}"))
    } else {
        None
    }
    .unwrap_or_else(|| format!("{}.mtl", mesh.trim_end_matches(".obj")));
    let mtl = source.read(&mtl_path).unwrap_or_default();
    let diffuse = crate::object_mesh::diffuse(&mtl);
    let mut material_paths = BTreeMap::new();
    let mut current = "";
    let mtl = String::from_utf8_lossy(&mtl);
    for line in mtl.lines() {
        if let Some(name) = line.strip_prefix("newmtl ") {
            current = name.trim();
        } else if let Some(path) = line.strip_prefix("map_Kd ") {
            let basename = path
                .trim()
                .rsplit(['/', '\\'])
                .find(|part| !part.is_empty());
            let declared = art
                .source_textures
                .iter()
                .find(|candidate| candidate.rsplit('/').next() == basename);
            let relative = format!(
                "{}/{}",
                mtl_path.rsplit_once('/').unwrap().0,
                path.trim().replace('\\', "/")
            );
            if let Some(path) = declared {
                material_paths.insert(current, format!("{root}/{path}"));
            } else if let Some(file) = path.trim().strip_prefix("../_sources/packed/") {
                if !file.contains(['/', char::from(92)]) {
                    material_paths.insert(current, format!("Props/_sources/packed/{file}"));
                }
            } else if !path.contains("..") && !path.contains(':') && source.exists(&relative) {
                material_paths.insert(current, relative);
            }
        }
    }
    let selectors = if name == "pad" {
        &art.objects[..art.objects.len().min(1)]
    } else {
        art.objects.as_slice()
    };
    let mut names = Vec::new();
    let (faces, low, high) = crate::object_mesh::read(&read(&mesh)?, |object, material| {
        if override_mesh.is_none()
            && (art.object.as_deref().is_some_and(|wanted| object != wanted)
                || (!selectors.is_empty() && !selectors.iter().any(|wanted| object == wanted)))
        {
            return None;
        }
        let index = names
            .iter()
            .position(|known| known == material)
            .unwrap_or_else(|| {
                names.push(material.to_owned());
                names.len() - 1
            });
        Some(index)
    })
    .ok_or_else(|| format!("{mesh}: no valid geometry for {name}"))?;
    let scale = width.max(depth) / (high[0] - low[0]).max(high[2] - low[2]).max(1e-6);
    let shared = art.maps.get("albedo").or_else(|| {
        let mut albedos = art.source_textures.iter().filter(|path| {
            let name = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
            name.contains("basecolor") || name.contains("base_color")
        });
        let first = albedos.next()?;
        albedos.next().is_none().then_some(first)
    });
    let mut tiers = art.texture_tiers.clone();
    let defaults = tiers.entry("4096".into()).or_default();
    for (role, path) in &art.maps {
        defaults.entry(role.clone()).or_insert_with(|| path.clone());
    }
    if let Some(path) = shared {
        defaults
            .entry("albedo".into())
            .or_insert_with(|| path.clone());
    }
    tiers.retain(|_, maps| !maps.is_empty());
    for maps in tiers.values_mut() {
        for path in maps.values_mut() {
            *path = format!("{root}/{path}");
        }
    }
    let materials = PropMaterials {
        cells: names
            .iter()
            .map(|name| PropMaterial {
                colour: diffuse.get(name).copied().unwrap_or([138, 142, 150]),
                albedo: art
                    .material_maps
                    .get(name)
                    .and_then(|maps| maps.get("albedo"))
                    .map(|path| format!("{root}/{path}"))
                    .or_else(|| material_paths.remove(name.as_str())),
                ao: art
                    .material_maps
                    .get(name)
                    .and_then(|maps| maps.get("ao"))
                    .map(|path| format!("{root}/{path}")),
                emissive: art
                    .material_maps
                    .get(name)
                    .and_then(|maps| maps.get("emissive"))
                    .map(|path| format!("{root}/{path}")),
                lit: name.to_ascii_lowercase().contains("light"),
            })
            .collect(),
        shared_maps: ffe_content::model_art::Skin { maps: tiers },
    };
    let corners = faces
        .into_iter()
        .flat_map(|[a, b, c]| [a, c, b])
        .map(|corner| {
            let [x, y, z] = corner.at;
            let [nx, ny, nz] = corner.normal;
            MeshVertex {
                position: [x * scale, y * scale + bottom, -z * scale],
                normal: [nx, ny, -nz],
                colour: [1.0; 4],
                landscape: ffe_render::CITY_PROP,
                uv: materials.uv(corner.material, corner.uv),
                canopy: 0.0,
                terrain_y: 0.0,
                relief: [0.0; 3],
            }
        })
        .collect();
    Ok((
        Model {
            slot,
            variants: 1,
            corners,
        },
        Some(materials),
    ))
}

fn load_original_lamp(
    art: &crate::art_source::ArtSource,
    name: &str,
    height: f64,
) -> Option<Result<Model, String>> {
    let folder = format!("Props/{name}");
    let manifest_path = format!("{folder}/model.toml");
    let manifest = art.read(&manifest_path)?;
    Some(
        ffe_content::model_art::ObjectArt::read(&manifest)
            .map_err(|error| format!("{manifest_path}: {error}"))
            .and_then(|model| {
                let path = format!("{folder}/{}", model.mesh);
                let mesh = art.read(&path).ok_or_else(|| format!("{path}: missing"))?;
                original_lamp(&mesh, model.object.as_deref(), height)
                    .ok_or_else(|| format!("{path}: invalid street-light geometry"))
            }),
    )
}

/// The existing palette supplies the paint variants
/// and marks the source's light material for nighttime lighting.
fn original_lamp(source: &[u8], object: Option<&str>, height: f64) -> Option<Model> {
    let mut positions = Vec::<[f64; 3]>::new();
    let mut triangles = Vec::new();
    let mut selected = object.is_none();
    let mut light_object = false;
    let mut paint = Paint::DarkSteel;
    for line in std::str::from_utf8(source).ok()?.lines() {
        let mut fields = line.split_whitespace();
        match fields.next() {
            Some("v") => {
                let point = [
                    fields.next()?.parse::<f64>().ok()?,
                    fields.next()?.parse::<f64>().ok()?,
                    fields.next()?.parse::<f64>().ok()?,
                ];
                if !point.iter().all(|value| value.is_finite()) {
                    return None;
                }
                positions.push(point);
            }
            Some("o") => {
                let name = fields.next()?;
                selected = object.is_none_or(|object| object == name);
                light_object = name.starts_with("Light_low");
                paint = if light_object {
                    Paint::Warm
                } else {
                    Paint::DarkSteel
                };
            }
            Some("usemtl") => {
                paint = if fields.next()?.starts_with("Light") || light_object {
                    Paint::Warm
                } else {
                    Paint::DarkSteel
                };
            }
            Some("f") if selected => {
                let polygon = fields
                    .map(|field| {
                        let index = field.split('/').next()?.parse::<usize>().ok()?;
                        positions.get(index.checked_sub(1)?).copied()
                    })
                    .collect::<Option<Vec<_>>>()?;
                if polygon.len() < 3 {
                    return None;
                }
                for edge in polygon[1..].windows(2) {
                    triangles.push(([polygon[0], edge[0], edge[1]], paint));
                }
            }
            _ => {}
        }
    }
    fn place(triangles: Vec<([[f64; 3]; 3], Paint)>, height: f64) -> Option<Model> {
        let mut top = f64::NEG_INFINITY;
        let mut bottom = f64::INFINITY;
        for (points, _) in &triangles {
            for point in points {
                top = top.max(point[1]);
                bottom = bottom.min(point[1]);
            }
        }
        let range = top - bottom;
        if !range.is_finite() || range <= 0.0 {
            return None;
        }
        let (mut x, mut z, mut feet) = (0.0, 0.0, 0u32);
        for (points, _) in &triangles {
            for point in points {
                if point[1] - bottom < range * 0.01 {
                    x += point[0];
                    z += point[2];
                    feet += 1;
                }
            }
        }
        if feet == 0 {
            return None;
        }
        let (x, z, scale) = (x / f64::from(feet), z / f64::from(feet), height / range);
        let mut shape = Shape::default();
        for ([a, b, c], paint) in triangles {
            let points = [a, c, b].map(|p| {
                [
                    (p[0] - x) * scale,
                    (p[1] - bottom) * scale,
                    (z - p[2]) * scale,
                ]
            });
            shape.triangle(points, paint);
        }
        Some(Model {
            slot: PROP_SLOT,
            variants: 1,
            corners: shape.vertices,
        })
    }
    place(triangles, height)
}

fn model(name: &str) -> Option<&'static Model> {
    MODELS.get()?.get(name)
}

fn street_fixture(seed: u32) -> Option<(&'static str, &'static Model, Paint)> {
    let local = || model("lamp-kloworks").map(|model| ("lamp-kloworks", model));
    let (name, metal) = match crate::modern_world::pcg(seed ^ 0x1590_f713) % 5 {
        0 => ("lamp-road", Paint::DarkSteel),
        1 => ("lamp-road", Paint::White),
        2 => ("lamp-post", Paint::DarkSteel),
        3 => ("lamp-post", Paint::Black),
        _ => return local().map(|(name, model)| (name, model, Paint::DarkSteel)),
    };
    model(name)
        .map(|model| (name, model))
        .or_else(local)
        .map(|(name, model)| (name, model, metal))
}

/// How many millimetres a street lamp's model unit (a metre) becomes: the lamp
/// stands 6.6 m tall.
fn street_lamp_scale(fixture: &Model) -> f32 {
    6_600.0 / fixture.heights()[1].max(1.0) as f32
}

pub(crate) fn port_street_lamp(
    seed: u32,
) -> Option<impl Iterator<Item = ([f32; 3], [f32; 3], bool)>> {
    let (_, fixture, metal) = street_fixture(seed)?;
    let scale = street_lamp_scale(fixture);
    Some(fixture.corners.iter().map(move |corner| {
        let (paint, rgb, lit) = Paint::ALL
            .iter()
            .find(|(paint, _, _)| paint.uv() == corner.uv)
            .copied()
            .unwrap_or(Paint::ALL[1]);
        let rgb = if paint == Paint::DarkSteel {
            Paint::ALL[metal as usize].1
        } else {
            rgb
        };
        (
            corner.position.map(|v| v * scale),
            rgb.map(|c| f32::from(c) / 255.0),
            lit,
        )
    }))
}

/// The port's street lamp as one retained mesh, shared by every lamp of its kind and
/// paint: its colour map slot, the mesh in metres about the lamp's foot, and how many
/// millimetres a metre of it becomes. Its lens glows after dark as a town's lamps do.
pub(crate) fn port_street_lamp_mesh(seed: u32) -> Option<(u32, Arc<StaticMesh>, f32)> {
    type Shared = (u32, Arc<StaticMesh>, f32);
    static MESHES: std::sync::Mutex<BTreeMap<(&str, u8), Shared>> =
        std::sync::Mutex::new(BTreeMap::new());
    let (name, fixture, metal) = street_fixture(seed)?;
    let mut meshes = MESHES.lock().ok()?;
    if let Some(shared) = meshes.get(&(name, metal as u8)) {
        return Some(shared.clone());
    }
    let mut shape = Shape::default();
    let swap = (metal != Paint::DarkSteel).then_some((Paint::DarkSteel, metal));
    shape.place(fixture, [0.0; 3], 0.0, swap);
    let shared = (
        fixture.painted(0),
        shape.mesh()?,
        street_lamp_scale(fixture),
    );
    meshes.insert((name, metal as u8), shared.clone());
    Some(shared)
}

/// The names of the installed bought models, for tools that look at them.
pub fn model_names() -> Vec<String> {
    MODELS
        .get()
        .map(|models| {
            models
                .keys()
                .filter(|name| !name.ends_with("/low"))
                .cloned()
                .collect()
        })
        .unwrap_or_default()
}

/// An installed bought model as one mesh at its own origin, and the colour map slot of its
/// first texture. For tools that look at them.
pub fn model_mesh(name: &str) -> Option<(u32, Arc<StaticMesh>)> {
    let model = model(name)?;
    let mut shape = Shape::default();
    shape.place(model, [0.0; 3], 0.0, None);
    Some((model.painted(0), shape.mesh()?))
}

/// Reuse the same authored mesh across facilities and frames.
pub(crate) fn shared_model_mesh(name: &'static str) -> Option<(u32, Arc<StaticMesh>)> {
    type Shared = (u32, Arc<StaticMesh>);
    static MESHES: std::sync::Mutex<BTreeMap<&str, Shared>> =
        std::sync::Mutex::new(BTreeMap::new());
    let mut meshes = MESHES.lock().ok()?;
    if let Some(mesh) = meshes.get(name) {
        return Some(mesh.clone());
    }
    let mesh = model_mesh(name)?;
    meshes.insert(name, mesh.clone());
    Some(mesh)
}

/// Beds and paths for the square at the centre of a biodome.
pub(crate) fn biodome_park() -> Option<(u32, Arc<StaticMesh>)> {
    static PARK: std::sync::OnceLock<Option<Arc<StaticMesh>>> = std::sync::OnceLock::new();
    let mesh = PARK
        .get_or_init(|| {
            let mut shape = Shape::default();
            shape.block(
                [0., 0.18, 0.],
                [14., 0.18, 14.],
                0.,
                Paint::Steel,
                Paint::DarkSteel,
            );
            for x in [-7.0, 7.0] {
                for z in [-7.0, 7.0] {
                    shape.block(
                        [x, 0.6, z],
                        [4.8, 0.3, 4.8],
                        0.,
                        Paint::Leaf,
                        Paint::DarkSteel,
                    );
                    shape.block(
                        [x, 2.0, z],
                        [0.25, 1.1, 0.25],
                        0.,
                        Paint::Trunk,
                        Paint::Trunk,
                    );
                    shape.cone([x, 2.3, z], 2.2, 4.8, Paint::DarkLeaf);
                }
            }
            shape.mesh()
        })
        .as_ref()?;
    Some((PROP_SLOT, mesh.clone()))
}

/// A mesh being built: x east (or to a machine's right), y up, z north (or
/// forward), metres.
#[derive(Default)]
pub struct Shape {
    vertices: Vec<MeshVertex>,
}

impl Shape {
    fn triangle(&mut self, points: [[f64; 3]; 3], paint: Paint) {
        let [a, b, c] = points;
        let u: [f64; 3] = std::array::from_fn(|k| b[k] - a[k]);
        let v: [f64; 3] = std::array::from_fn(|k| c[k] - a[k]);
        let n = [
            u[1] * v[2] - u[2] * v[1],
            u[2] * v[0] - u[0] * v[2],
            u[0] * v[1] - u[1] * v[0],
        ];
        let length = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-9);
        let uv = paint.uv();
        self.vertices.extend(points.map(|p| MeshVertex {
            position: p.map(|v| v as f32),
            normal: n.map(|v| (v / length) as f32),
            colour: [1.0; 4],
            landscape: ffe_render::CITY_PROP,
            uv,
            canopy: 0.0,
            terrain_y: 0.0,
            relief: [0.0; 3],
        }));
    }

    fn quad(&mut self, [a, b, c, d]: [[f64; 3]; 4], paint: Paint) {
        self.triangle([a, b, c], paint);
        self.triangle([a, c, d], paint);
    }

    /// A box of `half` extents about `centre`, turned by `yaw` (its x axis from
    /// east towards north), with another paint under it.
    pub fn block(
        &mut self,
        centre: [f64; 3],
        half: [f64; 3],
        yaw: f64,
        paint: Paint,
        under: Paint,
    ) {
        let (sin, cos) = yaw.sin_cos();
        let at = |x: f64, y: f64, z: f64| {
            [
                centre[0] + x * half[0] * cos - z * half[2] * sin,
                centre[1] + y * half[1],
                centre[2] + x * half[0] * sin + z * half[2] * cos,
            ]
        };
        self.quad(
            [
                at(-1., 1., 1.),
                at(1., 1., 1.),
                at(1., 1., -1.),
                at(-1., 1., -1.),
            ],
            paint,
        );
        self.quad(
            [
                at(-1., -1., -1.),
                at(1., -1., -1.),
                at(1., -1., 1.),
                at(-1., -1., 1.),
            ],
            under,
        );
        for (a, b) in [
            ((-1., 1.), (1., 1.)),
            ((1., 1.), (1., -1.)),
            ((1., -1.), (-1., -1.)),
            ((-1., -1.), (-1., 1.)),
        ] {
            self.quad(
                [
                    at(a.0, -1., a.1),
                    at(b.0, -1., b.1),
                    at(b.0, 1., b.1),
                    at(a.0, 1., a.1),
                ],
                paint,
            );
        }
    }

    /// An eight-sided upright pipe standing on `base`, open at both ends.
    fn pipe(&mut self, base: [f64; 3], radius: f64, height: f64, paint: Paint) {
        const SIDES: usize = 8;
        let rim = |k: usize, up: f64| {
            let angle = std::f64::consts::TAU * k as f64 / SIDES as f64;
            [
                base[0] + angle.cos() * radius,
                base[1] + up,
                base[2] + angle.sin() * radius,
            ]
        };
        for k in 0..SIDES {
            self.quad(
                [
                    rim(k + 1, 0.0),
                    rim(k, 0.0),
                    rim(k, height),
                    rim(k + 1, height),
                ],
                paint,
            );
        }
    }

    /// A pointed crown or cone of `sides` about the vertical at `base`.
    fn cone(&mut self, base: [f64; 3], radius: f64, height: f64, paint: Paint) {
        const SIDES: usize = 6;
        let rim = |k: usize| {
            let angle = std::f64::consts::TAU * k as f64 / SIDES as f64;
            [
                base[0] + angle.cos() * radius,
                base[1],
                base[2] + angle.sin() * radius,
            ]
        };
        let tip = [base[0], base[1] + height, base[2]];
        for k in 0..SIDES {
            self.triangle([rim(k + 1), rim(k), tip], paint);
        }
    }

    /// Add a model with its origin at `[x, up, z]`, its x axis turned `yaw`
    /// from east towards north, changing one paint of the palette for another.
    fn place(&mut self, model: &Model, origin: [f64; 3], yaw: f64, swap: Option<(Paint, Paint)>) {
        self.place_scaled(model, origin, yaw, [1.0; 3], swap);
    }

    /// `place`, with the model's width, height and depth each stretched by
    /// `scale` before it is turned.
    fn place_scaled(
        &mut self,
        model: &Model,
        origin: [f64; 3],
        yaw: f64,
        scale: [f64; 3],
        swap: Option<(Paint, Paint)>,
    ) {
        let (sin, cos) = yaw.sin_cos();
        let (sin, cos) = (sin as f32, cos as f32);
        let scale = scale.map(|v| v as f32);
        let turned = |[x, y, z]: [f32; 3]| [x * cos - z * sin, y, x * sin + z * cos];
        let origin = origin.map(|v| v as f32);
        self.vertices.extend(model.corners.iter().map(|corner| {
            let at = turned(std::array::from_fn(|k| corner.position[k] * scale[k]));
            let uv = match swap {
                Some((from, to)) if corner.uv == from.uv() => to.uv(),
                _ => corner.uv,
            };
            MeshVertex {
                position: std::array::from_fn(|k| origin[k] + at[k]),
                normal: turned(corner.normal),
                uv,
                ..*corner
            }
        }));
    }

    /// The shape as meshes of at most [`MESH_VERTICES`] corners each, so that a square full of
    /// big models never makes a buffer larger than the GPU allows. Whole triangles stay together.
    pub fn meshes(self) -> Vec<Arc<StaticMesh>> {
        let mut out = Vec::new();
        let mut vertices = self.vertices;
        while vertices.len() > MESH_VERTICES {
            let rest = vertices.split_off(MESH_VERTICES);
            out.extend(Shape { vertices }.mesh());
            vertices = rest;
        }
        out.extend(Shape { vertices }.mesh());
        out
    }

    pub fn mesh(self) -> Option<Arc<StaticMesh>> {
        if self.vertices.is_empty() {
            return None;
        }
        let mut bounds = [[f32::INFINITY; 3], [f32::NEG_INFINITY; 3]];
        for vertex in &self.vertices {
            for k in 0..3 {
                bounds[0][k] = bounds[0][k].min(vertex.position[k]);
                bounds[1][k] = bounds[1][k].max(vertex.position[k]);
            }
        }
        Some(Arc::new(StaticMesh {
            vertices: self.vertices,
            bounds,
        }))
    }
}

/// The most corners in one retained mesh (a multiple of three): about 36 MB of vertices.
const MESH_VERTICES: usize = 499_998;

/// The body colours vehicles come in.
const LIVERY: [Paint; 4] = [Paint::White, Paint::Blue, Paint::Red, Paint::Black];
/// How much of the bought car's own paint is kept, by livery: its pure white and
/// red look like plastic beside everything round them.
const CAR_TINT: [f32; 4] = [0.66, 0.82, 0.44, 1.0];
const VEHICLES: [VehicleKind; 5] = [
    VehicleKind::Car,
    VehicleKind::Van,
    VehicleKind::Freight,
    VehicleKind::Security,
    VehicleKind::Utility,
];
const DRONES: [DroneKind; 4] = [
    DroneKind::Security,
    DroneKind::Farm,
    DroneKind::Courier,
    DroneKind::Survey,
];

/// A box across a machine: `x` to its right, `y` up, `z` forward.
fn part(shape: &mut Shape, centre: [f64; 3], half: [f64; 3], paint: Paint) {
    shape.block(centre, half, 0.0, paint, paint);
}

/// A hover vehicle about its own middle, facing `z`, wheels never touching.
fn vehicle_shape(kind: VehicleKind, paint: Paint) -> Shape {
    let mut shape = Shape::default();
    let s = &mut shape;
    // Half width, half length.
    let (wide, long) = match kind {
        VehicleKind::Car | VehicleKind::Security => (0.95, 2.2),
        VehicleKind::Van => (1.1, 2.7),
        VehicleKind::Freight => (1.3, 5.6),
        VehicleKind::Utility => (1.2, 2.4),
    };
    match kind {
        VehicleKind::Car | VehicleKind::Security => {
            let body = if kind == VehicleKind::Security {
                Paint::White
            } else {
                paint
            };
            part(s, [0.0, 0.0, 0.0], [wide, 0.34, long], body);
            part(s, [0.0, -0.02, long + 0.28], [wide * 0.72, 0.2, 0.32], body);
            part(
                s,
                [0.0, 0.52, -0.25],
                [wide * 0.78, 0.2, long * 0.48],
                Paint::Glass,
            );
            part(s, [0.0, 0.76, -0.4], [wide * 0.7, 0.05, long * 0.34], body);
            if kind == VehicleKind::Security {
                part(
                    s,
                    [0.0, 0.2, 0.0],
                    [wide + 0.02, 0.09, long * 0.7],
                    Paint::Blue,
                );
                part(s, [-0.35, 0.9, -0.4], [0.22, 0.09, 0.18], Paint::Beacon);
                part(s, [0.35, 0.9, -0.4], [0.22, 0.09, 0.18], Paint::Stop);
            }
        }
        VehicleKind::Van => {
            part(s, [0.0, 0.55, -0.5], [wide, 0.95, long - 0.5], Paint::White);
            part(s, [0.0, 0.2, long - 0.1], [wide, 0.6, 0.65], paint);
            part(
                s,
                [0.0, 0.98, long - 0.35],
                [wide * 0.94, 0.28, 0.42],
                Paint::Glass,
            );
        }
        VehicleKind::Freight => {
            part(
                s,
                [0.0, -0.1, 0.0],
                [wide * 0.8, 0.22, long],
                Paint::DarkSteel,
            );
            part(s, [0.0, 1.0, long - 1.0], [wide, 1.05, 0.95], paint);
            part(
                s,
                [0.0, 1.55, long - 0.04],
                [wide * 0.9, 0.42, 0.04],
                Paint::Glass,
            );
            let load = [Paint::Rust, Paint::Blue, Paint::Green, Paint::Ochre][paint as usize % 4];
            part(s, [0.0, 1.4, -1.3], [wide * 0.96, 1.27, 3.05], load);
            for end in [-4.28, -1.3, 1.68] {
                part(s, [0.0, 1.4, end], [wide, 1.3, 0.08], Paint::DarkSteel);
            }
        }
        VehicleKind::Utility => {
            part(s, [0.0, 0.2, -0.3], [wide, 0.45, long - 0.3], Paint::Ochre);
            part(s, [0.0, 1.05, 0.6], [wide * 0.7, 0.42, 0.7], Paint::Glass);
            part(s, [0.0, 1.52, 0.6], [wide * 0.74, 0.05, 0.74], Paint::Ochre);
            part(
                s,
                [0.0, -0.35, long + 0.15],
                [wide * 1.4, 0.12, 0.25],
                Paint::DarkSteel,
            );
            part(s, [0.0, 1.66, 0.6], [0.16, 0.09, 0.16], Paint::Warm);
        }
    }
    // Lift pods, and the glow under them.
    for (x, z) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
        let at = [x * wide * 0.92, -0.34, z * long * 0.68];
        part(s, at, [0.24, 0.16, 0.5], Paint::DarkSteel);
        part(s, [at[0], -0.52, at[2]], [0.16, 0.03, 0.38], Paint::Cool);
    }
    // Headlamps ahead and tail lamps behind.
    let front = match kind {
        VehicleKind::Car | VehicleKind::Security => long + 0.6,
        VehicleKind::Van => long + 0.56,
        VehicleKind::Freight => long - 0.04,
        VehicleKind::Utility => long - 0.28,
    };
    for x in [-0.62, 0.62] {
        part(s, [x * wide, 0.02, front], [0.2, 0.11, 0.07], Paint::Warm);
        part(
            s,
            [x * wide, 0.02, -long - 0.03],
            [0.22, 0.08, 0.05],
            Paint::Stop,
        );
    }
    shape
}

/// A drone about its own middle, facing `z`.
fn drone_shape(kind: DroneKind) -> Shape {
    let mut shape = Shape::default();
    let s = &mut shape;
    let body = match kind {
        DroneKind::Security => Paint::DarkSteel,
        DroneKind::Farm => Paint::Green,
        DroneKind::Courier => Paint::White,
        DroneKind::Survey => Paint::Ochre,
    };
    part(s, [0.0, 0.0, 0.0], [0.42, 0.18, 0.52], body);
    part(s, [0.0, 0.22, -0.05], [0.26, 0.07, 0.3], Paint::Steel);
    // The eye and the downward lamp.
    part(s, [0.0, -0.06, 0.56], [0.13, 0.1, 0.06], Paint::Black);
    part(s, [0.0, -0.22, 0.3], [0.11, 0.05, 0.11], Paint::Warm);
    for (x, z) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
        part(
            s,
            [x * 0.58, 0.05, z * 0.58],
            [0.22, 0.04, 0.05],
            Paint::Steel,
        );
        part(
            s,
            [x * 0.86, 0.16, z * 0.62],
            [0.4, 0.015, 0.06],
            Paint::Black,
        );
        part(
            s,
            [x * 0.86, 0.16, z * 0.62],
            [0.06, 0.015, 0.4],
            Paint::Black,
        );
        part(s, [x * 0.86, 0.03, z * 0.62], [0.07, 0.1, 0.07], body);
    }
    part(s, [-1.12, 0.03, 0.62], [0.07, 0.06, 0.07], Paint::Stop);
    part(s, [1.12, 0.03, 0.62], [0.07, 0.06, 0.07], Paint::Cool);
    match kind {
        DroneKind::Security => part(s, [0.0, 0.34, -0.2], [0.12, 0.06, 0.12], Paint::Beacon),
        DroneKind::Courier => part(s, [0.0, -0.46, -0.05], [0.28, 0.22, 0.28], Paint::Ochre),
        DroneKind::Farm => part(s, [0.0, -0.3, -0.2], [0.9, 0.04, 0.05], Paint::Steel),
        DroneKind::Survey => part(s, [0.0, -0.34, -0.15], [0.16, 0.16, 0.16], Paint::Glass),
    }
    shape
}

/// A machine's mesh and the colour map slot it is drawn with.
pub type Part = (Arc<StaticMesh>, u32);

/// How much of a vehicle's shape is drawn, by how far off it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Detail {
    Near,
    Middle,
    Far,
}

/// The lamps of the bought car after dark.
fn car_lamps() -> Option<Arc<StaticMesh>> {
    static MESH: OnceLock<Option<Arc<StaticMesh>>> = OnceLock::new();
    MESH.get_or_init(|| {
        let mut shape = Shape::default();
        for x in [-0.72, 0.72] {
            // Just proud of the nose and the tail.
            part(
                &mut shape,
                [x, -0.12, 2.46],
                [0.18, 0.08, 0.07],
                Paint::Warm,
            );
            part(
                &mut shape,
                [x, -0.15, -2.46],
                [0.18, 0.06, 0.05],
                Paint::Stop,
            );
        }
        shape.mesh()
    })
    .clone()
}

/// A craft at a middle distance: a slim hull coming to a nose, with a canopy.
fn hull(paint: u8) -> Option<Part> {
    static MESHES: OnceLock<Vec<Option<Arc<StaticMesh>>>> = OnceLock::new();
    let meshes = MESHES.get_or_init(|| {
        LIVERY
            .iter()
            .map(|&livery| {
                let mut shape = Shape::default();
                let nose = [0.0, -0.05, 2.8];
                let tail = [0.0, 0.05, -2.4];
                let (left, right) = ([-1.05, -0.05, -0.6], [1.05, -0.05, -0.6]);
                let (top, keel) = ([0.0, 0.5, -0.5], [0.0, -0.4, -0.4]);
                for side in [left, right] {
                    shape.triangle([nose, side, top], livery);
                    shape.triangle([top, side, tail], livery);
                    shape.triangle([nose, keel, side], Paint::DarkSteel);
                    shape.triangle([side, keel, tail], Paint::DarkSteel);
                }
                part(&mut shape, [0.0, 0.42, 0.1], [0.4, 0.12, 0.6], Paint::Glass);
                shape.mesh()
            })
            .collect()
    });
    meshes[usize::from(paint) % LIVERY.len()]
        .clone()
        .map(|mesh| (mesh, PROP_SLOT))
}

/// A craft's lamps seen from far off after dark: white ahead and a short red
/// trail behind.
fn streak() -> Option<Part> {
    static MESH: OnceLock<Option<Arc<StaticMesh>>> = OnceLock::new();
    MESH.get_or_init(|| {
        let mut shape = Shape::default();
        part(&mut shape, [0.0, 0.0, 2.2], [0.55, 0.3, 0.6], Paint::Warm);
        part(&mut shape, [0.0, 0.0, -3.6], [0.28, 0.16, 2.6], Paint::Stop);
        shape.mesh()
    })
    .clone()
    .map(|mesh| (mesh, PROP_SLOT))
}

/// What draws a vehicle of `kind` in one of its liveries, with its lamps when
/// `dark`.
pub fn vehicle(kind: VehicleKind, paint: u8, dark: bool, detail: Detail) -> [Option<Part>; 2] {
    static BOUGHT: OnceLock<Vec<Option<Arc<StaticMesh>>>> = OnceLock::new();
    static BOUGHT_LOW: OnceLock<Vec<Option<Arc<StaticMesh>>>> = OnceLock::new();
    if kind == VehicleKind::Car {
        let (car, cache) = if matches!(detail, Detail::Near) {
            (model("car"), &BOUGHT)
        } else {
            (model("car/low"), &BOUGHT_LOW)
        };
        if let Some(car) = car {
            let meshes = cache.get_or_init(|| {
                CAR_TINT
                    .iter()
                    .map(|&tint| {
                        let vertices = car
                            .corners
                            .iter()
                            .map(|corner| {
                                let [r, g, b, a] = corner.colour;
                                MeshVertex {
                                    colour: [r * tint, g * tint, b * tint, a],
                                    ..*corner
                                }
                            })
                            .collect();
                        Shape { vertices }.mesh()
                    })
                    .collect()
            });
            let mesh = &meshes[usize::from(paint) % meshes.len()];
            return [
                mesh.clone().map(|mesh| (mesh, car.painted(paint))),
                car_lamps().filter(|_| dark).map(|mesh| (mesh, PROP_SLOT)),
            ];
        }
    }
    // The long freighters keep their shape as far as it shows: it is cheap, and
    // tells them apart.
    match detail {
        Detail::Far if dark => return [streak(), None],
        Detail::Far => return [hull(paint), None],
        Detail::Middle if kind != VehicleKind::Freight => {
            return [hull(paint), streak().filter(|_| dark)];
        }
        _ => {}
    }
    static MESHES: OnceLock<Vec<Option<Arc<StaticMesh>>>> = OnceLock::new();
    let meshes = MESHES.get_or_init(|| {
        VEHICLES
            .iter()
            .flat_map(|&kind| LIVERY.map(|paint| vehicle_shape(kind, paint).mesh()))
            .collect()
    });
    let Some(kind) = VEHICLES.iter().position(|&k| k == kind) else {
        return [None, None];
    };
    let own = kind * LIVERY.len() + usize::from(paint) % LIVERY.len();
    [meshes[own].clone().map(|mesh| (mesh, PROP_SLOT)), None]
}

/// A drone of `kind`: the bought security drone and sphere where the art has
/// them, each with a lamp under it.
fn drone_model(kind: DroneKind) -> Option<Shape> {
    let (name, below) = match kind {
        DroneKind::Security => ("drone-security", -0.5),
        DroneKind::Survey => ("drone-sphere", -0.6),
        DroneKind::Farm | DroneKind::Courier => return None,
    };
    let model = model(name)?;
    let mut shape = Shape::default();
    shape.place(model, [0.0; 3], 0.0, None);
    part(&mut shape, [0.0, below, 0.3], [0.1, 0.05, 0.1], Paint::Warm);
    if kind == DroneKind::Security {
        part(
            &mut shape,
            [0.0, 0.55, -0.15],
            [0.09, 0.05, 0.09],
            Paint::Beacon,
        );
    }
    Some(shape)
}

/// The shared mesh of a drone of `kind`.
pub fn drone(kind: DroneKind, far: bool) -> Option<Part> {
    // Far off a drone is a speck under its lamp.
    if far {
        static SPECK: OnceLock<Option<Arc<StaticMesh>>> = OnceLock::new();
        return SPECK
            .get_or_init(|| {
                let mut shape = Shape::default();
                part(
                    &mut shape,
                    [0.0, 0.0, 0.0],
                    [0.6, 0.18, 0.6],
                    Paint::DarkSteel,
                );
                part(
                    &mut shape,
                    [0.0, -0.24, 0.0],
                    [0.16, 0.08, 0.16],
                    Paint::Warm,
                );
                shape.mesh()
            })
            .clone()
            .map(|mesh| (mesh, PROP_SLOT));
    }
    static MESHES: OnceLock<Vec<Option<Arc<StaticMesh>>>> = OnceLock::new();
    let meshes = MESHES.get_or_init(|| {
        DRONES
            .map(|kind| {
                drone_model(kind)
                    .unwrap_or_else(|| drone_shape(kind))
                    .mesh()
            })
            .to_vec()
    });
    let mesh = meshes[DRONES.iter().position(|&k| k == kind)?].clone()?;
    Some((mesh, PROP_SLOT))
}

/// The kinds of standing thing: each has its own farthest distance.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Lamps,
    Containers,
    Works,
    Trees,
    /// The houses and tenements of a town's streets.
    Homes,
}

impl Kind {
    fn far(self) -> f64 {
        match self {
            Kind::Lamps => 1_100.0,
            Kind::Containers => 1_800.0,
            Kind::Works => 3_500.0,
            Kind::Trees => 1_400.0,
            Kind::Homes => 6_000.0,
        }
    }
}

/// Shapes by kind, detail, colour map slot and square.
type Squares = BTreeMap<(Kind, Shown, u32, i32, i32), Shape>;

/// The shape of the square `at` lies in, and the place of `at` in it.
fn square(
    squares: &mut Squares,
    kind: Kind,
    shown: Shown,
    slot: u32,
    at: [f64; 2],
) -> (&mut Shape, [f64; 2]) {
    let cell = at.map(|v| (v / CHUNK).floor() as i32);
    let middle = cell.map(|v| (f64::from(v) + 0.5) * CHUNK);
    (
        squares
            .entry((kind, shown, slot, cell[0], cell[1]))
            .or_default(),
        [at[0] - middle[0], at[1] - middle[1]],
    )
}

fn lamp(shape: &mut Shape, [x, z]: [f64; 2], ground: f64, lamp: &Lamp, cool: bool, seed: u32) {
    let height = if lamp.tall { 8.6 } else { 6.2 };
    if let Some((_, model, metal)) = street_fixture(seed) {
        let swap = if metal != Paint::DarkSteel {
            Some((Paint::DarkSteel, metal))
        } else {
            cool.then_some((Paint::Warm, Paint::Cool))
        };
        let scale = height / model.heights()[1].max(1.0);
        shape.place_scaled(model, [x, ground, z], lamp.yaw, [scale; 3], swap);
        return;
    }
    let (sin, cos) = lamp.yaw.sin_cos();
    shape.block(
        [x, ground + height * 0.5, z],
        [0.09, height * 0.5, 0.09],
        lamp.yaw,
        Paint::Steel,
        Paint::Steel,
    );
    let reach = if lamp.tall { 1.7 } else { 1.1 };
    let top = ground + height;
    shape.block(
        [x + cos * reach * 0.5, top, z + sin * reach * 0.5],
        [reach * 0.5, 0.06, 0.06],
        lamp.yaw,
        Paint::DarkSteel,
        Paint::DarkSteel,
    );
    let light = if cool { Paint::Cool } else { Paint::Warm };
    // A flat dark hood over a lens that shows from the sides and beneath.
    let head = [x + cos * reach, z + sin * reach];
    shape.block(
        [head[0], top + 0.07, head[1]],
        [0.4, 0.05, 0.22],
        lamp.yaw,
        Paint::DarkSteel,
        Paint::DarkSteel,
    );
    shape.block(
        [head[0], top - 0.09, head[1]],
        [0.46, 0.11, 0.28],
        lamp.yaw,
        light,
        light,
    );
}

/// A lamp too far off for its shape to show: a post and its lit head.
fn far_lamp(shape: &mut Shape, [x, z]: [f64; 2], ground: f64, lamp: &Lamp, cool: bool) {
    let (height, reach) = if lamp.tall { (8.4, 1.7) } else { (5.2, 0.0) };
    shape.block(
        [x, ground + height * 0.5, z],
        [0.1, height * 0.5, 0.1],
        lamp.yaw,
        Paint::DarkSteel,
        Paint::DarkSteel,
    );
    let (sin, cos) = lamp.yaw.sin_cos();
    let light = if cool { Paint::Cool } else { Paint::Warm };
    shape.block(
        [x + cos * reach, ground + height, z + sin * reach],
        [0.36, 0.12, 0.24],
        lamp.yaw,
        light,
        light,
    );
}

fn container(shape: &mut Shape, [x, z]: [f64; 2], ground: f64, item: &Container) {
    // A twenty-foot box, 2.6 m high.
    const HALF: [f64; 3] = [3.05, 1.29, 1.22];
    let (sin, cos) = item.yaw.sin_cos();
    for level in 0..item.stack {
        let paint = [Paint::Rust, Paint::Blue, Paint::Green, Paint::Ochre]
            [usize::from(item.paint + level * 3) % 4];
        let y = ground + HALF[1] + f64::from(level) * 2.62;
        shape.block([x, y, z], HALF, item.yaw, paint, Paint::DarkSteel);
        // The frame at each end and ribs along the sides.
        for end in [-1.0, -0.5, 0.0, 0.5, 1.0] {
            let off = end * (HALF[0] - 0.07);
            let wide = if end == 1.0 || end == -1.0 {
                0.09
            } else {
                0.05
            };
            shape.block(
                [x + cos * off, y, z + sin * off],
                [wide, HALF[1] + 0.01, HALF[2] + 0.04],
                item.yaw,
                Paint::DarkSteel,
                Paint::DarkSteel,
            );
        }
    }
}

/// A bought container, or a stack of them. Its length runs along the model's z
/// and along `yaw` on the ground.
fn bought_container(
    shape: &mut Shape,
    model: &Model,
    [x, z]: [f64; 2],
    ground: f64,
    item: &Container,
) {
    let [low, high] = model.heights();
    for level in 0..item.stack {
        let y = ground - low + f64::from(level) * (high - low - 0.06);
        shape.place(
            model,
            [x, y, z],
            item.yaw - std::f64::consts::FRAC_PI_2,
            None,
        );
    }
}

/// The scenery tree a planted one is, when the art has them.
fn tree_mesh(tree: &Tree) -> Option<&'static Arc<StaticMesh>> {
    let meshes = TREES.get()?;
    meshes.get(usize::from(tree.kind) % meshes.len().max(1))
}

fn tree(shape: &mut Shape, [x, z]: [f64; 2], ground: f64, tree: &Tree) {
    let height = tree.height;
    if let Some(mesh) = tree_mesh(tree) {
        // Turned about its trunk by where it stands, and sunk a little into the ground.
        let yaw = (x * 12.9898 + z * 78.233).sin() * 43_758.545_3;
        let (sin, cos) = ((yaw - yaw.floor()) * std::f64::consts::TAU).sin_cos();
        let (sin, cos) = (sin as f32, cos as f32);
        let size = height as f32;
        shape.vertices.extend(mesh.vertices.iter().map(|corner| {
            let [px, py, pz] = corner.position;
            let [nx, ny, nz] = corner.normal;
            ffe_render::MeshVertex {
                position: [
                    x as f32 + (px * cos - pz * sin) * size,
                    ground as f32 + py * size,
                    z as f32 + (px * sin + pz * cos) * size,
                ],
                normal: [nx * cos - nz * sin, ny, nx * sin + nz * cos],
                ..*corner
            }
        }));
        return;
    }
    shape.block(
        [x, ground + height * 0.2, z],
        [0.16, height * 0.2, 0.16],
        0.6,
        Paint::Trunk,
        Paint::Trunk,
    );
    if tree.kind % 3 == 2 {
        // A conifer: three skirts.
        for k in 0..3 {
            let k = f64::from(k);
            shape.cone(
                [x, ground + height * (0.25 + 0.2 * k), z],
                height * (0.27 - 0.055 * k),
                height * 0.4,
                Paint::Pine,
            );
        }
    } else {
        // A broad crown: a cone up and a shallow one down from its waist.
        let paint = if tree.kind % 3 == 0 {
            Paint::Leaf
        } else {
            Paint::DarkLeaf
        };
        let waist = ground + height * 0.55;
        let radius = height * 0.3;
        shape.cone([x, waist, z], radius, height * 0.45, paint);
        shape.cone([x, waist + 0.01, z], radius, -height * 0.24, paint);
        shape.cone(
            [x, waist + height * 0.14, z],
            radius * 0.72,
            height * 0.38,
            paint,
        );
    }
}

/// The name of the fitting model in the prop catalog.
fn fitting_model(item: &Fitting) -> String {
    let name = match item.kind {
        FittingKind::SphereTank => "tank-sphere",
        FittingKind::UprightTank => "tank-upright",
        FittingKind::LongTank => "tank-long",
        FittingKind::BulkTank => "tank-bulk",
        FittingKind::LargeTank => "tank-large",
        FittingKind::ProcessTank => "tank-process",
        FittingKind::Drums => "drums",
        FittingKind::Habitat => "habitat",
        FittingKind::Hangar => "hangar",
        FittingKind::Dome => "dome",
        FittingKind::BioZone => "biozone",
        FittingKind::Solar => "solar",
        FittingKind::SolarLong => "solar-long",
        FittingKind::LandingZone => "pad",
        FittingKind::RadarMast => "mast-radar",
        FittingKind::CommsMast => "mast-comms",
        FittingKind::Dish => "dish",
        FittingKind::Generator => "generator",
        FittingKind::Factory => "factory",
        FittingKind::Slum => "slum",
        FittingKind::Gateway => "gateway",
        // Drawn from plain shapes, with its rotor apart: see `turbine_tower`.
        FittingKind::WindTurbine => "wind-turbine",
        FittingKind::Industrial => "industrial",
        FittingKind::Relay => "relay",
        FittingKind::Billboard => "billboard",
        FittingKind::Tech => "tech",
        FittingKind::Hq => "hq",
        FittingKind::Office => "office",
        FittingKind::Home => return format!("home-{}", item.paint % HOME_MODELS),
        FittingKind::Cabin => return format!("cabin-{}", item.paint % CABIN_MODELS),
    };
    name.to_owned()
}

/// One licensed building variation for technology sites in the city.
fn technology_variant() -> Option<&'static Model> {
    static TECH: OnceLock<Option<Model>> = OnceLock::new();
    TECH.get_or_init(|| {
        let art = crate::modern_station::retained_mesh(port_file("scifi-building/model.x")?)?;
        let [low, high] = art.bounds;
        let centre = [(low[0] + high[0]) * 0.5, low[1], (low[2] + high[2]) * 0.5];
        let size = FittingKind::Tech.size();
        let scale = (0..3)
            .map(|k| size[k] as f32 / (high[k] - low[k]).max(0.01))
            .fold(1.0, f32::min);
        let corners = art
            .vertices
            .iter()
            .map(|vertex| MeshVertex {
                position: std::array::from_fn(|k| (vertex.position[k] - centre[k]) * scale),
                ..*vertex
            })
            .collect();
        Some(Model {
            slot: PROP_SLOT,
            variants: 1,
            corners,
        })
    })
    .as_ref()
}

/// A tank or colony piece, near and far: the bought model where the art has
/// it, else a plain block of its size.
fn fitting(squares: &mut Squares, item: &Fitting, ground: f64) {
    let name = fitting_model(item);
    let name = name.as_str();
    // Its foot is a little in the ground, so no light shows under it.
    let foot = ground - 0.15;
    let [east, north] = item.at.map(|v| (v * 4.0).round() as i32 as u32);
    let variant = item.kind == FittingKind::Tech
        && crate::modern_world::pcg(east.rotate_left(16) ^ north) & 3 == 0;
    let alternate = variant.then(technology_variant).flatten();
    let Some(near) = alternate.or_else(|| model(name)) else {
        let [wide, mut tall, deep] = item.kind.size();
        // With no art a landing zone is only its deck, not a block that high.
        if item.kind == FittingKind::LandingZone {
            tall = 0.4;
        }
        let (shape, [x, z]) = square(squares, Kind::Works, Shown::Always, PROP_SLOT, item.at);
        shape.block(
            [x, foot + tall * 0.5, z],
            [wide * 0.5, tall * 0.5, deep * 0.5],
            item.yaw,
            Paint::Steel,
            Paint::DarkSteel,
        );
        return;
    };
    // Drums are specks far off and are left out; what has no plainer shape
    // keeps its own.
    let far = alternate
        .or_else(|| model(&format!("{name}/low")))
        .or_else(|| (item.kind != FittingKind::Drums).then_some(near));
    let shapes = if far.is_some_and(|far| std::ptr::eq(near, far)) {
        [(Shown::Always, Some(near)), (Shown::Far, None)]
    } else {
        [(Shown::Near, Some(near)), (Shown::Far, far)]
    };
    for (shown, model) in shapes
        .into_iter()
        .filter_map(|(shown, model)| model.map(|model| (shown, model)))
    {
        // Each billboard shows its own advert, chosen by where it stands.
        let paint = if item.kind == FittingKind::Billboard {
            (item.at[0] * 7.3 + item.at[1] * 3.1).abs() as u32 as u8
        } else {
            item.paint
        };
        let slot = model.painted(paint);
        let (shape, [x, z]) = square(squares, Kind::Works, shown, slot, item.at);
        shape.place(model, [x, foot, z], item.yaw, None);
    }
}

/// How tall a refinery's flare stack stands, metres: clear of its tanks.
pub const FLARE_HEIGHT: f64 = 24.0;
/// Tanks this near one another are one works, with one flare.
const WORKS_REACH: f64 = 60.0;

/// Where the flare stacks of a settlement's refineries stand, metres east and
/// north: one to each group of process tanks, at a corner of the first one's
/// own ground. Polluted towns have open works alongside sealed housing.
pub fn flares(
    parts: &[ffe_core::settlement::Part],
    fittings: &[Fitting],
    polluted: bool,
) -> Vec<[f64; 2]> {
    let domes: Vec<_> = parts
        .iter()
        .filter(|part| {
            part.shape == ffe_core::settlement::Shape::Dome
                && part.material == ffe_core::settlement::Material::Glass
        })
        .map(|part| (part.at, part.size[0] * 0.5))
        .collect();
    if !polluted && !domes.is_empty() {
        return Vec::new();
    }
    let mut works: Vec<[f64; 2]> = Vec::new();
    let mut stacks = Vec::new();
    for item in fittings {
        if item.kind != FittingKind::ProcessTank
            || works
                .iter()
                .any(|at| (at[0] - item.at[0]).hypot(at[1] - item.at[1]) < WORKS_REACH)
        {
            continue;
        }
        let (sin, cos) = item.yaw.sin_cos();
        let [x, z] = [4.2, 4.2];
        let at = [
            item.at[0] + x * cos - z * sin,
            item.at[1] + x * sin + z * cos,
        ];
        if !crate::modern_floor::indoors(&domes, at) {
            works.push(item.at);
            stacks.push(at);
        }
    }
    stacks
}

/// How high a wind turbine's rotor turns above its foot, and how far in front
/// of the tower, metres.
pub const TURBINE_HUB: f64 = 55.0;
pub const TURBINE_REACH: f64 = 3.9;
/// A blade's length from the hub's middle, metres.
const BLADE: f64 = 27.0;

/// The standing part of a wind turbine: a tapering white tower and the nacelle
/// on top of it, with a beacon for what flies by.
fn turbine_tower(squares: &mut Squares, item: &Fitting, ground: f64) {
    let (sin, cos) = item.yaw.sin_cos();
    for shown in [Shown::Near, Shown::Far] {
        let (shape, [x, z]) = square(squares, Kind::Works, shown, PROP_SLOT, item.at);
        let foot = ground - 0.2;
        for (k, radius) in [2.0, 1.7, 1.4, 1.15].into_iter().enumerate() {
            let tall = TURBINE_HUB * 0.25;
            shape.pipe([x, foot + k as f64 * tall, z], radius, tall, Paint::White);
        }
        let top = foot + TURBINE_HUB;
        // The nacelle lies along the model's depth, towards the wind.
        let ahead = |far: f64, up: f64| [x - far * sin, top + up, z + far * cos];
        shape.block(
            ahead(0.0, 0.0),
            [1.35, 1.35, 3.1],
            item.yaw,
            Paint::White,
            Paint::Steel,
        );
        shape.block(
            ahead(-1.0, 1.55),
            [0.25, 0.25, 0.25],
            item.yaw,
            Paint::Beacon,
            Paint::Beacon,
        );
    }
}

/// A wind turbine's three blades about its hub, in the x-y plane.
pub fn rotor() -> Option<Part> {
    static MESH: OnceLock<Option<Arc<StaticMesh>>> = OnceLock::new();
    MESH.get_or_init(|| {
        let mut shape = Shape::default();
        part(&mut shape, [0.0; 3], [0.95, 0.95, 0.8], Paint::White);
        for blade in 0..3 {
            let (sin, cos) = (f64::from(blade) * std::f64::consts::TAU / 3.0).sin_cos();
            // `out` along the blade, `across` its width.
            let at = |out: f64, across: f64, z: f64| {
                [out * cos - across * sin, out * sin + across * cos, z]
            };
            let outline = [
                (0.8, -0.5),
                (5.0, -0.9),
                (BLADE, -0.25),
                (BLADE, 0.2),
                (5.0, 2.0),
                (0.8, 0.6),
            ];
            // A face to each side, a little apart so they do not fight for
            // the same depth.
            let [a, b, c, d, e, f] = outline.map(|(out, across)| at(out, across, 0.4));
            shape.quad([a, b, e, f], Paint::White);
            shape.quad([b, c, d, e], Paint::White);
            let [a, b, c, d, e, f] = outline.map(|(out, across)| at(out, across, 0.05));
            shape.quad([f, e, b, a], Paint::White);
            shape.quad([e, d, c, b], Paint::White);
        }
        shape.mesh()
    })
    .clone()
    .map(|mesh| (mesh, PROP_SLOT))
}

/// A flare stack: a thin steel pipe with a dark burner at its head.
fn flare_stack(squares: &mut Squares, at: [f64; 2], ground: f64) {
    for shown in [Shown::Near, Shown::Far] {
        let (shape, [x, z]) = square(squares, Kind::Works, shown, PROP_SLOT, at);
        shape.pipe(
            [x, ground - 0.15, z],
            0.45,
            FLARE_HEIGHT - 1.4,
            Paint::Steel,
        );
        shape.pipe([x, ground + FLARE_HEIGHT - 1.6, z], 0.75, 1.6, Paint::Black);
    }
}

/// Where a works' stacks let out their smoke: the tops of the factory model's
/// tallest parts, turned and set where the works stands. Metres east, up from
/// its foot and north in the settlement's frame.
pub fn stacks(item: &Fitting) -> Vec<[f64; 3]> {
    if item.kind != FittingKind::Factory {
        return Vec::new();
    }
    // One plume to each run of roofline 7 metres across, the three tallest.
    static TOPS: OnceLock<Vec<[f32; 3]>> = OnceLock::new();
    let tops = TOPS.get_or_init(|| {
        let Some(model) = model("factory") else {
            return Vec::new();
        };
        let height = |corner: &MeshVertex| corner.position[1];
        let top = model.corners.iter().map(height).fold(f32::MIN, f32::max);
        let low = model.corners.iter().map(height).fold(f32::MAX, f32::min);
        let cut = top - (top - low) * 0.06;
        let mut found: Vec<[f32; 3]> = Vec::new();
        for corner in model.corners.iter().filter(|corner| height(corner) >= cut) {
            let [x, _, z] = corner.position;
            match found.iter_mut().find(|f| (f[0] - x).hypot(f[2] - z) < 7.0) {
                Some(near) => {
                    if corner.position[1] > near[1] {
                        *near = corner.position;
                    }
                }
                None => found.push(corner.position),
            }
        }
        found.sort_by(|a, b| b[1].total_cmp(&a[1]));
        found.truncate(3);
        found
    });
    let (sin, cos) = item.yaw.sin_cos();
    tops.iter()
        .map(|&[x, y, z]| {
            let (x, z) = (f64::from(x), f64::from(z));
            [
                item.at[0] + x * cos - z * sin,
                f64::from(y),
                item.at[1] + x * sin + z * cos,
            ]
        })
        .collect()
}

/// A house or tenement of the bought models standing where the planner laid a
/// plain lot: the town's own buildings, in the style of its tech and means.
#[derive(Debug, Clone, PartialEq)]
pub struct Dwelling {
    /// The lot it replaces.
    pub part: Lot,
    name: String,
    yaw: f64,
    scale: [f64; 3],
    paint: u8,
    /// Whether it has the full model for close up as well as the plain one for afar.
    detailed: bool,
}

/// How a house's lot compares with the model: the smallest and largest stretch.
const HOME_STRETCH: [f64; 2] = [0.85, 1.25];
/// A lot narrower than this both ways takes a pod, since a house shrunk to it
/// would have storeys too low to stand in.
const SMALL_LOT: f64 = 8.5;
/// The small houses, at their authored sizes.
const PODS: u64 = 2;

/// The width, height and depth of an authored model.
fn extent(model: &Model) -> [f64; 3] {
    let mut low = [f64::INFINITY; 3];
    let mut high = [f64::NEG_INFINITY; 3];
    for corner in &model.corners {
        for k in 0..3 {
            low[k] = low[k].min(f64::from(corner.position[k]));
            high[k] = high[k].max(f64::from(corner.position[k]));
        }
    }
    std::array::from_fn(|k| (high[k] - low[k]).max(0.1))
}

/// A hash of where a lot stands.
fn lot_hash(at: [f64; 2]) -> u64 {
    let key = (at[0].round() as i64 as u64).rotate_left(32) ^ at[1].round() as i64 as u64;
    let mut hash = key.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    hash ^= hash >> 29;
    hash.wrapping_mul(0xbf58_476d_1ce4_e5b9) >> 16
}

/// The direction from `at` to the nearest point of a road, east and north.
fn towards_road(at: [f64; 2], routes: &[Route]) -> Option<[f64; 2]> {
    let mut best: Option<(f64, [f64; 2])> = None;
    for route in routes {
        for pair in route.points.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let edge = [b[0] - a[0], b[1] - a[1]];
            let length2 = (edge[0] * edge[0] + edge[1] * edge[1]).max(1e-9);
            let along =
                (((at[0] - a[0]) * edge[0] + (at[1] - a[1]) * edge[1]) / length2).clamp(0.0, 1.0);
            let near = [a[0] + edge[0] * along, a[1] + edge[1] * along];
            let to = [near[0] - at[0], near[1] - at[1]];
            let range = to[0] * to[0] + to[1] * to[1];
            if best.is_none_or(|(least, _)| range < least) {
                best = Some((range, to));
            }
        }
    }
    best.map(|(_, to)| to)
}

/// Take the houses and apartment blocks out of `parts` and give them models,
/// where the art has them: cabins on the frontier, the housing collection's
/// houses elsewhere, and the cyberpunk tenements in the poor and the dense
/// places. Each faces its street. `rundown` says the place is poor and grimy.
pub fn dwellings(
    parts: &mut Vec<Lot>,
    tier: Tier,
    rundown: bool,
    routes: &[Route],
) -> Vec<Dwelling> {
    let frontier = tier == Tier::Frontier;
    let (Some(home), Some(slum)) = (
        model(if frontier { "cabin-0" } else { "home-0" }),
        model("slum"),
    ) else {
        return Vec::new();
    };
    let _ = (home, slum);
    // Under a dome there is only room for small homes, at their true size.
    let domes: Vec<([f64; 2], f64)> = parts
        .iter()
        .filter(|part| {
            part.shape == Form::Dome && part.material == ffe_core::settlement::Material::Glass
        })
        .map(|part| (part.at, part.size[0] * 0.5))
        .collect();
    let mut found: Vec<Dwelling> = Vec::new();
    let mut kept = Vec::with_capacity(parts.len());
    for part in parts.drain(..) {
        let [width, height, depth] = part.size;
        let hash = lot_hash(part.at);
        let wall = matches!(part.material, Material::Wall(_));
        // A glazed ridge is a greenhouse, not a house.
        let house = (part.shape == Form::Gable
            && part.material != ffe_core::settlement::Material::Glass)
            || (part.shape == Form::Block && wall && height <= 9.0 && width <= 16.0);
        let flats = part.shape == Form::Block
            && wall
            && !frontier
            && width >= 24.0
            && depth <= 19.0
            && height >= 13.0
            && (rundown || hash % 100 < 30);
        // The planner's towers are the tall glass offices of the bought model,
        // most of them (the rest stay as they were, for variety).
        let office = matches!(part.shape, Form::Tower | Form::Spire)
            && !frontier
            && hash % 100 < 70
            && model("office").is_some();
        let sealed = crate::modern_floor::indoors(&domes, part.at);
        // A dome's blocks are tall narrow houses, not plain boxes.
        let townhouse = sealed && part.shape == Form::Block && height > 8.0;
        let pod = (house && (sealed || (!frontier && width.max(depth) < SMALL_LOT))) && !townhouse;
        let name = if townhouse {
            "townhouse".to_owned()
        } else if pod {
            format!("pod-{}", hash % PODS)
        } else if office {
            "office".to_owned()
        } else if flats {
            "slum".to_owned()
        } else if house && frontier {
            format!("cabin-{}", hash % u64::from(CABIN_MODELS))
        } else if house {
            format!("home-{}", hash % u64::from(HOME_MODELS))
        } else {
            kept.push(part);
            continue;
        };
        let Some(base) = model(&name) else {
            kept.push(part);
            continue;
        };
        let [wide, tall, deep] = extent(base);
        let stretch = |lot: f64, own: f64| (lot / own).clamp(HOME_STRETCH[0], HOME_STRETCH[1]);
        let mut scale = [stretch(width, wide), 1.0, stretch(depth, deep)];
        // Small homes keep their own proportions, near their own size.
        if pod || townhouse {
            let fit = ((width / wide + depth / deep) * 0.5).clamp(0.82, 1.05);
            scale = [fit; 3];
        }
        scale[1] = if pod || townhouse {
            scale[1]
        } else if office {
            (height / tall).clamp(0.7, 1.6)
        } else if flats {
            (height / tall).clamp(0.6, 1.25)
        } else {
            (scale[0] + scale[2]) * 0.5
        };
        // The front looks along the model's +z: turn it to the street.
        let mut yaw = part.yaw;
        if let Some(to) = towards_road(part.at, routes) {
            let front = [-yaw.sin(), yaw.cos()];
            if front[0] * to[0] + front[1] * to[1] < 0.0 {
                yaw += std::f64::consts::PI;
            }
        }
        found.push(Dwelling {
            part,
            name,
            yaw,
            scale,
            paint: (hash >> 8) as u8,
            // Every house has the full model for when the player is close and the simplified
            // one beyond `Shown::DETAIL`; only the one in range is drawn.
            detailed: true,
        });
    }
    *parts = kept;
    found
}

/// The meshes of the town's houses and tenements, each on the ground under it.
pub fn build_dwellings(
    dwellings: &[Dwelling],
    ground: impl Fn([f64; 2]) -> Option<f64>,
) -> Vec<Chunk> {
    let mut squares = Squares::new();
    for item in dwellings {
        let Some(height) = ground(item.part.at) else {
            continue;
        };
        let foot = height - 0.15;
        let Some(near) = model(&item.name) else {
            continue;
        };
        let far = model(&format!("{}/low", item.name)).unwrap_or(near);
        let shapes = if item.detailed && !std::ptr::eq(near, far) {
            vec![(Shown::Near, near), (Shown::Far, far)]
        } else {
            vec![(Shown::Always, far)]
        };
        for (shown, model) in shapes {
            let slot = model.painted(item.paint);
            let (shape, [x, z]) = square(&mut squares, Kind::Homes, shown, slot, item.part.at);
            shape.place_scaled(model, [x, foot, z], item.yaw, item.scale, None);
        }
    }
    squares
        .into_iter()
        .flat_map(|((kind, shown, slot, east, north), shape)| {
            shape.meshes().into_iter().map(move |mesh| Chunk {
                middle: [east, north].map(|v| (f64::from(v) + 0.5) * CHUNK),
                far: kind.far(),
                shown,
                slot,
                mesh,
            })
        })
        .collect()
}

/// The meshes of a settlement's standing things, each on the ground under it.
pub fn build(
    lamps: &[Lamp],
    containers: &[Container],
    fittings: &[Fitting],
    flares: &[[f64; 2]],
    trees: &[Tree],
    cool_lights: bool,
    seed: u32,
    ground: impl Fn([f64; 2]) -> Option<f64>,
) -> Vec<Chunk> {
    let mut squares = Squares::new();
    for item in lamps {
        if let Some(height) = ground(item.at) {
            let lamps = Kind::Lamps;
            let (shape, at) = square(&mut squares, lamps, Shown::Near, PROP_SLOT, item.at);
            lamp(shape, at, height, item, cool_lights, seed);
            let (shape, at) = square(&mut squares, lamps, Shown::Far, PROP_SLOT, item.at);
            far_lamp(shape, at, height, item, cool_lights);
        }
    }
    for item in containers {
        if let Some(height) = ground(item.at) {
            let boxes = Kind::Containers;
            let name = if model("container-cyber").is_some() {
                "container-cyber"
            } else {
                "container"
            };
            if let Some(high) = model(name) {
                if let Some(low) = model(&format!("{name}/low")) {
                    for (shown, model) in [(Shown::Near, high), (Shown::Far, low)] {
                        let slot = model.painted(item.paint);
                        let (shape, at) = square(&mut squares, boxes, shown, slot, item.at);
                        bought_container(shape, model, at, height, item);
                    }
                } else {
                    let slot = high.painted(item.paint);
                    let (shape, at) = square(&mut squares, boxes, Shown::Always, slot, item.at);
                    bought_container(shape, high, at, height, item);
                }
            } else {
                // The plain ones are cheap enough at any distance.
                let (shape, at) = square(&mut squares, boxes, Shown::Always, PROP_SLOT, item.at);
                container(shape, at, height, item);
            }
        }
    }
    for item in fittings {
        if let Some(height) = ground(item.at) {
            if item.kind == FittingKind::WindTurbine {
                turbine_tower(&mut squares, item, height);
            } else {
                fitting(&mut squares, item, height);
            }
        }
    }
    for &at in flares {
        if let Some(height) = ground(at) {
            flare_stack(&mut squares, at, height);
        }
    }
    for item in trees {
        if let Some(height) = ground(item.at) {
            let trees = Kind::Trees;
            let slot = if tree_mesh(item).is_some() {
                TREE_SLOT
            } else {
                PROP_SLOT
            };
            let (shape, at) = square(&mut squares, trees, Shown::Always, slot, item.at);
            tree(shape, at, height - 0.2, item);
        }
    }
    squares
        .into_iter()
        .flat_map(|((kind, shown, slot, east, north), shape)| {
            shape.meshes().into_iter().map(move |mesh| Chunk {
                middle: [east, north].map(|v| (f64::from(v) + 0.5) * CHUNK),
                far: kind.far(),
                shown,
                slot,
                mesh,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_port_models_load_from_the_shipped_assets() {
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets");
        let art = crate::art_source::ArtSource::Folder(root);
        let files = read_port_files(&art);
        for path in PORT_FILE_PATHS {
            assert!(files.contains_key(path), "Ports/{path} is missing");
        }
        for path in PORT_FILE_PATHS.iter().filter(|p| p.ends_with("model.x")) {
            let mesh = crate::modern_station::retained_mesh(&files[path]);
            assert!(mesh.is_some(), "Ports/{path} does not parse as a mesh");
        }
    }

    #[test]
    fn a_prop_can_supply_its_own_distant_obj() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("Props/test");
        std::fs::create_dir_all(folder.join("lod")).unwrap();
        let manifest = "mesh = \"mesh.obj\"\nplacement = [1.0, 1.0, 0.0]\n";
        std::fs::write(
            folder.join("model.toml"),
            format!("{manifest}low_mesh = \"lod/low.obj\""),
        )
        .unwrap();
        let vertices = "v 0 0 0\nv 1 0 0\nv 0 1 1\nv 1 1 1\n";
        std::fs::write(
            folder.join("mesh.obj"),
            format!("{vertices}f 1 2 3\nf 2 4 3\n"),
        )
        .unwrap();
        std::fs::write(folder.join("lod/low.obj"), format!("{vertices}f 1 2 3\n")).unwrap();
        let art = crate::art_source::ArtSource::Folder(root.path().to_path_buf());
        let (high, _) = load_original_prop(&art, "test", PROP_SLOT + 1, false).unwrap();
        let (low, _) = load_original_prop(&art, "test", PROP_SLOT + 2, true).unwrap();
        assert_eq!(high.corners.len(), 6);
        assert_eq!(low.corners.len(), 3);
        assert_eq!(high.corners[0].position, low.corners[0].position);
    }

    #[test]
    #[ignore = "requires the local original prop folders"]
    fn every_prop_loads_from_asset_folders() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
        let source = std::env::var_os("FFERS_TEST_PROP_ASSET_BIN").map_or_else(
            || crate::art_source::ArtSource::Folder(root),
            |path| {
                let path = std::path::PathBuf::from(path);
                let pack = Arc::new(ffe_content::art_pack::IndexedPack::open(&path).unwrap());
                crate::art_source::ArtSource::Indexed { path, pack }
            },
        );
        let mut names = std::collections::BTreeSet::new();
        source.object_folders("Props", &mut names);
        assert_eq!(names.len(), 53);
        for name in names {
            let height = match name.as_str() {
                "lamp-road" => Some(8.4),
                "lamp-post" => Some(5.2),
                "lamp-kloworks" => Some(6.6),
                _ => None,
            };
            if let Some(height) = height {
                let model = load_original_lamp(&source, &name, height).unwrap().unwrap();
                assert!(!model.corners.is_empty(), "{name}");
                assert!(model
                    .corners
                    .iter()
                    .any(|corner| corner.uv == Paint::Warm.uv()));
                continue;
            }
            let (model, material) = load_original_prop(&source, &name, PROP_SLOT + 1, false)
                .unwrap_or_else(|error| panic!("{name}: {error}"));
            assert!(!model.corners.is_empty(), "{name}");
            assert!(material.is_some(), "{name}");
        }
    }

    #[test]
    #[ignore = "requires the locally supplied original street-light OBJ"]
    fn original_street_lights_keep_every_polygon() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
        let loose = crate::art_source::ArtSource::Folder(root);
        let indexed = std::env::var_os("FFERS_TEST_PROP_ASSET_BIN").map(|path| {
            let path = std::path::PathBuf::from(path);
            let pack = Arc::new(ffe_content::art_pack::IndexedPack::open(&path).unwrap());
            crate::art_source::ArtSource::Indexed { path, pack }
        });
        for (name, object, height) in [
            ("lamp-road", "Street_Light_1_(grey)_Plane.002", 8.4),
            ("lamp-post", "Street_Light_2_(grey)_Plane.013", 5.2),
        ] {
            let model = load_original_lamp(&loose, name, height).unwrap().unwrap();
            let path = format!("Props/{name}/model.obj");
            let bytes = loose.read(&path).unwrap();
            let mut selected = false;
            let mut expected = 0;
            for line in std::str::from_utf8(&bytes).unwrap().lines() {
                if let Some(name) = line.strip_prefix("o ") {
                    selected = name.trim() == object;
                } else if selected {
                    if let Some(face) = line.strip_prefix("f ") {
                        expected += face.split_whitespace().count() - 2;
                    }
                }
            }
            assert_eq!(model.corners.len(), expected * 3);
            assert!((model.heights()[1] - height).abs() < 1.0e-6);
            assert!(model
                .corners
                .iter()
                .any(|corner| corner.uv == Paint::Warm.uv()));
            if let Some(indexed) = &indexed {
                let packed = load_original_lamp(indexed, name, height).unwrap().unwrap();
                assert_eq!(packed.corners.len(), model.corners.len());
                assert_eq!(indexed.read(&path).unwrap(), bytes);
            }
        }
    }

    #[test]
    fn each_tank_farm_has_one_flare_on_its_own_ground() {
        let tank = |x: f64, kind: FittingKind| Fitting {
            at: [x, 0.0],
            yaw: 0.0,
            kind,
            paint: 0,
        };
        let fittings = [
            tank(0.0, FittingKind::ProcessTank),
            tank(10.0, FittingKind::ProcessTank),
            tank(300.0, FittingKind::SphereTank),
            tank(500.0, FittingKind::ProcessTank),
        ];
        assert_eq!(flares(&[], &fittings, false), [[4.2, 4.2], [504.2, 4.2]]);
        // Under glass nothing burns.
        let dome = ffe_core::settlement::Part {
            shape: ffe_core::settlement::Shape::Dome,
            material: ffe_core::settlement::Material::Glass,
            at: [0.0, 0.0],
            size: [60.0, 25.0, 60.0],
            yaw: 0.0,
        };
        assert!(flares(&[dome], &fittings, false).is_empty());
        assert_eq!(flares(&[dome], &fittings, true), [[504.2, 4.2]]);
    }

    #[test]
    fn standing_things_are_one_mesh_a_square_on_their_ground() {
        let lamps: Vec<Lamp> = (0..10)
            .map(|k| Lamp {
                at: [10.0 + 60.0 * f64::from(k), 5.0],
                yaw: 1.0,
                tall: k % 2 == 0,
            })
            .collect();
        let containers = [Container {
            at: [20.0, 20.0],
            yaw: 0.0,
            stack: 2,
            paint: 1,
        }];
        let chunks = build(&lamps, &containers, &[], &[], &[], false, 0, |_| Some(3.0));
        // Lamps in the first and second squares, near and far, and the plain
        // containers in the first.
        assert_eq!(chunks.len(), 5);
        assert!(chunks.iter().all(|chunk| {
            chunk.shown.at(0.0) != chunk.shown.at(Shown::DETAIL) || chunk.shown == Shown::Always
        }));
        for chunk in &chunks {
            assert!(chunk.mesh.bounds[0][1] >= 2.9);
            assert!(chunk.far < 2_000.0);
        }
        assert!(texture(PROP_SLOT, None)
            .rgba
            .chunks_exact(4)
            .any(|texel| texel[3] == LIT));
        assert!(build(&lamps, &containers, &[], &[], &[], false, 0, |_| None).is_empty());
        // Without the art a tank is a block of its size, on the ground.
        let tank = Fitting {
            at: [20.0, 20.0],
            yaw: 0.0,
            kind: FittingKind::LargeTank,
            paint: 0,
        };
        let chunks = build(&[], &[], &[tank], &[], &[], false, 0, |_| Some(3.0));
        assert_eq!(chunks.len(), 1);
        let [low, high] = chunks[0].mesh.bounds;
        assert!(low[1] > 2.8 && high[1] > 18.0);
    }

    #[test]
    fn only_a_works_with_its_model_has_stacks() {
        let works = |kind| Fitting {
            at: [10.0, 20.0],
            yaw: 0.3,
            kind,
            paint: 0,
        };
        // Without the art there is no model to find a stack on; and no other
        // kind of fitting smokes.
        assert!(stacks(&works(FittingKind::Factory)).is_empty());
        assert!(stacks(&works(FittingKind::Generator)).is_empty());
    }

    #[test]
    fn without_the_art_the_plain_lots_stay() {
        let lot = |shape| Lot {
            shape,
            material: Material::Wall(1),
            at: [10.0, 20.0],
            size: [10.0, 6.0, 9.0],
            yaw: 0.3,
        };
        let mut parts = vec![lot(Form::Gable), lot(Form::Block)];
        let made = dwellings(&mut parts, Tier::Advanced, true, &[]);
        assert!(made.is_empty());
        assert_eq!(parts.len(), 2);
        assert!(build_dwellings(&made, |_| Some(0.0)).is_empty());
    }
}
