//! The modern console, fitted into the dashboard band rather than added to the flight view.
//! Drawing and picking share the mesh's perspective-correct UV map. Icons follow FFED3D's
//! PreparePanel layout; actions and availability come from the existing console state.

use crate::{art_source::ArtSource, console::Console, display::Rect, ffed3d::Panel};

const SCALE: usize = 4;
const WIDTH: usize = 320 * SCALE;
pub const TOP: usize = 132;
const HEIGHT: usize = (200 - TOP) * SCALE;
const ICON_X: usize = 34;
const ICON_Y: usize = 595;
const ICON_STEP: usize = 52;
const ICON_HEIGHT: usize = 51;
const ICON_WIDTH: usize = 773;

#[derive(Clone)]
pub struct Dashboard {
    pub console: Console,
    /// First logical row the dashboard may cover on this screen.
    pub top: usize,
    pub speeds: Vec<String>,
    pub altitude: Vec<String>,
    pub clock: String,
    pub messages: Vec<String>,
    pub scanner: Vec<(crate::scanner::Mark, u32)>,
    pub sprites: Vec<InterfaceSprite>,
    /// The energy and heat bars' lit steps (0..=11), for the glass dashboard.
    pub gauges: [i32; 3],
    /// The Combat Targeting Computer's port-only button is up (it takes the escape
    /// capsule's slot) and whether its list is open, for the glass dashboard.
    pub npc_button: bool,
    pub npc_list_open: bool,
    /// Radar contacts and the selected target, for the glass dashboard.
    pub glass: Option<crate::glass_dash::Data>,
    /// The original's F5 page for this ship (missiles and fitted systems), whether it is
    /// docked or landed, and the set and actual speeds, for the glass dashboard.
    pub ship_page: Console,
    pub docked: bool,
    pub speed_set: Option<String>,
    pub speed_act: String,
    /// The Modern Escape menu, when it replaces the console for this frame.
    pub menu: Option<crate::glass_dash::menu::Menu>,
}

impl Dashboard {
    /// A dashboard whose whole frame is the Modern Escape menu.
    pub fn menu(menu: crate::glass_dash::menu::Menu) -> Self {
        Self {
            console: Console::new(),
            top: 0,
            speeds: Vec::new(),
            altitude: Vec::new(),
            clock: String::new(),
            messages: Vec::new(),
            scanner: Vec::new(),
            sprites: Vec::new(),
            gauges: [0; 3],
            npc_button: false,
            npc_list_open: false,
            glass: None,
            ship_page: Console::new(),
            docked: false,
            speed_set: None,
            speed_act: String::new(),
            menu: Some(menu),
        }
    }
}

#[derive(Clone)]
pub struct InterfaceSprite {
    pub bitmap: u16,
    pub bounds: [i32; 4],
    pub clip_top: i32,
}

#[derive(Clone)]
struct Picture {
    width: usize,
    height: usize,
    rgba: Vec<u8>,
}

impl Picture {
    fn read(sources: &[&ArtSource], name: &str) -> Result<Self, String> {
        let path = format!("Textures/panelicons/{name}.png");
        Self::read_path(sources, &path)
    }

    fn read_path(sources: &[&ArtSource], path: &str) -> Result<Self, String> {
        let bytes = sources
            .iter()
            .find_map(|source| source.read(path))
            .ok_or_else(|| format!("missing {path}"))?;
        let (width, height, rgba) = crate::ffed3d::decode_png(&bytes)?;
        if width == 0 || height == 0 {
            return Err(format!("empty {path}"));
        }
        Ok(Self {
            width: width as usize,
            height: height as usize,
            rgba,
        })
    }

    fn at(&self, x: usize, y: usize) -> [u8; 4] {
        let at = (y.min(self.height - 1) * self.width + x.min(self.width - 1)) * 4;
        self.rgba[at..at + 4].try_into().unwrap()
    }

    fn sample(&self, uv: [f32; 2]) -> [u8; 4] {
        let x = (uv[0] * self.width as f32 - 0.5).clamp(0.0, (self.width - 1) as f32);
        let y = (uv[1] * self.height as f32 - 0.5).clamp(0.0, (self.height - 1) as f32);
        let (ix, iy) = (x.floor() as usize, y.floor() as usize);
        let (fx, fy) = (x - ix as f32, y - iy as f32);
        let samples = [
            (self.at(ix, iy), (1.0 - fx) * (1.0 - fy)),
            (self.at(ix + 1, iy), fx * (1.0 - fy)),
            (self.at(ix, iy + 1), (1.0 - fx) * fy),
            (self.at(ix + 1, iy + 1), fx * fy),
        ];
        let alpha: f32 = samples.iter().map(|(p, w)| f32::from(p[3]) * w).sum();
        if alpha <= 0.0 {
            return [0; 4];
        }
        let rgb: [u8; 3] = std::array::from_fn(|c| {
            (samples
                .iter()
                .map(|(p, w)| f32::from(p[c]) * f32::from(p[3]) * w)
                .sum::<f32>()
                / alpha)
                .round() as u8
        });
        [rgb[0], rgb[1], rgb[2], alpha.round() as u8]
    }
}

fn over(background: [u8; 4], foreground: [u8; 4]) -> [u8; 4] {
    let a = u32::from(foreground[3]);
    let old_a = u32::from(background[3]) * (255 - a) / 255;
    let alpha = a + old_a;
    if alpha == 0 {
        return [0; 4];
    }
    let rgb: [u8; 3] = std::array::from_fn(|c| {
        ((u32::from(foreground[c]) * a + u32::from(background[c]) * old_a) / alpha) as u8
    });
    [rgb[0], rgb[1], rgb[2], alpha as u8]
}

