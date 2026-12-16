//! Art too fine for the ordinary map layers, such as a station bay drawn from one large
//! atlas, kept in a small array of its own.

use crate::{ColourMap, FaceMaps};

/// Set in a [`ColourMap`] id to keep nearby art at up to [`LARGE_MAP_SIZE`]
/// instead of [`crate::MAP_SIZE`]. For authored faces and meshes.
/// When more such maps are drawn at once than there are layers, the rest use ordinary ones.
pub const LARGE_MAP: u64 = 1 << 59;
/// The side of a large layer.
pub const LARGE_MAP_SIZE: u32 = 2048;
/// A close authored texture can request a 4K layer in the close atlas.
pub const SHIP_PREVIEW_MAP: u64 = 1 << 52;
/// Reserve the first available high-resolution layer for the player ship.
pub const PLAYER_SHIP_MAP: u64 = 1 << 61;
const SHIP_PREVIEW_SIZE: u32 = 4096;
/// About 22 MB each with their mip levels, allocated when first used.
const BASE_LAYERS: u32 = 4;
pub(crate) const MAX_LAYERS: u32 = 16;
const MAX_4K_LAYERS: u32 = 2;
/// Set in a [`ColourMap`] id for a station interior's surface: kept in an array only the
/// interiors sample, at the finest of those maps' own sizes, from [`crate::MAP_SIZE`] up
/// to [`FINE_MAP_SIZE`]. Such a map may only be named by an interior face.
pub const FINE_MAP: u64 = 1 << 57;
/// The finest side of a [`FINE_MAP`] layer: a hall holds every surface at once, some
/// forty of them, so about 220 MB at this side.
const FINE_MAP_SIZE: u32 = 1024;
/// Set on an uploaded layer number that is in the large array.
pub(crate) const IN_LARGE: u32 = 1 << 16;

/// The shader's texture and palette numbers for an uploaded `layer`: a large one is
/// marked by palette -5, any other keeps `palette`.
pub(crate) fn material(layer: u32, palette: f32) -> (f32, f32) {
    if layer & IN_LARGE != 0 {
        ((layer & !IN_LARGE) as f32, -5.0)
    } else {
        (layer as f32, palette)
    }
}

pub(crate) struct LargeMaps {
    array: Option<FaceMaps>,
    /// Bound until the first large map is drawn.
    empty: wgpu::TextureView,
    /// Filters along a sloping surface, so a deck seen edge-on stays sharp.
    pub(crate) sampler: wgpu::Sampler,
}

fn array(device: &wgpu::Device, size: u32, layers: u32) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("large maps"),
        size: wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: layers,
        },
        mip_level_count: size.ilog2() + 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D2Array),
        ..Default::default()
    });
    (texture, view)
}

impl LargeMaps {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        Self {
            array: None,
            empty: array(device, 1, 1).1,
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("large map sampler"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                mipmap_filter: wgpu::MipmapFilterMode::Linear,
                anisotropy_clamp: 8,
                ..Default::default()
            }),
        }
    }

    pub(crate) fn view(&self) -> &wgpu::TextureView {
        self.array.as_ref().map_or(&self.empty, |array| &array.view)
    }

    /// Start a frame: grow for a crowded close view, and reuse previous layers.
    pub(crate) fn begin(&mut self, device: &wgpu::Device, maps: &[ColourMap], close: &[usize]) {
        if close.is_empty() {
            return;
        }
        let limits = device.limits();
        let preview = close.iter().take(MAX_4K_LAYERS as usize).any(|&index| {
            let map = &maps[index];
            map.id & (SHIP_PREVIEW_MAP | PLAYER_SHIP_MAP) != 0
                && map.width.max(map.height) > LARGE_MAP_SIZE
        }) && limits.max_texture_dimension_2d >= SHIP_PREVIEW_SIZE;
        let limit = MAX_LAYERS.min(limits.max_texture_array_layers);
        let capacity = (close.len().min(limit as usize) as u32)
            .max(BASE_LAYERS)
            .next_power_of_two()
            .min(limit);
        let side = close
            .iter()
            .take(limit as usize)
            .map(|&index| maps[index].width.max(maps[index].height))
            .max()
            .unwrap_or(crate::MAP_SIZE)
            .min(LARGE_MAP_SIZE)
            .next_power_of_two();
        let (side, capacity) = if preview {
            (SHIP_PREVIEW_SIZE, capacity.min(MAX_4K_LAYERS))
        } else {
            (side, capacity)
        };
        let (old_side, old_capacity) = self.array.as_ref().map_or((0, 0), |array| {
            (array.texture.width(), array.layers.len() as u32)
        });
        let switched = preview != (old_side == SHIP_PREVIEW_SIZE);
        if switched || old_side < side || old_capacity < capacity {
            let (side, capacity) = if switched {
                (side, capacity)
            } else {
                (old_side.max(side), old_capacity.max(capacity))
            };
            let (texture, view) = array(device, side, capacity);
            self.array = Some(FaceMaps {
                texture,
                view,
                layers: vec![None; capacity as usize],
                by_id: Default::default(),
                frame: 0,
            });
        }
        if let Some(array) = &mut self.array {
            array.frame += 1;
        }
    }

    /// The layer number of a map marked [`LARGE_MAP`], uploading it if it is not there;
    /// `None` for an ordinary map or when this frame has filled the array.
    ///
    /// While `streaming` (a town is being flown into) a map's levels are prepared on worker
    /// threads: it is left out (`None`) until they are ready, instead of stopping the frame.
    pub(crate) fn place(
        &mut self,
        queue: &wgpu::Queue,
        source: &ColourMap,
        preparer: Option<(&mut crate::prepare::Preparer, u64)>,
    ) -> Option<u32> {
        if source.id & LARGE_MAP == 0 {
            return None;
        }
        let faces = self.array.as_mut()?;
        let frame = faces.frame;
        let known = faces
            .layers
            .iter()
            .position(|layer| layer.is_some_and(|(id, _)| id == source.id));
        let layer = match known {
            Some(layer) => layer,
            None => {
                let side = faces.texture.width();
                let levels = match preparer {
                    Some((preparer, frame)) if source.id != 0 => {
                        preparer.take(source, side, frame)?
                    }
                    _ => crate::prepare::levels(source, side),
                };
                let layer = (0..faces.layers.len())
                    .filter(|&k| faces.layers[k].is_none_or(|(_, used)| used < frame))
                    .min_by_key(|&k| faces.layers[k].map_or(0, |(_, used)| used))?;
                crate::count_upload(2);
                crate::write_levels(queue, &faces.texture, layer as u32, side, &levels);
                layer
            }
        };
        faces.layers[layer] = Some((source.id, frame));
        Some(layer as u32 | IN_LARGE)
    }
}

