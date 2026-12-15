//! Local-only frames of the living planets enhancement: the settlements on the
//! planet under Hope's starport, seen from low altitude.
//!
//! `FFE_WORLD_CACHE=<data.bin> FFE_SHOT_DIR=<dir> cargo test -p ffe-rs --test
//! planet_life_view -- --ignored --nocapture`

use ffe_rs::camera::ViewState;
use ffe_rs::display::Rect;
use ffe_rs::flight::{Flight, Mode};
use ffe_rs::model_viewer::ModelViewer;
use ffe_rs::modern3d::Gpu3d;
use ffe_rs::modern_floor::FLOOR_SLOT;
use ffe_rs::navigation::{Kind, Navigator, NEW_GAME_SHIP};
use ffe_rs::original_flight::UNITS_PER_FLIGHT_UNIT as UNIT;
use ffe_rs::screen::{Disc, Screen, SystemStation};

fn cache() -> std::sync::Arc<ffe_content::VerifiedCache> {
    std::sync::Arc::new(
        ffe_content::read(&std::fs::read(std::env::var_os("FFE_WORLD_CACHE").unwrap()).unwrap())
            .unwrap(),
    )
}

#[test]
#[ignore = "temporary Hope inspection"]
fn hope_spawn_inspection() {
    let cache = cache();
    let mut nav = Navigator::new_game(&cache, 0).unwrap();
    nav.set_raised_decks(true);
    let start = nav.new_game.unwrap();
    let port = nav.bodies[nav.docked.unwrap()].clone();
    let planet = nav.bodies[port.parent.unwrap()].clone();
    let position = start.seat.map(|v| v as f64 / UNIT);
    let viewer = ModelViewer::new(&cache).unwrap();
    let mut screen = Screen::new(&cache).unwrap();
    scene(&mut screen, &nav);
    screen.capture = true;
    screen.stations = SystemStation::all(&nav, 0);
    let art = ffe_rs::art_source::ArtSource::Folder(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets"),
    );
    let _ = ffe_rs::modern_props::install(&art);
    screen.city_models = ffe_rs::modern_city::CityModels::load(&art).map(std::sync::Arc::new);
    screen.sun = Some(normalise(std::array::from_fn(|k| {
        (planet.position[k] - port.position[k]) as f64
    })));
    let state = Flight {
        mode: Mode::Flight,
        position,
        axes: Some(port.orientation),
        ship: start.ship,
        system_flight: true,
        ..Flight::default()
    };
    screen.scenery = settled(
        &cache,
        &mut nav,
        Some(&viewer),
        position,
        screen.surface_detail,
    );
    let coordinates = |patch: &ffe_rs::navigation::Patch, at: [f64; 2]| {
        let offset: [f64; 3] = std::array::from_fn(|k| {
            (patch.origin[k] - position[k]) * 9.7
                + patch.axes[0][k] * at[0]
                + patch.axes[2][k] * at[1]
        });
        port.orientation.map(|axis| {
            axis.into_iter()
                .zip(offset)
                .map(|(a, b)| a * b)
                .sum::<f64>()
        })
    };
    for patch in &screen.scenery {
        for part in &patch.plan.parts {
            let [x, y, z] = coordinates(patch, part.at);
            if !matches!(
                part.shape,
                ffe_core::settlement::Shape::Flat | ffe_core::settlement::Shape::Disc
            ) && (0.0..700.0).contains(&z)
                && x.abs() < z * 0.48 + 20.0
            {
                eprintln!("part {x:.0}/{y:.0}/{z:.0} {part:?}");
            }
        }
        for fitting in &patch.plan.fittings {
            let [x, y, z] = coordinates(patch, fitting.at);
            if (0.0..350.0).contains(&z) && x.abs() < z * 0.55 + 20.0 {
                eprintln!("fitting {x:.0}/{y:.0}/{z:.0} {fitting:?}");
            }
        }
    }
    let mut gpu = Gpu3d::new();
    gpu.set_art_source(art);
    let _ = gpu.set_ffed3d_dir(std::env::var_os("FFED3D_DIR").unwrap().as_ref());
    for _ in 0..1 {
        screen.draw(&state, ViewState::default(), Some(&viewer), true, "");
    }
    let world = screen.world().unwrap();
    for parts in world.facility_parts.values() {
        for child in &parts.children {
            let [x, y, z] = child.origin;
            if child.model == 271 {
                eprintln!(
                    "model {} at {x:.0}/{y:.0}/{z:.0} rows {:?}",
                    child.model, child.rows
                );
            }
        }
    }
    let path = std::path::PathBuf::from(std::env::var_os("FFED3D_DIR").unwrap())
        .join("MODELS/271/model.X");
    let mesh = ffe_convert::xfile::read(&std::fs::read(path).unwrap()).unwrap();
    for face in &mesh.triangles {
        if let Some(uv) = face.uvs {
            let [x, y, z]: [f32; 3] =
                std::array::from_fn(|k| face.positions.iter().map(|p| p[k]).sum::<f32>() / 3.0);
            let z = 188.75 - z * 10.0;
            if z > 0.0 && z < 400.0 && (-204.0 - x * 10.0).abs() < 0.78 * z && y < 15.0 && y > 0.8 {
                eprintln!(
                    "atlas {:?}: {:?}",
                    uv.map(|p| p.map(|x| (x * 1024.0).round())),
                    face.positions
                );
            }
        }
    }
    if std::env::var_os("FFE_SHOT_DIR").is_some() {
        save_pixels(&modern_pixels(&screen, &mut gpu), "hope-spawn.ppm");
    }
}

fn save(screen: &Screen, name: &str) {
    save_pixels(screen.logical_pixels(), name);
}

/// FFE_SCALE=n draws the Modern frames n times the classic size.
fn scale() -> usize {
    std::env::var("FFE_SCALE")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1)
}

fn save_pixels(pixels: &[u32], name: &str) {
    if let Some(dir) = std::env::var_os("FFE_SHOT_DIR") {
        let (width, height) = (320 * scale(), pixels.len() / (320 * scale()));
        let mut ppm = format!(
            "P6
{width} {height}
255
"
        )
        .into_bytes();
        for pixel in pixels {
            ppm.extend([(pixel >> 16) as u8, (pixel >> 8) as u8, *pixel as u8]);
        }
        std::fs::write(std::path::Path::new(&dir).join(name), ppm).unwrap();
    }
}