pub struct ModernPanel {
    /// Original-resolution images; atlas coordinates are normalized, never pixel-cropped.
    base: Picture,
    icons: [Picture; 4],
    blank: Picture,
    /// Atlas coordinates at each dashboard subpixel; None is a mesh hole.
    uv: Vec<Option<[f32; 2]>>,
    insets: [Option<Picture>; 2],
    battle: bool,
    state: Option<Console>,
    fallback: bool,
    sprites: std::collections::BTreeMap<u16, Picture>,
    shade: Vec<[f32; 4]>,
    surface: Vec<Option<Surface>>,
    shine: Vec<f32>,
    baked: std::cell::RefCell<Option<Vec<[u8; 4]>>>,
    /// The glass dashboard (`enhancement.glass_dashboard`) replaces this panel's art.
    glass: bool,
    glass_cache: std::cell::RefCell<Option<crate::glass_dash::Cache>>,
    /// The owner's repainted glass console and keys.
    glass_art: crate::glass_dash::Art,
    /// Where the glass dashboard was last drawn, which picking follows.
    glass_rect: std::cell::Cell<Rect>,
    glass_extra: std::cell::Cell<crate::glass_dash::Extra>,
    glass_state: GlassState,
}

/// Presentation state for the cockpit controls and their animations.
struct GlassState {
    epoch: std::time::Instant,
    /// A ship-bay click waiting for the game to take it.
    action: std::cell::Cell<Option<u8>>,
    /// The mouse took hold of the lever, and where it has dragged it to.
    gripped: std::cell::Cell<bool>,
    lever: std::cell::Cell<Option<f32>>,
    /// Where the lever's handle is drawn, and when it was last moved there.
    handle: std::cell::Cell<f32>,
    handle_at: std::cell::Cell<Option<std::time::Instant>>,
}

impl Default for GlassState {
    fn default() -> Self {
        Self {
            epoch: std::time::Instant::now(),
            action: Default::default(),
            gripped: Default::default(),
            lever: Default::default(),
            handle: Default::default(),
            handle_at: Default::default(),
        }
    }
}

impl GlassState {
    /// Move the drawn handle towards where it belongs at `now`: under the mouse while it is
    /// held, else wherever the speed keys (`thrust`: +1, -1 or 0) push it.
    fn move_handle(&self, thrust: i8, now: std::time::Instant) -> f32 {
        let (target, lag) = match self.lever.get() {
            Some(at) => (at, HELD_LAG),
            None => (f32::from(thrust.signum()), KEY_LAG),
        };
        let seconds = self
            .handle_at
            .replace(Some(now))
            .map_or(0.0, |at| now.saturating_duration_since(at).as_secs_f32());
        let mut next = target + (self.handle.get() - target) * (-seconds / lag).exp();
        if (next - target).abs() < 0.005 {
            next = target;
        }
        self.handle.set(next);
        next
    }

    fn live(&self, thrust: i8) -> crate::glass_dash::Live {
        let now = std::time::Instant::now();
        crate::glass_dash::Live {
            seconds: now.duration_since(self.epoch).as_secs_f32(),
            lever: self.move_handle(thrust, now),
        }
    }
}

/// How far the lever's handle trails (the time to close about two thirds of the gap, in
/// seconds): barely under the mouse, a little more when a key throws it or it springs back.
const HELD_LAG: f32 = 0.025;
const KEY_LAG: f32 = 0.07;

#[derive(Clone, Copy)]
struct Surface {
    position: [f32; 3],
    normal: [f32; 3],
    colour: [f32; 4],
}

struct Raster {
    uv: Vec<Option<[f32; 2]>>,
    shade: Vec<[f32; 4]>,
    surface: Vec<Option<Surface>>,
}

// w32video.cpp's panel point lights, in original view units (DIVIDER=10000).
const LIGHTS: [[f32; 3]; 15] = [
    [-13500.0, -9400.0, 39100.0],
    [-11800.0, -9500.0, 40800.0],
    [-10100.0, -9400.0, 42500.0],
    [-8600.0, -9400.0, 43500.0],
    [-6400.0, -9800.0, 44400.0],
    [-4200.0, -9900.0, 44500.0],
    [-1200.0, -10100.0, 44500.0],
    [1900.0, -9600.0, 44500.0],
    [4100.0, -9700.0, 43600.0],
    [6000.0, -9300.0, 42400.0],
    [8400.0, -9300.0, 41000.0],
    [10700.0, -9400.0, 39600.0],
    [14000.0, -9600.0, 38300.0],
    [18500.0, -9600.0, 37700.0],
    [22500.0, -9400.0, 36800.0],
];

/// The legacy action position corresponding to each modern row slot. Keeping the existing
/// dispatcher also keeps status pages, map actions, equipment gates and keyboard behaviour.
const ACTION_POINTS: [(i32, i32); 15] = [
    (68, 181),
    (81, 174),
    (102, 174),
    (118, 172),
    (136, 172),
    (153, 172),
    (173, 172),
    (192, 172),
    (209, 174),
    (222, 176),
    (235, 178),
    (248, 183),
    (272, 186),
    (287, 187),
    (307, 187),
];

fn row(console: &Console) -> (usize, [usize; 15]) {
    let (page, last) = if console.is_visible(0x24) {
        (2, 0x24)
    } else if console.is_visible(0x36) || console.buttons[0x0b].cur != 0 {
        (3, 0x36)
    } else if console.is_visible(0x0a) {
        (1, 0x0a)
    } else {
        (0, 0x19)
    };
    let mut ids = [0; 15];
    ids[..4].copy_from_slice(&[0x0e, 0x0d, 0x0c, 0x0b]);
    for (slot, id) in ids[4..].iter_mut().enumerate() {
        *id = last - slot;
    }
    (page, ids)
}

impl ModernPanel {
    pub fn fallback() -> Self {
        let base = Picture {
            width: 1024,
            height: 1024,
            rgba: [20, 35, 45, 255].repeat(1024 * 1024),
        };
        let mut uv = vec![None; WIDTH * HEIGHT];
        for y in 162 * SCALE..178 * SCALE {
            for x in 64 * SCALE..WIDTH {
                uv[(y - TOP * SCALE) * WIDTH + x] = Some([
                    (ICON_X as f32 + (x as f32 / SCALE as f32 - 64.0) * ICON_WIDTH as f32 / 256.0)
                        / 1024.0,
                    (ICON_Y as f32 + (y as f32 / SCALE as f32 - 162.0) * ICON_HEIGHT as f32 / 16.0)
                        / 1024.0,
                ]);
            }
        }
        let icon = Picture {
            width: 1,
            height: 1,
            rgba: vec![42, 69, 86, 255],
        };
        Self {
            insets: [None, None],
            battle: false,
            base,
            icons: std::array::from_fn(|_| icon.clone()),
            blank: Picture {
                width: 1,
                height: 1,
                rgba: vec![15, 26, 34, 255],
            },
            uv,
            state: None,
            fallback: true,
            sprites: Default::default(),
            shade: vec![[1.0; 4]; WIDTH * HEIGHT],
            surface: Vec::new(),
            shine: vec![0.0; WIDTH * HEIGHT],
            baked: Default::default(),
            glass: false,
            glass_cache: Default::default(),
            glass_art: Default::default(),
            glass_rect: Default::default(),
            glass_extra: Default::default(),
            glass_state: Default::default(),
        }
    }

