//! A player's installed FFED3D, whose art the Modern engine draws with
//! (`docs/notes/ffed3d-modern.md`). Nothing here is part of the game: the
//! files stay in the player's folder and are only read.
//!
//! So far: the `texNNN` textures. FFED3D gives a textured face of the
//! original's models `tex(400 + record)`, `record` being the material's
//! texture record (`material & 0xfff`, `DATA_007811`), and shows it in full
//! colour (`ffed3d-master/win/gfx.cpp` `setMaterial`,
//! `win/w32video.cpp`'s loader: `.png`, then `.dds`, then `.tga`; the port
//! reads PNG). FFED3D's cabin backdrops (`Textures/CABIN<n>.png`) are not used: the
//! owner keeps the port's own.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// FFED3D's texture number for a textured face's record (`400 + record`).
pub fn texture_number(record: u32) -> u32 {
    400 + record
}

/// FFED3D AJ's effect sprites (`Textures/texNNN.png`), drawn by the Modern engine with its own
/// shaders (`docs/notes/ffed3d-modern.md`, "Effects and lighting"): the sun, the alternative
/// sun/flash, the laser, the flash/shield strike and a light's outer glow.
pub const SUN_TEXTURE: u32 = 701;
pub const FLASH_TEXTURE: u32 = 702;
pub const LASER_TEXTURE: u32 = 705;
pub const STRIKE_TEXTURE: u32 = 706;
pub const GLOW_TEXTURE: u32 = 603;

/// A child of `dir` named `name` in any letter case (FFED3D installs keep
/// `MODELS`, `Textures`, `CABIN0.png` and the like).
pub fn find(dir: &Path, name: &str) -> Option<PathBuf> {
    let exact = dir.join(name);
    if exact.exists() {
        return Some(exact);
    }
    std::fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .find(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .eq_ignore_ascii_case(name)
        })
        .map(|entry| entry.path())
}

/// The install's texture folder (`Textures`, or `resources/textures` in the
/// source tree's layout).
pub fn textures_dir(root: &Path) -> Option<PathBuf> {
    find(root, "textures").or_else(|| find(&find(root, "resources")?, "textures"))
}

/// One face of [`Panel`]: its corners in the port's view space and their texture coordinates.
#[derive(Debug, Clone, PartialEq)]
pub struct PanelFace {
    pub colour: [f32; 4],
    pub normals: [[f32; 3]; 3],
    pub positions: [[f32; 3]; 3],
    pub uvs: [[f32; 2]; 3],
}

/// FFED3D's 3-D console: `MODELS/panel.X` with `Textures/panelicons/panel.png`, read once and
/// drawn fixed to the camera in Modern graphics (`docs/notes/ffed3d-modern.md`, "Panel and HUD").
#[derive(Debug, Clone, PartialEq)]
pub struct Panel {
    /// The console's faces, FFED3D's placement already applied.
    pub faces: Vec<PanelFace>,
    /// The console texture (`panel.png`), full colour.
    pub texture: ffe_render::ColourMap,
}

/// FFED3D draws the console with `scale(1.4, 1, 1)` then `translate(-0.35, -1.085, 3.95)` in its
/// Direct3D view space, which the port reads in units where one `.X` unit is 10000 of the
/// original's view units (`DIVIDER`, `docs/notes/ffed3d-modern.md`, "Placement"). A panel vertex
/// `(x, y, z)` therefore lands at `(14000x - 3500, 10000y - 10850, 10000z + 39500)`.
pub fn panel_vertex(p: [f32; 3]) -> [f32; 3] {
    [
        p[0] * 14000.0 - 3500.0,
        p[1] * 10000.0 - 10850.0,
        p[2] * 10000.0 + 39500.0,
    ]
}

/// The panel texture's map id: one fixed texture, uploaded once.
const PANEL_TEXTURE_ID: u64 = 4 << 40;

impl Panel {
    /// Read the console of the FFED3D installed at `root` (`MODELS/panel.X` and
    /// `Textures/panelicons/panel.png`, names in any case). `None` when either file is missing.
    pub fn load(root: &Path) -> Result<Option<Self>, String> {
        Self::from_source(&crate::art_source::ArtSource::Folder(root.to_path_buf()))
    }

    pub fn from_source(source: &crate::art_source::ArtSource) -> Result<Option<Self>, String> {
        let mesh = "MODELS/panel.X";
        let image = "Textures/panelicons/panel.png";
        let Some(mesh_bytes) = source.read(mesh) else {
            return Ok(None);
        };
        let Some(bytes) = source.read(image) else {
            return Ok(None);
        };
        let model = ffe_convert::xfile::read(&mesh_bytes)?;
        let (width, height, rgba) = decode_png(&bytes)?;
        if width == 0 || height == 0 {
            return Err(format!(
                "{}: the panel texture is empty",
                source.describe(image)
            ));
        }
        let texture = ffe_render::ColourMap {
            id: PANEL_TEXTURE_ID,
            width,
            height,
            rgba: rgba.into(),
        };
        let faces = model
            .triangles
            .iter()
            .map(|triangle| PanelFace {
                normals: triangle
                    .normals
                    .unwrap_or_else(|| {
                        let p = triangle.positions;
                        let a = [0, 1, 2].map(|i| p[1][i] - p[0][i]);
                        let b = [0, 1, 2].map(|i| p[2][i] - p[0][i]);
                        [[
                            a[1] * b[2] - a[2] * b[1],
                            a[2] * b[0] - a[0] * b[2],
                            a[0] * b[1] - a[1] * b[0],
                        ]; 3]
                    })
                    .map(|n| {
                        let n = [n[0] / 1.4, n[1], n[2]];
                        let length = n.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-10);
                        n.map(|v| v / length)
                    }),
                colour: triangle
                    .material
                    .and_then(|id| model.materials.get(id))
                    .map_or([1.0; 4], |material| material.colour),
                positions: triangle.positions.map(panel_vertex),
                uvs: triangle.uvs.unwrap_or([[0.0, 0.0]; 3]),
            })
            .collect();
        Ok(Some(Self { faces, texture }))
    }
}

/// A PNG decoded to RGBA bytes: its width, height and pixels.
pub fn decode_png(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().map_err(|e| e.to_string())?;
    let mut buffer = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buffer).map_err(|e| e.to_string())?;
    let (width, height) = (info.width, info.height);
    let pixels = (width * height) as usize;
    let rgba = match info.color_type {
        png::ColorType::Rgba => buffer[..pixels * 4].to_vec(),
        png::ColorType::Rgb => buffer[..pixels * 3]
            .chunks_exact(3)
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect(),
        png::ColorType::GrayscaleAlpha => buffer[..pixels * 2]
            .chunks_exact(2)
            .flat_map(|p| [p[0], p[0], p[0], p[1]])
            .collect(),
        png::ColorType::Grayscale => buffer[..pixels]
            .iter()
            .flat_map(|g| [*g, *g, *g, 255])
            .collect(),
        png::ColorType::Indexed => return Err("an indexed PNG was not expanded".to_owned()),
    };
    Ok((width, height, rgba))
}

/// `texNNN` textures, read when first asked for and kept: FFED3D's own
/// (its `Textures` folder) or the owner's replacements of them
/// (`Textures/texNNN.png` in [`crate::art_source::ArtSource`]).
#[derive(Default)]
pub struct Textures {
    dir: Option<PathBuf>,
    /// The install's folder, where `textures.cfg` lives.
    root: Option<PathBuf>,
    /// `textures.cfg`'s skins, read when first asked for.
    skins: Option<HashMap<String, Skin>>,
    /// The atmosphere gradients read so far, by `atmosphereN.png` number.
    gradients: HashMap<u32, Option<Gradient>>,
    owner: Option<crate::art_source::ArtSource>,
    loaded: HashMap<u32, Option<ffe_render::ColourMap>>,
    /// What could not be read, for the log.
    pub problems: Vec<String>,
}

impl Textures {
    /// Read the textures of the FFED3D installed at `root`.
    pub fn new(root: &Path) -> Self {
        Self {
            dir: textures_dir(root),
            root: Some(root.to_path_buf()),
            ..Self::default()
        }
    }

    /// The owner's replacements of FFED3D's textures.
    pub fn from_source(source: crate::art_source::ArtSource) -> Self {
        Self {
            owner: Some(source),
            ..Self::default()
        }
    }

    /// Whether there is a texture folder (or the owner's images).
    pub fn found(&self) -> bool {
        self.dir.is_some() || self.owner.is_some()
    }

    /// The file's bytes and its name for the log.
    fn read(&mut self, number: u32) -> Option<(Vec<u8>, String)> {
        self.read_named(&format!("tex{number}.png"))
    }

