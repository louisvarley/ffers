//! Local-only frame check for the `shipview` debug box: the hull is drawn with
//! its textures inside the box, the drag turns it, and the Modern dashboard is
//! kept off it.
//!
//! `FFE_WORLD_CACHE=<data.bin> cargo test -p ffe-rs --test shipview_view -- --ignored`

use ffe_rs::art_source::ArtSource;
use ffe_rs::camera::ViewState;
use ffe_rs::debug_console::{Listing, ShipView};
use ffe_rs::flight::{Flight, Mode};
use ffe_rs::model_viewer::ModelViewer;
use ffe_rs::screen::Screen;
use ffe_rs::ships::ShipList;

fn cache() -> ffe_content::VerifiedCache {
    ffe_content::read(&std::fs::read(std::env::var_os("FFE_WORLD_CACHE").unwrap()).unwrap())
        .unwrap()
}

fn save(screen: &Screen, name: &str) {
    if let Some(dir) = std::env::var_os("FFE_SHOT_DIR") {
        let mut ppm = b"P6\n320 200\n255\n".to_vec();
        for p in screen.logical_pixels() {
            ppm.extend([(p >> 16) as u8, (p >> 8) as u8, *p as u8]);
        }
        std::fs::write(std::path::Path::new(&dir).join(name), ppm).unwrap();
    }
}

fn changed(off: &[u32], on: &[u32], x0: usize, x1: usize, y0: usize, y1: usize) -> usize {
    (y0..y1)
        .flat_map(|y| (x0..x1).map(move |x| (x, y)))
        .filter(|(x, y)| {
            let at = y * 320 + x;
            off[at] != on[at]
        })
        .count()
}

fn flight() -> Flight {
    Flight {
        mode: Mode::Flight,
        system_flight: true,
        axes: Some([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]),
        ..Flight::default()
    }
}

#[test]
#[ignore = "Local-only: needs the content cache (FFE_WORLD_CACHE)"]
fn the_ship_view_draws_a_textured_hull_that_turns_and_no_dashboard() {
    let cache = cache();
    let viewer = ModelViewer::new(&cache).unwrap();
    let mut screen = Screen::new(&cache).unwrap();
    let ships = ShipList::from_cache(&cache, &viewer);
    assert!(!ships.is_empty(), "no named hulls in the cache");
    let mut view = ShipView::new(ships, None);

    // A flight frame first, so the dashboard and world are there to be kept off.
    let state = flight();
    screen.draw(&state, ViewState::default(), Some(&viewer), false, "");
    let flight = screen.logical_pixels().to_vec();

    screen.draw_shipview(&mut view, Some(&viewer), false, false);
    let drawn = screen.logical_pixels().to_vec();
    save(&screen, "shipview.ppm");
    // The box is the only thing added: nothing changes outside it.
    let outside = changed(&flight, &drawn, 0, 320, 0, 8)
        + changed(&flight, &drawn, 0, 320, 154, 200)
        + changed(&flight, &drawn, 0, 20, 8, 154)
        + changed(&flight, &drawn, 300, 320, 8, 154);
    assert_eq!(outside, 0, "the box drew outside its frame");
    // Inside it, the hull covers a good part of the model area...
    let model_area = changed(&flight, &drawn, 30, 290, 30, 140);
    assert!(model_area > 500, "only {model_area} pixels of hull drawn");
    // ...in more colours than a wireframe's one line colour, so its textures
    // (or at least their shaded faces) are drawn.
    let colours: std::collections::BTreeSet<u32> = (30..290)
        .flat_map(|x| (30..140).map(move |y| (x, y)))
        .map(|(x, y)| drawn[y * 320 + x])
        .collect();
    assert!(
        colours.len() > 8,
        "only {} colours: a flat drawing",
        colours.len()
    );

    // The box is drawn after the flight frame, and neither the 3-D view nor the
    // glass dashboard may be drawn over it.
    assert!(screen.world().is_none());
    assert!(screen.modern_dashboard().is_none());

    // Dragging with the left button turns the hull: the drawing changes.
    view.drag(Some((0.0, 0.0)), true);
    view.drag(Some((40.0, 10.0)), true);
    screen.draw_shipview(&mut view, Some(&viewer), false, false);
    save(&screen, "shipview-turned.ppm");
    assert!(
        changed(&drawn, screen.logical_pixels(), 30, 290, 30, 140) > 100,
        "the drag did not turn the hull"
    );

    // M switches to every model in the cache, the hull still on show at first.
    let shown = view.model().unwrap();
    view.toggle_listing();
    assert_eq!(view.listing(), Listing::Models);
    assert_eq!(view.model(), Some(shown), "the hull is kept across it");
    assert!(view.title().starts_with("MODEL "), "{}", view.title());
    view.step(1);
    assert_ne!(view.model(), Some(shown));
    screen.draw_shipview(&mut view, Some(&viewer), false, false);
    view.toggle_listing();
    assert_eq!(view.listing(), Listing::Ships);
}