    pub fn uses_imported_art(&self) -> bool {
        !self.fallback
    }

    pub fn load(panel: &Panel, sources: &[&ArtSource]) -> Result<Self, String> {
        let base = Picture::read(sources, "panel")?;
        let icons = [
            Picture::read(sources, "icons0")?,
            Picture::read(sources, "icons1")?,
            Picture::read(sources, "icons2")?,
            Picture::read(sources, "icons3")?,
        ];
        let blank = Picture::read(sources, "voidbutton")?;
        let insets = [
            Picture::read(sources, "navigatepanel").ok(),
            Picture::read(sources, "battlepanel").ok(),
        ];
        for (name, picture) in ["navigatepanel", "battlepanel"].iter().zip(&insets) {
            if let Some(picture) = picture {
                let path = format!("Textures/panelicons/{name}.png");
                if let Some(source) = sources.iter().find(|source| source.exists(&path)) {
                    eprintln!(
                        "Modern panel: {}x{} {}",
                        picture.width,
                        picture.height,
                        source.describe(&path)
                    );
                }
            }
        }
        let Raster { uv, shade, surface } = rasterize(panel);
        Ok(Self {
            insets,
            battle: false,
            base,
            icons,
            blank,
            uv,
            shade,
            surface,
            shine: vec![0.0; WIDTH * HEIGHT],
            baked: Default::default(),
            glass: false,
            glass_cache: Default::default(),
            glass_art: crate::glass_dash::Art::load(sources),
            glass_rect: Default::default(),
            glass_extra: Default::default(),
            glass_state: Default::default(),
            state: None,
            fallback: false,
            sprites: (212..=346)
                .filter_map(|id| {
                    Picture::read_path(sources, &format!("Textures/tex{id}.png"))
                        .ok()
                        .map(|picture| (id, picture))
                })
                .collect(),
        })
    }

    pub fn update(&mut self, console: &Console) {
        if self.state.as_ref() == Some(console) {
            return;
        }
        let (page, ids) = row(console);
        if page == 0 {
            self.battle = console.buttons[ids[4]].visible && console.buttons[ids[4]].cur != 0;
        }
        let lights: Vec<_> = ids
            .iter()
            .enumerate()
            .filter(|(_, id)| {
                let button = &console.buttons[**id];
                button.visible && button.cur != 0
            })
            .map(|(slot, _)| LIGHTS[slot])
            .collect();
        for ((sample, shade), shine) in self
            .surface
            .iter()
            .zip(&mut self.shade)
            .zip(&mut self.shine)
        {
            if let Some(sample) = sample {
                *shade = sample.colour;
                let light = lights
                    .iter()
                    .map(|light| panel_light(*sample, *light))
                    .fold([0.0, 0.0], |a, b| [a[0] + b[0], a[1] + b[1]]);
                shade[1] = (shade[1] * (1.0 + light[0])).min(1.0);
                *shine = light[1].min(1.0);
            }
        }
        self.state = Some(console.clone());
        *self.baked.get_mut() = None;
        *self.glass_cache.get_mut() = None;
    }

    /// Draw the glass dashboard instead of FFED3D's console.
    /// Read the glass dashboard's pictures, for a panel made without FFED3D's art.
    pub fn load_glass_art(&mut self, sources: &[&ArtSource]) {
        self.glass_art = crate::glass_dash::Art::load(sources);
        *self.glass_cache.get_mut() = None;
    }

    pub fn set_glass(&mut self, on: bool) {
        if self.glass != on {
            self.glass = on;
            *self.glass_cache.get_mut() = None;
        }
    }