    /// A file of the texture folder by name (the owner's `Textures/<name>` first).
    fn read_named(&mut self, name: &str) -> Option<(Vec<u8>, String)> {
        if let Some(owner) = &self.owner {
            let path = format!("Textures/{name}");
            return owner
                .read(&path)
                .map(|bytes| (bytes, owner.describe(&path)));
        }
        let path = find(self.dir.as_ref()?, name)?;
        match std::fs::read(&path) {
            Ok(bytes) => Some((bytes, path.display().to_string())),
            Err(error) => {
                self.problems.push(format!("{}: {error}", path.display()));
                None
            }
        }
    }

    /// `texN.png`, when the install has it.
    pub fn texture(&mut self, number: u32) -> Option<ffe_render::ColourMap> {
        if let Some(known) = self.loaded.get(&number) {
            return known.clone();
        }
        // The owner's replacement and FFED3D's own are different pictures.
        let base: u64 = if self.owner.is_some() {
            3 << 40
        } else {
            2 << 40
        };
        let map = self
            .read(number)
            .and_then(|(bytes, name)| match decode_png(&bytes) {
                Ok((width, height, rgba)) if width > 0 && height > 0 => {
                    Some(ffe_render::ColourMap {
                        id: base | u64::from(number),
                        width,
                        height,
                        rgba: rgba.into(),
                    })
                }
                Ok(_) => None,
                Err(error) => {
                    self.problems.push(format!("{name}: {error}"));
                    None
                }
            });
        self.loaded.insert(number, map.clone());
        map
    }
}

impl Textures {
    /// The skin `textures.cfg` gives the planet or star in model slot `model` (its section
    /// `[<model>]`), when the install has the file and the section.
    pub fn skin(&mut self, model: u32) -> Option<Skin> {
        if self.skins.is_none() {
            let bytes = if let Some(owner) = &self.owner {
                owner.read("textures.cfg")
            } else {
                self.root
                    .as_ref()
                    .and_then(|root| find(root, "textures.cfg"))
                    .and_then(|path| std::fs::read(path).ok())
            };
            self.skins = Some(bytes.map_or_else(HashMap::new, |bytes| parse_textures_cfg(&bytes)));
        }
        self.skins.as_ref()?.get(&model.to_string()).cloned()
    }

    /// `atmosphereN.png`, the 2-D colour gradient FFED3D's atmosphere shader looks up (brightness
    /// across, height down), when the install has it.
    pub fn gradient(&mut self, number: u32) -> Option<Gradient> {
        if let Some(known) = self.gradients.get(&number) {
            return known.clone();
        }
        let gradient = self
            .read_named(&format!("atmosphere{number}.png"))
            .and_then(|(bytes, name)| match decode_png(&bytes) {
                Ok((width, height, rgba)) if width > 0 && height > 0 => Some(Gradient {
                    width,
                    height,
                    texels: rgba
                        .chunks_exact(4)
                        .map(|p| [p[0], p[1], p[2], p[3]].map(|c| f32::from(c) / 255.0))
                        .collect(),
                }),
                Ok(_) => None,
                Err(error) => {
                    self.problems.push(format!("{name}: {error}"));
                    None
                }
            });
        self.gradients.insert(number, gradient.clone());
        gradient
    }
}

/// A decoded atmosphere gradient: RGBA texels, row by row from the top.
#[derive(Debug, Clone, PartialEq)]
pub struct Gradient {
    pub width: u32,
    pub height: u32,
    pub texels: Vec<[f32; 4]>,
}

/// FFED3D's `tris.ini` placement for a replacement model: its scale/offset and whether the
/// replacement is skipped. Only the keys the first slice uses are read.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tris {
    pub skip: bool,
    pub scale: [f32; 3],
    pub offset: [f32; 3],
}

impl Default for Tris {
    fn default() -> Self {
        Self {
            skip: false,
            scale: [1.0; 3],
            offset: [0.0; 3],
        }
    }
}