/// `R` reads the model and skin files again: with a hull's art in a folder of
/// its own, taking model.x away and refreshing falls back to the original model.
#[test]
#[ignore = "Local-only: needs the content cache (FFE_WORLD_CACHE) and the local FFED3D art"]
fn r_reads_the_model_file_again() {
    let cache = cache();
    let viewer = ModelViewer::new(&cache).unwrap();
    let ships = ShipList::from_cache(&cache, &viewer);
    let install = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../ffed3d");
    // The first hull whose art the local install has.
    let chosen = (0..ships.len()).find_map(|index| {
        let (model, name) = ships.at(index)?;
        install
            .join("MODELS")
            .join(model.to_string())
            .is_dir()
            .then(|| (model, name.to_owned()))
    });
    let Some((model, name)) = chosen else {
        eprintln!("no ship art in {}", install.display());
        return;
    };
    // A copy of that hull's art, so an edit is safe.
    let temp = tempfile::tempdir().unwrap();
    let hull = temp.path().join("MODELS").join(model.to_string());
    std::fs::create_dir_all(&hull).unwrap();
    for entry in std::fs::read_dir(install.join("MODELS").join(model.to_string())).unwrap() {
        let entry = entry.unwrap();
        if entry.path().is_file() {
            std::fs::copy(entry.path(), hull.join(entry.file_name())).unwrap();
        }
    }
    let art = ArtSource::Folder(temp.path().to_path_buf());
    let one = ShipList::from_ships(vec![(model, name)]);
    let mut view = ShipView::new(one, Some(art));
    let mut screen = Screen::new(&cache).unwrap();
    screen.draw(&flight(), ViewState::default(), Some(&viewer), false, "");
    screen.draw_shipview(&mut view, Some(&viewer), false, false);
    let with_art = screen.logical_pixels().to_vec();
    save(&screen, "shipview-replacement.ppm");
    assert!(view.art_line().contains("model.x"), "{}", view.art_line());

    // The model file is gone: a refresh must notice and draw the original.
    std::fs::remove_file(hull.join("model.x")).unwrap();
    view.refresh();
    screen.draw_shipview(&mut view, Some(&viewer), false, false);
    save(&screen, "shipview-refreshed.ppm");
    assert!(!view.art_line().contains("model.x"), "{}", view.art_line());
    assert!(
        changed(&with_art, screen.logical_pixels(), 30, 290, 30, 140) > 100,
        "the refresh did not redraw the hull"
    );
}

/// The owner's `assets/Models/31` is drawn in place of the original hull, with
/// its skin read from `assets` too.
#[test]
#[ignore = "Local-only: needs the content cache and the owner's assets"]
fn a_ship_draws_the_owners_model_from_assets() {
    let cache = cache();
    let viewer = ModelViewer::new(&cache).unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    if !root.join("assets/Models/31").is_dir() {
        eprintln!("no assets/Models/31");
        return;
    }
    let art = ArtSource::overlay([
        ArtSource::Folder(root.join("assets")),
        ArtSource::Folder(root.join("ffed3d")),
    ]);
    let mut view = ShipView::new(
        ShipList::from_ships(vec![(31, "TEST".to_owned())]),
        Some(art),
    );
    let mut screen = Screen::new(&cache).unwrap();
    screen.draw(&flight(), ViewState::default(), Some(&viewer), false, "");
    screen.draw_shipview(&mut view, Some(&viewer), false, false);
    save(&screen, "shipview-31.ppm");
    eprintln!("{}", view.art_line());
    assert!(view.art_line().contains("[assets]"), "{}", view.art_line());
}

/// Every hull in the game's list draws inside the box, at its own fit.
#[test]
#[ignore = "Local-only: needs the content cache (FFE_WORLD_CACHE)"]
fn every_hull_fits_inside_the_box() {
    let cache = cache();
    let viewer = ModelViewer::new(&cache).unwrap();
    let mut screen = Screen::new(&cache).unwrap();
    let ships = ShipList::from_cache(&cache, &viewer);
    let count = ships.len();
    assert!(count > 0, "no named hulls in the cache");
    let mut view = ShipView::new(ships, None);
    screen.draw(&flight(), ViewState::default(), Some(&viewer), false, "");

    let mut drawn = Vec::new();
    for _ in 0..count {
        let before = screen.logical_pixels().to_vec();
        screen.draw_shipview(&mut view, Some(&viewer), false, false);
        let after = screen.logical_pixels();
        // The box is redrawn every frame: nothing outside it may change.
        let outside = changed(&before, after, 0, 320, 0, 8)
            + changed(&before, after, 0, 320, 154, 200)
            + changed(&before, after, 0, 20, 8, 154)
            + changed(&before, after, 300, 320, 8, 154);
        assert_eq!(outside, 0, "{} drew outside the box", view.title());
        // The box's own background, clear of the border and the hull.
        let background = after[100 * 320 + 22];
        let hull = (30..290)
            .flat_map(|x| (30..140).map(move |y| (x, y)))
            .filter(|&(x, y)| after[y * 320 + x] != background)
            .count();
        if hull > 100 {
            drawn.push(view.title());
        }
        view.step(1);
    }
    assert!(
        drawn.len() * 2 >= count,
        "only {} of {count} hulls drew: {drawn:?}",
        drawn.len()
    );
}