    // Only the Windows presenter asks.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub(crate) fn uses_glass(&self) -> bool {
        self.glass
    }

    /// FFED3D's 1024-square layout is a coordinate system, not a required
    /// image resolution. Sample each original sheet over its entire UV rectangle.
    fn colour_at(&self, uv: [f32; 2]) -> [u8; 4] {
        let mut colour = self.base.sample(uv);
        let (x, y) = (uv[0] * 1024.0, uv[1] * 1024.0);
        if (73.0..585.0).contains(&x) && (239.0..495.0).contains(&y) {
            if let Some(inset) = &self.insets[usize::from(self.battle)] {
                colour = over(
                    colour,
                    inset.sample([(x - 73.0) / 512.0, (y - 239.0) / 256.0]),
                );
            }
        }
        if (ICON_X as f32..(ICON_X + ICON_WIDTH) as f32).contains(&x)
            && (ICON_Y as f32..(ICON_Y + ICON_HEIGHT) as f32).contains(&y)
        {
            if let Some(console) = &self.state {
                let (page, ids) = row(console);
                let dx = x - ICON_X as f32;
                let dy = y - ICON_Y as f32;
                let button = &console.buttons[ids[(dx / ICON_STEP as f32) as usize]];
                let mut icon = self.icons[page].sample([dx / 1024.0, dy / 64.0]);
                // VoidButton copies the first 50x50 of a 64x64 sheet, after
                // the icon row. These are virtual coordinates at any scale.
                let cell_x = dx % ICON_STEP as f32;
                if !button.visible && cell_x < 50.0 && dy < 50.0 {
                    icon = over(icon, self.blank.sample([cell_x / 64.0, dy / 64.0]));
                }
                if self.fallback && button.visible && button.cur != 0 {
                    icon[0] = (u16::from(icon[0]) * 2 / 3) as u8;
                    icon[1] = icon[1].saturating_add(65);
                    icon[2] = (u16::from(icon[2]) * 2 / 3) as u8;
                }
                colour = over(colour, icon);
            }
        }
        colour
    }

    /// The glass ship bay's click since the last call: an action of the original's F5 page.
    pub fn take_glass_action(&self) -> Option<u8> {
        self.glass_state.action.take()
    }

    /// The thrust lever with the mouse button `held` at logical row `y`: +1 speed up, -1 slow
    /// down, 0 in the middle or once let go. Only a press that began on the lever moves it.
    pub fn glass_lever(&self, y: Option<f32>, held: bool) -> i8 {
        let state = &self.glass_state;
        if !(self.glass && held && state.gripped.get()) {
            state.gripped.set(false);
            state.lever.set(None);
            return 0;
        }
        if let Some(y) = y {
            let at = crate::glass_dash::lever_at(self.glass_rect.get(), y);
            state.lever.set(Some(at));
        }
        match state.lever.get() {
            Some(at) if at > 0.25 => 1,
            Some(at) if at < -0.25 => -1,
            _ => 0,
        }
    }

    /// Buttons and picking share the uncompressed camera projection.
    pub fn logical_point(&self, x: i32, y: i32, top: usize) -> Option<(i32, i32)> {
        if !(0..320).contains(&x) || !(0..200).contains(&y) {
            return None;
        }
        if self.glass {
            let console = self.state.as_ref()?;
            return match crate::glass_dash::pick(
                console,
                self.glass_extra.get(),
                self.glass_rect.get(),
                x,
                y,
            ) {
                crate::glass_dash::Pick::View => Some((x, y)),
                crate::glass_dash::Pick::Action { point } => Some(point),
                crate::glass_dash::Pick::Ship(action) => {
                    self.glass_state.action.set(Some(action));
                    None
                }
                crate::glass_dash::Pick::Lever => {
                    self.glass_state.gripped.set(true);
                    None
                }
                crate::glass_dash::Pick::Dead => None,
            };
        }
        if y < top.max(TOP) as i32 {
            return Some((x, y));
        }
        // FFED3D retains the small ship-diagram and lever hot areas. Their
        // replacement sprites use these same logical coordinates.
        if x < 58
            && (crate::console::systems_click(x, y).is_some()
                || matches!(
                    crate::console::click(x, y),
                    Some(
                        crate::console::Click::Pause
                            | crate::console::Click::Acceleration(_)
                            | crate::console::Click::Target
                    )
                ))
        {
            return Some((x, y));
        }
        let uv = self.uv
            [((y as usize - TOP) * SCALE + SCALE / 2) * WIDTH + x as usize * SCALE + SCALE / 2]?;
        let (u, v) = (uv[0] * 1024.0, uv[1] * 1024.0);
        if !(ICON_X as f32..(ICON_X + ICON_WIDTH) as f32).contains(&u)
            || !(ICON_Y as f32..(ICON_Y + ICON_HEIGHT) as f32).contains(&v)
        {
            return None;
        }
        let slot = (u as usize - ICON_X) / ICON_STEP;
        let (_, ids) = row(self.state.as_ref()?);
        self.state
            .as_ref()?
            .is_visible(ids[slot])
            .then_some(ACTION_POINTS[slot])
    }

    /// Only modern artwork and semantic game data are drawn here. No classic bitmap,
    /// scanner image, lamp, button or framebuffer crop enters this pass.
    pub fn draw(
        &self,
        target: &mut [u32],
        width: usize,
        rect: Rect,
        dashboard: &Dashboard,
        modern: &mut crate::modern::ModernRenderer,
    ) {
        self.draw_panel(target, width, rect, dashboard, modern, false);
    }

    pub(crate) fn draw_panel(
        &self,
        target: &mut [u32],
        width: usize,
        rect: Rect,
        dashboard: &Dashboard,
        modern: &mut crate::modern::ModernRenderer,
        layer: bool,
    ) {
        if rect.width == 0 || rect.height == 0 {
            return;
        }
        if let Some(menu) = &dashboard.menu {
            crate::glass_dash::menu::draw(target, width, rect, menu, layer);
            return;
        }
        if self.glass {
            self.glass_rect.set(rect);
            self.glass_extra
                .set(crate::glass_dash::Extra::of(dashboard));
            crate::glass_dash::draw(
                &self.glass_cache,
                target,
                width,
                rect,
                dashboard,
                layer,
                self.glass_state
                    .live(dashboard.glass.as_ref().map_or(0, |data| data.thrust)),
                &self.glass_art,
            );
            return;
        }
        let mut cache = self.baked.borrow_mut();
        let baked = cache.get_or_insert_with(|| {
            self.uv
                .iter()
                .enumerate()
                .map(|(at, uv)| {
                    let Some(uv) = *uv else { return [0; 4] };
                    let mut colour = self.colour_at(uv);
                    for (channel, tint) in colour.iter_mut().zip(self.shade[at]) {
                        *channel = (f32::from(*channel) * tint.clamp(0.0, 1.0)) as u8;
                    }
                    colour[1] = colour[1].saturating_add((self.shine[at] * 255.0) as u8);
                    colour
                })
                .collect()
        });
        let first = rect.height * TOP / 200;
        let opaque = if layer { 0xff00_0000 } else { 0 };
        let columns: Vec<_> = (0..rect.width).map(|dx| dx * WIDTH / rect.width).collect();
        let panel_start = rect.height * dashboard.top / 200;
        let clear_start = rect.height * 158 / 200;
        for dy in panel_start..rect.height {
            let row = (rect.y + dy) * width + rect.x;
            let uy = ((dy - first) * HEIGHT / (rect.height - first)).min(HEIGHT - 1);
            for (pixel, &ux) in target[row..row + rect.width].iter_mut().zip(&columns) {
                // Mesh gaps above the original console still show the world. Below it,
                // clear every pixel, so none of the old dashboard can ever show through.
                if dy >= clear_start {
                    *pixel = 0x0b1118 | opaque;
                }
                let [r, g, b, a] = baked[uy * WIDTH + ux];
                if a != 0 {
                    let rgb = (u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b);
                    *pixel = if a == 255 {
                        rgb | opaque
                    } else if layer {
                        crate::display::layer_mix(*pixel, rgb, u32::from(a) * 65536 / 255, true)
                    } else {
                        let old = *pixel;
                        let [r, g, b, _] = over(
                            [(old >> 16) as u8, (old >> 8) as u8, old as u8, 255],
                            [r, g, b, a],
                        );
                        (u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b)
                    };
                }
            }
        }
        let mut canvas = Canvas {
            target,
            width,
            rect,
            layer,
        };
        let mut labels: Vec<(i32, i32, String, u32)> = Vec::new();
        if self.fallback {
            let (_, ids) = row(&dashboard.console);
            for (slot, label) in [
                "F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11", "F12", "NAV",
                "TXT", "JMP",
            ]
            .iter()
            .enumerate()
            {
                if dashboard.console.is_visible(ids[slot]) {
                    labels.push((65 + slot as i32 * 17, 166, label.to_string(), 0xb5dce7));
                }
            }
        }
        // Match C_BlitClipInternal: draw FFED3D's replacement interface sprites,
        // in F272 order, using the original placement metadata but none of its art.
        for sprite in &dashboard.sprites {
            if let Some(picture) = self.sprites.get(&sprite.bitmap) {
                canvas.sprite(picture, sprite, dashboard.top);
            }
        }
        // F275 contacts stay in the original scanner coordinates over tex254..261.
        for (mark, colour) in &dashboard.scanner {
            let stalk = (mark.y - mark.stalk).clamp(158, 198);
            canvas.line((mark.x, mark.y), (mark.x, stalk), *colour);
            canvas.box_fill(mark.x - 1, stalk, 3, 1, *colour);
        }
        // F272's header and log are text over the panel, with no added window.
        labels.push((196, 159, dashboard.clock.clone(), 0x00ff00));
        for (line, text) in dashboard.messages.iter().take(4).enumerate() {
            labels.push((196, 167 + line as i32 * 8, text.clone(), 0xe5e5e5));
        }
        for (line, text) in dashboard.speeds.iter().enumerate() {
            labels.push((
                2,
                139 + line as i32 * 9,
                text.replace("km{", "km/h").replace("km|", "km/s"),
                0xe5e5e5,
            ));
        }
        for (line, text) in dashboard.altitude.iter().enumerate() {
            labels.push((266, 139 + line as i32 * 9, text.clone(), 0xe5e5e5));
        }
        for (x, y, label, colour) in labels {
            if y < dashboard.top as i32 {
                continue;
            }
            modern.overlay_text(&label, (x, y), colour, canvas.target, width, rect, layer);
        }
    }
}

