use serde::Deserialize;
use std::collections::BTreeMap;

/// Maps declared for a single resolution tier of one skin.
pub type Maps = BTreeMap<String, String>;

pub const TEXTURE_TIERS: [u32; 4] = [512, 1024, 2048, 4096];

/// The nearest conventional tier by longest edge. Source dimensions are preserved.
pub fn texture_tier(width: u32, height: u32) -> u32 {
    *TEXTURE_TIERS
        .iter()
        .min_by_key(|&&tier| tier.abs_diff(width.max(height)))
        .unwrap()
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Skin {
    pub maps: BTreeMap<String, Maps>,
}

impl Skin {
    /// Prefer the largest available map within budget, then the smallest above it.
    pub fn map_path(&self, name: &str, limit: u32) -> Option<&str> {
        let path = |tier: &u32| {
            self.maps
                .get(&tier.to_string())?
                .get(name)
                .map(String::as_str)
        };
        TEXTURE_TIERS
            .iter()
            .rev()
            .filter(|&&tier| tier <= limit)
            .find_map(path)
            .or_else(|| {
                TEXTURE_TIERS
                    .iter()
                    .filter(|&&tier| tier > limit)
                    .find_map(path)
            })
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelArt {
    /// Original DirectX mesh, relative to the numbered model directory.
    pub mesh: String,
    #[serde(default)]
    pub skins: BTreeMap<String, Skin>,
}

impl ModelArt {
    pub fn read(bytes: &[u8]) -> Result<Self, String> {
        let text = std::str::from_utf8(bytes).map_err(|error| error.to_string())?;
        let manifest: Self = toml::from_str(text).map_err(|error| error.to_string())?;
        if !safe_path(&manifest.mesh) || !manifest.mesh.eq_ignore_ascii_case("model.x") {
            return Err("expected mesh = \"model.x\"".into());
        }
        if !manifest.skins.is_empty() && !manifest.skins.contains_key("skin") {
            return Err("missing default skin".into());
        }
        for (name, skin) in &manifest.skins {
            if skin_slot(name).is_none() || skin.map_path("albedo", 4096).is_none() {
                return Err(format!("{name}: invalid skin name or missing albedo"));
            }
            for (tier, maps) in &skin.maps {
                if !TEXTURE_TIERS.iter().any(|side| side.to_string() == *tier) {
                    return Err(format!("{name}: unknown texture tier {tier}"));
                }
                for (kind, path) in maps {
                    if !matches!(
                        kind.as_str(),
                        "albedo"
                            | "ao"
                            | "normal"
                            | "roughness"
                            | "metallic"
                            | "emissive"
                            | "height"
                    ) || !safe_path(path)
                        || !path.starts_with(&format!("skins/{name}/{tier}/"))
                        || !path.ends_with(".png")
                    {
                        return Err(format!("{name}: invalid {kind} map path {path}"));
                    }
                }
            }
        }
        Ok(manifest)
    }
}

fn safe_path(path: &str) -> bool {
    !path.contains(['\\', ':']) && path.split('/').all(|part| !matches!(part, "" | "." | ".."))
}

/// A source-detail model and its optional material files.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ObjectArt {
    pub mesh: String,
    /// Full-detail OBJ export for sources the runtime cannot read directly.
    pub runtime_mesh: Option<String>,
    /// Optional artist-supplied OBJ for distant settlement views.
    pub low_mesh: Option<String>,
    /// Runtime width, depth reference and bottom height, in metres.
    pub placement: Option<[f32; 3]>,
    pub object: Option<String>,
    #[serde(default)]
    pub objects: Vec<String>,
    /// Optional directory under Props/_sources for a shared original kit.
    pub library: Option<String>,
    pub materials: Option<String>,
    #[serde(default)]
    pub source_textures: Vec<String>,
    #[serde(default)]
    pub maps: Maps,
    /// Optional variants of the object's shared maps, keyed by longest-edge tier.
    #[serde(default)]
    pub texture_tiers: BTreeMap<String, Maps>,
    #[serde(default)]
    pub material_maps: BTreeMap<String, Maps>,
}

impl ObjectArt {
    pub fn read(bytes: &[u8]) -> Result<Self, String> {
        let text = std::str::from_utf8(bytes).map_err(|error| error.to_string())?;
        let manifest: Self = toml::from_str(text).map_err(|error| error.to_string())?;
        if !safe_path(&manifest.mesh)
            || ![".obj", ".fbx", ".blend", ".glb"]
                .iter()
                .any(|extension| manifest.mesh.ends_with(extension))
        {
            return Err("expected a relative original model path".into());
        }
        if [
            manifest.runtime_mesh.as_deref(),
            manifest.low_mesh.as_deref(),
        ]
        .into_iter()
        .flatten()
        .any(|path| !safe_path(path) || !path.ends_with(".obj"))
            || manifest.placement.is_some_and(|[width, depth, bottom]| {
                !width.is_finite()
                    || !depth.is_finite()
                    || !bottom.is_finite()
                    || width <= 0.0
                    || depth <= 0.0
            })
        {
            return Err("invalid runtime mesh or placement".into());
        }
        if manifest
            .library
            .as_deref()
            .is_some_and(|name| !safe_path(name) || name.contains('/'))
            || manifest.source_textures.iter().any(|path| !safe_path(path))
        {
            return Err("invalid source library or texture path".into());
        }
        if manifest
            .materials
            .as_deref()
            .is_some_and(|path| !safe_path(path) || !path.ends_with(".mtl"))
        {
            return Err("expected a relative MTL path".into());
        }
        if manifest
            .texture_tiers
            .keys()
            .any(|tier| !TEXTURE_TIERS.iter().any(|side| side.to_string() == *tier))
        {
            return Err("unknown object texture tier".into());
        }
        for (kind, path) in manifest
            .maps
            .iter()
            .chain(manifest.texture_tiers.values().flatten())
            .chain(manifest.material_maps.values().flatten())
        {
            if !matches!(
                kind.as_str(),
                "albedo"
                    | "albedo_alpha"
                    | "ao"
                    | "normal"
                    | "normal_directx"
                    | "normal_opengl"
                    | "roughness"
                    | "metallic"
                    | "specular"
                    | "metallic_smoothness"
                    | "emissive"
                    | "height"
            ) || !safe_path(path)
                || !(path.ends_with(".png") || path.ends_with(".jpg"))
            {
                return Err(format!("invalid {kind} map path {path}"));
            }
        }
        Ok(manifest)
    }

    pub fn dependencies(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.mesh.as_str())
            .chain(self.materials.as_deref())
            .chain(self.source_textures.iter().map(String::as_str))
            .chain(self.maps.values().map(String::as_str))
            .chain(
                self.texture_tiers
                    .values()
                    .flatten()
                    .map(|(_, path)| path.as_str()),
            )
            .chain(
                self.material_maps
                    .values()
                    .flat_map(|maps| maps.values().map(String::as_str)),
            )
    }
}

pub const FEDERAL_SKIN: u32 = 251;
pub const IMPERIAL_SKIN: u32 = 252;
pub const POLICE_SKIN: u32 = 253;
pub const PIRATE_SKIN: u32 = 254;
pub const MILITARY_SKIN: u32 = 255;

pub fn skin_slot(name: &str) -> Option<u32> {
    match name {
        "skin" => Some(0),
        "skinfederal" => Some(FEDERAL_SKIN),
        "skinimperial" => Some(IMPERIAL_SKIN),
        "skinpolice" => Some(POLICE_SKIN),
        "skinpirate" => Some(PIRATE_SKIN),
        "skinmilitary" => Some(MILITARY_SKIN),
        _ => {
            let suffix = name.strip_prefix("skin")?;
            let slot = suffix.parse::<u32>().ok()?;
            (slot > 0 && slot < FEDERAL_SKIN && slot.to_string() == suffix).then_some(slot)
        }
    }
}

/// The settlement kit uses one atlas and ordered, independently editable meshes.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BuildingArt {
    pub pieces: Vec<String>,
    pub albedo: String,
    pub emissive: String,
    pub normal: String,
    pub specular: String,
}

