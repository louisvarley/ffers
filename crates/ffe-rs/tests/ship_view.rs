//! F439's View page of a hull, drawn from the real cache over the one-row ship
//! list (`docs/notes/station.md`). Local-only: `FFE_WORLD_CACHE=<data.bin>
//! FFE_SHOT_DIR=<dir> cargo test -p ffe-rs --test ship_view -- --ignored`.
use ffe_rs::camera::ViewState;
use ffe_rs::flight::{Flight, Mode};
use ffe_rs::model_viewer::ModelViewer;
use ffe_rs::screen::{Screen, ShipViewFrame};
use ffe_rs::station::{self, DockRow, DockView, Screen as StationScreen};

fn save(screen: &Screen, name: &str) {
    if let Some(dir) = std::env::var_os("FFE_SHOT_DIR") {
        let mut ppm = b"P6\n320 200\n255\n".to_vec();
        for pixel in screen.logical_pixels() {
            ppm.extend([(pixel >> 16) as u8, (pixel >> 8) as u8, *pixel as u8]);
        }
        std::fs::write(std::path::Path::new(&dir).join(name), ppm).unwrap();
    }
}

#[test]
#[ignore = "Local-only: needs the content cache (FFE_WORLD_CACHE) and a GPU"]
fn modern_model_viewer_renders_without_the_flight_dashboard() {
    let cache =
        ffe_content::read(&std::fs::read(std::env::var_os("FFE_WORLD_CACHE").unwrap()).unwrap())
            .unwrap();
    let viewer = ModelViewer::new(&cache).unwrap();
    let mut screen = Screen::new(&cache).unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let art = ffe_rs::art_source::ArtSource::open(&root).0;
    let mut view = ffe_rs::debug_console::ShipView::new(
        ffe_rs::ships::ShipList::from_cache(&cache, &viewer),
        art.clone(),
    );
    view.toggle_listing();
    view.ensure_models(&viewer);
    let model = view.model().unwrap();
    screen.modern_console = true;
    screen.draw(
        &Flight::default(),
        ViewState::default(),
        Some(&viewer),
        false,
        "",
    );
    screen.draw_shipview(&mut view, Some(&viewer), true, true);
    let world = screen.world().expect("GPU model preview");
    assert!(world.full_screen && world.ship_preview);
    assert!(world
        .batch_models
        .iter()
        .flatten()
        .any(|placed| placed.model == model));
    assert!(screen.modern_dashboard().is_none());
    assert!(screen.logical_pixels()[190 * 320..]
        .iter()
        .all(|&pixel| pixel == 0x111820));

    let mut gpu = ffe_rs::modern3d::Gpu3d::new();
    assert!(gpu.available(), "{}", gpu.describe());
    if let Some(art) = &art {
        gpu.set_art_source(art.clone());
    }
    let [width, height] = [960, 600];
    let backdrop = || {
        (0..width * height)
            .map(|i| screen.logical_pixels()[i / width / 3 * 320 + i % width / 3])
            .collect::<Vec<_>>()
    };
    let mut pixels = backdrop();
    let rect = ffe_rs::display::Rect {
        x: 0,
        y: 0,
        width,
        height,
    };
    gpu.render(screen.logical_pixels(), world, &mut pixels, width, rect)
        .unwrap();
    let panel = screen.logical_pixels()[80 * 320 + 25];
    let changed = pixels
        .iter()
        .zip(backdrop())
        .filter(|(a, b)| **a != *b)
        .count();
    if let Some(dir) = std::env::var_os("FFE_SHOT_DIR") {
        let mut ppm = format!("P6\n{width} {height}\n255\n").into_bytes();
        for pixel in pixels {
            ppm.extend([(pixel >> 16) as u8, (pixel >> 8) as u8, pixel as u8]);
        }
        std::fs::write(std::path::Path::new(&dir).join("modelviewer.ppm"), ppm).unwrap();
    }
    assert!(
        changed > 200,
        "model {model}: {changed} GPU pixels, {:?}",
        world.batch_models
    );
    if art.is_some_and(|art| {
        art.first(&["ffed3d/1000271/model.x", "MODELS/1000271/model.x"])
            .is_some()
    }) {
        let length = view.len();
        for _ in 0..length {
            if view.model() == Some(1_000_271) {
                break;
            }
            view.step(1);
        }
        assert_eq!(view.model(), Some(1_000_271));
        screen.draw_shipview(&mut view, Some(&viewer), true, true);
        let world = screen.world().expect("replacement-only GPU model preview");
        assert!(world
            .batch_models
            .iter()
            .flatten()
            .any(|placed| placed.model == 1_000_271));
        let mut pixels = vec![0u32; width * height];
        gpu.render(screen.logical_pixels(), world, &mut pixels, width, rect)
            .unwrap();
        assert!(pixels
            .chunks_exact(width)
            .skip(160)
            .take(320)
            .any(|row| row[90..870]
                .iter()
                .any(|&pixel| pixel & 0xffffff != panel && pixel & 0xffffff != 0)));
    }
}

#[test]
#[ignore = "Local-only: needs the content cache (FFE_WORLD_CACHE)"]
fn the_view_page_shows_the_hull_and_its_statistics() {
    let cache =
        ffe_content::read(&std::fs::read(std::env::var_os("FFE_WORLD_CACHE").unwrap()).unwrap())
            .unwrap();
    let viewer = ModelViewer::new(&cache).unwrap();
    let mut screen = Screen::new(&cache).unwrap();
    let state = Flight {
        mode: Mode::Docked,
        ..Flight::default()
    };
    let list = |screen: &mut Screen| {
        screen.dock = Some(DockView {
            screen: StationScreen::Ships,
            title: station::title(StationScreen::Ships, "Lave Station"),
            rows: vec![DockRow {
                main: "Turner Class".to_owned(),
                detail: None,
                columns: vec![
                    (station::SHIP_COST_X, "$1531000".to_owned(), 0x7d),
                    (station::SHIP_EXCHANGE_X, "$1500000".to_owned(), 0x7d),
                    (station::SHIP_CAPACITY_X, "1243t".to_owned(), 0x7d),
                ],
                fitted: false,
            }],
            total: 1,
            ..DockView::default()
        });
    };
    list(&mut screen);
    screen.draw(&state, ViewState::default(), Some(&viewer), true, "");
    let plain = screen.logical_pixels().to_vec();
    for (name, model, seed) in [
        ("turner", 0x2e_u32, 7u16),
        ("saker", 31, 2),
        ("eagle", 23, 9),
    ] {
        list(&mut screen);
        let page = ffe_rs::ship_view::page(&cache, model, seed).expect("the page");
        screen.ship_view = Some(ShipViewFrame {
            skin_seed: seed,
            page,
            tics: 0,
            spin: 65_536,
        });
        screen.draw(&state, ViewState::default(), Some(&viewer), true, "");
        save(&screen, &format!("ship-view-{name}.ppm"));
        let changed = plain
            .iter()
            .zip(screen.logical_pixels())
            .take(320 * 158)
            .filter(|(a, b)| a != b)
            .count();
        assert!(changed > 800, "{name}: the View page drew {changed} pixels");
        // The model is in the left window and the text at the right.
        let side = |range: std::ops::Range<usize>| {
            (0..158usize)
                .flat_map(|y| range.clone().map(move |x| y * 320 + x))
                .filter(|at| plain[*at] != screen.logical_pixels()[*at])
                .count()
        };
        assert!(side(0..130) > 100, "{name}: no model at the left");
        assert!(side(135..320) > 300, "{name}: no text at the right");
    }
}