/// Parse the `[MODEL]` keys of a `tris.ini` (`scale`, `scale_x/y/z`, `offset_x/y/z`, `skip`).
pub fn parse_tris(text: &str) -> Tris {
    let mut tris = Tris::default();
    let mut uniform_scale = 1.0;
    let mut model = false;
    for line in text.lines() {
        let line = line
            .split("//")
            .next()
            .unwrap_or("")
            .split([';', '#'])
            .next()
            .unwrap_or("")
            .trim();
        if line.starts_with('[') {
            model = line.eq_ignore_ascii_case("[MODEL]");
            continue;
        }
        if !model {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim().to_ascii_lowercase();
        let value = value.trim();
        let number = |value: &str| value.parse::<f32>().ok();
        match key.as_str() {
            "skip" => tris.skip = value != "0",
            "scale" => {
                if let Some(value) = number(value) {
                    uniform_scale = value;
                }
            }
            "scale_x" => {
                if let Some(value) = number(value) {
                    tris.scale[0] = value;
                }
            }
            "scale_y" => {
                if let Some(value) = number(value) {
                    tris.scale[1] = value;
                }
            }
            "scale_z" => {
                if let Some(value) = number(value) {
                    tris.scale[2] = value;
                }
            }
            "offset_x" => {
                if let Some(value) = number(value) {
                    tris.offset[0] = value;
                }
            }
            "offset_y" => {
                if let Some(value) = number(value) {
                    tris.offset[1] = value;
                }
            }
            "offset_z" => {
                if let Some(value) = number(value) {
                    tris.offset[2] = value;
                }
            }
            _ => {}
        }
    }
    tris.scale = tris.scale.map(|axis| axis * uniform_scale);
    tris
}

/// FFED3D's replacement models (`MODELS/<n>/model.x`) and their skins, read once each.
/// The `.X` reader flattens the frame hierarchy (and now keeps its animation sets); the
/// renderer places the mesh by the object's view-space rows and origin.
#[derive(Default)]
pub struct Models {
    source: Option<crate::art_source::ArtSource>,
    revision: u8,
    loaded: HashMap<u32, Option<ffe_convert::xfile::Model>>,
    bounds: HashMap<u32, Option<[[f32; 3]; 2]>>,
    foundation_bounds: HashMap<u32, Option<[[f32; 3]; 2]>>,
    skins: HashMap<(u32, u32), Option<ffe_render::ColourMap>>,
    ship_materials: HashMap<(u32, u32), Option<[ffe_render::ColourMap; 2]>>,
    civilian_skins: HashMap<u32, Vec<u32>>,
    model_art: HashMap<u32, Option<ModelArt>>,
    emission: HashMap<u32, Option<ffe_render::ColourMap>>,
    tris: HashMap<u32, Tris>,
    /// What could not be read, for the log.
    pub problems: Vec<String>,
}

impl Models {
    pub(crate) fn reload(&mut self) {
        let source = self.source.take();
        *self = Self {
            source,
            revision: self.revision.wrapping_add(1),
            ..Self::default()
        };
    }

    pub(crate) fn foundation_bounds(&mut self, model: u32, tris: Tris) -> Option<[[f32; 3]; 2]> {
        if let Some(bounds) = self.foundation_bounds.get(&model) {
            return *bounds;
        }
        let bounds = self.mesh(model).and_then(|mesh| {
            let vertices = || {
                mesh.triangles
                    .iter()
                    .flat_map(|triangle| triangle.positions)
                    .map(|p| {
                        std::array::from_fn::<_, 3, _>(|k| {
                            (p[k] * tris.scale[k] + tris.offset[k]) * 10_000.0
                        })
                    })
            };
            let (bottom, top) = vertices()
                .map(|p| p[1])
                .fold((f32::INFINITY, f32::NEG_INFINITY), |(low, high), y| {
                    (low.min(y), high.max(y))
                });
            if !bottom.is_finite() || !top.is_finite() || top - bottom < 1_000.0 {
                return None;
            }
            let base_band = ((top - bottom) * 0.12).clamp(750.0, 4_000.0);
            let mut low = [f32::INFINITY, bottom, f32::INFINITY];
            let mut high = [f32::NEG_INFINITY, top, f32::NEG_INFINITY];
            for p in vertices().filter(|p| p[1] <= bottom + base_band) {
                for axis in [0, 2] {
                    low[axis] = low[axis].min(p[axis]);
                    high[axis] = high[axis].max(p[axis]);
                }
            }
            [0, 2]
                .into_iter()
                .all(|axis| high[axis] > low[axis])
                .then_some([low, high])
        });
        self.foundation_bounds.insert(model, bounds);
        bounds
    }

    pub fn new(root: &Path) -> Self {
        Self::from_source(crate::art_source::ArtSource::Folder(root.to_path_buf()))
    }

    pub fn from_source(source: crate::art_source::ArtSource) -> Self {
        Self {
            source: Some(source),
            ..Self::default()
        }
    }

    pub fn found(&self) -> bool {
        self.source
            .as_ref()
            .is_some_and(|source| source.has_dir("MODELS"))
    }

    pub fn mesh(&mut self, model: u32) -> Option<&ffe_convert::xfile::Model> {
        if !self.loaded.contains_key(&model) {
            let loaded = self.read_mesh(model);
            self.loaded.insert(model, loaded);
        }
        self.loaded.get(&model).and_then(Option::as_ref)
    }

    pub fn bounds(&mut self, model: u32) -> Option<[[f32; 3]; 2]> {
        if let Some(known) = self.bounds.get(&model) {
            return *known;
        }
        let bounds = self
            .mesh(model)
            .filter(|mesh| !mesh.triangles.is_empty())
            .map(|mesh| {
                let mut low = [f32::INFINITY; 3];
                let mut high = [f32::NEG_INFINITY; 3];
                for p in mesh
                    .triangles
                    .iter()
                    .flat_map(|triangle| triangle.positions)
                {
                    for k in 0..3 {
                        low[k] = low[k].min(p[k]);
                        high[k] = high[k].max(p[k]);
                    }
                }
                [low, high]
            });
        self.bounds.insert(model, bounds);
        bounds
    }

    fn read_mesh(&mut self, model: u32) -> Option<ffe_convert::xfile::Model> {
        let mut mesh = self.read_mesh_file(model)?;
        // Some FFED3D meshes place the entire atlas in the V tile below zero.
        // Move that tile into the GPU sampler's clamped range. The edited
        // Model 23 also has new faces already in the positive tile.
        let negative_tile = -1.0..=0.0;
        let mut coordinates = mesh
            .triangles
            .iter()
            .filter_map(|face| face.uvs.as_ref())
            .flatten();
        let uses_negative_tile = coordinates.clone().any(|uv| uv[1] < 0.0)
            && coordinates.all(|uv| negative_tile.contains(&uv[1]));
        if uses_negative_tile || model == 23 {
            for uvs in mesh
                .triangles
                .iter_mut()
                .filter_map(|face| face.uvs.as_mut())
            {
                if uvs.iter().all(|uv| negative_tile.contains(&uv[1])) {
                    for uv in uvs {
                        uv[1] += 1.0;
                    }
                }
            }
        }
        if model == crate::modern_station::HOPE_HALL {
            let mut low = [f32::INFINITY; 3];
            let mut high = [f32::NEG_INFINITY; 3];
            for [x, y, z] in mesh.triangles.iter().flat_map(|face| face.positions) {
                for (axis, value) in [x, y, z].into_iter().enumerate() {
                    low[axis] = low[axis].min(value);
                    high[axis] = high[axis].max(value);
                }
            }
            let anchor = [(low[0] + high[0]) * 0.5, low[1], (low[2] + high[2]) * 0.5];
            for corner in mesh
                .triangles
                .iter_mut()
                .flat_map(|face| &mut face.positions)
            {
                for (value, origin) in corner.iter_mut().zip(anchor) {
                    *value -= origin;
                }
            }
            // This export uses zero alpha for its solid materials.
            for material in &mut mesh.materials {
                if material.colour[3] == 0.0 {
                    material.colour[3] = 1.0;
                }
            }
        }
        // The raised deck stands on a wide black floor. Without it the deck
        // stands on the world's own ground.
        if model == 268 {
            mesh.triangles
                .retain(|face| !face.positions.iter().all(|p| p[1] < 0.5));
        }
        Some(mesh)
    }

    fn read_mesh_file(&mut self, model: u32) -> Option<ffe_convert::xfile::Model> {
        let source = self.source.as_ref()?;
        let standard = format!("MODELS/{model}/model.x");
        let canonical = format!("ffed3d/{model}/model.x");
        let path = if model == crate::modern_station::HOPE_HALL {
            source.first(&[crate::modern_station::HOPE_HALL_EXPORT, &standard])?
        } else {
            source.first(&[&canonical, &standard])?
        };
        match ffe_convert::xfile::read(&source.read(path)?) {
            Ok(mesh) => Some(mesh),
            Err(error) => {
                self.problems
                    .push(format!("{}: {error}", source.describe(path)));
                None
            }
        }
    }

    pub fn skin(&mut self, model: u32, number: u32) -> Option<ffe_render::ColourMap> {
        let key = (model, number);
        if let Some(known) = self.skins.get(&key) {
            return known.clone();
        }
        let mut map = self.read_skin(model, number, false);
        if map.is_none() && model == crate::modern_station::HOPE_HALL {
            map = Some(
                self.skin(271, number)
                    .unwrap_or_else(|| ffe_render::ColourMap {
                        id: 6 << 40 | (u64::from(model) << 8),
                        width: 1,
                        height: 1,
                        rgba: vec![255; 4].into(),
                    }),
            );
        }
        self.skins.insert(key, map.clone());
        map
    }

    pub(crate) fn ship_skin(
        &mut self,
        model: u32,
        choice: ShipSkin,
    ) -> Option<(ffe_render::ColourMap, u32)> {
        let number = match choice {
            ShipSkin::PreviewSlot(number) | ShipSkin::PlayerSlot(number) => number,
            ShipSkin::Police => POLICE_SKIN,
            ShipSkin::Pirate => PIRATE_SKIN,
            ShipSkin::Military => MILITARY_SKIN,
            ShipSkin::Imperial => IMPERIAL_SKIN,
            ShipSkin::Federal => FEDERAL_SKIN,
            ShipSkin::Civilian(seed) | ShipSkin::Player(seed) => {
                let source = self.source.as_ref()?;
                let slots = self
                    .civilian_skins
                    .entry(model)
                    .or_insert_with(|| skin_slots(source, model, false));
                if slots.is_empty() {
                    0
                } else {
                    let pick = crate::modern_world::pcg(seed ^ model.rotate_left(16)) as usize;
                    slots[pick % slots.len()]
                }
            }
        };
        if matches!(choice, ShipSkin::Player(_) | ShipSkin::PlayerSlot(_)) {
            // Player albedo has a distinct cache entry and GPU texture ID.
            let key = (model, number | 0x100);
            let high = if let Some(known) = self.skins.get(&key) {
                known.clone()
            } else {
                let map = self.read_skin(model, number, true);
                self.skins.insert(key, map.clone());
                map
            };
            if let Some(map) = high {
                return Some((map, number));
            }
        }
        self.skin(model, number)
            .map(|map| (map, number))
            .or_else(|| self.skin(model, 0).map(|map| (map, 0)))
    }

    pub(crate) fn ship_surface(
        &mut self,
        model: u32,
        choice: ShipSkin,
        limit: u32,
    ) -> (
        Option<ffe_render::ColourMap>,
        Option<[ffe_render::ColourMap; 2]>,
    ) {
        let Some(source) = self.source.as_ref() else {
            return (None, None);
        };
        let Some(manifest) = self
            .model_art
            .entry(model)
            .or_insert_with(|| model_art(source, model))
            .as_ref()
        else {
            return self
                .ship_skin(model, choice)
                .map_or((None, None), |(skin, slot)| {
                    (Some(skin), self.ship_material(model, slot))
                });
        };
        let slot = match choice {
            ShipSkin::PreviewSlot(slot) | ShipSkin::PlayerSlot(slot) => slot,
            ShipSkin::Police => POLICE_SKIN,
            ShipSkin::Pirate => PIRATE_SKIN,
            ShipSkin::Military => MILITARY_SKIN,
            ShipSkin::Imperial => IMPERIAL_SKIN,
            ShipSkin::Federal => FEDERAL_SKIN,
            ShipSkin::Civilian(seed) | ShipSkin::Player(seed) => {
                let mut slots: Vec<_> = manifest
                    .skins
                    .keys()
                    .filter_map(|name| skin_slot(name))
                    .filter(|&slot| slot < FEDERAL_SKIN)
                    .collect();
                slots.sort_unstable();
                if slots.is_empty() {
                    return (None, None);
                }
                slots[crate::modern_world::pcg(seed ^ model.rotate_left(16)) as usize % slots.len()]
            }
        };
        let Some((slot, skin)) = manifest
            .skins
            .iter()
            .find(|(name, _)| skin_slot(name) == Some(slot))
            .map(|(_, skin)| (slot, skin))
            .or_else(|| manifest.skins.get("skin").map(|skin| (0, skin)))
        else {
            return (None, None);
        };
        let tier = limit.ilog2() - 9;
        let key = (model, slot | ((tier + 2) << 8));
        let path = |name: &str| {
            skin.map_path(name, limit)
                .map(|path| format!("ffed3d/{model}/{path}"))
        };
        let id = (u64::from(self.revision) << 44)
            | (u64::from(tier) << 24)
            | (u64::from(model) << 8)
            | u64::from(slot);
        let albedo = self
            .skins
            .entry(key)
            .or_insert_with(|| {
                let (width, height, mut rgba) = decode_png(&source.read(&path("albedo")?)?).ok()?;
                if let Some(ao) = path("ao")
                    .and_then(|path| source.read(&path))
                    .and_then(|bytes| decode_png(&bytes).ok())
                {
                    apply_skin_ao(width, height, &mut rgba, ao);
                }
                let mut map = ffe_render::ColourMap {
                    id: (6 << 40)
                        | id
                        | if limit == 4096 {
                            ffe_render::SHIP_PREVIEW_MAP
                        } else {
                            0
                        },
                    width,
                    height,
                    rgba: rgba.into(),
                };
                if width.max(height) > limit {
                    map.rgba = ffe_render::resample_rgba(&map, limit).into();
                    map.width = limit;
                    map.height = limit;
                }
                Some(map)
            })
            .clone();
        let material = self
            .ship_materials
            .entry(key)
            .or_insert_with(|| {
                make_ship_material(id, |name| {
                    let (width, height, rgba) = decode_png(&source.read(&path(name)?)?).ok()?;
                    Some(ffe_render::resample_rgba(
                        &ffe_render::ColourMap {
                            id: 0,
                            width,
                            height,
                            rgba: rgba.into(),
                        },
                        ffe_render::MAP_SIZE,
                    ))
                })
            })
            .clone();
        (albedo, material)
    }

    pub(crate) fn ship_material(
        &mut self,
        model: u32,
        number: u32,
    ) -> Option<[ffe_render::ColourMap; 2]> {
        if let Some(known) = self.ship_materials.get(&(model, number)) {
            return known.clone();
        }
        let material = self.read_ship_material(model, number);
        self.ship_materials
            .insert((model, number), material.clone());
        material
    }

    fn read_ship_material(
        &mut self,
        model: u32,
        number: u32,
    ) -> Option<[ffe_render::ColourMap; 2]> {
        use ffe_render::{resample_rgba, ColourMap, MAP_SIZE, SURFACE_DETAIL};
        let source = self.source.as_ref()?;
        let folder = ship_skin_folder(model, &skin_path(source, model, number)?)?;
        let load = |name: &str| {
            let path = format!("{folder}/{name}.png");
            match decode_png(&source.read(&path)?) {
                Ok((width, height, rgba)) => Some(resample_rgba(
                    &ColourMap {
                        id: SURFACE_DETAIL,
                        width,
                        height,
                        rgba: rgba.into(),
                    },
                    MAP_SIZE,
                )),
                Err(error) => {
                    self.problems
                        .push(format!("{}: {error}", source.describe(&path)));
                    None
                }
            }
        };
        let skin_id =
            (u64::from(self.revision) << 44) | (u64::from(model) << 8) | u64::from(number & 0xff);
        make_ship_material(skin_id, load)
    }

    fn read_skin(&mut self, model: u32, number: u32, high: bool) -> Option<ffe_render::ColourMap> {
        let source = self.source.as_ref()?;
        let path = skin_path(source, model, number)?;
        let folder = ship_skin_folder(model, &path);
        let high_slots = skin_config_section(source, model, "[SKINS_4K]");
        let texture = if high {
            high_slots.get(&number)?.clone()
        } else if !high_slots.is_empty()
            && source.exists(&path)
            && skin_config(source, model)
                .iter()
                .any(|(slot, configured)| configured == &path && high_slots.contains_key(slot))
        {
            path.clone()
        } else {
            skin_texture_path(source, model, &path)?
        };
        let decoded = decode_png(&source.read(&texture)?).or_else(|error| {
            if !high && texture != path {
                if let Some(bytes) = source.read(&path) {
                    return decode_png(&bytes);
                }
            }
            Err(error)
        });
        match decoded {
            Ok((width, height, mut rgba)) if width > 0 && height > 0 => {
                if let Some(ao) = folder
                    .and_then(|folder| source.read(&format!("{folder}/ao.png")))
                    .and_then(|bytes| decode_png(&bytes).ok())
                {
                    apply_skin_ao(width, height, &mut rgba, ao);
                }
                // The freighter's skin is close to white and sunlight burns it
                // out to a flat shape, so it is darkened as it loads.
                if model == 71 {
                    for pixel in rgba.chunks_exact_mut(4) {
                        for channel in &mut pixel[..3] {
                            *channel /= 4;
                        }
                    }
                }
                // The round towers' walls are a field of white dots, which reads
                // as static from the air; they are glazed as they load.
                if matches!(model, 390 | 392) {
                    glaze_tower(width as usize, &mut rgba);
                }
                Some(ffe_render::ColourMap {
                    id: (u64::from(self.revision) << 44)
                        | (u64::from(high) << 43)
                        | 6 << 40
                        | (u64::from(model) << 8)
                        | u64::from(number & 0xff),
                    width,
                    height,
                    rgba: rgba.into(),
                })
            }
            Ok(_) => None,
            Err(error) => {
                self.problems
                    .push(format!("{}: {error}", source.describe(&texture)));
                None
            }
        }
    }

    /// A facility's optional colour emission map. Black marks unlit texels.
    pub fn emission(&mut self, model: u32) -> Option<ffe_render::ColourMap> {
        if let Some(known) = self.emission.get(&model) {
            return known.clone();
        }
        let map = (|| {
            let source = self.source.as_ref()?;
            let path = format!("MODELS/{model}/skin_emissive.png");
            match decode_png(&source.read(&path)?) {
                Ok((width, height, rgba)) => Some(ffe_render::ColourMap {
                    id: (u64::from(self.revision) << 44) | 7 << 40 | u64::from(model),
                    width,
                    height,
                    rgba: rgba.into(),
                }),
                Err(error) => {
                    self.problems
                        .push(format!("{}: {error}", source.describe(&path)));
                    None
                }
            }
        })();
        self.emission.insert(model, map.clone());
        map
    }

    pub fn tris(&mut self, model: u32) -> Tris {
        if let Some(known) = self.tris.get(&model) {
            return *known;
        }
        let tris = self.read_tris(model);
        self.tris.insert(model, tris);
        tris
    }

    fn read_tris(&mut self, model: u32) -> Tris {
        let Some(source) = self.source.as_ref() else {
            return Tris::default();
        };
        let legacy = format!("MODELS/{model}/tris.ini");
        let canonical = format!("ffed3d/{model}/tris.ini");
        let path = source.first(&[&canonical, &legacy]).unwrap_or(&legacy);
        let Some(bytes) = source.read(path) else {
            return Tris::default();
        };
        match String::from_utf8(bytes) {
            Ok(text) => parse_tris(&text),
            Err(error) => {
                self.problems
                    .push(format!("{}: {error}", source.describe(path)));
                Tris::default()
            }
        }
    }
}

fn make_ship_material(
    skin_id: u64,
    mut load: impl FnMut(&str) -> Option<Vec<u8>>,
) -> Option<[ffe_render::ColourMap; 2]> {
    use ffe_render::{ColourMap, MAP_SIZE, SHIP_MATERIAL_MAP, SURFACE_DETAIL};
    let normal = load("normal");
    let roughness = load("roughness");
    let metallic = load("metallic").or_else(|| load("metalic"));
    let emissive = load("emissive");
    let height = load("height");
    if [&normal, &roughness, &metallic, &emissive, &height]
        .iter()
        .all(|map| map.is_none())
    {
        return None;
    }
    let channel =
        |map: &Option<Vec<u8>>, i, default| map.as_ref().map_or(default, |pixels| pixels[i]);
    let bytes = (MAP_SIZE * MAP_SIZE * 4) as usize;
    let mut surface = Vec::with_capacity(bytes);
    let mut glow = Vec::with_capacity(bytes);
    for i in (0..bytes).step_by(4) {
        surface.extend([
            channel(&normal, i, 128),
            channel(&normal, i + 1, 128),
            channel(&roughness, i, 115),
            channel(&metallic, i, 0),
        ]);
        glow.extend([
            channel(&emissive, i, 0),
            channel(&emissive, i + 1, 0),
            channel(&emissive, i + 2, 0),
            channel(&height, i, 128),
        ]);
    }
    Some([(8, surface), (9, glow)].map(|(kind, rgba)| ColourMap {
        id: SURFACE_DETAIL | SHIP_MATERIAL_MAP | (kind << 40) | skin_id,
        width: MAP_SIZE,
        height: MAP_SIZE,
        rgba: rgba.into(),
    }))
}

/// One planet, asteroid or star skin of FFED3D AJ's `textures.cfg`, keyed by its section name
/// (the model slot, e.g. `134`, or a named variant like `134_Medium`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Skin {
    /// The surface texture (`texture`, a `texNNN` number); 0 for a living planet, whose bands come
    /// from [`Skin::terrain`].
    pub texture: u32,
    /// A living planet's terrain textures by band name (`textureHillSide`, `textureWater`, ...).
    pub terrain: HashMap<&'static str, u32>,
    pub atmosphere_ratio: f32,
    pub atmosphere_opacity: f32,
    pub atmosphere_texture: u32,
    /// `atmosphereStretchAmt`, `atmosphereG` and `surfaceTweak` (the shader's defaults 0.15,
    /// -0.95 and 1 when the section does not give them).
    pub atmosphere_stretch: Option<f32>,
    pub atmosphere_g: Option<f32>,
    pub surface_tweak: Option<f32>,
    pub sun_glow: bool,
    pub shade_atmosphere: bool,
    /// The fog: its RGBA (0..255) and the distance ratio where it is full strength (0 = off).
    pub fog: Option<([u8; 4], f32)>,
    /// The glow: its RGBA (0..255) and the distance ratio where it begins (0 = off).
    pub glow: Option<([u8; 4], f32)>,
    /// `lighten` (0..100) and the colour scale (`colMult`/`colDiv`/`colAdd`) for `colourise`.
    pub lighten: i32,
    pub colourise: bool,
    pub col_mult: i32,
    pub col_div: i32,
    pub col_add: i32,
    /// The sun's `scale`.
    pub scale: u32,
}