struct Canvas<'a> {
    target: &'a mut [u32],
    width: usize,
    rect: Rect,
    layer: bool,
}
impl Canvas<'_> {
    fn box_fill(&mut self, x: i32, y: i32, w: i32, h: i32, colour: u32) {
        let colour = colour | if self.layer { 0xff00_0000 } else { 0 };
        let x0 = (x.max(0) as usize * self.rect.width / 320).min(self.rect.width);
        let y0 = (y.max(0) as usize * self.rect.height / 200).min(self.rect.height);
        let x1 = ((x + w).max(0) as usize * self.rect.width / 320).min(self.rect.width);
        let y1 = ((y + h).max(0) as usize * self.rect.height / 200).min(self.rect.height);
        for row in y0..y1 {
            self.target[(self.rect.y + row) * self.width + self.rect.x + x0
                ..(self.rect.y + row) * self.width + self.rect.x + x1]
                .fill(colour);
        }
    }
    fn line(&mut self, a: (i32, i32), b: (i32, i32), colour: u32) {
        self.line_f((a.0 as f32, a.1 as f32), (b.0 as f32, b.1 as f32), colour);
    }
    fn line_f(&mut self, a: (f32, f32), b: (f32, f32), colour: u32) {
        let colour = colour | if self.layer { 0xff00_0000 } else { 0 };
        let steps = (((a.0 - b.0).abs().max((a.1 - b.1).abs()) * 8.0) as i32).max(1);
        let scale = (self.rect.width / 640).max(1);
        for step in 0..=steps {
            let t = step as f32 / steps as f32;
            let x = (a.0 + (b.0 - a.0) * t) * self.rect.width as f32 / 320.0;
            let y = (a.1 + (b.1 - a.1) * t) * self.rect.height as f32 / 200.0;
            if x < 0.0 || y < 0.0 {
                continue;
            }
            for dy in 0..scale {
                for dx in 0..scale {
                    let (x, y) = (x as usize + dx, y as usize + dy);
                    if x < self.rect.width && y < self.rect.height {
                        self.target[(self.rect.y + y) * self.width + self.rect.x + x] = colour;
                    }
                }
            }
        }
    }
    fn sprite(&mut self, picture: &Picture, sprite: &InterfaceSprite, top: usize) {
        let [x, y, w, h] = sprite.bounds;
        if w <= 0 || h <= 0 {
            return;
        }
        let x0 = (x.max(0) as usize * self.rect.width / 320).min(self.rect.width);
        let x1 = ((x + w).max(0) as usize * self.rect.width / 320).min(self.rect.width);
        let y0 = (y.max(sprite.clip_top).max(top as i32) as usize * self.rect.height / 200)
            .min(self.rect.height);
        let y1 = ((y + h).max(0) as usize * self.rect.height / 200).min(self.rect.height);
        for dy in y0..y1 {
            for dx in x0..x1 {
                let u = ((dx as f32 + 0.5) * 320.0 / self.rect.width as f32 - x as f32) / w as f32;
                let v = ((dy as f32 + 0.5) * 200.0 / self.rect.height as f32 - y as f32) / h as f32;
                let rgba = picture.at(
                    (u * picture.width as f32) as usize,
                    (v * picture.height as f32) as usize,
                );
                if rgba[3] == 0 {
                    continue;
                }
                let at = (self.rect.y + dy) * self.width + self.rect.x + dx;
                let old = self.target[at];
                let a = u32::from(rgba[3]);
                let rgb = [16, 8, 0].map(|shift| (old >> shift) & 255);
                let channels: [u32; 3] =
                    std::array::from_fn(|i| (u32::from(rgba[i]) * a + rgb[i] * (255 - a)) / 255);
                self.target[at] = (channels[0] << 16)
                    | (channels[1] << 8)
                    | channels[2]
                    | if self.layer {
                        crate::display::layer_alpha(old, a * 65536 / 255)
                    } else {
                        0
                    };
            }
        }
    }
}