impl BuildingArt {
    pub const ROOT: &str = "Cities/buildings";
    pub const MANIFEST: &str = "Cities/buildings/models.toml";

    pub fn read(bytes: &[u8]) -> Result<Self, String> {
        let text = std::str::from_utf8(bytes).map_err(|error| error.to_string())?;
        let art: Self = toml::from_str(text).map_err(|error| error.to_string())?;
        let mut names = std::collections::BTreeSet::new();
        if !(1..=64).contains(&art.pieces.len())
            || art
                .pieces
                .iter()
                .any(|name| !safe_path(name) || name.contains('/') || !names.insert(name))
            || [&art.albedo, &art.emissive, &art.normal, &art.specular]
                .into_iter()
                .any(|path| {
                    !safe_path(path) || !path.starts_with("textures/") || !path.ends_with(".png")
                })
        {
            return Err("invalid building kit paths or piece count".into());
        }
        Ok(art)
    }

    pub fn dependencies(&self) -> impl Iterator<Item = String> + '_ {
        self.pieces
            .iter()
            .map(|piece| format!("{}/{piece}/model.obj", Self::ROOT))
            .chain(
                [&self.albedo, &self.emissive, &self.normal, &self.specular]
                    .into_iter()
                    .map(|map| format!("{}/{map}", Self::ROOT)),
            )
    }
}