/// The living-planet terrain bands of [`Skin::terrain`], in the order the readme names them.
pub const TERRAIN_BANDS: [&str; 9] = [
    "textureHillSide",
    "textureLowPlain",
    "textureRockyPlain",
    "textureHighPlain",
    "textureHighSlope",
    "textureShoreline",
    "textureShoreToLand",
    "textureHillToWater",
    "textureWater",
];

/// Parse FFED3D AJ's `textures.cfg` (`docs/notes/ffed3d-modern.md`, "Planets and atmospheres"):
/// INI-like sections `[113]`..`[148]` (with named variants like `[134_Medium]`) holding `key=value`
/// lines, `#` comments and blank lines. Unknown keys are ignored; a malformed number keeps the
/// default (0). Returns one [`Skin`] per section.
pub fn parse_textures_cfg(bytes: &[u8]) -> HashMap<String, Skin> {
    let mut skins: HashMap<String, Skin> = HashMap::new();
    let mut section: Option<String> = None;
    for line in String::from_utf8_lossy(bytes).lines() {
        let line = line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            section = Some(line[1..line.len() - 1].trim().to_owned());
            skins.entry(section.clone().unwrap()).or_default();
            continue;
        }
        let Some(key) = section.as_deref() else {
            continue;
        };
        let Some((name, value)) = line.split_once('=') else {
            continue;
        };
        let name = name.trim();
        let value = value.trim();
        let skin = skins.get_mut(key).expect("the section");
        let f = |text: &str| text.parse::<f32>().unwrap_or(0.0);
        let u = |text: &str| text.parse::<u32>().unwrap_or(0);
        let i = |text: &str| text.parse::<i32>().unwrap_or(0);
        match name {
            "texture" => skin.texture = u(value),
            "lighten" => skin.lighten = i(value),
            "colourise" => skin.colourise = u(value) != 0,
            "colMult" => skin.col_mult = i(value),
            "colDiv" => skin.col_div = i(value),
            "colAdd" => skin.col_add = i(value),
            "scale" => skin.scale = u(value),
            "atmosphereRatio" => skin.atmosphere_ratio = f(value),
            "atmosphereOpacity" | "AtmosphereOpacity" => skin.atmosphere_opacity = f(value),
            "atmosphereTextureId" => skin.atmosphere_texture = u(value),
            "atmosphereStretchAmt" => skin.atmosphere_stretch = Some(f(value)),
            "atmosphereG" => skin.atmosphere_g = Some(f(value)),
            "surfaceTweak" => skin.surface_tweak = Some(f(value)),
            "sunGlow" => skin.sun_glow = u(value) != 0,
            "shadeAtmosphere" => skin.shade_atmosphere = u(value) != 0,
            "fogEffectRatio" => {
                let ratio = f(value);
                skin.fog = (ratio > 0.0).then(|| (skin.fog.map_or([0; 4], |(c, _)| c), ratio));
            }
            "fogEffectColorR" => {
                let ratio = skin.fog.map_or(0.0, |(_, r)| r);
                let mut rgba = skin.fog.map_or([0; 4], |(c, _)| c);
                rgba[0] = u(value).min(255) as u8;
                skin.fog = (ratio > 0.0).then_some((rgba, ratio));
            }
            "fogEffectColorG" => {
                let ratio = skin.fog.map_or(0.0, |(_, r)| r);
                let mut rgba = skin.fog.map_or([0; 4], |(c, _)| c);
                rgba[1] = u(value).min(255) as u8;
                skin.fog = (ratio > 0.0).then_some((rgba, ratio));
            }
            "fogEffectColorB" => {
                let ratio = skin.fog.map_or(0.0, |(_, r)| r);
                let mut rgba = skin.fog.map_or([0; 4], |(c, _)| c);
                rgba[2] = u(value).min(255) as u8;
                skin.fog = (ratio > 0.0).then_some((rgba, ratio));
            }
            "fogEffectColorA" => {
                let ratio = skin.fog.map_or(0.0, |(_, r)| r);
                let mut rgba = skin.fog.map_or([0; 4], |(c, _)| c);
                rgba[3] = u(value).min(255) as u8;
                skin.fog = (ratio > 0.0).then_some((rgba, ratio));
            }
            "glowEffectRatio" => {
                let ratio = f(value);
                skin.glow = (ratio > 0.0).then(|| (skin.glow.map_or([0; 4], |(c, _)| c), ratio));
            }
            "glowEffectColorR" => {
                let ratio = skin.glow.map_or(0.0, |(_, r)| r);
                let mut rgba = skin.glow.map_or([0; 4], |(c, _)| c);
                rgba[0] = u(value).min(255) as u8;
                skin.glow = (ratio > 0.0).then_some((rgba, ratio));
            }
            "glowEffectColorG" => {
                let ratio = skin.glow.map_or(0.0, |(_, r)| r);
                let mut rgba = skin.glow.map_or([0; 4], |(c, _)| c);
                rgba[1] = u(value).min(255) as u8;
                skin.glow = (ratio > 0.0).then_some((rgba, ratio));
            }
            "glowEffectColorB" => {
                let ratio = skin.glow.map_or(0.0, |(_, r)| r);
                let mut rgba = skin.glow.map_or([0; 4], |(c, _)| c);
                rgba[2] = u(value).min(255) as u8;
                skin.glow = (ratio > 0.0).then_some((rgba, ratio));
            }
            "glowEffectColorA" => {
                let ratio = skin.glow.map_or(0.0, |(_, r)| r);
                let mut rgba = skin.glow.map_or([0; 4], |(c, _)| c);
                rgba[3] = u(value).min(255) as u8;
                skin.glow = (ratio > 0.0).then_some((rgba, ratio));
            }
            band if TERRAIN_BANDS.contains(&band) => {
                skin.terrain.insert(
                    TERRAIN_BANDS.iter().find(|b| **b == band).copied().unwrap(),
                    u(value),
                );
            }
            _ => {}
        }
    }
    skins
}