/// FFED3D doPerspectiveNear: 35-degree vertical FOV, aspect 2, ViewPort(false).
/// The cockpit is projected over the full 320x200 viewport, not the 320x158 world.
fn project_panel(p: [f32; 3]) -> [f32; 2] {
    let cot = 1.0 / (35.0_f32.to_radians() * 0.5).tan();
    [
        160.0 + 80.0 * cot * p[0] / p[2],
        100.0 - 100.0 * cot * p[1] / p[2],
    ]
}

fn rasterize(panel: &Panel) -> Raster {
    let mut uv = vec![None; WIDTH * HEIGHT];
    let mut shade = vec![[1.0; 4]; WIDTH * HEIGHT];
    let mut surface = vec![None; WIDTH * HEIGHT];
    let mut depth = vec![f32::INFINITY; WIDTH * HEIGHT];
    for face in &panel.faces {
        if face.positions.iter().any(|p| p[2] <= 0.0) {
            continue;
        }
        let points = face.positions.map(|p| {
            [
                project_panel(p)[0] * SCALE as f32,
                (project_panel(p)[1] - TOP as f32) * SCALE as f32,
            ]
        });
        let min = [0, 1].map(|axis| {
            points
                .iter()
                .map(|p| p[axis])
                .fold(f32::INFINITY, f32::min)
                .floor()
                .max(0.0) as usize
        });
        let max = [0, 1].map(|axis| {
            points
                .iter()
                .map(|p| p[axis])
                .fold(f32::NEG_INFINITY, f32::max)
                .ceil()
                .max(0.0) as usize
        });
        for y in min[1]..max[1].min(HEIGHT) {
            for x in min[0]..max[0].min(WIDTH) {
                let Some(weights) = barycentric(points, [x as f32 + 0.5, y as f32 + 0.5]) else {
                    continue;
                };
                let perspective = [0, 1, 2].map(|i| weights[i] / face.positions[i][2]);
                let sum: f32 = perspective.iter().sum();
                let z = 1.0 / sum;
                let at = y * WIDTH + x;
                if z < depth[at] {
                    depth[at] = z;
                    shade[at] = face.colour;
                    surface[at] = Some(Surface {
                        position: [0, 1, 2].map(|axis| {
                            (0..3)
                                .map(|i| perspective[i] * face.positions[i][axis])
                                .sum::<f32>()
                                / sum
                        }),
                        normal: [0, 1, 2].map(|axis| {
                            (0..3)
                                .map(|i| perspective[i] * face.normals[i][axis])
                                .sum::<f32>()
                                / sum
                        }),
                        colour: face.colour,
                    });
                    uv[at] = Some([0, 1].map(|axis| {
                        (0..3)
                            .map(|i| perspective[i] * face.uvs[i][axis])
                            .sum::<f32>()
                            / sum
                    }));
                }
            }
        }
    }
    Raster { uv, shade, surface }
}

fn panel_light(sample: Surface, light: [f32; 3]) -> [f32; 2] {
    let to_light = [0, 1, 2].map(|i| light[i] - sample.position[i]);
    let squared: f32 = to_light.iter().map(|v| v * v).sum();
    if squared > 1800.0 * 1800.0 || squared < 1e-6 {
        return [0.0; 2];
    }
    let normalize = |v: [f32; 3]| {
        let length = v.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-10);
        v.map(|v| v / length)
    };
    let normal = normalize(sample.normal);
    let direction = normalize(to_light);
    let diffuse: f32 = (0..3)
        .map(|i| normal[i] * direction[i])
        .sum::<f32>()
        .max(0.0);
    if diffuse == 0.0 {
        return [0.0; 2];
    }
    let view = normalize(sample.position.map(|v| -v));
    let half = normalize([0, 1, 2].map(|i| direction[i] + view[i]));
    let specular = (0..3)
        .map(|i| normal[i] * half[i])
        .sum::<f32>()
        .max(0.0)
        .powi(30)
        * 0.774597;
    [diffuse, specular]
}

