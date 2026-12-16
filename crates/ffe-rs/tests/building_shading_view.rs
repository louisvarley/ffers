//! Local-only: a bought city piece with and without baked shading, in the star's light and then
//! under the sky alone, so the shading can be looked at.
//!
//! `FFE_SHOT_DIR=<dir> cargo test --release -p ffe-rs --test building_shading_view -- --ignored`

use ffe_render::{
    Batch, Environment, Image, Light, MeshInstance, MeshVertex, Projection, Quality, Renderer,
    Scene, StaticMesh, Water, CITY_FLOOR,
};
use ffe_rs::modern_city::{city_texture, CityModels};

fn scene(models: &CityModels, piece: u64, sun: bool, shaded_env: bool) -> Scene {
    let (mesh, slot) = models.mesh(piece, true).unwrap();
    let colour_map = city_texture(0, None);
    let [low, high] = mesh.bounds;
    let height = high[1] - low[1];
    let scale = 900.0 / height.max(1.0e-3);
    let middle: [f32; 3] = std::array::from_fn(|k| (low[k] + high[k]) * 0.5);
    let _ = slot;
    // Paving three times the piece's width, at its foot.
    let reach = (high[0] - low[0]).max(high[2] - low[2]) * 1.6;
    let corner = |x: f32, z: f32| MeshVertex {
        position: [middle[0] + x, low[1] - 0.02 * height, middle[2] + z],
        normal: [0.0, 1.0, 0.0],
        colour: [1.0; 4],
        landscape: CITY_FLOOR,
        uv: [x * 0.02, z * 0.02],
        canopy: 0.0,
        terrain_y: 0.0,
        relief: [0.0; 3],
    };
    let ground = std::sync::Arc::new(StaticMesh {
        vertices: vec![
            corner(-reach, -reach),
            corner(reach, reach),
            corner(reach, -reach),
            corner(-reach, -reach),
            corner(-reach, reach),
            corner(reach, reach),
        ],
        bounds: [
            [middle[0] - reach, low[1] - 0.02 * height, middle[2] - reach],
            [middle[0] + reach, low[1] - 0.02 * height, middle[2] + reach],
        ],
    });
    let placed = |mesh, y: f32| MeshInstance {
        mesh,
        rows: [[scale, 0.0, 0.0], [0.0, scale, 0.0], [0.0, 0.0, scale]],
        origin: [
            -middle[0] * scale,
            y - middle[1] * scale,
            2600.0 - middle[2] * scale,
        ],
        map: 0,
        landscaping: None,
        opacity: 1.0,
        shadow_only: false,
        woodland: None,
        geology: None,
        relief_weight: 0.0,
        windows: 0,
        indices: None,
    };
    Scene {
        width: 640,
        height: 480,
        background: Some(Image {
            width: 1,
            height: 1,
            pixels: vec![0x20262e],
        }),
        projection: Projection {
            x_scale: 1.6,
            y_scale: 1.6,
            near: 64.0,
            y_offset: 0.0,
        },
        batches: vec![Batch {
            meshes: vec![placed(mesh, -850.0), placed(ground, -850.0)],
            light: Some(Light {
                direction: [0.45, 0.75, -0.5],
                colour: if sun { [1.0, 0.95, 0.85] } else { [0.0; 3] },
                ambient: 0.125,
                ship: false,
                building: true,
                hull: None,
            }),
            environment: shaded_env.then_some(Environment {
                up: [0.0, 1.0, 0.0],
                sky: [0.20, 0.30, 0.45],
                ground: [0.05, 0.045, 0.04],
            }),
            shadow_scale: 1.0,
            ..Batch::default()
        }],
        maps: vec![],
        palettes: vec![],
        colour_maps: vec![colour_map],
        water: Water::default(),
        shadow_sun: None,
        surface_shadow: None,
        local_lights: vec![],
        secondary_stars: vec![],
        bloom: 0.0,
        time: 0.0,
        sky: None,
        supersample: 1.0,
    }
}

fn save(pixels: &[u32], name: &str) {
    let Some(dir) = std::env::var_os("FFE_SHOT_DIR") else {
        return;
    };
    let mut ppm = b"P6\n640 480\n255\n".to_vec();
    for p in pixels {
        ppm.extend([(p >> 16) as u8, (p >> 8) as u8, *p as u8]);
    }
    std::fs::write(std::path::Path::new(&dir).join(name), ppm).unwrap();
}

#[test]
#[ignore = "Local-only: needs the bought city pieces and a GPU"]
fn baked_shading_on_a_city_piece() {
    let art = ffe_rs::art_source::ArtSource::Folder(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets"),
    );
    for (name, shaded) in [("plain", false), ("shaded", true)] {
        let mut renderer = Renderer::with_quality(Quality {
            samples: 1,
            shadow_size: 0,
            occlusion: shaded,
            taa: false,
        })
        .expect("a GPU");
        let models = CityModels::load_with(&art, shaded).unwrap();
        for (label, sun) in [("sun", true), ("sky", false)] {
            let pixels = renderer.render(&scene(&models, 3, sun, true)).unwrap();
            save(&pixels, &format!("piece-{name}-{label}.ppm"));
        }
    }
}