/// Paint curtain-wall glazing over the wall part of a round tower's skin: floor
/// slabs, slim mullions and panes that catch more sky towards the top. The caps
/// and trim on the right of the sheet stay as authored.
fn glaze_tower(width: usize, rgba: &mut [u8]) {
    let height = rgba.len() / 4 / width.max(1);
    // The wall in the sheet's 256 by 512 layout.
    for y in 7 * height / 512..500 * height / 512 {
        for x in 2 * width / 256..182 * width / 256 {
            let (u, v) = (x * 256 / width, y * 512 / height);
            let (floor, row) = (v / 14, v % 14);
            let (pane, column) = (u / 9, u % 9);
            let tone = (crate::modern_world::pcg((floor * 64 + pane) as u32) >> 24) as f32 / 255.0;
            let colour = if row < 3 {
                [150.0, 160.0, 170.0]
            } else if column == 0 {
                [52.0, 60.0, 70.0]
            } else {
                let sky = 1.0 - (row - 3) as f32 / 11.0;
                let lift = 0.82 + 0.36 * tone * tone;
                [34.0 + 34.0 * sky, 52.0 + 44.0 * sky, 74.0 + 52.0 * sky].map(|c| c * lift)
            };
            let at = (y * width + x) * 4;
            for k in 0..3 {
                rgba[at + k] = colour[k].min(255.0) as u8;
            }
        }
    }
}

/// Skin choice for a ship in flight or a shipyard listing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShipSkin {
    PreviewSlot(u32),
    PlayerSlot(u32),
    Civilian(u32),
    Player(u32),
    Police,
    Pirate,
    Military,
    Imperial,
    Federal,
}

impl ShipSkin {
    /// The livery for an NPC. `allegiance` is the current system's allegiance
    /// (1 Imperial, 2 Federal, other values unaligned): Military ships of an
    /// Imperial or Federal system wear that faction's livery.
    pub fn npc(role: ffe_core::npc::Role, seed: u32, allegiance: u16) -> Self {
        use ffe_core::npc::Role;
        match role {
            Role::Police => Self::Police,
            Role::Pirate => Self::Pirate,
            Role::Military => match allegiance {
                1 => Self::Imperial,
                2 => Self::Federal,
                _ => Self::Military,
            },
            _ => Self::Civilian(seed),
        }
    }
}

