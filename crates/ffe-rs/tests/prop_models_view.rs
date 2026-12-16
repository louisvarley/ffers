//! Local-only: every bought model in `Cities/props.bin` on its own, turned to show its front and
//! side, so a bad one can be seen.
//!
//! `FFE_SHOT_DIR=<dir> [FFE_ONLY=home-0,home-0-far] cargo test --release -p ffe-rs --test
//! prop_models_view -- --ignored --nocapture`

use ffe_render::{
    Batch, ColourMap, Image, Light, MeshInstance, Projection, Quality, Renderer, Scene, Water,
};
use ffe_rs::modern_props::{model_mesh, model_names, texture};

fn scene(
    name: &str,
    yaw: f32,
    maps: Vec<ColourMap>,
    mesh: std::sync::Arc<ffe_render::StaticMesh>,
) -> Scene {
    let [low, high] = mesh.bounds;
    let size = (0..3)
        .map(|k| high[k] - low[k])
        .fold(0.0_f32, f32::max)
        .max(0.01);
    let scale = 900.0 / size;
    let middle: [f32; 3] = std::array::from_fn(|k| (low[k] + high[k]) * 0.5);
    let _ = name;
    let (sin, cos) = yaw.sin_cos();
    // Turned about the vertical, looked at from slightly above.
    let rows = [
        [cos * scale, 0.0, -sin * scale],
        [0.0, scale, 0.0],
        [sin * scale, 0.0, cos * scale],
    ];
    let c = middle;
    let rotated = [
        c[0] * rows[0][0] + c[1] * rows[1][0] + c[2] * rows[2][0],
        c[0] * rows[0][1] + c[1] * rows[1][1] + c[2] * rows[2][1],
        c[0] * rows[0][2] + c[1] * rows[1][2] + c[2] * rows[2][2],
    ];
    Scene {
        width: 320,
        height: 240,
        background: Some(Image {
            width: 1,
            height: 1,
            pixels: vec![0x303840],
        }),
        projection: Projection {
            x_scale: 2.0,
            y_scale: 2.0,
            near: 64.0,
            y_offset: 0.0,
        },
        batches: vec![Batch {
            meshes: vec![MeshInstance {
                mesh,
                rows,
                origin: [-rotated[0], -rotated[1] - 120.0, 2200.0 - rotated[2]],
                map: 0,
                landscaping: None,
                opacity: 1.0,
                shadow_only: false,
                woodland: None,
                geology: None,
                relief_weight: 0.0,
                windows: 0,
                indices: None,
            }],
            light: Some(Light {
                direction: [0.4, 0.8, -0.45],
                colour: [1.0, 0.95, 0.85],
                ambient: 0.2,
                ship: false,
                building: true,
                hull: None,
            }),
            shadow_scale: 1.0,
            ..Batch::default()
        }],
        maps: vec![],
        palettes: vec![],
        colour_maps: maps,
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

#[test]
#[ignore = "Local-only: needs the bought props and a GPU"]
fn the_bought_models_one_by_one() {
    let art = ffe_rs::art_source::ArtSource::Folder(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets"),
    );
    let _ = ffe_rs::modern_props::install(&art);
    let only: Option<Vec<String>> = std::env::var("FFE_ONLY")
        .ok()
        .map(|v| v.split(',').map(str::to_owned).collect());
    let mut renderer = Renderer::with_quality(Quality {
        samples: 4,
        shadow_size: 0,
        occlusion: false,
        taa: false,
    })
    .expect("a GPU");
    let dir = std::env::var_os("FFE_SHOT_DIR").map(std::path::PathBuf::from);
    for name in model_names() {
        if only.as_ref().is_some_and(|only| !only.contains(&name)) {
            continue;
        }
        let Some((slot, mesh)) = model_mesh(&name) else {
            continue;
        };
        let triangles = mesh.vertices.len() / 3;
        let [low, high] = mesh.bounds;
        println!(
            "{name}: {triangles} triangles, {:.2} x {:.2} x {:.2} m",
            high[0] - low[0],
            high[1] - low[1],
            high[2] - low[2]
        );
        for (k, yaw) in [0.6_f32, 2.2].into_iter().enumerate() {
            let pixels = renderer
                .render(&scene(
                    &name,
                    yaw,
                    vec![texture(slot, Some(&art))],
                    mesh.clone(),
                ))
                .unwrap();
            if let Some(dir) = &dir {
                let mut ppm = b"P6\n320 240\n255\n".to_vec();
                for p in &pixels {
                    ppm.extend([(p >> 16) as u8, (p >> 8) as u8, *p as u8]);
                }
                std::fs::write(dir.join(format!("model-{name}-{k}.ppm")), ppm).unwrap();
            }
        }
    }
}
