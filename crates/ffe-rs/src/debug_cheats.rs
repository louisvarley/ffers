//! The debug console in the running game: reads its keys, carries its commands
//! out and moves the camera or the ship (`ffe_rs::debug_console`).

use ffe_content::VerifiedCache;
use ffe_rs::camera::{ship_axes, Camera};
use ffe_rs::debug_console::{
    self as console, Command, Console, FreeCamera, GtaPose, ShipView, MOST_CREDITS,
};
use ffe_rs::debug_start::{self, Catalogue, Place};
use ffe_rs::flight::{Flight, Mode};
use ffe_rs::modern3d::{PortPreview, WeatherOverride};
use ffe_rs::navigation::{Kind, Navigator};
use ffe_rs::original_flight::{OriginalFlight, UNITS_PER_FLIGHT_UNIT};
use ffe_rs::session::Frame;
use ffe_rs::ships;
use minifb::Key;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc};
use std::time::Instant;

/// Metres in one flight unit.
const METRES: f64 = UNITS_PER_FLIGHT_UNIT / 1000.0;

/// What a command changed that the game loop has to follow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    None,
    /// The ship is somewhere else: the last place's views and sequences go.
    Moved,
}

/// The game as the commands see it.
pub struct World<'a> {
    pub cache: &'a VerifiedCache,
    pub state: &'a mut Flight,
    pub nav: &'a mut Navigator,
    pub original: &'a mut Option<OriginalFlight>,
    pub acceleration: usize,
    /// The game's named, drawable craft, for `shipview`.
    pub ships: &'a ships::ShipList,
    /// The art the game loads models and skins from, for `shipview`'s line.
    pub art: Option<&'a ffe_rs::art_source::ArtSource>,
}

/// The controls of `noclip` and `gta` for one frame.
#[derive(Debug, Clone, Copy, Default)]
struct Move {
    ahead: f64,
    right: f64,
    up: f64,
    turn: f64,
    zoom: f64,
    look: (f64, f64),
    fast: bool,
}

#[derive(Default)]
pub struct Debug {
    /// `--debug`, unless the launcher turned the console off.
    enabled: bool,
    pub console: Console,
    god: bool,
    fps_shown: bool,
    fps: f64,
    counted: u32,
    since: Option<Instant>,
    fly: Option<FreeCamera>,
    port_inspection: Option<(i32, PortPreview)>,
    gta: Option<GtaPose>,
    ship_view: Option<ShipView>,
    reload_viewer_art: bool,
    moving: Move,
    mouse: Option<(f32, f32)>,
    list: Option<Catalogue>,
    loading: Option<mpsc::Receiver<Result<Catalogue, String>>>,
    folder: PathBuf,
    /// A weather mode the console asked for, for the game loop to take.
    pending_weather: Option<WeatherOverride>,
}

fn write_list(folder: &Path, file: &str, lines: impl IntoIterator<Item = String>) {
    let text: String = lines.into_iter().map(|line| line + "\n").collect();
    let written =
        std::fs::create_dir_all(folder).and_then(|()| std::fs::write(folder.join(file), text));
    if let Err(error) = written {
        eprintln!("debug: cannot write {file}: {error}");
    }
}

fn equipment_names() -> (Vec<u8>, Vec<String>) {
    debug_start::items()
        .map(|(index, item)| (index, item.name.to_owned()))
        .unzip()
}

fn cargo_names(nav: &Navigator) -> Vec<String> {
    nav.market_tables().map_or_else(Vec::new, |tables| {
        (0..ffe_core::market::GOODS)
            .map(|good| tables.name(good).unwrap_or_default().to_owned())
            .collect()
    })
}

fn ship_names(cache: &VerifiedCache) -> (Vec<u32>, Vec<String>) {
    (ships::FIRST_SHIP..=ships::LAST_SHIP)
        .filter_map(|model| {
            let name = ships::model_name(cache, model)?;
            let named = name.starts_with(char::is_alphabetic) && name != "Unknown";
            named.then_some((model, name))
        })
        .unzip()
}