use ffe_content::model_art::{
    skin_slot, ModelArt, FEDERAL_SKIN, IMPERIAL_SKIN, MILITARY_SKIN, PIRATE_SKIN, POLICE_SKIN,
};

fn model_art(source: &crate::art_source::ArtSource, model: u32) -> Option<ModelArt> {
    let path = format!("ffed3d/{model}/model.toml");
    let bytes = source.read(&path)?;
    match ModelArt::read(&bytes) {
        Ok(manifest) => Some(manifest),
        Err(error) => {
            eprintln!("{}: {error}", source.describe(&path));
            None
        }
    }
}

fn skin_config(
    source: &crate::art_source::ArtSource,
    model: u32,
) -> std::collections::BTreeMap<u32, String> {
    if let Some(manifest) = model_art(source, model) {
        return manifest
            .skins
            .iter()
            .filter_map(|(name, skin)| {
                let path = skin.map_path("albedo", 2048)?;
                Some((skin_slot(name)?, format!("ffed3d/{model}/{path}")))
            })
            .collect();
    }
    skin_config_section(source, model, "[SKINS]")
}

fn skin_config_section(
    source: &crate::art_source::ArtSource,
    model: u32,
    heading: &str,
) -> std::collections::BTreeMap<u32, String> {
    let mut slots = std::collections::BTreeMap::new();
    let Some(bytes) = source.read(&format!("MODELS/{model}/skins.ini")) else {
        return slots;
    };
    let mut section = false;
    for line in String::from_utf8_lossy(&bytes).lines().map(str::trim) {
        if line.starts_with('[') {
            section = line.eq_ignore_ascii_case(heading);
            continue;
        }
        if !section {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let number = match key.trim().to_ascii_lowercase().as_str() {
            "skin" => Some(0),
            "skinpolice" => Some(POLICE_SKIN),
            "skinpirate" => Some(PIRATE_SKIN),
            "skinmilitary" => Some(MILITARY_SKIN),
            "skinimperial" => Some(IMPERIAL_SKIN),
            "skinfederal" => Some(FEDERAL_SKIN),
            key => key
                .strip_prefix("skin")
                .and_then(|suffix| suffix.parse::<u32>().ok())
                .filter(|&number| number > 0 && number < FEDERAL_SKIN),
        };
        let value = value
            .split("//")
            .next()
            .unwrap_or("")
            .trim()
            .trim_matches('"');
        if let Some(number) = number.filter(|_| !value.is_empty()) {
            slots.insert(number, format!("MODELS/{model}/{value}"));
        }
    }
    slots
}

fn ship_skin_folder(model: u32, path: &str) -> Option<String> {
    if !(crate::ships::FIRST_SHIP..=crate::ships::LAST_SHIP).contains(&model) {
        return None;
    }
    if path.starts_with("ffed3d/") {
        return Some(path.rsplit_once('/')?.0.to_owned());
    }
    Some(path.rsplit_once('.')?.0.to_owned())
}

fn skin_texture_path(
    source: &crate::art_source::ArtSource,
    model: u32,
    path: &str,
) -> Option<String> {
    ship_skin_folder(model, path)
        .map(|folder| format!("{folder}/albedo.png"))
        .filter(|albedo| source.exists(albedo))
        .or_else(|| source.exists(path).then(|| path.to_owned()))
}

fn apply_skin_ao(width: u32, height: u32, rgba: &mut [u8], ao: (u32, u32, Vec<u8>)) {
    let (ao_width, ao_height, ao) = ao;
    if ao_width == 0 || ao_height == 0 {
        return;
    }
    let (width, height) = (width as usize, height as usize);
    let (ao_width, ao_height) = (ao_width as usize, ao_height as usize);
    for (i, pixel) in rgba.chunks_exact_mut(4).enumerate() {
        let x = (i % width) * ao_width / width;
        let y = (i / width) * ao_height / height;
        let shade = u16::from(ao[4 * (y * ao_width + x)]);
        for channel in &mut pixel[..3] {
            *channel = ((u16::from(*channel) * shade + 127) / 255) as u8;
        }
    }
}

/// The INI entry takes precedence, with the conventional name as a fallback.
fn skin_path(source: &crate::art_source::ArtSource, model: u32, number: u32) -> Option<String> {
    let slots = skin_config(source, model);
    let configured = |slot| {
        slots
            .get(&slot)
            .filter(|path| skin_texture_path(source, model, path).is_some())
            .cloned()
    };
    if let Some(path) = configured(number) {
        return Some(path);
    }
    // Model 235 used numbered files for its animation before ship skins were selectable.
    if model == 235 && number != 0 {
        let path = format!("MODELS/{model}/skin{number}.png");
        if source.exists(&path) {
            return Some(path);
        }
    }
    configured(0).or_else(|| {
        let path = format!("MODELS/{model}/skin.png");
        skin_texture_path(source, model, &path).map(|_| path)
    })
}

/// Distinct configured textures in slot order, with the default texture first.
pub(crate) fn skin_slots(
    source: &crate::art_source::ArtSource,
    model: u32,
    include_roles: bool,
) -> Vec<u32> {
    let mut paths = std::collections::HashSet::new();
    let mut slots = Vec::new();
    if let Some(path) = skin_path(source, model, 0) {
        paths.insert(path.to_ascii_lowercase());
        slots.push(0);
    }
    for (slot, path) in skin_config(source, model) {
        if slot != 0
            && (include_roles || slot < FEDERAL_SKIN)
            && skin_texture_path(source, model, &path).is_some()
            && paths.insert(path.to_ascii_lowercase())
        {
            slots.push(slot);
        }
    }
    slots
}

pub(crate) fn next_preview_skin(
    source: &crate::art_source::ArtSource,
    model: u32,
    current: u32,
) -> u32 {
    if !(crate::ships::FIRST_SHIP..=crate::ships::LAST_SHIP).contains(&model) {
        return 0;
    }
    let slots = skin_slots(source, model, true);
    let next = slots
        .iter()
        .position(|&slot| slot == current)
        .map_or(0, |index| (index + 1) % slots.len());
    slots.get(next).copied().unwrap_or(0)
}

/// The replacement mesh and skin of `model` in `source`, each named with where
/// it is read from (`model.x [assets]`), for the debug ship view. `None` for
/// each when the art has none.
pub fn model_files(
    source: &crate::art_source::ArtSource,
    model: u32,
) -> (Option<String>, Option<String>) {
    model_files_with_skin(source, model, 0)
}

pub(crate) fn model_files_with_skin(
    source: &crate::art_source::ArtSource,
    model: u32,
    skin_number: u32,
) -> (Option<String>, Option<String>) {
    let noted = |path: &str| {
        source.exists(path).then(|| {
            let name = path.rsplit('/').next().unwrap_or(path);
            match source.origin(path) {
                Some(origin) => format!("{name} [{origin}]"),
                None => name.to_owned(),
            }
        })
    };
    let mesh = noted(&format!("ffed3d/{model}/model.x"))
        .or_else(|| noted(&format!("MODELS/{model}/model.x")));
    let skin = skin_path(source, model, skin_number).map(|path| {
        let name = path.rsplit('/').next().unwrap_or(&path);
        let origin =
            skin_texture_path(source, model, &path).and_then(|texture| source.origin(&texture));
        match origin {
            Some(origin) => format!("{name} [{origin}]"),
            None => name.to_owned(),
        }
    });
    (mesh, skin)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_number_from_400() {
        assert_eq!(texture_number(0), 400);
        assert_eq!(texture_number(147), 547);
    }

    #[test]
    fn tris_ini_reads_the_model_scale_and_offset() {
        let tris =
            parse_tris("[MODEL]\nskip=1\nscale=2.0\noffset_x=10\noffset_y=-5\n[OTHER]\nscale=9\n");
        assert!(tris.skip);
        assert_eq!(tris.scale, [2.0; 3]);
        assert_eq!(tris.offset, [10.0, -5.0, 0.0]);
        // A missing file/key keeps FFED3D's defaults.
        assert_eq!(
            parse_tris("[MODEL]\nscale_z=0.5\nscale=0.1024 // model units\nscale_x=1.0\n").scale,
            [0.1024, 0.1024, 0.0512]
        );
        assert_eq!(parse_tris(""), Tris::default());
    }

    #[test]
    fn files_are_found_in_any_case_and_decoded() {
        let dir = tempfile::tempdir().unwrap();
        let textures = dir.path().join("Textures");
        std::fs::create_dir_all(&textures).unwrap();
        // A 2x1 RGB PNG: red, then blue.
        let mut bytes = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut bytes, 2, 1);
            encoder.set_color(png::ColorType::Rgb);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().unwrap();
            writer.write_image_data(&[255, 0, 0, 0, 0, 255]).unwrap();
        }
        std::fs::write(textures.join("TEX412.png"), &bytes).unwrap();
        let mut store = Textures::new(dir.path());
        assert!(store.found());
        let map = store.texture(412).expect("found in another case");
        assert_eq!((map.width, map.height), (2, 1));
        assert_eq!(&map.rgba[..], &[255, 0, 0, 255, 0, 0, 255, 255]);
        assert!(store.texture(413).is_none());
        assert!(store.problems.is_empty());
    }

    /// A one-triangle text `.X` console for [`Panel::load`].
    const PANEL_X: &str = "xof 0303txt 0032