fn barycentric(p: [[f32; 2]; 3], q: [f32; 2]) -> Option<[f32; 3]> {
    let det = (p[1][1] - p[2][1]) * (p[0][0] - p[2][0]) + (p[2][0] - p[1][0]) * (p[0][1] - p[2][1]);
    if det.abs() < 1e-6 {
        return None;
    }
    let a = ((p[1][1] - p[2][1]) * (q[0] - p[2][0]) + (p[2][0] - p[1][0]) * (q[1] - p[2][1])) / det;
    let b = ((p[2][1] - p[0][1]) * (q[0] - p[2][0]) + (p[0][0] - p[2][0]) * (q[1] - p[2][1])) / det;
    let c = 1.0 - a - b;
    (a >= -1e-5 && b >= -1e-5 && c >= -1e-5).then_some([a, b, c])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        camera::ViewMode,
        console::{self, Click, ConsoleState, ShipSystems},
    };

    #[test]
    fn panel_projection_uses_ffed3ds_full_viewport_and_35_degree_fov() {
        assert_eq!(project_panel([0.0, 0.0, 10000.0]), [160.0, 100.0]);
        let p = project_panel([10000.0, -10000.0, 40000.0]);
        assert!((p[0] - 223.4319).abs() < 0.001);
        assert!((p[1] - 179.2899).abs() < 0.001);
    }

    #[test]
    fn button_lights_use_the_sources_range_and_surface_normals() {
        let sample = Surface {
            position: [0.0, 0.0, 40000.0],
            normal: [0.0, 0.0, -1.0],
            colour: [0.588235; 4],
        };
        assert_eq!(panel_light(sample, [0.0, 0.0, 39000.0]), [1.0, 0.774597]);
        assert_eq!(panel_light(sample, [0.0, 0.0, 37000.0]), [0.0; 2]);
        assert_eq!(panel_light(sample, [0.0, 0.0, 41000.0]), [0.0; 2]);
    }

    fn picture(colour: [u8; 4]) -> Picture {
        Picture {
            width: 1,
            height: 1,
            rgba: colour.to_vec(),
        }
    }

    fn png(width: u32, height: u32, pixel: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
        let mut bytes = Vec::new();
        let mut encoder = png::Encoder::new(&mut bytes, width, height);
        encoder.set_color(png::ColorType::Rgba);
        let mut writer = encoder.write_header().unwrap();
        let mut pixels = Vec::with_capacity(width as usize * height as usize * 4);
        for y in 0..height {
            for x in 0..width {
                pixels.extend_from_slice(&pixel(x, y));
            }
        }
        writer.write_image_data(&pixels).unwrap();
        drop(writer);
        bytes
    }

    #[test]
    fn upscaled_navigation_and_battle_overrides_use_the_entire_native_image_in_folder_and_pack() {
        use std::{collections::BTreeMap, sync::Arc};
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("Textures/panelicons");
        std::fs::create_dir_all(&folder).unwrap();
        let navigate = png(1536, 768, |x, y| {
            if x == 1400 && y == 700 {
                return [250, 10, 240, 255];
            }
            [
                [255, 0, 0, 255],
                [0, 255, 0, 255],
                [0, 0, 255, 255],
                [255, 255, 0, 255],
            ][usize::from(x >= 768) + 2 * usize::from(y >= 384)]
        });
        let battle = png(1024, 512, |_, _| [40, 80, 160, 255]);
        std::fs::write(folder.join("navigatepanel.png"), &navigate).unwrap();
        std::fs::write(folder.join("battlepanel.png"), &battle).unwrap();
        let packed = ArtSource::Pack {
            path: dir.path().join("asset.bin"),
            files: Arc::new(BTreeMap::from([
                ("textures/panelicons/navigatepanel.png".to_owned(), navigate),
                ("textures/panelicons/battlepanel.png".to_owned(), battle),
            ])),
        };
        let mut defaults = BTreeMap::new();
        for name in [
            "panel",
            "icons0",
            "icons1",
            "icons2",
            "icons3",
            "voidbutton",
            "navigatepanel",
            "battlepanel",
        ] {
            defaults.insert(
                format!("textures/panelicons/{name}.png"),
                png(1, 1, |_, _| [0, 0, 0, 255]),
            );
        }
        let fallback = ArtSource::Pack {
            path: dir.path().join("ffed3d.bin"),
            files: Arc::new(defaults),
        };
        let mesh = Panel {
            faces: Vec::new(),
            texture: ffe_render::ColourMap::default(),
        };
        for owner in [ArtSource::Folder(dir.path().to_owned()), packed] {
            let mut panel = ModernPanel::load(&mesh, &[&owner, &fallback]).unwrap();
            let inset = panel.insets[0].as_ref().unwrap();
            assert_eq!((inset.width, inset.height), (1536, 768));
            let uv = |u: f32, v: f32| [(73.0 + u * 512.0) / 1024.0, (239.0 + v * 256.0) / 1024.0];
            for (u, v, expected) in [
                (0.25, 0.25, [255, 0, 0, 255]),
                (0.75, 0.25, [0, 255, 0, 255]),
                (0.25, 0.75, [0, 0, 255, 255]),
                (0.75, 0.75, [255, 255, 0, 255]),
            ] {
                assert_eq!(panel.colour_at(uv(u, v)), expected);
            }
            let marker = panel.colour_at(uv(1400.5 / 1536.0, 700.5 / 768.0));
            assert!(
                marker[0] >= 249 && marker[1] <= 11 && marker[2] >= 239,
                "native pixel was cropped or downscaled: {marker:?}"
            );
            let mut console = Console::new();
            console.apply_flight(
                ViewMode::Front,
                &ConsoleState {
                    status_page: true,
                    ..ConsoleState::default()
                },
                &ShipSystems::default(),
            );
            panel.update(&console);
            assert_eq!(panel.colour_at(uv(0.75, 0.75)), [40, 80, 160, 255]);
        }
    }

    #[test]
    fn scaled_icon_and_void_sheets_keep_the_original_source_rectangles() {
        let mut panel = panel();
        panel.fallback = false;
        panel.icons[0] = Picture {
            width: 2048,
            height: 128,
            rgba: (0..128)
                .flat_map(|_| (0..2048).flat_map(|x| [(x / 104 * 13) as u8, 50, 10, 255]))
                .collect(),
        };
        panel.blank = Picture {
            width: 128,
            height: 128,
            rgba: (0..128)
                .flat_map(|y| {
                    (0..128).flat_map(move |x| {
                        if x < 100 && y < 100 {
                            [20, 20, 20, 255]
                        } else {
                            [255, 0, 255, 255]
                        }
                    })
                })
                .collect(),
        };
        let mut console = Console::new();
        console.apply_flight(
            ViewMode::Front,
            &ConsoleState::default(),
            &ShipSystems::default(),
        );
        panel.update(&console);
        let uv = |slot: usize, y: f32| {
            [
                (ICON_X as f32 + slot as f32 * 52.0 + 25.0) / 1024.0,
                (ICON_Y as f32 + y) / 1024.0,
            ]
        };
        assert_eq!(panel.colour_at(uv(5, 25.0)), [65, 50, 10, 255]);
        assert_eq!(panel.colour_at(uv(9, 49.0)), [20, 20, 20, 255]);
        assert_eq!(panel.colour_at(uv(9, 50.5)), [117, 50, 10, 255]);
    }

    fn panel() -> ModernPanel {
        let base = Picture {
            width: 1024,
            height: 1024,
            rgba: vec![0; 1024 * 1024 * 4],
        };
        ModernPanel {
            insets: [None, None],
            battle: false,
            base,
            state: None,
            fallback: true,
            icons: [
                picture([100, 100, 100, 255]),
                picture([180, 0, 0, 255]),
                picture([0, 180, 0, 255]),
                picture([0, 0, 180, 255]),
            ],
            blank: picture([20, 20, 20, 255]),
            sprites: Default::default(),
            shade: vec![[1.0; 4]; WIDTH * HEIGHT],
            surface: Vec::new(),
            shine: vec![0.0; WIDTH * HEIGHT],
            baked: Default::default(),
            glass: false,
            glass_cache: Default::default(),
            glass_art: Default::default(),
            glass_rect: Default::default(),
            glass_extra: Default::default(),
            glass_state: Default::default(),
            uv: vec![None; WIDTH * HEIGHT],
        }
    }

    fn point_at_slot(panel: &mut ModernPanel, slot: usize) {
        let at = ((170 - TOP) * SCALE + SCALE / 2) * WIDTH + 100 * SCALE + SCALE / 2;
        panel.uv[at] = Some([
            (ICON_X + slot * ICON_STEP + 20) as f32 / 1024.0,
            (ICON_Y + 25) as f32 / 1024.0,
        ]);
    }

    #[test]
    fn clicks_use_the_displayed_uv_and_disable_unavailable_equipment() {
        let mut panel = panel();
        let mut console = Console::new();
        console.apply_flight(
            ViewMode::Front,
            &ConsoleState::default(),
            &ShipSystems::default(),
        );
        panel.update(&console);
        point_at_slot(&mut panel, 5);
        let (x, y) = panel.logical_point(100, 170, TOP).unwrap();
        assert_eq!(console::click(x, y), Some(Click::Front));
        // This pixel used to be on a classic view button; the visible scanner has no action.
        assert_eq!(panel.logical_point(153, 190, TOP), None);
        assert_eq!(panel.logical_point(12, 40, TOP), Some((12, 40)));
        point_at_slot(&mut panel, 9);
        assert_eq!(
            panel.logical_point(100, 170, TOP),
            None,
            "no missile viewer fitted"
        );
        console.show(0x14);
        panel.update(&console);
        assert_eq!(panel.logical_point(100, 170, TOP), Some(ACTION_POINTS[9]));
        console.hide(0x14);
        panel.update(&console);
        assert_eq!(panel.logical_point(100, 170, TOP), None);
    }

    #[test]
    fn page_changes_and_selected_icons_rebuild_the_atlas() {
        let mut panel = panel();
        let mut console = Console::new();
        console.apply_flight(
            ViewMode::Front,
            &ConsoleState::default(),
            &ShipSystems::default(),
        );
        panel.update(&console);
        assert_eq!(
            panel.colour_at([
                (ICON_X + 5 * ICON_STEP + 20) as f32 / 1024.0,
                (ICON_Y + 25) as f32 / 1024.0
            ]),
            [66, 165, 66, 255]
        );
        let old = panel.colour_at([0.3, 0.6]);
        console.apply_status(0, &[true; 7]);
        panel.update(&console);
        assert_ne!(old, panel.colour_at([0.3, 0.6]));
        assert_eq!(
            panel.colour_at([
                (ICON_X + 5 * ICON_STEP + 20) as f32 / 1024.0,
                (ICON_Y + 25) as f32 / 1024.0
            ]),
            [120, 65, 0, 255]
        );
        console.apply_flight(
            ViewMode::Front,
            &ConsoleState::default(),
            &ShipSystems::default(),
        );
        console.apply_map(&console::MapConsole::default());
        panel.update(&console);
        assert_eq!(
            panel.colour_at([
                (ICON_X + 5 * ICON_STEP + 20) as f32 / 1024.0,
                (ICON_Y + 25) as f32 / 1024.0
            ]),
            [0, 180, 0, 255]
        );
    }

    #[test]
    fn transformed_ship_and_time_controls_keep_their_actions() {
        let panel = panel();
        let (x, y) = panel.logical_point(30, 170, TOP).unwrap();
        assert_eq!(
            console::systems_click(x, y),
            Some(console::SystemsClick::Autopilot)
        );
        let (x, y) = panel.logical_point(48, 195, TOP).unwrap();
        assert_eq!(console::click(x, y), Some(Click::Pause));
        assert_eq!(panel.logical_point(-1, 180, TOP), None);
        assert_eq!(panel.logical_point(320, 180, TOP), None);
    }

    #[test]
    fn missing_art_uses_modern_controls_instead_of_the_classic_panel() {
        let mut panel = ModernPanel::fallback();
        let mut console = Console::new();
        console.apply_flight(
            ViewMode::Front,
            &ConsoleState::default(),
            &ShipSystems::default(),
        );
        panel.update(&console);
        assert!(!panel.uses_imported_art());
        assert_eq!(panel.logical_point(70, 168, TOP), Some(ACTION_POINTS[0]));
        console.hide(0x0e);
        panel.update(&console);
        assert_eq!(panel.logical_point(70, 168, TOP), None);
    }
}

