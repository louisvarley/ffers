//! The "Accurate Earth" setting: Earth drawn from the real coastlines. Local-only
//! (needs the content cache); pictures go to `FFE_SHOT_DIR` when it is set.

use ffe_core::earth::{self, EarthMap};
use ffe_rs::camera::ViewState;
use ffe_rs::display::Rect;
use ffe_rs::flight::{Flight, Mode};
use ffe_rs::model_viewer::ModelViewer;
use ffe_rs::modern3d::Gpu3d;
use ffe_rs::navigation::{bodies, galaxy, Body};
use ffe_rs::original_flight::UNITS_PER_FLIGHT_UNIT as UNIT;
use ffe_rs::screen::{Disc, Screen};

type Vector = [f64; 3];

fn cross(a: Vector, b: Vector) -> Vector {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn unit(v: Vector) -> Vector {
    let length = v.iter().map(|x| x * x).sum::<f64>().sqrt();
    v.map(|x| x / length)
}

/// A direction in the planet's own frame, turned into the system's axes.
fn to_system(body: &Body, local: Vector) -> Vector {
    std::array::from_fn(|axis| (0..3).map(|k| local[k] * body.orientation[k][axis]).sum())
}

fn load() -> (std::sync::Arc<ffe_content::VerifiedCache>, Body) {
    let cache = std::sync::Arc::new(
        ffe_content::read(&std::fs::read(std::env::var_os("FFE_WORLD_CACHE").unwrap()).unwrap())
            .unwrap(),
    );
    let entries = galaxy(&cache).unwrap();
    let sol = entries.iter().find(|e| e.name == "Sol").unwrap();
    let earth = bodies(&cache, sol, [0x1000, 0])
        .unwrap()
        .into_iter()
        .find(|b| b.name == "Earth")
        .unwrap();
    (cache, earth)
}

/// Earth seen from `radii` planet radii out, over latitude and longitude.
fn view(
    screen: &mut Screen,
    viewer: &ModelViewer,
    gpu: &mut Option<Gpu3d>,
    body: &Body,
    lat: f64,
    lon: f64,
    radii: f64,
) -> (usize, usize, Vec<u32>) {
    let radius = body.radius as f64 / UNIT;
    let centre = body.position.map(|v| v as f64 / UNIT);
    let out = unit(to_system(body, EarthMap::direction(lat, lon)));
    let pole = to_system(body, [0.0, 1.0, 0.0]);
    let right = unit(cross(pole, out));
    let up = cross(out, right);
    let back = out.map(|v| -v);
    let mut state = Flight {
        mode: Mode::Flight,
        ..Flight::default()
    };
    state.axes = Some([right, up, back]);
    state.position = std::array::from_fn(|k| centre[k] + out[k] * radii * radius);
    // The light comes from over the camera's left shoulder.
    let light = unit(std::array::from_fn(|k| {
        -out[k] + 0.7 * right[k] - 0.2 * up[k]
    }));
    screen.discs = vec![Disc {
        system_type: Some(body.system_type),
        polluted: body.polluted,
        centre,
        radius,
        light,
        colours: (12, 4),
        star: false,
        temperature: u16::try_from(body.temperature).ok(),
        model: Some((body.model, body.seed)),
        orientation: body.orientation,
    }];
    if gpu.is_some() {
        screen.discs.push(Disc {
            star: true,
            centre: std::array::from_fn(|k| centre[k] - light[k] * radius * 15_000.0),
            radius: radius * 109.0,
            model: None,
            temperature: Some(5_772),
            ..screen.discs[0]
        });
    }
    screen.draw(&state, ViewState::default(), Some(viewer), false, "");
    let logical = &screen.logical_pixels()[..320 * 200];
    if let (Some(gpu), Some(world)) = (gpu.as_mut(), screen.world()) {
        let (width, height) = (640, 400);
        let mut pixels = vec![0; width * height];
        let all = Rect {
            x: 0,
            y: 0,
            width,
            height,
        };
        gpu.render(logical, world, &mut pixels, width, all).unwrap();
        return (width, height, pixels);
    }
    (320, 200, logical.to_vec())
}

fn save(name: &str, (width, height, pixels): (usize, usize, Vec<u32>)) {
    if let Some(dir) = std::env::var_os("FFE_SHOT_DIR") {
        let mut ppm = format!("P6\n{width} {height}\n255\n").into_bytes();
        for p in &pixels {
            ppm.extend([(p >> 16) as u8, (p >> 8) as u8, *p as u8]);
        }
        std::fs::write(std::path::Path::new(&dir).join(format!("{name}.ppm")), ppm).unwrap();
    }
}

#[test]
#[ignore = "Local-only: needs the content cache (FFE_WORLD_CACHE)"]
fn earth_from_orbit_shows_the_real_continents() {
    for on in [false, true] {
        earth::set_enabled(on);
        let (cache, earth_body) = load();
        let viewer = ModelViewer::new(&cache).unwrap();
        let mut screen = Screen::new(&cache).unwrap();
        let mut gpu = std::env::var_os("FFE_MODERN").map(|_| Gpu3d::new());
        if let (Some(gpu), Some(art)) = (gpu.as_mut(), std::env::var_os("FFED3D_DIR")) {
            assert!(gpu.set_ffed3d_dir(art.as_ref()), "FFED3D_DIR has no art");
        }
        if gpu.is_some() {
            screen.enable_streamed_terrain(cache.clone());
            screen.capture = true;
        }
        for (name, lat, lon, radii) in [
            ("europe", 30.0, 10.0, 5.0),
            ("americas", 15.0, -80.0, 5.0),
            ("asia", 25.0, 100.0, 5.0),
            ("pacific", -20.0, 170.0, 5.0),
            ("britain", 52.0, -2.0, 2.0),
            ("far", 30.0, 10.0, 9.0),
            ("mid", 30.0, 10.0, 3.0),
        ] {
            let pixels = view(&mut screen, &viewer, &mut gpu, &earth_body, lat, lon, radii);
            save(
                &format!("{}_{name}", if on { "real" } else { "original" }),
                pixels,
            );
        }
    }
    earth::set_enabled(false);
}

/// Each Earth starport stands within a degree of its city, on land.
#[test]
#[ignore = "Local-only: needs the content cache (FFE_WORLD_CACHE)"]
fn earth_starports_stand_in_their_cities() {
    use ffe_rs::navigation::{Kind, Navigator};
    earth::set_enabled(true);
    let cache =
        ffe_content::read(&std::fs::read(std::env::var_os("FFE_WORLD_CACHE").unwrap()).unwrap())
            .unwrap();
    let nav = Navigator::new_game(&cache, 2).unwrap();
    earth::set_enabled(false);
    let earth_index = nav.bodies.iter().position(|b| b.name == "Earth").unwrap();
    let earth_body = &nav.bodies[earth_index];
    assert_eq!(earth_body.model, u32::from(earth::MODEL));
    let map = earth::map();
    let mut seen = 0;
    for port in nav
        .bodies
        .iter()
        .filter(|b| b.parent == Some(earth_index) && b.kind == Kind::Starport)
    {
        let (_, m) = port.parent_frame.unwrap();
        let out: Vector =
            std::array::from_fn(|k| (port.position[k] - earth_body.position[k]) as f64);
        let local: Vector = std::array::from_fn(|k| {
            (0..3)
                .map(|a| out[a] * f64::from(m[3 * k + a]) / 2_147_483_648.0)
                .sum()
        });
        let (lat, lon) = EarthMap::lat_lon(local);
        let (name, want_lat, want_lon) = earth::CITIES
            .iter()
            .find(|c| c.0 == port.name)
            .unwrap_or_else(|| panic!("{}", port.name));
        let (near_lat, near_lon) = map.nearest_inland(*want_lat, *want_lon);
        eprintln!("{name}: at {lat:.2}, {lon:.2}; city {want_lat:.2}, {want_lon:.2}");
        assert!(
            (lat - near_lat).abs() < 1.0 && (lon - near_lon).abs() < 1.5,
            "{name}"
        );
        assert!(map.is_land(lat, lon), "{name} is at sea");
        seen += 1;
    }
    assert_eq!(seen, earth::CITIES.len());
}

#[test]
#[ignore = "Local-only: needs the content cache (FFE_WORLD_CACHE) and a GPU"]
fn modern_london_and_the_north_sea_render() {
    earth::set_enabled(true);
    let (cache, earth) = load();
    let entries = galaxy(&cache).unwrap();
    let sol = entries.iter().find(|entry| entry.name == "Sol").unwrap();
    let system = bodies(&cache, sol, [0x1000, 0]).unwrap();
    let viewer = ModelViewer::new(&cache).unwrap();
    let mut screen = Screen::new(&cache).unwrap();
    screen.enable_streamed_terrain(cache.clone());
    screen.set_terrain_bodies(sol.params.code, &system, ffe_core::surface::DEFAULT_DETAIL);
    screen.capture = true;
    let mut gpu = Some(Gpu3d::new());
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let renderer = gpu.as_mut().unwrap();
    renderer.set_art_source(ffe_rs::art_source::ArtSource::Folder(root.join("assets")));
    assert!(renderer.set_ffed3d_dir(&root.join("ffed3d")));
    assert!(renderer.available());
    let library = ffe_rs::navigation::Library(&cache);
    let tools = ffe_core::surface::SurfaceTools {
        shapes: &library,
        terrain_table: cache.asset("base:terrain/tables").unwrap(),
        terrain_maps: cache.asset("base:terrain/maps").unwrap(),
        detail: ffe_core::surface::DEFAULT_DETAIL,
    };
    let mut surface = ffe_rs::modern_terrain::RadialSurface::new(&earth, &tools).unwrap();
    let mut radii = |lat, lon, above_metres| {
        let ground = surface.radius(EarthMap::direction(lat, lon)).unwrap();
        (ground + above_metres) * 1000.0 / earth.radius as f64
    };
    let london = view(
        &mut screen,
        &viewer,
        &mut gpu,
        &earth,
        51.5074,
        -0.1278,
        radii(51.5074, -0.1278, 6_000.0),
    );
    let world = screen.world().unwrap();
    assert!(
        !world.terrain_meshes.is_empty(),
        "London must use the retained terrain"
    );
    assert!(
        world
            .terrain_rivers
            .iter()
            .any(|(_, rivers)| rivers.iter().any(|river| river.mapped)),
        "London must send the mapped Thames to the renderer"
    );
    save("london-thames", london);
    let sea = view(
        &mut screen,
        &viewer,
        &mut gpu,
        &earth,
        51.65,
        2.3,
        radii(51.65, 2.3, 6_000.0),
    );
    assert!(
        screen
            .world()
            .unwrap()
            .terrain_meshes
            .iter()
            .any(|(_, meshes)| {
                meshes.iter().any(|mesh| {
                    mesh.mesh
                        .vertices
                        .iter()
                        .any(|vertex| vertex.colour[3] < 0.0)
                })
            }),
        "the North Sea must use submerged terrain tiles"
    );
    let (width, height, ref pixels) = sea;
    let centre = pixels[height / 3 * width + width / 2];
    assert!(
        (centre & 255) > ((centre >> 16) & 255),
        "North Sea colour: {centre:06x}"
    );
    save("north-sea", sea);
}