Frame Root {
  FrameTransformMatrix { 1.0,0.0,0.0,0.0, 0.0,1.0,0.0,0.0, 0.0,0.0,1.0,0.0, 0.0,0.0,0.0,1.0;; }
  Mesh {
    3; 0.0;0.0;0.0;, 1.0;0.0;0.0;, 0.0;1.0;0.0;;
    1; 3;0,1,2;;
    MeshTextureCoords { 3; 0.0;0.0;, 1.0;0.0;, 0.0;1.0;; }
  }
}";

    #[test]
    fn the_panel_vertex_places_a_vertex_in_ffed3ds_view() {
        assert_eq!(panel_vertex([0.0, 0.0, 0.0]), [-3500.0, -10850.0, 39500.0]);
        assert_eq!(panel_vertex([1.0, 1.0, 1.0]), [10500.0, -850.0, 49500.0]);
    }

    #[test]
    fn a_panel_reads_its_mesh_and_texture() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("MODELS")).unwrap();
        std::fs::write(dir.path().join("MODELS/panel.X"), PANEL_X).unwrap();
        let icons = dir.path().join("Textures/panelicons");
        std::fs::create_dir_all(&icons).unwrap();
        // A 1x1 opaque red PNG.
        let mut png = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut png, 1, 1);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().unwrap();
            writer.write_image_data(&[255, 0, 0, 255]).unwrap();
        }
        std::fs::write(icons.join("panel.png"), &png).unwrap();

        let panel = Panel::load(dir.path()).unwrap().expect("the panel");
        assert_eq!((panel.texture.width, panel.texture.height), (1, 1));
        assert_eq!(panel.faces.len(), 1);
        let face = &panel.faces[0];
        assert_eq!(face.positions[0], panel_vertex([0.0, 0.0, 0.0]));
        assert_eq!(face.positions[1], panel_vertex([1.0, 0.0, 0.0]));
        assert_eq!(face.positions[2], panel_vertex([0.0, 1.0, 0.0]));
        assert_eq!(face.uvs, [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]]);
        // A textured cockpit still uses its material colour; dropping this
        // made the installed grey panel render as an unlit white material.
        let grey = PANEL_X.replace("MeshTextureCoords", "MeshMaterialList { 1; 1; 0;; Material { 0.588235;0.588235;0.588235;1.0;; 0.0; 0.0;0.0;0.0;; 0.0;0.0;0.0;; } } MeshTextureCoords");
        std::fs::write(dir.path().join("MODELS/panel.X"), grey).unwrap();
        let shaded = Panel::load(dir.path()).unwrap().unwrap();
        assert_eq!(shaded.faces[0].colour, [0.588235, 0.588235, 0.588235, 1.0]);
        assert!(Panel::load(&dir.path().join("no-such")).unwrap().is_none());
    }

    #[test]
    fn packed_owner_assets_override_meshes_skins_placement_and_the_panel_per_file() {
        use crate::art_source::ArtSource;
        use std::{collections::BTreeMap, sync::Arc};
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("MODELS/20")).unwrap();
        std::fs::create_dir_all(dir.path().join("Textures/panelicons")).unwrap();
        std::fs::write(dir.path().join("MODELS/20/model.x"), PANEL_X).unwrap();
        std::fs::write(dir.path().join("MODELS/panel.X"), PANEL_X).unwrap();
        let image = |colour: [u8; 4]| {
            let mut bytes = Vec::new();
            let mut encoder = png::Encoder::new(&mut bytes, 1, 1);
            encoder.set_color(png::ColorType::Rgba);
            let mut writer = encoder.write_header().unwrap();
            writer.write_image_data(&colour).unwrap();
            drop(writer);
            bytes
        };
        std::fs::write(
            dir.path().join("MODELS/20/skin.png"),
            image([255, 0, 0, 255]),
        )
        .unwrap();
        std::fs::write(
            dir.path().join("Textures/panelicons/panel.png"),
            image([255, 0, 0, 255]),
        )
        .unwrap();
        let modified = PANEL_X.replace("1.0;0.0;0.0", "2.0;0.0;0.0");
        let owner = ArtSource::Pack {
            path: dir.path().join("asset.bin"),
            files: Arc::new(BTreeMap::from([
                ("models/20/model.x".to_owned(), modified.as_bytes().to_vec()),
                ("models/20/skin.png".to_owned(), image([0, 255, 0, 255])),
                ("models/271/skin.png".to_owned(), image([0, 0, 255, 255])),
                (
                    "models/20/tris.ini".to_owned(),
                    b"[MODEL]\nscale=3\noffset_y=7".to_vec(),
                ),
                (
                    "textures/panelicons/panel.png".to_owned(),
                    image([0, 0, 255, 255]),
                ),
            ])),
        };
        let source = ArtSource::overlay([owner, ArtSource::Folder(dir.path().to_owned())]);
        let mut models = Models::from_source(source.clone());
        assert!(models.found());
        assert_eq!(
            models.mesh(20).unwrap().triangles[0].positions[1],
            [2.0, 0.0, 0.0]
        );
        assert_eq!(&*models.skin(20, 0).unwrap().rgba, &[0, 255, 0, 255]);
        assert_eq!(
            &*models
                .skin(crate::modern_station::HOPE_HALL, 0)
                .unwrap()
                .rgba,
            &[0, 0, 255, 255]
        );
        assert_eq!(models.tris(20).scale, [3.0; 3]);
        assert_eq!(models.tris(20).offset, [0.0, 7.0, 0.0]);
        let panel = Panel::from_source(&source).unwrap().unwrap();
        // Mesh falls back to FFED3D while the texture comes from the pack.
        assert_eq!(panel.faces[0].positions[1], panel_vertex([1.0, 0.0, 0.0]));
        assert_eq!(&*panel.texture.rgba, &[0, 0, 255, 255]);
    }

    #[test]
    fn ship_skins_use_distinct_ini_variants_and_reserve_role_paint() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("MODELS/23");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(
            folder.join("skins.ini"),
            "[SKINS]\nuseINI=0\nskin=base.png\nskin1=blue.png\nskin2=BLUE.PNG\n\
             skin3=missing.png\nskinpolice=police.png\nskinpirate=pirate.png\n\
             skinmilitary=military.png\n[SKINS_4K]\nskin=base_4k.png\nskin1=missing_4k.png\n",
        )
        .unwrap();
        std::fs::create_dir(folder.join("pirate")).unwrap();
        for (paint, colour) in [
            ("base.png", 10),
            ("base_4k.png", 11),
            ("blue.png", 20),
            ("police.png", 30),
            ("pirate/albedo.png", 80),
            ("pirate/ao.png", 128),
            ("pirate/roughness.png", 60),
            ("pirate/emissive.png", 90),
            ("pirate/height.png", 180),
            ("military.png", 50),
            ("skin4.png", 60),
        ] {
            let file = std::fs::File::create(folder.join(paint)).unwrap();
            let mut encoder = png::Encoder::new(file, 1, 1);
            encoder.set_color(png::ColorType::Rgb);
            encoder
                .write_header()
                .unwrap()
                .write_image_data(&[colour; 3])
                .unwrap();
        }
        let mut models = Models::new(dir.path());
        let mut paint = |choice| models.ship_skin(23, choice).unwrap().0.rgba[0];
        let variants: std::collections::BTreeSet<_> = (0..32)
            .map(|seed| paint(ShipSkin::Civilian(seed)))
            .collect();
        assert_eq!(variants, [10, 20].into());
        let (standard, _) = models.ship_skin(23, ShipSkin::PreviewSlot(0)).unwrap();
        let (high, slot) = models.ship_skin(23, ShipSkin::PlayerSlot(0)).unwrap();
        assert_eq!(slot, 0);
        assert_eq!(high.rgba[0], 11);
        assert_ne!(high.id, standard.id);
        let (fallback, _) = models.ship_skin(23, ShipSkin::PlayerSlot(1)).unwrap();
        assert_eq!(fallback.rgba[0], 20);
        assert_eq!(models.civilian_skins[&23], [0, 1]);
        let source = models.source.as_ref().unwrap();
        assert_eq!(
            skin_slots(source, 23, true),
            [0, 1, POLICE_SKIN, PIRATE_SKIN, MILITARY_SKIN]
        );
        let (_, preview_skin) = model_files_with_skin(source, 23, PIRATE_SKIN);
        assert!(preview_skin.unwrap().starts_with("pirate.png ["));
        assert_eq!(
            models.ship_skin(23, ShipSkin::Police).unwrap().0.rgba[0],
            30
        );
        assert_eq!(
            models.ship_skin(23, ShipSkin::Pirate).unwrap().0.rgba[0],
            40
        );
        assert!(models.ship_material(23, 0).is_none());
        let [surface, glow] = models.ship_material(23, PIRATE_SKIN).unwrap();
        assert_eq!(&surface.rgba[..4], &[128, 128, 60, 0]);
        assert_eq!(&glow.rgba[..4], &[90, 90, 90, 180]);
        assert_eq!(
            models.ship_skin(23, ShipSkin::Military).unwrap().0.rgba[0],
            50
        );
        std::fs::remove_file(folder.join("military.png")).unwrap();
        models.reload();
        assert_eq!(
            models.ship_skin(23, ShipSkin::Military).unwrap().0.rgba[0],
            10
        );
    }

    #[test]
    fn manifest_ship_selects_tiers_and_same_skin_maps_from_loose_or_packed_art() {
        use crate::art_source::ArtSource;
        let dir = tempfile::tempdir().unwrap();
        let assets = dir.path().join("assets");
        let prefix = "ffed3d/24";
        let manifest = r#"
mesh = "model.x"
[skins.skin.maps."512"]
albedo = "skins/skin/512/albedo.png"
[skins.skin.maps."2048"]
roughness = "skins/skin/2048/roughness.png"
[skins.skin.maps."4096"]
albedo = "skins/skin/4096/albedo.png"
[skins.skinpirate.maps."1024"]
albedo = "skins/skinpirate/1024/albedo.png"
"#;
        let mut files = std::collections::BTreeMap::from([(
            format!("{prefix}/model.toml"),
            manifest.as_bytes().to_vec(),
        )]);
        for (path, colour) in [
            ("skin/512/albedo.png", 30),
            ("skin/2048/roughness.png", 60),
            ("skin/4096/albedo.png", 120),
            ("skinpirate/1024/albedo.png", 90),
        ] {
            let mut bytes = Vec::new();
            let mut encoder = png::Encoder::new(&mut bytes, 1, 1);
            encoder.set_color(png::ColorType::Rgb);
            encoder
                .write_header()
                .unwrap()
                .write_image_data(&[colour; 3])
                .unwrap();
            files.insert(format!("{prefix}/skins/{path}"), bytes);
        }
        for (path, bytes) in &files {
            let path = assets.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, bytes).unwrap();
        }
        let pack_path = dir.path().join("asset.bin");
        std::fs::write(&pack_path, ffe_content::art_pack::pack(files).unwrap().0).unwrap();
        let pack = ffe_content::art_pack::IndexedPack::open(&pack_path).unwrap();
        for source in [
            ArtSource::Folder(assets),
            ArtSource::Indexed {
                path: pack_path,
                pack: std::sync::Arc::new(pack),
            },
        ] {
            assert_eq!(next_preview_skin(&source, 24, 0), PIRATE_SKIN);
            let mut models = Models::from_source(source);
            let (low, _) = models.ship_surface(24, ShipSkin::Police, 512);
            let (high, material) = models.ship_surface(24, ShipSkin::PreviewSlot(0), 4096);
            let (pirate, pirate_material) = models.ship_surface(24, ShipSkin::Pirate, 2048);
            assert_eq!(low.unwrap().rgba[0], 30);
            assert_eq!(high.unwrap().rgba[0], 120);
            assert_eq!(material.unwrap()[0].rgba[2], 60);
            assert_eq!(pirate.unwrap().rgba[0], 90);
            assert!(pirate_material.is_none());
        }
    }

    #[test]
    fn a_ship_names_the_model_and_skin_it_loads_from_each_layer() {
        use crate::art_source::ArtSource;
        let dir = tempfile::tempdir().unwrap();
        let assets = dir.path().join("assets");
        let install = dir.path().join("ffed3d");
        std::fs::create_dir_all(assets.join("MODELS/31")).unwrap();
        std::fs::create_dir_all(install.join("MODELS/31")).unwrap();
        std::fs::write(assets.join("MODELS/31/skin.png"), b"skin").unwrap();
        std::fs::write(install.join("MODELS/31/model.x"), b"mesh").unwrap();
        let source = ArtSource::overlay([ArtSource::Folder(assets), ArtSource::Folder(install)]);
        // The owner's skin wins; the mesh falls back to the FFED3D install.
        assert_eq!(
            model_files(&source, 31),
            (
                Some("model.x [ffed3d]".to_owned()),
                Some("skin.png [assets]".to_owned())
            )
        );
        // A model with neither file says so.
        assert_eq!(model_files(&source, 32), (None, None));
    }

    /// The real FFED3DAJ console reads: the binary `panel.X` (with its animation templates) gives
    /// at least one face and `panel.png` a texture (`FFED3D_DIR`, an installed FFED3D).
    #[test]
    #[ignore = "Local-only: needs an installed FFED3D (FFED3D_DIR)"]
    fn the_installed_panel_reads_its_binary_mesh() {
        let root = std::path::PathBuf::from(std::env::var_os("FFED3D_DIR").expect("FFED3D_DIR"));
        let panel = Panel::load(&root).unwrap().expect("the console");
        assert!(!panel.faces.is_empty(), "panel.X has no faces");
        assert!(panel.texture.width > 0 && panel.texture.height > 0);
    }

    #[test]
    fn the_planet_skins_parse_from_textures_cfg() {
        let cfg = b"# a comment
[GENERAL]
lightOuter=603

[125]
texture=0
textureHillSide=646
textureWater=720
atmosphereRatio=1.04
atmosphereOpacity=1.00
atmosphereTextureId=1
sunGlow=1
shadeAtmosphere=1
fogEffectRatio=0.0

[134_Medium]
texture=752
atmosphereRatio=1.05
fogEffectRatio=1.02
fogEffectColorR=255
fogEffectColorG=255
fogEffectColorB=200
fogEffectColorA=80
";
        let skins = parse_textures_cfg(cfg);
        assert_eq!(skins.len(), 3);
        let living = &skins["125"];
        assert_eq!(living.texture, 0);
        assert_eq!(living.terrain["textureHillSide"], 646);
        assert_eq!(living.terrain["textureWater"], 720);
        assert!((living.atmosphere_ratio - 1.04).abs() < 1.0e-6);
        assert_eq!(living.atmosphere_texture, 1);
        assert!(living.sun_glow);
        assert!(living.shade_atmosphere);
        assert!(living.fog.is_none(), "ratio 0 disables the fog");
        let gas = &skins["134_Medium"];
        assert_eq!(gas.texture, 752);
        assert_eq!(gas.fog, Some(([255, 255, 200, 80], 1.02)));
        assert!((gas.atmosphere_ratio - 1.05).abs() < 1.0e-6);
    }

    #[test]
    fn an_atmosphere_skin_and_its_gradient_are_read_from_the_install() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("textures.cfg"),
            "[131]