#[cfg(test)]
mod lever_tests {
    use super::GlassState;
    use std::time::{Duration, Instant};

    /// The handle's path at 60 frames a second, from the frame after `start`.
    fn run(state: &GlassState, thrust: i8, start: Instant, frames: u32) -> Vec<f32> {
        (1..=frames)
            .map(|i| state.move_handle(thrust, start + Duration::from_micros(16_667) * i))
            .collect()
    }

    #[test]
    fn a_speed_key_swings_the_handle_over_several_frames_and_back() {
        let state = GlassState::default();
        let start = Instant::now();
        assert_eq!(state.move_handle(0, start), 0.0);
        let up = run(&state, 1, start, 30);
        assert!(up[0] > 0.1 && up[0] < 0.35, "no jump: {}", up[0]);
        assert!(up.windows(2).all(|w| w[1] >= w[0]));
        assert!(up[12] > 0.9, "there within a fifth of a second: {}", up[12]);
        assert_eq!(up[29], 1.0);
        let later = start + Duration::from_micros(16_667) * 30;
        let back = run(&state, 0, later, 30);
        assert!(back[0] > 0.65 && back[0] < 1.0, "no snap: {}", back[0]);
        assert!(back.windows(2).all(|w| w[1] <= w[0]));
        assert_eq!(back[29], 0.0);
    }

    #[test]
    fn a_held_handle_stays_close_under_the_mouse() {
        let state = GlassState::default();
        let start = Instant::now();
        state.move_handle(0, start);
        state.lever.set(Some(-0.6));
        // The keys do not move a handle the mouse is holding.
        let path = run(&state, 1, start, 10);
        assert!(path[2] < -0.5, "{:?}", path);
        assert_eq!(path[9], -0.6);
    }
}
