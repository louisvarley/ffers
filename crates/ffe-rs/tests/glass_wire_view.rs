//! Local-only picture of the glass dashboard's wireframes from the real models.
//!
//! `FFE_GAME=<game dir> FFE_SHOT_DIR=<dir> cargo test -p ffe-rs --test glass_wire_view --
//! --ignored --nocapture` (absolute paths).

use ffe_rs::model_viewer::ModelViewer;
use ffe_rs::navigation::{Kind, Navigator, NEW_GAME_SHIP};

#[test]
#[ignore = "needs the game files and writes a picture for a person to look at"]
fn wireframes_of_the_ships_stations_and_starports() {
    let (Some(game), Some(dir)) = (
        std::env::var_os("FFE_GAME"),
        std::env::var_os("FFE_SHOT_DIR"),
    ) else {
        return;
    };
    let bytes = ffe_tools::cache::build_bytes(std::path::Path::new(&game)).unwrap();
    let cache = ffe_content::read(&bytes).unwrap();
    let scene = ModelViewer::new(&cache).unwrap();
    let mut models = vec![("own ship".to_owned(), NEW_GAME_SHIP)];
    for start in 0..3 {
        let nav = Navigator::new_game(&cache, start).unwrap();
        for body in &nav.bodies {
            if matches!(body.kind, Kind::Station | Kind::Starport)
                && !models.iter().any(|(_, m)| *m == body.model)
            {
                models.push((format!("{:?} {}", body.kind, body.name), body.model));
            }
        }
    }
    models.truncate(8);
    // One row a model: from above, from the front, and turned.
    let (cell, columns) = (300usize, 3usize);
    let (width, height) = (cell * columns, cell * models.len());
    let mut pixels = vec![0u8; width * height * 3];
    for (row, (name, model)) in models.iter().enumerate() {
        let wire = ffe_rs::glass_wire::from_model(&scene, *model);
        let Some(wire) = wire else {
            println!("{row}: {name} model {model}: no wire");
            continue;
        };
        println!(
            "{row}: {name} model {model}: {} points {} edges",
            wire.points.len(),
            wire.edges.len()
        );
        for column in 0..columns {
            let place = |p: [f32; 3]| -> (f32, f32) {
                let (x, y) = match column {
                    0 => (p[0], -p[2]),
                    1 => (p[0], -p[1]),
                    _ => {
                        let (s, c) = 0.7f32.sin_cos();
                        let (x1, z1) = (p[0] * c + p[2] * s, -p[0] * s + p[2] * c);
                        (x1, -(p[1] * 0.87 + z1 * 0.48))
                    }
                };
                (
                    (column * cell) as f32 + cell as f32 * (0.5 + x * 0.45),
                    (row * cell) as f32 + cell as f32 * (0.5 + y * 0.45),
                )
            };
            for &(a, b) in &wire.edges {
                let (p, q) = (
                    place(wire.points[a as usize]),
                    place(wire.points[b as usize]),
                );
                let steps = (q.0 - p.0).abs().max((q.1 - p.1).abs()).ceil().max(1.0) as usize;
                for step in 0..=steps {
                    let t = step as f32 / steps as f32;
                    let (x, y) = (p.0 + (q.0 - p.0) * t, p.1 + (q.1 - p.1) * t);
                    let at = (y as usize).min(height - 1) * width + (x as usize).min(width - 1);
                    pixels[at * 3..at * 3 + 3].copy_from_slice(&[255, 154, 46]);
                }
            }
        }
    }
    let mut ppm = format!("P6\n{width} {height}\n255\n").into_bytes();
    ppm.extend(pixels);
    std::fs::write(std::path::Path::new(&dir).join("wires.ppm"), ppm).unwrap();
}