atmosphereRatio=1.04
atmosphereOpacity=0.5
atmosphereStretchAmt=0.2
             atmosphereG=-0.9
surfaceTweak=0.98
sunGlow=1
shadeAtmosphere=1
             atmosphereTextureId=7
[134]
atmosphereRatio=1.02
",
        )
        .unwrap();
        let textures = dir.path().join("Textures");
        std::fs::create_dir(&textures).unwrap();
        // A 2x1 gradient, red then blue.
        let file = std::fs::File::create(textures.join("atmosphere7.png")).unwrap();
        let mut encoder = png::Encoder::new(file, 2, 1);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&[255, 0, 0, 0, 0, 255])
            .unwrap();
        let mut textures = Textures::new(dir.path());
        let skin = textures.skin(131).unwrap();
        assert_eq!(skin.atmosphere_stretch, Some(0.2));
        assert_eq!(skin.atmosphere_g, Some(-0.9));
        assert_eq!(skin.surface_tweak, Some(0.98));
        assert_eq!(skin.atmosphere_texture, 7);
        // A section that leaves them out keeps the shader's defaults (None here), and a planet
        // with no section has no skin.
        assert_eq!(textures.skin(134).unwrap().atmosphere_stretch, None);
        assert!(textures.skin(999).is_none());
        let gradient = textures.gradient(7).unwrap();
        assert_eq!((gradient.width, gradient.height), (2, 1));
        assert_eq!(
            gradient.texels,
            vec![[1.0, 0.0, 0.0, 1.0], [0.0, 0.0, 1.0, 1.0]]
        );
        assert!(textures.gradient(8).is_none());
    }
}
