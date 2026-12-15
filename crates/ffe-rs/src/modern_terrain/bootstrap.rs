//! A sparse, independently stitched cover for a cold near-surface view.

use super::{
    renderer::surface_clearance, staged::StagedGround, Face, Point, RadialSurface, SelectedTile,
    TileId, TileMesh,
};
use crate::navigation::{Body, Library};
use ffe_content::VerifiedCache;
use ffe_core::surface::SurfaceTools;
use std::collections::HashMap;
use std::sync::Arc;

const CELLS: u32 = 2;
const MAX_TILES: usize = 480;
const MAX_LEVEL: u8 = 23;

#[derive(Default)]
pub(super) struct Bootstrap {
    tiles: HashMap<TileId, Arc<TileMesh>>,
    cover: Vec<SelectedTile>,
    bounded_at: Option<TileId>,
}

impl Bootstrap {
    pub fn select(
        &mut self,
        cache: &VerifiedCache,
        body: &Body,
        detail: i32,
        eye: Point,
        staged: Option<&StagedGround>,
    ) -> Option<&[SelectedTile]> {
        let focus = Face::project(eye);
        if usable(&self.cover, eye) || self.bounded_at.is_some_and(|id| id.covers(focus)) {
            return Some(&self.cover);
        }
        let library = Library(cache);
        let tools = if staged.is_none() {
            Some(SurfaceTools {
                shapes: &library,
                terrain_table: cache.asset("base:terrain/tables")?,
                terrain_maps: cache.asset("base:terrain/maps")?,
                detail,
            })
        } else {
            None
        };
        let mut measured = match &tools {
            Some(tools) => Some(RadialSurface::new(body, tools)?),
            None => None,
        };
        // A staged ground answers from a formula; the real one by the original's search.
        let mut sampler = |ray: Point| match (staged, measured.as_mut()) {
            (Some(ground), _) => ground.sample(ray),
            (None, Some(measured)) => measured.sample(ray),
            (None, None) => None,
        };
        let radius = super::length(eye);
        let (ground, _) = sampler(eye.map(|v| v / radius))?;
        let target_bound = ((radius - ground) * 2.0).max(128.0);
        let mut samples = HashMap::new();
        let mut tile = |id| {
            let mesh = if let Some(mesh) = self.tiles.get(&id) {
                mesh.clone()
            } else {
                let mesh = Arc::new(TileMesh::sample_grid(id, CELLS, |ray| {
                    *samples
                        .entry(ray.map(|v| if v == 0.0 { 0 } else { v.to_bits() }))
                        .or_insert_with(|| sampler(ray))
                })?);
                self.tiles.insert(id, mesh.clone());
                mesh
            };
            Some(SelectedTile {
                id,
                mesh,
                stitch_edges: 0,
            })
        };
        let mut cover = TileId::roots()
            .into_iter()
            .map(&mut tile)
            .collect::<Option<Vec<_>>>()?;
        self.bounded_at = None;
        while cover.len() + 3 <= MAX_TILES {
            let mut index = cover.iter().position(|tile| tile.id.covers(focus))?;
            if cover[index].id.level >= MAX_LEVEL {
                break;
            }
            while let Some(blocker) = cover[index]
                .id
                .coarser_neighbour(cover.iter().map(|tile| tile.id))
            {
                index = blocker;
            }
            let Some(children) = cover[index]
                .id
                .children()
                .into_iter()
                .map(&mut tile)
                .collect::<Option<Vec<_>>>()
            else {
                // Keep the parent if a child cannot be sampled.
                break;
            };
            cover.swap_remove(index);
            cover.extend(children);
            if cover
                .iter()
                .any(|tile| tile.id.covers(focus) && tile.mesh.bound < target_bound)
            {
                for index in 0..cover.len() {
                    let id = cover[index].id;
                    if id.covers(focus) {
                        cover[index].stitch_edges = stitch_mask(id, &cover);
                    }
                }
                if usable(&cover, eye) {
                    return Some(self.finish(cover));
                }
            }
        }
        self.bounded_at = cover
            .iter()
            .find(|tile| tile.id.covers(focus))
            .map(|tile| tile.id);
        Some(self.finish(cover))
    }

    fn finish(&mut self, mut cover: Vec<SelectedTile>) -> &[SelectedTile] {
        stitch(&mut cover);
        self.cover = cover;
        if self.tiles.len() > MAX_TILES * 2 {
            self.tiles
                .retain(|id, _| self.cover.iter().any(|tile| tile.id == *id));
        }
        &self.cover
    }
}

fn usable(cover: &[SelectedTile], eye: Point) -> bool {
    let focus = Face::project(eye);
    surface_clearance(cover, eye).is_some_and(|(height, error)| {
        height > (error * 0.8).max(0.15)
            && cover
                .iter()
                .any(|tile| tile.id.covers(focus) && tile.mesh.bound < (2.0 * height).max(128.0))
    })
}

pub(super) fn stitch(cover: &mut [SelectedTile]) {
    for index in 0..cover.len() {
        cover[index].stitch_edges = stitch_mask(cover[index].id, cover);
    }
}

fn stitch_mask(tile: TileId, cover: &[SelectedTile]) -> u8 {
    tile.edge_neighbours()
        .into_iter()
        .enumerate()
        .fold(0, |mask, (side, edge)| {
            if cover
                .iter()
                .any(|other| other.id.level < tile.level && other.id.contains(edge))
            {
                mask | 1 << side
            } else {
                mask
            }
        })
}