fn unit(v: [f64; 3]) -> [f64; 3] {
    let length = v.iter().map(|x| x * x).sum::<f64>().sqrt().max(1e-12);
    v.map(|x| x / length)
}

/// The world under the ship: the nearest planet or star by its surface.
fn ground(nav: &Navigator, ship: [i64; 3]) -> Option<(usize, [f64; 3], f64)> {
    nav.bodies
        .iter()
        .enumerate()
        .filter(|(_, body)| !body.kind.is_place() && body.radius > 0)
        .map(|(index, body)| {
            let from: [f64; 3] =
                std::array::from_fn(|k| ship[k].wrapping_sub(body.position[k]) as f64);
            let far = from.iter().map(|x| x * x).sum::<f64>().sqrt();
            (index, from, far - body.radius as f64)
        })
        .min_by(|a, b| a.2.total_cmp(&b.2))
}

fn position(original: &Option<OriginalFlight>, state: &Flight) -> [i64; 3] {
    original.as_ref().map_or_else(
        || {
            state
                .position
                .map(|v| (v * UNITS_PER_FLIGHT_UNIT).round() as i64)
        },
        OriginalFlight::absolute_position,
    )
}

impl Debug {
    pub fn new(enabled: bool, root: &Path, cache: &Arc<VerifiedCache>) -> Self {
        let mut debug = Self {
            enabled,
            folder: root.join("debug"),
            ..Self::default()
        };
        if !enabled {
            return debug;
        }
        // The list leaves out a system that cannot be generated: its panic
        // is not news.
        let report = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |panic| {
            if std::thread::current().name() != Some(debug_start::CATALOGUE_THREAD) {
                report(panic);
            }
        }));
        write_list(&debug.folder, "equipment.txt", equipment_names().1);
        write_list(&debug.folder, "ship.txt", ship_names(cache).1);
        // The list of ports takes some seconds: it is made on the side.
        let (send, receive) = mpsc::channel();
        let cache = cache.clone();
        let started = std::thread::Builder::new()
            .name(debug_start::CATALOGUE_THREAD.to_owned())
            .spawn(move || {
                let _ = send.send(debug_start::catalogue(&cache));
            });
        if started.is_ok() {
            debug.loading = Some(receive);
        }
        debug.console.say("Type help for the commands.");
        debug
    }

    fn poll(&mut self, nav: &Navigator) {
        let Some(receive) = &self.loading else {
            return;
        };
        match receive.try_recv() {
            Ok(Ok(list)) => {
                write_list(&self.folder, "cargo.txt", cargo_names(nav));
                write_list(
                    &self.folder,
                    "locations.txt",
                    list.ports.iter().map(|port| {
                        format!(
                            "{}, {}  ({} on {})",
                            port.name, port.system, port.biome, port.world
                        )
                    }),
                );
                self.list = Some(list);
                self.loading = None;
            }
            Ok(Err(error)) => {
                self.console.say(format!("No list of ports: {error}"));
                self.loading = None;
            }
            Err(mpsc::TryRecvError::Disconnected) => self.loading = None,
            Err(mpsc::TryRecvError::Empty) => {}
        }
    }

    /// Whether the keys are the console's or a mode's, not the ship's.
    pub fn holds_keys(&self) -> bool {
        self.console.open || self.fly.is_some() || self.gta.is_some() || self.ship_view.is_some()
    }

    /// Whether the mouse turns the camera: the game holds and hides the cursor.
    pub fn looking(&self) -> bool {
        self.fly.is_some() && !self.console.open
    }

    /// While the game's flight, crash and docking tests must leave the ship be.
    pub fn driving(&self) -> bool {
        self.gta.is_some()
    }

    /// Take this frame's input: the console's typing, or the keys of `noclip`
    /// and `gta`. What is taken never reaches the game. Returns a line typed.
    pub fn input(&mut self, frame: &mut Frame) -> Option<String> {
        if !self.enabled {
            return None;
        }
        self.moving = Move::default();
        let mouse = std::mem::replace(&mut self.mouse, frame.mouse);
        if !frame.active {
            return None;
        }
        let mut line = None;
        if frame.pressed.contains(&Key::Backquote) {
            self.console.toggle();
        } else if self.console.open {
            let shift =
                frame.down.contains(&Key::LeftShift) || frame.down.contains(&Key::RightShift);
            for &key in &frame.repeated {
                if !self.console.open {
                    break;
                }
                line = self.console.key(key, shift).or(line);
            }
        } else if self.ship_view.is_some() {
            if frame.pressed.contains(&Key::Escape) {
                self.ship_view = None;
            } else {
                let pressed = |key| frame.pressed.contains(&key) || frame.repeated.contains(&key);
                let step = i32::from(pressed(Key::PageDown)) - i32::from(pressed(Key::PageUp));
                if let Some(view) = self.ship_view.as_mut() {
                    view.step(step);
                    view.drag(frame.mouse, frame.left);
                    if let Some((_, y)) = frame.wheel.filter(|(_, y)| *y != 0.0) {
                        view.zoom_by(f64::from(y.signum()));
                    }
                    if frame.pressed.contains(&Key::R) {
                        view.refresh();
                        self.reload_viewer_art = true;
                    }
                    if frame.pressed.contains(&Key::M) {
                        view.toggle_listing();
                    }
                    if frame.pressed.contains(&Key::V) {
                        view.cycle_skin();
                    }
                }
                // The pointer is the box's: it must not steer the ship as well.
                frame.mouse = None;
            }
        } else if self.fly.is_some() || self.gta.is_some() {
            if frame.pressed.contains(&Key::Escape) {
                self.fly = None;
                self.gta = None;
                self.port_inspection = None;
            }
            let down = |key| frame.down.contains(&key);
            let axis = |plus: &[Key], minus: &[Key]| {
                f64::from(u8::from(plus.iter().any(|&key| down(key))))
                    - f64::from(u8::from(minus.iter().any(|&key| down(key))))
            };
            let wheel = frame
                .wheel
                .filter(|&(_, y)| y != 0.0)
                .map_or(0.0, |(_, y)| f64::from(y.signum()));
            if let Some((minutes, _)) = &mut self.port_inspection {
                *minutes = (*minutes + wheel as i32 * 30).rem_euclid(24 * 60);
            }
            let turned = frame.raw_mouse.map_or_else(
                || match (frame.mouse, mouse) {
                    (Some(now), Some(then)) => {
                        (f64::from(now.0 - then.0), f64::from(now.1 - then.1))
                    }
                    _ => (0.0, 0.0),
                },
                |(x, y)| (f64::from(x), f64::from(y)),
            );
            self.moving = if self.fly.is_some() {
                Move {
                    ahead: axis(&[Key::W], &[Key::S]),
                    right: axis(&[Key::D], &[Key::A]),
                    up: axis(&[Key::Space], &[Key::C]),
                    look: turned,
                    fast: down(Key::LeftShift) || down(Key::RightShift),
                    ..Move::default()
                }
            } else {
                Move {
                    ahead: axis(&[Key::Up], &[Key::Down]),
                    turn: axis(&[Key::Right], &[Key::Left]),
                    up: axis(&[Key::PageUp], &[Key::PageDown]),
                    zoom: axis(
                        &[Key::Minus, Key::NumPadMinus],
                        &[Key::Equal, Key::NumPadPlus],
                    ) - wheel * 4.0,
                    fast: down(Key::LeftShift) || down(Key::RightShift),
                    ..Move::default()
                }
            };
        } else {
            return None;
        }
        // Home and Ctrl+G were taken before this: the engines can still be
        // switched while looking about.
        frame.down.clear();
        frame.pressed.clear();
        frame.repeated.clear();
        frame.left = false;
        frame.right = false;
        frame.wheel = None;
        frame.raw_mouse = None;
        line
    }

    /// Hold what the switches ask before the frame's simulation: the ship
    /// where `gta` has it, and no damage.
    pub fn before_step(&mut self, world: &mut World) {
        if !self.enabled {
            return;
        }
        self.poll(world.nav);
        world.state.invulnerable = self.god || self.gta.is_some();
        self.pin(world);
    }

    /// Put the driven ship back where it is held, after the simulation moved it.
    pub fn pin(&mut self, world: &mut World) {
        let Some(pose) = &self.gta else {
            return;
        };
        let at = position(world.original, world.state);
        let Some((index, _, _)) = ground(world.nav, at) else {
            return;
        };
        let body = &world.nav.bodies[index];
        let (from, axes) = pose.ship(body.orientation);
        let to: [i64; 3] =
            std::array::from_fn(|k| body.position[k].wrapping_add(from[k].round() as i64));
        let rows: [i32; 9] = std::array::from_fn(|k| (axes[k / 3][k % 3] * 2_147_483_000.0) as i32);
        if let Some(model) = world.original.as_mut() {
            model.place(to, rows);
            model.halt();
            model.set_set_speed_units(0);
            model.apply(world.state);
        }
    }

    /// Move the camera or the driven ship by this frame's keys, after the
    /// simulation. Returns the camera to draw from, if not the ship's own.
    pub fn camera(&mut self, world: &mut World, dt: f64) -> Option<Camera> {
        let moving = self.moving;
        let speed = if moving.fast { 600.0 } else { 30.0 } * dt;
        let at = position(world.original, world.state);
        if let Some(fly) = &mut self.fly {
            let level = ground(world.nav, at)
                .filter(|&(index, _, over)| over < world.nav.bodies[index].radius as f64 * 0.1)
                .map(|(_, from, _)| unit(from));
            fly.look(moving.look.0 * 0.003, moving.look.1 * 0.003, level);
            fly.fly(
                moving.ahead * speed,
                moving.right * speed,
                moving.up * speed,
                level,
            );
            return Some(fly.camera(world.state.position, METRES));
        }
        let pose = self.gta.as_mut()?;
        pose.height = (pose.height * (moving.zoom * dt * 1.5).exp()).clamp(20.0, 20_000.0);
        pose.drive(
            moving.ahead * speed * 2.0,
            moving.turn * 1.8 * dt,
            moving.up * speed,
        );
        self.pin(world);
        let pose = self.gta.as_ref()?;
        let (index, _, _) = ground(world.nav, position(world.original, world.state))?;
        Some(pose.camera(
            world.state.position,
            world.nav.bodies[index].orientation,
            METRES,
        ))
    }

    fn noclip(&mut self, world: &mut World) -> String {
        self.port_inspection = None;
        self.ship_view = None;
        if self.fly.take().is_some() {
            return "noclip off.".to_owned();
        }
        self.gta = None;
        let [_, roof, nose] = ship_axes(world.state);
        let at = position(world.original, world.state);
        let up = ground(world.nav, at).map_or(roof, |(_, from, _)| unit(from));
        let offset: [f64; 3] = std::array::from_fn(|k| up[k] * 15.0 - nose[k] * 50.0);
        let forward = std::array::from_fn(|k| nose[k] * 50.0 - up[k] * 15.0);
        self.fly = Some(FreeCamera::new(offset, forward, up));
        "noclip on. Esc leaves.".to_owned()
    }

    fn gta(&mut self, world: &mut World) -> Result<String, String> {
        self.port_inspection = None;
        self.ship_view = None;
        if self.gta.take().is_some() {
            return Ok("gta off.".to_owned());
        }
        self.fly = None;
        let at = position(world.original, world.state);
        let (index, from, _) = ground(world.nav, at).ok_or("No world to hold on to.")?;
        let [_, roof, nose] = ship_axes(world.state);
        // A station has the ship stowed, with no flight of its own.
        if world.original.is_none() {
            let stats = ffe_rs::boot::ship_stats(world.cache, world.state.ship)?;
            *world.original = Some(OriginalFlight::from_flight(world.state, Some(&stats)));
        }
        let model = world.original.as_mut().ok_or("There is no ship to move.")?;
        // Off the pad, or out of the station, and into free flight.
        model.end_pad_takeoff();
        model.set_mode(0);
        model.halt();
        world.nav.debug_release();
        world.state.mode = Mode::Flight;
        world.state.system_flight = true;
        self.gta = Some(GtaPose::new(
            from,
            nose,
            roof,
            world.nav.bodies[index].orientation,
        ));
        Ok("gta on. Arrows drive, Page Up/Down height, +/- zoom.".to_owned())
    }

    fn port_inspect(&mut self, world: &mut World) -> String {
        self.ship_view = None;
        if self.port_inspection.take().is_some() {
            self.fly = None;
            return "Port inspection off.".to_owned();
        }
        if self.fly.is_none() {
            self.noclip(world);
        }
        self.port_inspection = Some((
            720,
            PortPreview {
                tile_metres: ffe_rs::modern3d::PORT_CONCRETE_TILE_METRES,
                concrete: None,
            },
        ));
        self.console.open = false;
        "Port inspection on. Wheel changes daylight. Esc leaves.".to_owned()
    }

    fn port_texture(&mut self, name: &str) -> Result<String, String> {
        let (_, preview) = self
            .port_inspection
            .as_mut()
            .ok_or("Enter portinspect first.")?;
        if name.eq_ignore_ascii_case("default") {
            preview.concrete = None;
            return Ok("Previewing the default port concrete.".to_owned());
        }
        if !name
            .bytes()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, b'-' | b'_'))
        {
            return Err("Use the material filename stem, such as pad-concrete.".to_owned());
        }
        let root = self.folder.parent().unwrap_or_else(|| Path::new("."));
        let source = ffe_rs::art_source::ArtSource::open(root)
            .0
            .ok_or("No art source found.")?;
        let load = |suffix| -> Result<ffe_render::ColourMap, String> {
            use std::sync::atomic::{AtomicU64, Ordering};
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let path = format!("Materials/{name}/{suffix}.png");
            let bytes = source
                .read(&path)
                .ok_or_else(|| format!("Missing {path}."))?;
            let (width, height, rgba) =
                ffe_rs::ffed3d::decode_png(&bytes).map_err(|error| format!("{path}. {error}"))?;
            Ok(ffe_render::ColourMap {
                id: (0x506 << 40)
                    | NEXT.fetch_add(1, Ordering::Relaxed)
                    | ffe_render::LARGE_MAP
                    | ffe_render::SURFACE_DETAIL,
                width,
                height,
                rgba: rgba.into(),
            })
        };
        preview.concrete = Some([load("colour")?, load("surface")?]);
        Ok(format!("Previewing {name} on the port concrete."))
    }

    pub fn preview_port(
        &self,
        nav: Option<&Navigator>,
        state: &Flight,
        screen: &mut ffe_rs::screen::Screen,
    ) {
        screen.port_preview = self
            .port_inspection
            .as_ref()
            .map(|(_, preview)| preview.clone());
        let Some(((minutes, _), nav)) = self.port_inspection.as_ref().zip(nav) else {
            return;
        };
        let position = state
            .position
            .map(|v| (v * UNITS_PER_FLIGHT_UNIT).round() as i64);
        let Some((index, from, _)) = ground(nav, position) else {
            return;
        };
        if nav.bodies[index].kind == Kind::Star {
            return;
        }
        let up = unit(from);
        let axis = (0..3)
            .min_by(|&a, &b| up[a].abs().total_cmp(&up[b].abs()))
            .unwrap();
        let horizon = unit(std::array::from_fn(|i| {
            f64::from(u8::from(i == axis)) - up[axis] * up[i]
        }));
        let angle = f64::from(*minutes - 720) * std::f64::consts::TAU / 1440.0;
        let (sin, cos) = angle.sin_cos();
        let sun: [f64; 3] = std::array::from_fn(|i| up[i] * cos + horizon[i] * sin);
        screen.sun = Some(sun);
        if let Some(star) = screen.discs.iter_mut().find(|disc| disc.star) {
            let distance = (0..3)
                .map(|i| (star.centre[i] - state.position[i]).powi(2))
                .sum::<f64>()
                .sqrt();
            star.centre = std::array::from_fn(|i| state.position[i] + sun[i] * distance);
        }
        let planet = nav.bodies[index]
            .position
            .map(|v| v as f64 / UNITS_PER_FLIGHT_UNIT);
        if let Some(disc) = screen.discs.iter_mut().find(|disc| disc.centre == planet) {
            disc.light = sun.map(|v| -v);
        }
    }

    /// Draw the `shipview` box over the finished frame, with the selected
    /// hull turned as it was dragged.
    pub fn take_viewer_art_reload(&mut self) -> bool {
        std::mem::take(&mut self.reload_viewer_art)
    }

    pub fn preview_ship(
        &mut self,
        scene: Option<&ffe_rs::model_viewer::ModelViewer>,
        screen: &mut ffe_rs::screen::Screen,
        modern: bool,
        gpu_preview: bool,
    ) {
        let Some(view) = self.ship_view.as_mut() else {
            return;
        };
        screen.draw_shipview(view, scene, modern, gpu_preview);
    }

    /// Take the ship to `place` (none: stay at this port) as a new game would
    /// put it there, keeping everything it carries.
    fn arrive(&mut self, world: &mut World, place: Option<Place>) -> Result<(), String> {
        let start = world
            .nav
            .new_game
            .ok_or("Only in a game begun as a new game.")?;
        let cash = i32::try_from(world.state.credits).unwrap_or(i32::MAX);
        world
            .nav
            .put_at(world.cache, place, start.start_type, world.state.ship, cash)?;
        let (fresh, model) = ffe_rs::boot::new_commander(world.cache, world.nav)?;
        let state = &mut *world.state;
        state.mode = fresh.mode;
        state.position = fresh.position;
        state.velocity = fresh.velocity;
        state.yaw = fresh.yaw;
        state.pitch = fresh.pitch;
        state.axes = fresh.axes;
        state.system_flight = fresh.system_flight;
        state.set_speed = fresh.set_speed;
        state.thrust = fresh.thrust;
        state.gear = fresh.gear;
        state.resume = fresh.resume;
        state.docking_requested = false;
        *world.original = Some(model.with_time_acceleration(world.acceleration));
        self.fly = None;
        self.port_inspection = None;
        self.gta = None;
        Ok(())
    }

    fn goto(&mut self, world: &mut World, typed: &str) -> Result<(String, Effect), String> {
        let list = self
            .list
            .as_ref()
            .ok_or("Still reading the galaxy; try again shortly.")?;
        let names: Vec<String> = list.ports.iter().map(|port| port.name.clone()).collect();
        let at = console::find(&names, typed).or_else(|short| {
            let long: Vec<String> = list
                .ports
                .iter()
                .map(|port| format!("{}, {}", port.name, port.system))
                .collect();
            console::find(&long, typed).map_err(|error| {
                // The longer names say which of two ports is which.
                if short.starts_with("Nothing") || !error.starts_with("Nothing") {
                    error
                } else {
                    short
                }
            })
        })?;
        let port = &list.ports[at];
        let said = format!("At {}, {}.", port.name, port.system);
        let place = port.place;
        self.arrive(world, Some(place))?;
        Ok((said, Effect::Moved))
    }

    fn change_ship(&mut self, world: &mut World, typed: &str) -> Result<(String, Effect), String> {
        let (models, names) = ship_names(world.cache);
        let at = console::find(&names, typed)?;
        let model = models[at];
        let stats = ffe_rs::boot::ship_stats(world.cache, model)?;
        let (drive, integral) = world.nav.hull_drive(world.cache, model);
        let state = &mut *world.state;
        state.ship = model;
        if integral || state.loadout.drive == 0 {
            state.loadout.drive = drive;
        }
        state.install_hull_combat(state.loadout.drive);
        state.hull = [0, 0];
        let shield = state.loadout.shield_max();
        state.shields = [shield, shield];
        state.resume = None;
        if let Some(start) = world.nav.new_game.as_mut() {
            start.ship = model;
            start.bought = true;
        }
        let said = format!("You fly the {}.", names[at]);
        // On a port's pad the new hull is seated afresh.
        if world.nav.on_pad() {
            self.arrive(world, None)?;
            return Ok((said, Effect::Moved));
        }
        if world.original.is_some() {
            *world.original = Some(
                OriginalFlight::from_flight(world.state, Some(&stats))
                    .with_time_acceleration(world.acceleration),
            );
        }
        Ok((said, Effect::None))
    }

    fn give(&mut self, world: &mut World, typed: &str) -> Result<String, String> {
        let (records, mut names) = equipment_names();
        let goods = cargo_names(world.nav);
        // One list, so a whole name wins over part of another.
        let mut cargo = Vec::new();
        for (good, name) in goods.iter().enumerate() {
            if !name.is_empty() && !names.iter().any(|other| other.eq_ignore_ascii_case(name)) {
                names.push(name.clone());
                cargo.push(good);
            }
        }
        let (at, quantity) = console::name_and_quantity(&names, typed)?;
        if let Some(&record) = records.get(at) {
            let given = console::give_equipment(world.state, record, quantity);
            return if given == 0 {
                Err(format!("No room for {}.", names[at]))
            } else {
                Ok(format!("Fitted {given} x {}.", names[at]))
            };
        }
        let good = cargo[at - records.len()];
        if world.state.hold.len() <= good {
            world.state.hold.resize(good + 1, 0);
        }
        let held = &mut world.state.hold[good];
        *held = held.saturating_add(u16::try_from(quantity).unwrap_or(u16::MAX));
        Ok(format!("Loaded {quantity} t of {}.", names[at]))
    }

    /// Carry a typed line out. The console shows what came of it.
    /// The weather mode the console set, once: the game loop puts it on the screen.
    pub fn take_weather(&mut self) -> Option<WeatherOverride> {
        self.pending_weather.take()
    }

    pub fn run(&mut self, line: &str, world: &mut World) -> Effect {
        self.poll(world.nav);
        let outcome = console::parse(line).and_then(|command| {
            let said = |text: String| (text, Effect::None);
            Ok(match command {
                Command::Help => {
                    for (name, what) in console::COMMANDS {
                        self.console.say(format!("{name}: {what}"));
                    }
                    said(String::new())
                }
                Command::NoClip => said(self.noclip(world)),
                Command::PortInspect => said(self.port_inspect(world)),
                Command::PortScale(cm) => {
                    let (_, preview) = self
                        .port_inspection
                        .as_mut()
                        .ok_or("Enter portinspect first.")?;
                    preview.tile_metres = cm as f32 / 100.0;
                    said(format!(
                        "Port concrete tiles: {:.2} m.",
                        preview.tile_metres
                    ))
                }
                Command::PortTexture(name) => said(self.port_texture(&name)?),
                Command::Gta => (self.gta(world)?, Effect::Moved),
                Command::God => {
                    self.god = !self.god;
                    world.state.invulnerable = self.god;
                    said(format!("god {}.", if self.god { "on" } else { "off" }))
                }
                Command::Rich => {
                    world.state.credits = MOST_CREDITS;
                    said("214,748,364 credits, the most the game holds.".to_owned())
                }
                Command::Give(name) => said(self.give(world, &name)?),
                Command::Ship(name) => self.change_ship(world, &name)?,
                Command::ModelViewer => {
                    let opening = self.ship_view.take().is_none();
                    if opening {
                        self.fly = None;
                        self.gta = None;
                        self.port_inspection = None;
                        self.console.open = false;
                        let mut view = ShipView::new(world.ships.clone(), world.art.cloned());
                        view.toggle_listing();
                        self.ship_view = Some(view);
                    }
                    said(if opening {
                        "Model viewer on. PgUp/PgDn browses. V cycles skins. Esc leaves.".to_owned()
                    } else {
                        "Model viewer off.".to_owned()
                    })
                }
                Command::Goto(name) => self.goto(world, &name)?,
                Command::JollyRoger => {
                    let at = position(world.original, world.state);
                    let axes = ship_axes(world.state);
                    let made = world.nav.debug_pirates(world.cache, at, axes);
                    let waiting = if world.nav.landed_view() || world.state.mode != Mode::Flight {
                        " They attack once you are up."
                    } else {
                        ""
                    };
                    said(format!("{made} pirates closing.{waiting}"))
                }
                Command::Weather(mode) => match mode {
                    None => said(format!(
                        "Weather: {}.",
                        WeatherOverride::ALL.map(WeatherOverride::key).join(", ")
                    )),
                    Some(mode) => {
                        // Weather is the air of a world: only inside one.
                        let at = position(world.original, world.state);
                        let on_planet = ground(world.nav, at).is_some_and(|(index, _, height)| {
                            height <= 0.0
                                && matches!(world.nav.bodies[index].kind, Kind::Planet | Kind::Moon)
                        });
                        if on_planet {
                            self.pending_weather = Some(mode);
                            said(format!("Weather: {}.", mode.key()))
                        } else {
                            said(
                                "Weather needs a planet: land or fly into its air first."
                                    .to_owned(),
                            )
                        }
                    }
                },
                Command::Fps(on) => {
                    self.fps_shown = on;
                    said(String::new())
                }
            })
        });
        match outcome {
            Ok((text, effect)) => {
                if !text.is_empty() {
                    self.console.say(text);
                }
                effect
            }
            Err(error) => {
                self.console.say(error);
                Effect::None
            }
        }
    }

    /// The text to lay over the finished frame: the top right line, the status
    /// line and, with the console open, its log and prompt.
    pub fn overlay(&mut self, nav: Option<&Navigator>) -> (String, String, Vec<String>) {
        if !self.enabled {
            return Default::default();
        }
        self.counted += 1;
        let now = Instant::now();
        let since = *self.since.get_or_insert(now);
        let passed = now.duration_since(since).as_secs_f64();
        if passed >= 0.5 {
            self.fps = f64::from(self.counted) / passed;
            self.counted = 0;
            self.since = Some(now);
        }
        let corner = if self.fps_shown {
            format!("{:.0} FPS", self.fps)
        } else {
            String::new()
        };
        let mut status = Vec::new();
        if let Some((minutes, preview)) = &self.port_inspection {
            status.push(format!(
                "PORT INSPECT  {:02}:{:02}  {:.2} m  WHEEL: DAYLIGHT",
                minutes / 60,
                minutes % 60,
                preview.tile_metres
            ));
        } else if self.fly.is_some() {
            status.push("NOCLIP".to_owned());
        }
        if self.gta.is_some() {
            let altitude = nav
                .map(|nav| nav.altitude)
                .filter(|&altitude| altitude != i32::MAX)
                .map_or_else(
                    || "-".to_owned(),
                    |altitude| format!("{} m", altitude.max(0) / 1000),
                );
            status.push(format!("GTA  ALT {altitude}"));
        }
        if self.god {
            status.push("GOD".to_owned());
        }
        let mut lines = Vec::new();
        if self.console.open {
            let first = self.console.log.len().saturating_sub(14);
            lines.extend(self.console.log[first..].iter().cloned());
            lines.push(format!("- {}_", self.console.line));
        }
        (corner, status.join("  "), lines)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn port_inspection_consumes_the_wheel_and_escape() {
        let mut debug = Debug {
            enabled: true,
            fly: Some(FreeCamera::new([0.0; 3], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0])),
            port_inspection: Some((
                23 * 60 + 30,
                PortPreview {
                    tile_metres: 2.0,
                    concrete: None,
                },
            )),
            ..Default::default()
        };
        let mut frame = Frame {
            active: true,
            wheel: Some((0.0, 1.0)),
            ..Default::default()
        };
        assert!(debug.input(&mut frame).is_none());
        assert_eq!(debug.port_inspection.as_ref().unwrap().0, 0);
        assert!(frame.wheel.is_none());
        frame.wheel = Some((1.0, 0.0));
        assert!(debug.input(&mut frame).is_none());
        assert_eq!(debug.port_inspection.as_ref().unwrap().0, 0);

        frame.pressed.push(Key::Escape);
        assert!(debug.input(&mut frame).is_none());
        assert!(debug.port_inspection.is_none() && debug.fly.is_none());
        assert!(frame.pressed.is_empty());
    }
}