fn modern_pixels(screen: &Screen, gpu: &mut Gpu3d) -> Vec<u32> {
    world_pixels(screen.logical_pixels(), screen.world().unwrap(), gpu)
}

fn world_pixels(logical: &[u32], world: &ffe_rs::modern3d::World, gpu: &mut Gpu3d) -> Vec<u32> {
    let factor = scale();
    let (width, height) = (320 * factor, 200 * factor);
    let mut pixels = if factor == 1 {
        logical.to_vec()
    } else {
        vec![0; width * height]
    };
    gpu.render(
        &logical[..320 * 200],
        world,
        &mut pixels,
        width,
        Rect {
            x: 0,
            y: 0,
            width,
            height,
        },
    )
    .unwrap();
    pixels
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn normalise(v: [f64; 3]) -> [f64; 3] {
    let length = v.iter().map(|x| x * x).sum::<f64>().sqrt().max(1e-12);
    v.map(|x| x / length)
}

/// Axes that look along `forward` with `up` as the roll reference.
fn axes(forward: [f64; 3], up: [f64; 3]) -> [[f64; 3]; 3] {
    let forward = normalise(forward);
    let right = normalise(cross(up, forward));
    let up = cross(forward, right);
    [right, up, forward]
}

fn scene(screen: &mut Screen, nav: &Navigator) {
    screen.discs = nav
        .bodies
        .iter()
        .filter(|b| matches!(b.kind, Kind::Star | Kind::Planet | Kind::Moon))
        .map(|b| {
            let length = b.position.iter().map(|v| (*v as f64).powi(2)).sum::<f64>();
            Disc {
                system_type: Some(b.system_type),
                polluted: b.polluted,
                centre: b.position.map(|v| v as f64 / UNIT),
                radius: ffe_rs::navigation::surface_radius(b, false),
                light: b.position.map(|v| (v as f64) / length.sqrt().max(1.0)),
                colours: match b.kind {
                    Kind::Star => (17, 17),
                    Kind::Planet => (12, 4),
                    _ => (10, 3),
                },
                star: b.kind == Kind::Star,
                temperature: u16::try_from(b.temperature)
                    .ok()
                    .filter(|t| *t > 0 && (b.kind != Kind::Star || *t >= 1000)),
                model: Some((b.model, b.seed)),
                orientation: b.orientation,
            }
        })
        .collect();
    screen.stations = nav
        .bodies
        .iter()
        .filter(|b| matches!(b.kind, Kind::Station | Kind::Starport))
        .map(|b| SystemStation {
            model: b.model,
            centre: b.position.map(|v| v as f64 / UNIT),
            orientation: b.orientation,
            speed: b.spin,
            door: 0,
            tics: 0,
            seed: b.seed,
            surface: None,
        })
        .collect();
    screen.sun = nav
        .bodies
        .iter()
        .find(|b| b.kind == Kind::Star)
        .map(|star| {
            // Set per frame below from the observer.
            star.position.map(|v| v as f64 / UNIT)
        });
}

/// The settlements in sight once all their ground has been measured.
fn settled(
    cache: &std::sync::Arc<ffe_content::VerifiedCache>,
    nav: &mut Navigator,
    viewer: Option<&ModelViewer>,
    from: [f64; 3],
    detail: i32,
) -> Vec<ffe_rs::navigation::Patch> {
    loop {
        let patches = nav.scenery(cache, viewer, from, detail);
        if !nav.scenery_pending() {
            return patches;
        }
        // Planning runs in the background.
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

/// Look at the nearest settlement of the planet from `range_m` away and
/// `height_m` up, at an `azimuth` round it.
#[allow(clippy::too_many_arguments)]
fn look_at_settlement(
    cache: &std::sync::Arc<ffe_content::VerifiedCache>,
    nav: &mut Navigator,
    viewer: &ModelViewer,
    screen: &mut Screen,
    range_m: f64,
    height_m: f64,
    azimuth: f64,
    name: &str,
) -> (usize, Option<Flight>) {
    let port = nav
        .bodies
        .iter()
        .find(|b| b.kind == Kind::Starport && b.open_air)
        .expect("a starport")
        .clone();
    let start: [f64; 3] = port.position.map(|v| v as f64 / UNIT);
    // The settlements round the port, from a point above it.
    let planet = nav.bodies[port.parent.unwrap()].clone();
    let up = normalise(std::array::from_fn(|k| {
        (port.position[k] - planet.position[k]) as f64
    }));
    let probe: [f64; 3] = std::array::from_fn(|k| start[k] + up[k] * 400.0 / 9.7);
    let patches = settled(cache, nav, Some(viewer), probe, screen.surface_detail);
    let Some(patch) = patches
        .iter()
        .min_by(|a, b| {
            let d = |p: &ffe_rs::navigation::Patch| {
                (0..3)
                    .map(|k| (p.origin[k] - probe[k]).powi(2))
                    .sum::<f64>()
            };
            d(a).total_cmp(&d(b))
        })
        .cloned()
    else {
        println!("{name}: no dry land near the port");
        return (0, None);
    };
    let [east, up, north] = patch.axes;
    // FFE_RANGE and FFE_HEIGHT (metres) override the viewpoint's own.
    let env = |key: &str| std::env::var(key).ok().and_then(|v| v.parse::<f64>().ok());
    let (range_m, height_m) = (
        env("FFE_RANGE").unwrap_or(range_m),
        env("FFE_HEIGHT").unwrap_or(height_m),
    );
    let (sin, cos) = azimuth.sin_cos();
    // FFE_FOCUS="east,north" looks at that place (metres from the anchor).
    let focus: [f64; 2] = std::env::var("FFE_FOCUS")
        .ok()
        .and_then(|v| {
            let mut it = v.split(',').filter_map(|n| n.trim().parse().ok());
            Some([it.next()?, it.next()?])
        })
        .unwrap_or([0.0; 2]);
    let anchor: [f64; 3] =
        std::array::from_fn(|k| patch.origin[k] + (east[k] * focus[0] + north[k] * focus[1]) / 9.7);
    let position: [f64; 3] = std::array::from_fn(|k| {
        anchor[k] + ((east[k] * sin + north[k] * cos) * -range_m + up[k] * height_m) / 9.7
    });
    let target: [f64; 3] = std::array::from_fn(|k| anchor[k] + up[k] * 10.0 / 9.7);
    let forward: [f64; 3] = std::array::from_fn(|k| target[k] - position[k]);
    let state = Flight {
        mode: Mode::Flight,
        position,
        velocity: [0.0; 3],
        system_flight: true,
        ship: NEW_GAME_SHIP,
        axes: Some(axes(forward, up)),
        ..Flight::default()
    };
    let star = nav
        .bodies
        .iter()
        .find(|b| b.kind == Kind::Star)
        .map(|s| s.position.map(|v| v as f64 / UNIT))
        .unwrap();
    // FFE_NIGHT=1 puts the star on the far side of the planet.
    let mut star = star;
    if std::env::var_os("FFE_NIGHT").is_some() {
        let middle: [f64; 3] = planet.position.map(|v| v as f64 / UNIT);
        star = std::array::from_fn(|k| 2.0 * middle[k] - star[k]);
        for disc in &mut screen.discs {
            if disc.star {
                disc.centre = star;
            } else {
                disc.light = disc.light.map(|v| -v);
            }
        }
    }
    screen.sun = Some(normalise(std::array::from_fn(|k| star[k] - position[k])));
    screen.scenery = settled(cache, nav, Some(viewer), position, screen.surface_detail);
    screen.draw(&state, ViewState::default(), Some(viewer), true, "");
    save(screen, name);
    let works: Vec<_> = screen
        .scenery
        .iter()
        .flat_map(|p| p.plan.fittings.iter())
        .filter(|f| f.kind == ffe_core::town_plan::FittingKind::Factory)
        .collect();
    for f in &works {
        println!("  factory at {:?}", f.at);
    }
    println!(
        "{name}: class parts {} patches {} factories {} stacks {}",
        patch.built.len(),
        screen.scenery.len(),
        works.len(),
        works
            .iter()
            .map(|f| ffe_rs::modern_props::stacks(f).len())
            .sum::<usize>()
    );
    (patch.built.len(), Some(state))
}

#[test]
#[ignore = "Local-only: needs the content cache (FFE_WORLD_CACHE)"]
fn a_settlement_seen_from_the_air() {
    let cache = cache();
    let mut nav = Navigator::new_game(&cache, 1).unwrap();
    let viewer = ModelViewer::new(&cache).unwrap();
    let mut screen = Screen::new(&cache).unwrap();
    scene(&mut screen, &nav);
    for (index, (range, height, azimuth)) in [
        (2_500.0, 600.0, 0.0),
        (2_500.0, 600.0, 2.0),
        (900.0, 250.0, 1.0),
        (6_000.0, 1_500.0, 4.0),
        (300.0, 60.0, 3.0),
    ]
    .iter()
    .enumerate()
    {
        let _ = look_at_settlement(
            &cache,
            &mut nav,
            &viewer,
            &mut screen,
            *range,
            *height,
            *azimuth,
            &format!("settlement-{index}.ppm"),
        );
    }
}

#[test]
#[ignore = "Local-only: needs the content cache (FFE_WORLD_CACHE)"]
fn purchased_buildings_reach_the_modern_surface_frame() {
    let cache = cache();
    let mut nav = Navigator::new_game(&cache, 0).unwrap();
    let viewer = ModelViewer::new(&cache).unwrap();
    let mut screen = Screen::new(&cache).unwrap();
    scene(&mut screen, &nav);
    screen.capture = true;
    let art = ffe_rs::art_source::ArtSource::Folder(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets"),
    );
    // With the furniture the game installs, so the budget below counts it.
    let _ = ffe_rs::modern_props::install(&art);
    screen.city_models = Some(std::sync::Arc::new(
        ffe_rs::modern_city::CityModels::load(&art).unwrap(),
    ));
    let (_, state) = look_at_settlement(
        &cache,
        &mut nav,
        &viewer,
        &mut screen,
        900.0,
        250.0,
        1.0,
        "purchased-buildings.ppm",
    );
    let meshes = &screen.world().unwrap().city_geometry[0].1;
    assert!(meshes.iter().any(|mesh| mesh.map < FLOOR_SLOT));
    assert!(
        meshes
            .iter()
            .map(|building| building.mesh.vertices.len())
            .sum::<usize>()
            <= 400_000
    );
    let mut gpu = Gpu3d::new();
    gpu.set_art_source(art);
    assert!(
        gpu.available(),
        "Modern GPU renderer required for pixel comparison"
    );
    // The game draws its streamed ground here, which the settlements level. This
    // harness has none, and the original's coarse mesh would hide the town, so
    // the towns are compared without sharing depth with it.
    let mut world = screen.world().unwrap().clone();
    world.local_atmosphere = None;
    let authored = world_pixels(screen.logical_pixels(), &world, &mut gpu);
    save_pixels(&authored, "hope-modern-textured.ppm");
    let mut repeated_world = world.clone();
    // Buildings only: the ground also varies its shade by where it is.
    let buildings = repeated_world.city_geometry[0]
        .1
        .iter_mut()
        .filter(|instance| instance.map < FLOOR_SLOT);
    for instance in buildings {
        let mut vertices = instance.mesh.vertices.clone();
        for vertex in &mut vertices {
            vertex.uv[0] += 5.0;
            vertex.uv[1] += 7.0;
        }
        instance.mesh = std::sync::Arc::new(ffe_render::StaticMesh {
            vertices,
            bounds: instance.mesh.bounds,
        });
    }
    let repeated = world_pixels(screen.logical_pixels(), &repeated_world, &mut gpu);
    let same_tile = authored
        .iter()
        .zip(&repeated)
        .filter(|(a, b)| {
            [0, 8, 16]
                .into_iter()
                .all(|shift| ((*a >> shift) & 255).abs_diff((*b >> shift) & 255) <= 2)
        })
        .count();
    // Rounding at tile edges moves a few hundred pixels at most; a texture that
    // did not repeat would move thousands.
    assert!(
        same_tile > authored.len() - 400,
        "only {same_tile} pixels survive a whole-tile UV shift"
    );
    let mut flat_world = world.clone();
    for mesh in &mut flat_world.city_geometry[0].1 {
        assert!(mesh.map > 0);
        mesh.map = 0;
    }
    let flat = world_pixels(screen.logical_pixels(), &flat_world, &mut gpu);
    let changed = authored
        .iter()
        .zip(&flat)
        .filter(|(textured, white)| textured != white)
        .count();
    assert!(changed > 30, "only {changed} pixels changed with textures");
    screen.city_models = None;
    screen.draw(
        &state.unwrap(),
        ViewState::default(),
        Some(&viewer),
        true,
        "",
    );
    // Without the pieces only the generated ground is left on the GPU.
    assert!(screen
        .world()
        .unwrap()
        .city_geometry
        .iter()
        .flat_map(|(_, meshes)| meshes)
        .all(|mesh| mesh.map >= FLOOR_SLOT));
    let procedural = modern_pixels(&screen, &mut gpu);
    assert!(authored != procedural);
}

#[test]
#[ignore = "Local-only: needs the content cache (FFE_WORLD_CACHE)"]
fn settlements_in_each_new_game_start() {
    let cache = cache();
    for start in 0..6u32 {
        let Ok(mut nav) = Navigator::new_game(&cache, start as u8) else {
            continue;
        };
        if !nav
            .bodies
            .iter()
            .any(|b| b.kind == Kind::Starport && b.open_air)
        {
            println!("start {start}: no open-air starport");
            continue;
        }
        let viewer = ModelViewer::new(&cache).unwrap();
        let mut screen = Screen::new(&cache).unwrap();
        scene(&mut screen, &nav);
        for (index, (range, height, azimuth)) in [(3_500.0, 900.0, 0.5), (1_200.0, 300.0, 2.5)]
            .iter()
            .enumerate()
        {
            let (parts, _) = look_at_settlement(
                &cache,
                &mut nav,
                &viewer,
                &mut screen,
                *range,
                *height,
                *azimuth,
                &format!("start-{start}-{index}.ppm"),
            );
            println!("start {start}: {parts} parts");
        }
    }
}

#[test]
#[ignore = "Local-only: needs the content cache (FFE_WORLD_CACHE)"]
fn the_settlements_are_in_the_frame_and_the_flag_off_leaves_it_alone() {
    let cache = cache();
    let mut nav = Navigator::new_game(&cache, 0).unwrap();
    let viewer = ModelViewer::new(&cache).unwrap();
    let mut screen = Screen::new(&cache).unwrap();
    scene(&mut screen, &nav);
    screen.capture = true;
    let (parts, state) = look_at_settlement(
        &cache,
        &mut nav,
        &viewer,
        &mut screen,
        1_500.0,
        400.0,
        0.5,
        "x.ppm",
    );
    let state = state.expect("a settlement near the port");
    assert!(parts > 100);
    // What the settlements cost a frame: the same view drawn ten times each way.
    let timed = |screen: &mut Screen| {
        let started = std::time::Instant::now();
        for _ in 0..10 {
            screen.draw(&state, ViewState::default(), Some(&viewer), true, "");
        }
        started.elapsed() / 10
    };
    let with_time = timed(&mut screen);
    let scenery = screen.scenery.clone();
    screen.scenery.clear();
    let without_time = timed(&mut screen);
    screen.scenery = scenery;
    println!("frame with the city {with_time:?}, without {without_time:?}");
    let mut gpu = Gpu3d::new();
    assert!(
        gpu.available(),
        "Modern GPU renderer required for pixel comparison"
    );
    screen.draw(&state, ViewState::default(), Some(&viewer), true, "");
    let with = modern_pixels(&screen, &mut gpu);
    // The same view with the scenery list empty, as the enhancement off leaves it.
    screen.scenery.clear();
    screen.draw(&state, ViewState::default(), Some(&viewer), true, "");
    let without = modern_pixels(&screen, &mut gpu);
    let changed = with.iter().zip(&without).filter(|(a, b)| a != b).count();
    assert!(changed > 2_000, "only {changed} pixels differ");
}

#[test]
#[ignore = "Local-only: needs the content cache (FFE_WORLD_CACHE)"]
fn what_a_city_costs_a_frame() {
    let cache = cache();
    let mut nav = Navigator::new_game(&cache, 2).unwrap();
    let mars = nav
        .bodies
        .iter()
        .position(|body| body.name.eq_ignore_ascii_case("Mars"))
        .unwrap();
    for port in &mut nav.bodies {
        if port.kind == Kind::Starport && port.parent != Some(mars) {
            port.open_air = false;
        }
    }
    let viewer = ModelViewer::new(&cache).unwrap();
    let mut screen = Screen::new(&cache).unwrap();
    scene(&mut screen, &nav);
    screen.capture = true;
    let art = ffe_rs::art_source::ArtSource::Folder(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets"),
    );
    screen.city_models = ffe_rs::modern_city::CityModels::load(&art).map(std::sync::Arc::new);
    // The vehicles, drones, containers and lamps, as the game installs them.
    let _ = ffe_rs::modern_props::install(&art);
    let mut gpu = Gpu3d::new();
    gpu.set_art_source(art);
    assert!(gpu.available());
    for (range, height) in [
        (9_000.0, 1_500.0),
        (4_000.0, 800.0),
        (2_000.0, 400.0),
        (800.0, 150.0),
    ] {
        let (_, state) = look_at_settlement(
            &cache,
            &mut nav,
            &viewer,
            &mut screen,
            range,
            height,
            0.5,
            "cost.ppm",
        );
        let state = state.expect("a settlement near the port");
        let original = screen.scenery.clone();
        for city in [false, true] {
            screen.scenery = if city { original.clone() } else { Vec::new() };
            screen.draw(&state, ViewState::default(), Some(&viewer), true, "");
            let _ = modern_pixels(&screen, &mut gpu);
            let mut capture = std::time::Duration::ZERO;
            let mut render = std::time::Duration::ZERO;
            for _ in 0..3 {
                let started = std::time::Instant::now();
                screen.draw(&state, ViewState::default(), Some(&viewer), true, "");
                capture += started.elapsed();
                let started = std::time::Instant::now();
                let _ = modern_pixels(&screen, &mut gpu);
                render += started.elapsed();
            }
            let buildings: Vec<_> = screen
                .world()
                .unwrap()
                .city_geometry
                .iter()
                .flat_map(|(_, meshes)| meshes)
                .filter(|mesh| mesh.map < FLOOR_SLOT)
                .collect();
            let meshes = buildings.len();
            let triangles = buildings
                .iter()
                .map(|mesh| mesh.mesh.vertices.len() / 3)
                .sum::<usize>();
            if city {
                assert!(meshes > 0, "expected Mars buildings in view");
                assert!(
                    triangles <= 250_000,
                    "Mars city exceeded the geometry budget"
                );
            }
            println!("Mars {range} m out, {height} m up, city {city}: capture {:?}, GPU/readback {:?}, {meshes} meshes / {triangles} triangles", capture / 3, render / 3);
        }
    }
}

/// The bought houses, factories and tenements round a settlement, in Modern.
#[test]
#[ignore = "Local-only: needs the content cache (FFE_WORLD_CACHE) and assets/Cities"]
fn bought_houses_and_works_in_the_modern_frame() {
    let cache = cache();
    let viewer = ModelViewer::new(&cache).unwrap();
    let art = ffe_rs::art_source::ArtSource::Folder(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets"),
    );
    let _ = ffe_rs::modern_props::install(&art);
    let mut gpu = Gpu3d::new();
    gpu.set_art_source(art.clone());
    assert!(gpu.available());
    for start in [0_u8, 1, 2, 4] {
        let mut nav = Navigator::new_game(&cache, start).unwrap();
        let mut screen = Screen::new(&cache).unwrap();
        scene(&mut screen, &nav);
        screen.capture = true;
        screen.city_models = Some(std::sync::Arc::new(
            ffe_rs::modern_city::CityModels::load(&art).unwrap(),
        ));
        for (k, (range, height, azimuth)) in [
            (1_800.0, 500.0, 0.5),
            (1_800.0, 500.0, 2.5),
            (1_000.0, 200.0, 4.5),
        ]
        .iter()
        .enumerate()
        {
            let _ = look_at_settlement(
                &cache,
                &mut nav,
                &viewer,
                &mut screen,
                *range,
                *height,
                *azimuth,
                &format!("bought-{start}-{k}-classic.ppm"),
            );
            if screen.world().is_some() {
                let pixels = modern_pixels(&screen, &mut gpu);
                save_pixels(&pixels, &format!("bought-{start}-{k}.ppm"));
            }
        }
    }
}

/// The road pack's gateway over a port's approach road, in Modern.
#[test]
#[ignore = "Local-only: needs the content cache (FFE_WORLD_CACHE) and assets/Cities"]
fn the_road_packs_gateway_stands_over_the_approach_in_the_modern_frame() {
    let cache = cache();
    let viewer = ModelViewer::new(&cache).unwrap();
    let art = ffe_rs::art_source::ArtSource::Folder(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets"),
    );
    let _ = ffe_rs::modern_props::install(&art);
    let mut gpu = Gpu3d::new();
    gpu.set_art_source(art.clone());
    assert!(gpu.available());
    for start in [0_u8, 1, 2, 3, 4, 5] {
        let mut nav = Navigator::new_game(&cache, start).unwrap();
        let mut screen = Screen::new(&cache).unwrap();
        scene(&mut screen, &nav);
        screen.capture = true;
        screen.city_models = Some(std::sync::Arc::new(
            ffe_rs::modern_city::CityModels::load(&art).unwrap(),
        ));
        let Some(port) = nav
            .bodies
            .iter()
            .find(|b| b.kind == Kind::Starport && b.open_air)
            .cloned()
        else {
            continue;
        };
        let start_at: [f64; 3] = port.position.map(|v| v as f64 / UNIT);
        let planet = nav.bodies[port.parent.unwrap()].clone();
        let up = normalise(std::array::from_fn(|k| {
            (port.position[k] - planet.position[k]) as f64
        }));
        let probe: [f64; 3] = std::array::from_fn(|k| start_at[k] + up[k] * 400.0 / 9.7);
        let patches = settled(
            &cache,
            &mut nav,
            Some(&viewer),
            probe,
            screen.surface_detail,
        );
        let gate = patches.iter().find_map(|patch| {
            patch
                .plan
                .fittings
                .iter()
                .find(|f| f.kind == ffe_core::town_plan::FittingKind::Gateway)
                .map(|f| (patch.clone(), *f))
        });
        let Some((patch, gate)) = gate else {
            println!("start {start}: no gateway in {} patches", patches.len());
            continue;
        };
        let [east, up, north] = patch.axes;
        // From along the road, and a little to one side.
        for (k, (back, aside, high)) in [(110.0, 25.0, 14.0), (230.0, -60.0, 40.0)]
            .iter()
            .enumerate()
        {
            let along = gate.yaw - std::f64::consts::FRAC_PI_2;
            let at = |x: f64, z: f64, y: f64| -> [f64; 3] {
                std::array::from_fn(|i| {
                    patch.origin[i] + (east[i] * x + north[i] * z + up[i] * y) / 9.7
                })
            };
            let [gx, gz] = gate.at;
            let across = gate.yaw;
            let position = at(
                gx - along.cos() * back + across.cos() * aside,
                gz - along.sin() * back + across.sin() * aside,
                *high,
            );
            let target = at(gx, gz, 14.0);
            let forward: [f64; 3] = std::array::from_fn(|i| target[i] - position[i]);
            let state = Flight {
                mode: Mode::Flight,
                position,
                velocity: [0.0; 3],
                system_flight: true,
                ship: NEW_GAME_SHIP,
                axes: Some(axes(forward, up)),
                ..Flight::default()
            };
            let star = nav
                .bodies
                .iter()
                .find(|b| b.kind == Kind::Star)
                .map(|s| s.position.map(|v| v as f64 / UNIT))
                .unwrap();
            screen.sun = Some(normalise(std::array::from_fn(|i| star[i] - position[i])));
            screen.scenery = settled(
                &cache,
                &mut nav,
                Some(&viewer),
                position,
                screen.surface_detail,
            );
            screen.draw(&state, ViewState::default(), Some(&viewer), true, "");
            if screen.world().is_some() {
                let pixels = modern_pixels(&screen, &mut gpu);
                save_pixels(&pixels, &format!("gateway-{start}-{k}.ppm"));
            }
        }
    }
}

/// The glass domes of an airless world's colony, in Modern.
#[test]
#[ignore = "Local-only: needs the content cache (FFE_WORLD_CACHE) and assets/Cities"]
fn the_domes_of_airless_worlds_in_the_modern_frame() {
    let cache = cache();
    let viewer = ModelViewer::new(&cache).unwrap();
    let art = ffe_rs::art_source::ArtSource::Folder(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets"),
    );
    let _ = ffe_rs::modern_props::install(&art);
    let mut gpu = Gpu3d::new();
    gpu.set_art_source(art.clone());
    if let Some(dir) = std::env::var_os("FFED3D_DIR") {
        assert!(gpu.set_ffed3d_dir(dir.as_ref()));
    }
    assert!(gpu.available());
    let starts: Vec<u8> = std::env::var("FFE_STARTS")
        .map(|v| v.split(',').filter_map(|n| n.parse().ok()).collect())
        .unwrap_or_else(|_| vec![1, 2]);
    for start in starts {
        let mut nav = Navigator::new_game(&cache, start).unwrap();
        if !nav
            .bodies
            .iter()
            .any(|b| b.kind == Kind::Starport && b.open_air)
        {
            println!("start {start}: no open-air starport");
            continue;
        }
        let mut screen = Screen::new(&cache).unwrap();
        scene(&mut screen, &nav);
        screen.capture = true;
        screen.city_models = Some(std::sync::Arc::new(
            ffe_rs::modern_city::CityModels::load(&art).unwrap(),
        ));
        for (k, (range, height, azimuth)) in [
            (1_500.0, 600.0, 0.5),
            (900.0, 300.0, 1.5),
            (500.0, 150.0, 2.0),
            (1_500.0, 600.0, 5.0),
        ]
        .iter()
        .enumerate()
        {
            let _ = look_at_settlement(
                &cache,
                &mut nav,
                &viewer,
                &mut screen,
                *range,
                *height,
                *azimuth,
                &format!("domes-{start}-{k}-classic.ppm"),
            );
            if screen.world().is_some() {
                let pixels = modern_pixels(&screen, &mut gpu);
                save_pixels(&pixels, &format!("domes-{start}-{k}.ppm"));
            }
        }
        for patch in &screen.scenery {
            let houses: Vec<_> = patch
                .plan
                .parts
                .iter()
                .filter(|p| p.shape == ffe_core::settlement::Shape::Gable)
                .filter(|p| (150.0..700.0).contains(&p.at[0].hypot(p.at[1])))
                .step_by(40)
                .take(6)
                .map(|p| (p.at[0].round(), p.at[1].round()))
                .collect();
            println!("start {start}: houses {houses:?}");
            let mut kinds = std::collections::BTreeMap::new();
            for fitting in &patch.plan.fittings {
                *kinds.entry(format!("{:?}", fitting.kind)).or_insert(0) += 1;
            }
            let domes = patch
                .plan
                .parts
                .iter()
                .filter(|p| p.shape == ffe_core::settlement::Shape::Dome)
                .count();
            println!(
                "start {start}: patch port {} domes {domes} fittings {kinds:?} tier {:?}",
                patch.port, patch.plan.tier
            );
        }
    }
}

/// The sky's and the city's light on the buildings (the launcher's "Sky and city light"):
/// `FFE_NIGHT=1` puts the star behind the planet and `FFE_AMBIENT=off` turns the light off, to
/// compare. Frames are `ambient-<on|off>.ppm` in FFE_SHOT_DIR.
#[test]
#[ignore = "Local-only: needs the content cache (FFE_WORLD_CACHE) and assets/Cities"]
fn the_air_and_city_light_on_buildings_and_craft() {
    let cache = cache();
    let mut nav = Navigator::new_game(&cache, 0).unwrap();
    let viewer = ModelViewer::new(&cache).unwrap();
    let mut screen = Screen::new(&cache).unwrap();
    scene(&mut screen, &nav);
    screen.capture = true;
    let art = ffe_rs::art_source::ArtSource::Folder(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets"),
    );
    let _ = ffe_rs::modern_props::install(&art);
    screen.city_models = Some(std::sync::Arc::new(
        ffe_rs::modern_city::CityModels::load(&art).unwrap(),
    ));
    let _ = look_at_settlement(
        &cache,
        &mut nav,
        &viewer,
        &mut screen,
        900.0,
        250.0,
        1.0,
        "ambient-source.ppm",
    );
    let mut gpu = Gpu3d::new();
    gpu.set_art_source(art);
    assert!(gpu.available(), "Modern GPU renderer required");
    let ambient = std::env::var("FFE_AMBIENT").is_ok_and(|v| v == "off");
    gpu.set_quality(ffe_rs::quality::Quality {
        ambient_light: !ambient,
        ..ffe_rs::quality::Quality::default()
    });
    let pixels = modern_pixels(&screen, &mut gpu);
    save_pixels(
        &pixels,
        if ambient {
            "ambient-off.ppm"
        } else {
            "ambient-on.ppm"
        },
    );
}

/// Mars's settlements with FFED3D's art, in Modern, as a player sees them.
#[test]
#[ignore = "Local-only: needs the content cache (FFE_WORLD_CACHE) and the ffed3d folder"]
fn mars_in_the_modern_frame() {
    let cache = cache();
    let mut nav = Navigator::new_game(&cache, 2).unwrap();
    let mars = nav
        .bodies
        .iter()
        .position(|body| {
            body.name
                .eq_ignore_ascii_case(&std::env::var("FFE_BODY").unwrap_or_else(|_| "Mars".into()))
        })
        .unwrap();
    for port in &mut nav.bodies {
        if port.kind == Kind::Starport && port.parent != Some(mars) {
            port.open_air = false;
        }
    }
    let viewer = ModelViewer::new(&cache).unwrap();
    let mut screen = Screen::new(&cache).unwrap();
    scene(&mut screen, &nav);
    screen.capture = true;
    let art = ffe_rs::art_source::ArtSource::Folder(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets"),
    );
    screen.city_models = ffe_rs::modern_city::CityModels::load(&art).map(std::sync::Arc::new);
    let _ = ffe_rs::modern_props::install(&art);
    let mut gpu = Gpu3d::new();
    gpu.set_art_source(art);
    let ffed3d = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../ffed3d");
    println!("FFED3D art: {}", gpu.set_ffed3d_dir(&ffed3d));
    assert!(gpu.available());
    for (k, (range, height, azimuth)) in [
        (1_500.0, 400.0, 0.5),
        (700.0, 150.0, 2.0),
        (300.0, 60.0, 3.5),
        (120.0, 25.0, 5.0),
    ]
    .iter()
    .filter(|_| std::env::var_os("FFE_ONLY_CLOSE").is_none())
    .chain(
        [(140.0, 35.0, 0.5), (90.0, 25.0, 2.5)]
            .iter()
            .filter(|_| std::env::var_os("FFE_ONLY_CLOSE").is_some()),
    )
    .enumerate()
    {
        let _ = look_at_settlement(
            &cache,
            &mut nav,
            &viewer,
            &mut screen,
            *range,
            *height,
            *azimuth,
            &format!("mars-{k}-classic.ppm"),
        );
        if k == 2 {
            // Where the houses are, to aim FFE_FOCUS at.
            let houses: Vec<_> = screen
                .scenery
                .iter()
                .flat_map(|p| p.built.iter())
                .filter(|b| b.part.shape == ffe_core::settlement::Shape::Gable)
                .take(400)
                .map(|b| b.part.at)
                .collect();
            println!(
                "houses: {} e.g. {:?}",
                houses.len(),
                houses.iter().step_by(40).collect::<Vec<_>>()
            );
            // Towers the plan has, and those left after the offices replace most.
            let towers = |parts: &mut dyn Iterator<Item = [f64; 2]>| parts.take(2000).count();
            let planned = towers(
                &mut screen
                    .scenery
                    .iter()
                    .flat_map(|p| p.plan.parts.iter())
                    .filter(|p| {
                        matches!(
                            p.shape,
                            ffe_core::settlement::Shape::Tower | ffe_core::settlement::Shape::Spire
                        )
                    })
                    .map(|p| p.at),
            );
            let left = towers(
                &mut screen
                    .scenery
                    .iter()
                    .flat_map(|p| p.built.iter())
                    .filter(|b| {
                        matches!(
                            b.part.shape,
                            ffe_core::settlement::Shape::Tower | ffe_core::settlement::Shape::Spire
                        )
                    })
                    .map(|b| b.part.at),
            );
            println!("towers planned {planned}, still drawn by the planner {left}");
            // The newer bought buildings: where each kind stands.
            use ffe_core::town_plan::FittingKind as Fit;
            for kind in [
                Fit::Industrial,
                Fit::Relay,
                Fit::Billboard,
                Fit::Tech,
                Fit::Hq,
                Fit::Office,
            ] {
                let at: Vec<_> = screen
                    .scenery
                    .iter()
                    .flat_map(|p| p.plan.fittings.iter())
                    .filter(|f| f.kind == kind)
                    .map(|f| f.at.map(|v| v.round()))
                    .collect();
                println!("{kind:?}: {} at {:?}", at.len(), &at[..at.len().min(4)]);
            }
        }
        if screen.world().is_some() {
            let pixels = modern_pixels(&screen, &mut gpu);
            save_pixels(&pixels, &format!("mars-{k}.ppm"));
        }
    }
}

/// The open-air starports of Mars from a few places, with FFED3D's art in Modern.
#[test]
#[ignore = "Local-only: needs the content cache (FFE_WORLD_CACHE) and the ffed3d folder"]
fn mars_starports_in_the_modern_frame() {
    let cache = cache();
    let mut nav = Navigator::new_game(&cache, 2).unwrap();
    let mars = nav
        .bodies
        .iter()
        .position(|body| body.name.eq_ignore_ascii_case("Mars"))
        .unwrap();
    let ports: Vec<usize> = nav
        .bodies
        .iter()
        .enumerate()
        .filter(|(_, b)| b.kind == Kind::Starport && b.parent == Some(mars))
        .map(|(index, _)| index)
        .collect();
    println!(
        "Mars ports: {:?}",
        ports
            .iter()
            .map(|&i| (
                nav.bodies[i].name.clone(),
                nav.bodies[i].model,
                nav.bodies[i].open_air,
                nav.bodies[i].bays
            ))
            .collect::<Vec<_>>()
    );
    let viewer = ModelViewer::new(&cache).unwrap();
    let mut screen = Screen::new(&cache).unwrap();
    scene(&mut screen, &nav);
    screen.stations = ffe_rs::screen::SystemStation::all(&nav, 0);
    screen.capture = true;
    let art = ffe_rs::art_source::ArtSource::Folder(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets"),
    );
    screen.city_models = ffe_rs::modern_city::CityModels::load(&art).map(std::sync::Arc::new);
    let _ = ffe_rs::modern_props::install(&art);
    let mut gpu = Gpu3d::new();
    gpu.set_art_source(art);
    let ffed3d = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../ffed3d");
    println!("FFED3D art: {}", gpu.set_ffed3d_dir(&ffed3d));
    let planet = nav.bodies[mars].clone();
    let star = nav
        .bodies
        .iter()
        .find(|b| b.kind == Kind::Star)
        .map(|s| s.position.map(|v| v as f64 / UNIT))
        .unwrap();
    for (n, &index) in ports.iter().enumerate() {
        let port = nav.bodies[index].clone();
        let planet_up = normalise(std::array::from_fn(|k| {
            (port.position[k] - planet.position[k]) as f64
        }));
        for bay in 0..=port.bays {
            if let Some(pad) = nav.precise_pad_point(index, bay) {
                let d: [f64; 3] =
                    std::array::from_fn(|k| (pad[k] - port.position[k]) as f64 / UNIT * 9.7);
                let height = d.iter().zip(planet_up).map(|(a, b)| a * b).sum::<f64>();
                let flat = (d.iter().map(|v| v * v).sum::<f64>() - height * height)
                    .max(0.0)
                    .sqrt();
                let e = normalise(cross(planet_up, [0.0, 0.0, 1.0]));
                let nn = cross(e, planet_up);
                let (de, dn) = (
                    d.iter().zip(e).map(|(a, b)| a * b).sum::<f64>(),
                    d.iter().zip(nn).map(|(a, b)| a * b).sum::<f64>(),
                );
                println!("port {} bay {bay}: {flat:.0} m across ({de:.0} E, {dn:.0} N), {height:.1} m up", port.name);
            }
        }
        // FFE_AT_PAD=n looks at that bay's pad instead of the port's middle.
        let aim = std::env::var("FFE_AT_PAD")
            .ok()
            .and_then(|v| v.parse::<u16>().ok())
            .and_then(|bay| nav.precise_pad_point(index, bay))
            .unwrap_or(port.position);
        let start: [f64; 3] = aim.map(|v| v as f64 / UNIT);
        let up = normalise(std::array::from_fn(|k| {
            (port.position[k] - planet.position[k]) as f64
        }));
        let east = normalise(cross(up, [0.0, 0.0, 1.0]));
        let north = cross(east, up);
        for (k, (range, height, azimuth)) in
            [(900.0, 500.0, 0.5), (350.0, 120.0, 2.0), (110.0, 18.0, 4.0)]
                .iter()
                .enumerate()
        {
            let shift = std::env::var("FFE_AZ")
                .ok()
                .and_then(|v| v.parse::<f64>().ok())
                .unwrap_or(0.0);
            let (sin, cos) = f64::sin_cos(*azimuth + shift);
            let position: [f64; 3] = std::array::from_fn(|i| {
                start[i] + ((east[i] * sin + north[i] * cos) * -range + up[i] * height) / 9.7
            });
            let forward: [f64; 3] = std::array::from_fn(|i| start[i] - position[i]);
            let state = Flight {
                mode: Mode::Flight,
                position,
                velocity: [0.0; 3],
                system_flight: true,
                ship: NEW_GAME_SHIP,
                axes: Some(axes(forward, up)),
                ..Flight::default()
            };
            screen.sun = Some(normalise(std::array::from_fn(|i| star[i] - position[i])));
            screen.scenery = settled(
                &cache,
                &mut nav,
                Some(&viewer),
                position,
                screen.surface_detail,
            );
            if k == 2 {
                for patch in &screen.scenery {
                    let count = |kind| {
                        patch
                            .plan
                            .fittings
                            .iter()
                            .filter(|f| f.kind == kind)
                            .count()
                    };
                    if patch.port {
                        let anchor = patch.origin.map(|v| v * UNIT);
                        let me = position.map(|v| v * UNIT);
                        let d: [f64; 3] = std::array::from_fn(|i| (me[i] - anchor[i]) / 1000.0);
                        let local = [
                            d.iter().zip(patch.axes[0]).map(|(a, b)| a * b).sum::<f64>(),
                            d.iter().zip(patch.axes[2]).map(|(a, b)| a * b).sum::<f64>(),
                        ];
                        println!("camera in patch frame {local:?}; pads and hangars near it:");
                        for chunk in patch.floors.iter().filter(|c| {
                            (c.middle[0] - local[0]).hypot(c.middle[1] - local[1]) < 160.0
                        }) {
                            println!(
                                "   chunk middle {:?} far {} shown {:?} slot {} bounds {:?}",
                                chunk.middle, chunk.far, chunk.shown, chunk.slot, chunk.mesh.bounds
                            );
                        }
                        for f in patch.plan.fittings.iter().filter(|f| {
                            matches!(
                                f.kind,
                                ffe_core::town_plan::FittingKind::Hangar
                                    | ffe_core::town_plan::FittingKind::LandingZone
                            ) && (f.at[0] - local[0]).hypot(f.at[1] - local[1]) < 220.0
                        }) {
                            println!("   {:?} at {:?}", f.kind, f.at);
                        }
                    }
                    println!(
                        "patch port {} : {} hangars, {} landing zones, {} lamps, {} parts",
                        patch.port,
                        count(ffe_core::town_plan::FittingKind::Hangar),
                        count(ffe_core::town_plan::FittingKind::LandingZone),
                        patch.plan.lamps.len(),
                        patch.plan.parts.len()
                    );
                }
            }
            // The ground under a port is levelled from the frame after it is seen.
            for _ in 0..3 {
                screen.draw(&state, ViewState::default(), Some(&viewer), true, "");
                let _ = modern_pixels(&screen, &mut gpu);
            }
            if screen.world().is_some() {
                let pixels = modern_pixels(&screen, &mut gpu);
                save_pixels(&pixels, &format!("port-{n}-{k}.ppm"));
            }
        }
    }
}

/// What every surface starport model holds: pieces, landing places and ground.
#[test]
#[ignore = "Local-only: needs the content cache (FFE_WORLD_CACHE)"]
fn starport_layouts_inventory() {
    let cache = cache();
    let viewer = ModelViewer::new(&cache).unwrap();
    for model in 81..=96u32 {
        let (mut models, pads, bare) = ffe_rs::modern_station::port_inventory(&viewer, model, 7);
        models.sort_unstable();
        let mut counts: Vec<(u32, usize)> = Vec::new();
        for m in models {
            match counts.last_mut() {
                Some((last, n)) if *last == m => *n += 1,
                _ => counts.push((m, 1)),
            }
        }
        println!(
            "port model {model}: bare {bare}, {} pads {:?}, pieces {counts:?}",
            pads.len(),
            pads.iter()
                .map(|p| (p[0].round(), p[1].round()))
                .collect::<Vec<_>>()
        );
    }
}