/// The interiors' surfaces: every one drawn in a frame, all at one size.
pub(crate) struct FineMaps {
    array: Option<(wgpu::Texture, wgpu::TextureView)>,
    side: u32,
    layers: u32,
    /// What each filled layer holds.
    held: Vec<u64>,
    /// Bound until the first surface is drawn.
    empty: wgpu::TextureView,
}

/// The side the layers need for `maps`, and whether `held` has room for them all in
/// `layers` of side `side`.
fn room(held: &[u64], side: u32, layers: u32, maps: &[&ColourMap]) -> (u32, bool) {
    let finest = maps
        .iter()
        .map(|map| map.width.max(map.height))
        .max()
        .unwrap_or(0);
    let needed = finest
        .next_power_of_two()
        .clamp(crate::MAP_SIZE, FINE_MAP_SIZE);
    let new = maps.iter().filter(|map| !held.contains(&map.id)).count();
    (
        needed,
        needed <= side && held.len() + new <= layers as usize,
    )
}

impl FineMaps {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        Self {
            array: None,
            side: 0,
            layers: 0,
            held: Vec::new(),
            empty: array(device, 1, 1).1,
        }
    }

    pub(crate) fn view(&self) -> &wgpu::TextureView {
        self.array.as_ref().map_or(&self.empty, |array| &array.1)
    }

    /// Have every map of `maps` marked [`FINE_MAP`] in a layer, making the array again
    /// when it is too small or too coarse for them.
    pub(crate) fn hold(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, maps: &[ColourMap]) {
        let wanted: Vec<&ColourMap> = maps.iter().filter(|map| map.id & FINE_MAP != 0).collect();
        if wanted.is_empty() {
            return;
        }
        let (side, fits) = room(&self.held, self.side, self.layers, &wanted);
        if !fits {
            self.side = side;
            self.layers = (wanted.len() as u32).next_multiple_of(4);
            self.array = Some(array(device, self.side, self.layers));
            self.held.clear();
        }
        let Some((texture, _)) = &self.array else {
            return;
        };
        let mut new = Vec::<&ColourMap>::new();
        for map in wanted {
            if !self.held.contains(&map.id) && !new.iter().any(|known| known.id == map.id) {
                new.push(map);
            }
        }
        // A whole hall's surfaces arrive at once, as its door opens: resample them side by
        // side so the frame is not held for one after another.
        let side = self.side;
        let prepared: Vec<Vec<Vec<u8>>> = std::thread::scope(|scope| {
            let workers: Vec<_> = new
                .iter()
                .map(|map| scope.spawn(move || crate::prepare::levels(map, side)))
                .collect();
            workers
                .into_iter()
                .map(|worker| worker.join().expect("preparing a surface map"))
                .collect()
        });
        for (map, levels) in new.iter().zip(prepared) {
            let layer = self.held.len() as u32;
            crate::count_upload(3);
            crate::write_levels(queue, texture, layer, side, &levels);
            self.held.push(map.id);
        }
    }

    /// The layer of a map marked [`FINE_MAP`] that [`Self::hold`] was given.
    pub(crate) fn layer(&self, source: &ColourMap) -> Option<u32> {
        (source.id & FINE_MAP != 0)
            .then(|| self.held.iter().position(|&id| id == source.id))?
            .map(|layer| layer as u32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_surfaces_array_grows_with_finer_or_more_maps() {
        let map = |id: u64, side: u32| ColourMap {
            id: FINE_MAP | id,
            width: side,
            height: side,
            rgba: Vec::new().into(),
        };
        let (small, fine) = (map(1, 64), map(2, 4096));
        assert_eq!(room(&[], 0, 0, &[&small]), (crate::MAP_SIZE, false));
        let held = [small.id];
        assert_eq!(room(&held, 512, 4, &[&small]), (512, true));
        assert_eq!(
            room(&held, 512, 4, &[&small, &fine]),
            (FINE_MAP_SIZE, false)
        );
        assert_eq!(room(&held, 512, 1, &[&small, &map(3, 512)]), (512, false));
    }

    #[test]
    fn only_a_large_layer_changes_the_material() {
        assert_eq!(material(7, -1.0), (7.0, -1.0));
        assert_eq!(material(2 | IN_LARGE, -1.0), (2.0, -5.0));
    }
}
