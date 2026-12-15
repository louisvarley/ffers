//! Port extension: how the 320x200 logical framebuffer reaches the window.
//!
//! The original draws a 320x200 screen and leaves scaling to the DOS video
//! mode: 320x200 on a 4:3 monitor means the pixels are 1.2 times taller than
//! they are wide (`CLS-002`). The port keeps that 320x200 buffer authoritative
//! (`screen::Screen::logical_pixels`) and scales it here, after the frame is
//! composed. Nothing in this module changes the game's pixels or the simulation.
//!
//! Classic goes through this file's own scaler, or `gpu` in Hardware mode. The
//! Modern engine (`modern`, `modern3d`) draws into the same fitted rectangle,
//! through its own Vulkan swapchain (`modern_present`) where it can.
//!
//! The presenter is deliberately its own small scaler rather than minifb's
//! `Scale` option: minifb can stretch a buffer to the window, but it cannot
//! centre an integer multiple and letterbox the rest, and it has no linear
//! filter choice. Options:
//!
//! | Option | Values | Effect |
//! |---|---|---|
//! | window scale | 1x..6x | initial window size (still resizable) |
//! | fit | pixel-perfect / fill window | integer multiples with black bars, or an aspect-preserving fractional fit |
//! | filter | nearest / linear | nearest is the original's blocky look; linear only differs in a fractional fit |
//! | pixels | 4:3 (DOS) / square | the original's non-square pixels, or square pixels |
//!
//! `Alt+Enter` toggles a borderless full-screen window. minifb 0.28 has no
//! live resize/fullscreen call, so the caller drops and reopens the window when
//! [`window_request`] changes. The screen size for full-screen comes from
//! `GetSystemMetrics` on Windows; other platforms fall back to the configured
//! window size. That is the module's only `unsafe` (documented in
//! `docs/ARCHITECTURE.md` §2.2).

use crate::indexed::{LOGICAL_HEIGHT, LOGICAL_WIDTH};
use crate::modern::{Graphics, ModernRenderer};
use crate::modern3d::{Gpu3d, World};
use minifb::{Scale, ScaleMode, Window, WindowOptions};

/// How dark Software mode's scanlines are. Hardware mode's scanlines are the CRT look instead
/// (`crate::gpu`); neither has a strength setting.
pub const SOFTWARE_SCANLINES: f32 = 0.30;

/// The smallest window scale the Display Options page offers.
pub const MIN_SCALE: u32 = 1;
/// The largest window scale the Display Options page offers.
pub const MAX_SCALE: u32 = 6;

/// How the logical frame is fitted into the window.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FitMode {
    /// Integer multiples of the logical frame, centred with black bars.
    PixelPerfect,
    /// Fill the window, keeping the display aspect ratio (fractional scale).
    FillWindow,
}

impl FitMode {
    pub fn key(self) -> &'static str {
        match self {
            Self::PixelPerfect => "pixel-perfect",
            Self::FillWindow => "fill-window",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        match key {
            "pixel-perfect" => Some(Self::PixelPerfect),
            "fill-window" => Some(Self::FillWindow),
            _ => None,
        }
    }
}

/// How the finished frame reaches the window.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum RenderMode {
    /// The processor scales the frame (the original path, and the default).
    #[default]
    Software,
    /// The graphics card scales the frame (`crate::gpu`), which adds the Sharp, Smooth and CRT
    /// filters. If no graphics card or driver is found the window uses Software instead.
    Hardware,
}

impl RenderMode {
    pub fn key(self) -> &'static str {
        match self {
            Self::Software => "software",
            Self::Hardware => "hardware",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        match key {
            "software" => Some(Self::Software),
            "hardware" => Some(Self::Hardware),
            _ => None,
        }
    }
}

/// The scaling filter.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Filter {
    /// One source pixel per block: the original's look, and the default.
    Nearest,
    /// Bilinear sampling; visible only when the fit is fractional.
    Linear,
    /// xBRZ 2x: Edge-aware pixel upscaling (recommended for modern displays).
    XbrzX2,
    /// Scale2x: Fast edge-directed scaling.
    Scale2x,
    /// Sharp bilinear (GPU presenter): crisp pixels at any scale, smoothed only at the seams.
    /// Without the GPU presenter this shows as `Linear`.
    Sharp,
    /// Catmull-Rom bicubic (GPU presenter). Without the GPU presenter this shows as `Linear`.
    Bicubic,
}

impl Filter {
    pub fn key(self) -> &'static str {
        match self {
            Self::Nearest => "nearest",
            Self::Linear => "linear",
            Self::XbrzX2 => "xbrz-2x",
            Self::Scale2x => "scale2x",
            Self::Sharp => "sharp",
            Self::Bicubic => "bicubic",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        match key {
            "nearest" => Some(Self::Nearest),
            "linear" => Some(Self::Linear),
            "xbrz-2x" => Some(Self::XbrzX2),
            // xBRZ 3x was removed (it looked poor in game); a saved choice
            // of it loads as xBRZ 2x instead of discarding the whole file.
            "xbrz-3x" => Some(Self::XbrzX2),
            "scale2x" => Some(Self::Scale2x),
            "sharp" => Some(Self::Sharp),
            "bicubic" => Some(Self::Bicubic),
            // The CRT filter became the scanlines option; a saved choice of it loads as Sharp.
            "crt" => Some(Self::Sharp),
            _ => None,
        }
    }

    /// Whether only the Hardware render mode has this filter: Software offers Nearest alone.
    pub fn needs_gpu(self) -> bool {
        !matches!(self, Self::Nearest)
    }

    /// Whether this filter is offered in `mode`.
    pub fn available(self, mode: RenderMode) -> bool {
        mode == RenderMode::Hardware || !self.needs_gpu()
    }

    /// Returns the upscaling factor applied before window scaling.
    pub fn upscale_factor(self) -> usize {
        match self {
            Self::Nearest | Self::Linear | Self::Sharp | Self::Bicubic => 1,
            Self::XbrzX2 | Self::Scale2x => 2,
        }
    }
}

/// The logical pixel's shape on the display.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PixelAspect {
    /// The original DOS 4:3 screen: 320x200 is shown as 320x240.
    Dos43,
    /// Widescreen: square pixels, so 320x200 is shown as 320x200 (16:10). Older files
    /// called it `square`, which is still read.
    Wide,
}

impl PixelAspect {
    pub fn key(self) -> &'static str {
        match self {
            Self::Dos43 => "dos-4:3",
            Self::Wide => "wide",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        match key {
            "dos-4:3" | "dos43" => Some(Self::Dos43),
            "wide" | "square" => Some(Self::Wide),
            _ => None,
        }
    }

    /// The logical height at scale 1, after the display correction.
    pub fn base_height(self) -> usize {
        match self {
            // 200 * 6 / 5 = 240.
            Self::Dos43 => LOGICAL_HEIGHT * 6 / 5,
            Self::Wide => LOGICAL_HEIGHT,
        }
    }
}

/// The persisted display choices. `Alt+Enter` is session-only and lives in
/// `prefs::Prefs`, not here.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct DisplaySettings {
    pub scale: u32,
    pub fit: FitMode,
    pub filter: Filter,
    pub aspect: PixelAspect,
    /// CRT scanline effect enabled.
    pub scanlines: bool,
    /// Software (the processor) or Hardware (the graphics card) scaling; read when the window
    /// opens.
    pub render: RenderMode,
    /// Classic draws through the original raster path; Modern requires hardware presentation.
    pub graphics: crate::modern::Graphics,
    /// What Modern's picture costs the graphics card (read when the game starts).
    pub quality: crate::quality::Quality,
}

impl Eq for DisplaySettings {} // f32 fields are always finite, so Eq is safe

impl Default for DisplaySettings {
    /// 1280x960, pixel-perfect, nearest, 4:3: the port's existing initial
    /// window and the original's non-square DOS pixels.
    fn default() -> Self {
        Self {
            scale: 4,
            fit: FitMode::PixelPerfect,
            filter: Filter::Nearest,
            aspect: PixelAspect::Dos43,
            scanlines: false,
            render: RenderMode::Software,
            graphics: crate::modern::Graphics::Classic,
            quality: crate::quality::Quality::default(),
        }
    }
}

impl DisplaySettings {
    /// The logical frame's size after the pixel-aspect correction (320x240 or
    /// 320x200), i.e. the unit an integer fit repeats.
    pub fn unit_size(self) -> (usize, usize) {
        (LOGICAL_WIDTH, self.aspect.base_height())
    }

    /// The initial window's client size. With the defaults this is 1280x960.
    pub fn window_size(self) -> (usize, usize) {
        let (width, height) = self.unit_size();
        let scale = self.scale.clamp(MIN_SCALE, MAX_SCALE) as usize;
        (width * scale, height * scale)
    }

    /// Where the logical frame lands in a window of `window` size.
    ///
    /// Modern fills the whole client area: its dashboard is laid out from the
    /// window's own width ([`crate::glass_dash`]) and its 3-D view spans the
    /// same rectangle, so the picture reaches the window's edges instead of
    /// being pillarboxed. Classic keeps the chosen fit and pixel shape.
    pub fn rect(self, window: (usize, usize)) -> Rect {
        if self.graphics == Graphics::Modern && window.0 > 0 && window.1 > 0 {
            return Rect {
                x: 0,
                y: 0,
                width: window.0,
                height: window.1,
            };
        }
        fit_rect(window.0, window.1, self.fit, self.aspect.base_height())
    }

    /// The persistable form (`saves/display.cfg`).
    pub fn to_config(self) -> String {
        format!(
            "scale={}\nfit={}\nfilter={}\naspect={}\nscanlines={}\nrender={}\ngraphics={}\n{}",
            self.scale.clamp(MIN_SCALE, MAX_SCALE),
            self.fit.key(),
            self.filter.key(),
            self.aspect.key(),
            if self.scanlines { "on" } else { "off" },
            self.render.key(),
            self.graphics.key(),
            self.quality.to_config()
        )
    }

    /// Parse `to_config`'s form. Missing keys keep the default; an unknown key
    /// is ignored (forward compatibility), but a known key with a bad value
    /// rejects the file. The caller keeps its default in that case.
    pub fn from_config(text: &str) -> Option<Self> {
        let mut settings = Self::default();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (key, value) = line.split_once('=')?;
            let value = value.trim();
            if let Some(read) = settings.quality.set(key.trim(), value) {
                if !read {
                    return None;
                }
                continue;
            }
            match key.trim() {
                "scale" => {
                    let scale: u32 = value.parse().ok()?;
                    if !(MIN_SCALE..=MAX_SCALE).contains(&scale) {
                        return None;
                    }
                    settings.scale = scale;
                }
                "fit" => settings.fit = FitMode::from_key(value)?,
                "filter" => settings.filter = Filter::from_key(value)?,
                "aspect" => settings.aspect = PixelAspect::from_key(value)?,
                "scanlines" => settings.scanlines = matches!(value, "on" | "true" | "1"),
                "render" => settings.render = RenderMode::from_key(value)?,
                "graphics" => settings.graphics = crate::modern::Graphics::from_key(value)?,
                _ => {}
            }
        }
        if settings.graphics == crate::modern::Graphics::Modern {
            settings.render = RenderMode::Hardware;
        }
        Some(settings)
    }
}

/// A centred destination rectangle in window pixels.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Rect {
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub height: usize,
}

/// Fit the 320x200 frame into a `window_width` x `window_height` client area.
///
/// `base_height` is 240 for the original 4:3 pixels and 200 for square pixels.
/// A pixel-perfect fit uses the largest integer multiple of 320 x `base_height`
/// that fits; when the window is smaller than the frame it falls back to the
/// aspect-preserving fractional fit so the whole frame stays visible.
pub fn fit_rect(
    window_width: usize,
    window_height: usize,
    fit: FitMode,
    base_height: usize,
) -> Rect {
    if window_width == 0 || window_height == 0 || base_height == 0 {
        return Rect {
            x: 0,
            y: 0,
            width: 0,
            height: 0,
        };
    }
    let base_width = LOGICAL_WIDTH;
    let integer = (fit == FitMode::PixelPerfect)
        .then(|| (window_width / base_width).min(window_height / base_height))
        .filter(|scale| *scale >= 1);
    let (width, height) = match integer {
        Some(scale) => (base_width * scale, base_height * scale),
        None => {
            // Aspect-preserving fractional fit. Compare window_width /
            // window_height with base_width / base_height without floats.
            if window_width * base_height >= window_height * base_width {
                let height = window_height;
                (window_height * base_width / base_height, height)
            } else {
                let width = window_width;
                (width, window_width * base_height / base_width)
            }
        }
    };
    let width = width.clamp(1, window_width);
    let height = height.clamp(1, window_height);
    Rect {
        x: (window_width - width) / 2,
        y: (window_height - height) / 2,
        width,
        height,
    }
}

/// The logical 320x200 pixel under a client position, or `None` on the black
/// bars/outside the window. This replaces the fixed 4:3 mapping of
/// `screen::Screen::logical_point` so clicks follow the chosen presentation.
pub fn logical_point(
    settings: &DisplaySettings,
    x: f32,
    y: f32,
    window: (usize, usize),
) -> Option<(i32, i32)> {
    let rect = settings.rect(window);
    if rect.width == 0 || rect.height == 0 {
        return None;
    }
    let x = x as i64;
    let y = y as i64;
    if x < rect.x as i64
        || y < rect.y as i64
        || x >= (rect.x + rect.width) as i64
        || y >= (rect.y + rect.height) as i64
    {
        return None;
    }
    let logical_x = (x - rect.x as i64) * LOGICAL_WIDTH as i64 / rect.width as i64;
    let logical_y = (y - rect.y as i64) * LOGICAL_HEIGHT as i64 / rect.height as i64;
    Some((
        logical_x.min(LOGICAL_WIDTH as i64 - 1) as i32,
        logical_y.min(LOGICAL_HEIGHT as i64 - 1) as i32,
    ))
}

/// The logical row, with its fraction, under window row `y`. Unlike [`logical_point`] it goes
/// on past the frame's edges, so a drag that leaves the window still has a place.
pub fn logical_row(settings: &DisplaySettings, y: f32, window: (usize, usize)) -> Option<f32> {
    let rect = settings.rect(window);
    (rect.width > 0 && rect.height > 0)
        .then(|| (y - rect.y as f32) * LOGICAL_HEIGHT as f32 / rect.height as f32)
}

/// Fill `target` (a `width`-pixel-wide window buffer) with black bars and the
/// scaled logical frame. Used by the presenter and by `--capture-display`.
pub fn compose(
    logical: &[u32],
    settings: &DisplaySettings,
    width: usize,
    height: usize,
    target: &mut Vec<u32>,
) {
    target.clear();
    target.resize(width.saturating_mul(height), 0);
    if width == 0 || height == 0 || logical.len() < LOGICAL_WIDTH * LOGICAL_HEIGHT {
        return;
    }
    if settings.graphics == Graphics::Modern {
        let mut modern = ModernRenderer::new();
        let rect = settings.rect((width, height));
        modern.render(logical, target, width, rect);
        modern.finish(target, width, rect);
        return;
    }

    // Step 1: Apply pixel-art upscaling filter if needed
    let rect = settings.rect((width, height));

    match settings.filter {
        Filter::Nearest => {
            blit(
                logical,
                (LOGICAL_WIDTH, LOGICAL_HEIGHT),
                target,
                width,
                rect,
                Filter::Nearest,
            );
        }
        // The GPU presenter's own filters have no CPU twin: without it they show as bilinear.
        Filter::Linear | Filter::Sharp | Filter::Bicubic => {
            blit(
                logical,
                (LOGICAL_WIDTH, LOGICAL_HEIGHT),
                target,
                width,
                rect,
                Filter::Linear,
            );
        }
        Filter::XbrzX2 => {
            use crate::filters::xbrz_2x;
            let upscaled = xbrz_2x(logical);
            blit(
                &upscaled,
                (LOGICAL_WIDTH * 2, LOGICAL_HEIGHT * 2),
                target,
                width,
                rect,
                Filter::Nearest, // Use nearest for final scaling after upscale
            );
        }
        Filter::Scale2x => {
            use crate::filters::scale2x;
            let upscaled = scale2x(logical);
            blit(
                &upscaled,
                (LOGICAL_WIDTH * 2, LOGICAL_HEIGHT * 2),
                target,
                width,
                rect,
                Filter::Nearest,
            );
        }
    }

    // Step 2: Apply scanlines if enabled: a fixed, natural strength.
    if settings.scanlines {
        use crate::filters::apply_scanlines;
        apply_scanlines(target, width, height, SOFTWARE_SCANLINES);
    }
}

/// Copy the intermediate frame into `rect` of `target`, sampling with filter.
fn blit(
    source: &[u32],
    source_size: (usize, usize),
    target: &mut [u32],
    target_width: usize,
    rect: Rect,
    filter: Filter,
) {
    if rect.width == 0 || rect.height == 0 || target_width == 0 {
        return;
    }

    let (source_width, source_height) = source_size;

    // For pixel-art filters, we already upscaled, so use nearest for final scaling
    // For Nearest/Linear, we scale directly from 320×200
    let use_linear = matches!(filter, Filter::Linear);

    for dy in 0..rect.height {
        let row = (rect.y + dy) * target_width + rect.x;
        let Some(destination) = target.get_mut(row..row + rect.width) else {
            continue;
        };

        if use_linear {
            // Bilinear sampling
            let (y0, y1, fy) = linear_row(dy, rect.height, source_height);
            for (dx, pixel) in destination.iter_mut().enumerate() {
                let (x0, x1, fx) = linear_row(dx, rect.width, source_width);
                let top = mix(
                    source[y0 * source_width + x0],
                    source[y0 * source_width + x1],
                    fx,
                );
                let bottom = mix(
                    source[y1 * source_width + x0],
                    source[y1 * source_width + x1],
                    fx,
                );
                *pixel = mix(top, bottom, fy);
            }
        } else {
            // Nearest neighbor sampling
            let source_y = dy * source_height / rect.height;
            let source_row = &source[source_y * source_width..][..source_width];
            for (dx, pixel) in destination.iter_mut().enumerate() {
                *pixel = source_row[dx * source_width / rect.width];
            }
        }
    }
}

/// The two source indices and the 0..=65535 weight for one destination index.
pub(crate) fn linear_row(index: usize, destination: usize, source: usize) -> (usize, usize, u32) {
    // u = (index + 0.5) * source / destination - 0.5, in 16.16 fixed point.
    let value = ((2 * index + 1) as i64 * source as i64 * 65536) / (2 * destination as i64) - 32768;
    let value = value.clamp(0, (source.saturating_sub(1) as i64) * 65536) as u64;
    let first = (value / 65536) as usize;
    let weight = (value % 65536) as u32;
    (first, (first + 1).min(source - 1), weight)
}

/// Blend two packed colours by `weight` (0 = `a`, 65536 = `b`).
pub(crate) fn mix(a: u32, b: u32, weight: u32) -> u32 {
    let channel = |shift: u32| {
        let first = (a >> shift) & 0xff;
        let second = (b >> shift) & 0xff;
        ((first * (65536 - weight) + second * weight + 32768) >> 16) & 0xff
    };
    (channel(16) << 16) | (channel(8) << 8) | channel(0)
}

/// Bilinearly resample a packed RGB image into a destination rectangle.
pub(crate) fn resample_linear(
    source: &[u32],
    source_width: usize,
    source_height: usize,
    target: &mut [u32],
    width: usize,
    rect: Rect,
) {
    if rect.width == 0 || rect.height == 0 || width == 0 || source_width == 0 || source_height == 0
    {
        return;
    }
    for dy in 0..rect.height {
        let row = (rect.y + dy) * width + rect.x;
        let Some(destination) = target.get_mut(row..row + rect.width) else {
            continue;
        };
        let (y0, y1, fy) = linear_row(dy, rect.height, source_height);
        for (dx, pixel) in destination.iter_mut().enumerate() {
            let (x0, x1, fx) = linear_row(dx, rect.width, source_width);
            let top = mix(
                source[y0 * source_width + x0],
                source[y0 * source_width + x1],
                fx,
            );
            let bottom = mix(
                source[y1 * source_width + x0],
                source[y1 * source_width + x1],
                fx,
            );
            *pixel = mix(top, bottom, fy);
        }
    }
}

pub(crate) const WORLD_MASK_BIT: u32 = 1 << 24;

pub(crate) fn layer_alpha(old: u32, coverage: u32) -> u32 {
    let alpha = old >> 24;
    ((alpha * (65536 - coverage) + 255 * coverage + 32768) >> 16) << 24
}

pub(crate) fn layer_mix(old: u32, rgb: u32, coverage: u32, layer: bool) -> u32 {
    let alpha = if layer { layer_alpha(old, coverage) } else { 0 };
    mix(old, rgb, coverage) | alpha
}

/// The window the presenter needs. `minifb` cannot change a window's size or
/// border after creation, so the caller compares this and reopens on a change.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct WindowRequest {
    pub width: usize,
    pub height: usize,
    pub fullscreen: bool,
    /// Classic in Hardware render mode: the window gets the `gpu` scaler's surface instead of
    /// minifb's CPU copy. Modern makes its own surface on the first frame instead.
    pub gpu: bool,
}

/// The request for these settings. Full-screen uses the desktop size where the
/// platform reports it; elsewhere it keeps the configured window size.
pub fn window_request(settings: &DisplaySettings, fullscreen: bool) -> WindowRequest {
    let (width, height) = if fullscreen {
        desktop_size().unwrap_or_else(|| settings.window_size())
    } else {
        settings.window_size()
    };
    WindowRequest {
        width,
        height,
        fullscreen,
        gpu: settings.render == RenderMode::Hardware && settings.graphics == Graphics::Classic,
    }
}

/// The mouse's own counts, as the original reads them (`InputMouseReadMickeys` takes
/// DirectInput's raw relative `lX`/`lY`). Windows pointer movement is not those counts: the
/// pointer-acceleration setting changes it, it is whole pixels, and re-centring the cursor
/// every frame adds noise, which made the ship's turn uneven. The window is subclassed so
/// its `WM_INPUT` messages (registered below) add the device's counts to a counter that
/// [`GameWindow::take_raw_mouse`] empties once a frame.
#[cfg(windows)]
mod raw_mouse {
    use std::sync::atomic::{AtomicI32, Ordering};
    use winapi::shared::basetsd::{DWORD_PTR, UINT_PTR};
    use winapi::shared::minwindef::{LPARAM, LPVOID, LRESULT, UINT, WPARAM};
    use winapi::shared::windef::HWND;
    use winapi::um::commctrl::{DefSubclassProc, SetWindowSubclass};
    use winapi::um::winuser::{
        GetRawInputData, RegisterRawInputDevices, HRAWINPUT, MOUSE_MOVE_ABSOLUTE, RAWINPUT,
        RAWINPUTDEVICE, RAWINPUTHEADER, RID_INPUT, RIM_TYPEMOUSE, WM_INPUT,
    };

    static X: AtomicI32 = AtomicI32::new(0);
    static Y: AtomicI32 = AtomicI32::new(0);

    unsafe extern "system" fn subclass(
        hwnd: HWND,
        message: UINT,
        wparam: WPARAM,
        lparam: LPARAM,
        _id: UINT_PTR,
        _data: DWORD_PTR,
    ) -> LRESULT {
        if message == WM_INPUT {
            // SAFETY: `lparam` is the handle this message carries and the buffer is a
            // local `RAWINPUT` whose size is passed along.
            unsafe {
                let mut raw: RAWINPUT = std::mem::zeroed();
                let mut size = std::mem::size_of::<RAWINPUT>() as UINT;
                let read = GetRawInputData(
                    lparam as HRAWINPUT,
                    RID_INPUT,
                    &mut raw as *mut RAWINPUT as LPVOID,
                    &mut size,
                    std::mem::size_of::<RAWINPUTHEADER>() as UINT,
                );
                if read != UINT::MAX && raw.header.dwType == RIM_TYPEMOUSE {
                    let mouse = raw.data.mouse();
                    // A pen or remote desktop reports absolute positions: not counts.
                    if mouse.usFlags & MOUSE_MOVE_ABSOLUTE == 0 {
                        X.fetch_add(mouse.lLastX, Ordering::Relaxed);
                        Y.fetch_add(mouse.lLastY, Ordering::Relaxed);
                    }
                }
            }
        }
        // SAFETY: the arguments are the ones this procedure was called with.
        unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
    }

    /// Ask for the mouse's raw input on `hwnd` and watch it. False where Windows refuses.
    pub fn install(hwnd: HWND) -> bool {
        let device = RAWINPUTDEVICE {
            usUsagePage: 0x01,
            usUsage: 0x02,
            // RIDEV_INPUTSINK: counts arrive whether or not the window has the focus at that
            // moment, so a click that focuses it cannot lose the first of them. They are only
            // used while the right button is held in the active window.
            dwFlags: 0x100,
            hwndTarget: hwnd,
        };
        // SAFETY: `hwnd` is this thread's live window; `device` is a local that outlives
        // the call and `subclass` has the signature `SetWindowSubclass` expects.
        unsafe {
            RegisterRawInputDevices(&device, 1, std::mem::size_of::<RAWINPUTDEVICE>() as UINT) != 0
                && SetWindowSubclass(hwnd, Some(subclass), 1, 0) != 0
        }
    }

    /// The counts since the last call.
    pub fn take() -> (i32, i32) {
        (X.swap(0, Ordering::Relaxed), Y.swap(0, Ordering::Relaxed))
    }
}

/// The game window. A thin wrapper so the presenter and the input session share
/// one type; it dereferences to the `minifb` window.
pub struct GameWindow {
    /// The GPU presenter's surface, when Hardware mode is on and the GPU opened. Declared
    /// before the window so the surface is dropped first.
    gpu: Option<crate::gpu::GpuPresenter>,
    /// The Modern engine's swapchain. It and `messages` are dropped before the window.
    #[cfg(windows)]
    surface: Option<crate::modern_present::WindowSurface>,
    #[cfg(windows)]
    messages: Option<crate::modern_present::WindowMessages>,
    /// What this window was opened with, to open it again without a swapchain.
    #[cfg(windows)]
    title: String,
    #[cfg(windows)]
    request: WindowRequest,
    /// The swapchain could not be used: Modern presents through minifb.
    #[cfg(windows)]
    software_only: bool,
    #[cfg(windows)]
    recovering_surface: bool,
    window: Window,
    /// Whether the mouse's raw counts are being collected (Windows only).
    #[cfg(windows)]
    raw_mouse: bool,
    #[cfg(windows)]
    cursor_confined: bool,
}

#[cfg(windows)]
impl Drop for GameWindow {
    fn drop(&mut self) {
        self.confine_cursor(false);
    }
}

impl GameWindow {
    /// Whether the last frame went through Modern's own swapchain, which can
    /// project `enhancement-28`'s videos. The software presenter cannot.
    pub fn projects_holograms(&self) -> bool {
        #[cfg(windows)]
        {
            self.surface.is_some()
        }
        #[cfg(not(windows))]
        {
            false
        }
    }
}

impl std::ops::Deref for GameWindow {
    type Target = Window;
    fn deref(&self) -> &Window {
        &self.window
    }
}

impl GameWindow {
    pub fn is_open(&self) -> bool {
        #[cfg(windows)]
        if self
            .messages
            .as_ref()
            .is_some_and(|messages| messages.is_closing())
        {
            return false;
        }
        self.window.is_open()
    }

    /// A graphics-engine key (Home, Ctrl+G) pressed since the last call.
    pub fn take_graphics_press(&self) -> Option<minifb::Key> {
        #[cfg(windows)]
        if let Some(messages) = &self.messages {
            return messages.take_graphics_press();
        }
        None
    }

    /// Where the left button went down since the last call, in client pixels.
    pub fn take_left_press(&self) -> Option<(i16, i16)> {
        #[cfg(windows)]
        if let Some(messages) = &self.messages {
            return messages.take_left_press();
        }
        None
    }

    /// The same window again with no swapchain of either kind on it: the Windows
    /// compositor can keep the last swapchain image over minifb's drawing.
    #[cfg(windows)]
    fn reopen_plain(&self) -> Result<Self, String> {
        self.reopen_with_gpu(false)
    }

    #[cfg(windows)]
    fn reopen_with_gpu(&self, gpu: bool) -> Result<Self, String> {
        let (width, height) = self.window.get_size();
        let mut window = open_window(
            &self.title,
            WindowRequest {
                width,
                height,
                gpu,
                ..self.request
            },
        )?;
        window.software_only = self.software_only;
        if !self.request.fullscreen {
            let (x, y) = self.window.get_position();
            window.window.set_position(x, y);
        }
        Ok(window)
    }

    /// Whether the GPU presenter is drawing this window.
    pub fn uses_gpu(&self) -> bool {
        self.gpu.is_some()
    }

    pub fn is_active(&mut self) -> bool {
        self.window.is_active()
    }

    /// The mouse's own counts since the last call (`x` right, `y` down): the original's
    /// mickeys, free of pointer acceleration and of the cursor being re-centred. `None`
    /// where they are not available (the caller measures the pointer instead).
    pub fn take_raw_mouse(&mut self) -> Option<(i32, i32)> {
        #[cfg(windows)]
        if self.raw_mouse {
            return Some(raw_mouse::take());
        }
        None
    }

    /// Hide or show the OS cursor. The Classic preset hides it while the right
    /// button steers the ship, and restores it as soon as the hold ends.
    pub fn set_cursor_visibility(&mut self, visible: bool) {
        self.window.set_cursor_visibility(visible);
    }

    /// Keep the pointer inside the focused Windows window while steering.
    /// Refresh the screen-space bounds in case the client area moved or resized.
    pub fn confine_cursor(&mut self, enabled: bool) {
        #[cfg(windows)]
        {
            use std::ptr::null;
            use winapi::shared::windef::{HWND, POINT, RECT};
            use winapi::um::winuser::{
                ClientToScreen, ClipCursor, GetClientRect, GetForegroundWindow,
            };

            let hwnd = self.window.get_window_handle() as HWND;
            // SAFETY: The handle belongs to this live window. Win32 only reads
            // or writes the local geometry during these calls.
            unsafe {
                if enabled && !hwnd.is_null() && GetForegroundWindow() == hwnd {
                    let mut client: RECT = std::mem::zeroed();
                    let mut origin = POINT { x: 0, y: 0 };
                    if GetClientRect(hwnd, &mut client) != 0
                        && client.right > 0
                        && client.bottom > 0
                        && ClientToScreen(hwnd, &mut origin) != 0
                    {
                        client.left += origin.x;
                        client.right += origin.x;
                        client.top += origin.y;
                        client.bottom += origin.y;
                        if ClipCursor(&client) != 0 {
                            self.cursor_confined = true;
                            return;
                        }
                    }
                }
                if self.cursor_confined && ClipCursor(null()) != 0 {
                    self.cursor_confined = false;
                }
            }
        }
        #[cfg(not(windows))]
        let _ = enabled;
    }

    /// Re-centre the OS cursor in the window's client area (Windows only; the
    /// release target). Classic mouse steering calls this each held frame so the
    /// cursor cannot reach the window edge and stop the turn.
    ///
    /// Returns where the cursor really is afterwards, in client pixels, so the
    /// caller can measure the next frame's movement from it. (The window's
    /// outer rectangle includes the title bar and borders, so the client centre
    /// cannot be worked out from `get_position`: assuming it put a constant
    /// offset in every frame's movement, which steered the ship on its own.)
    /// `None` where the cursor cannot be placed or read.
    #[cfg(windows)]
    pub fn warp_cursor_to_center(&self) -> Option<(f32, f32)> {
        use winapi::shared::windef::{HWND, POINT, RECT};
        use winapi::um::winuser::{
            ClientToScreen, GetClientRect, GetCursorPos, ScreenToClient, SetCursorPos,
        };
        let hwnd = self.window.get_window_handle() as HWND;
        if hwnd.is_null() {
            return None;
        }
        // SAFETY: `hwnd` is this window's live handle and every pointer is to a
        // local that outlives the call.
        unsafe {
            let mut client: RECT = std::mem::zeroed();
            if GetClientRect(hwnd, &mut client) == 0 {
                return None;
            }
            let mut centre = POINT {
                x: (client.right - client.left) / 2,
                y: (client.bottom - client.top) / 2,
            };
            if ClientToScreen(hwnd, &mut centre) == 0 || SetCursorPos(centre.x, centre.y) == 0 {
                return None;
            }
            // Read it back: the system may round or clamp the position.
            let mut landed: POINT = std::mem::zeroed();
            if GetCursorPos(&mut landed) == 0 || ScreenToClient(hwnd, &mut landed) == 0 {
                return None;
            }
            Some((landed.x as f32, landed.y as f32))
        }
    }

    #[cfg(not(windows))]
    pub fn warp_cursor_to_center(&self) -> Option<(f32, f32)> {
        None
    }
}

/// Open the game window. `minifb`'s scale is left at 1x and its stretch mode is
/// only a safety net: [`Presenter`] passes a client-sized buffer every frame.
pub fn open_window(title: &str, request: WindowRequest) -> Result<GameWindow, String> {
    let mut window = Window::new(
        title,
        request.width,
        request.height,
        WindowOptions {
            resize: !request.fullscreen,
            borderless: request.fullscreen,
            none: request.fullscreen,
            scale: Scale::X1,
            scale_mode: ScaleMode::Stretch,
            ..WindowOptions::default()
        },
    )
    .map_err(|error| format!("Cannot open game window: {error}"))?;
    window.set_target_fps(60);
    apply_window_icon(&window);
    window.topmost(request.fullscreen);
    if request.fullscreen {
        window.set_position(0, 0);
    }
    #[cfg(windows)]
    let raw_mouse = {
        use winapi::shared::windef::HWND;
        let hwnd = window.get_window_handle() as HWND;
        !hwnd.is_null() && raw_mouse::install(hwnd)
    };
    // The GPU presenter is optional everywhere: if it cannot start, the CPU presenter runs.
    let gpu = if request.gpu {
        let size = window.get_size();
        match crate::gpu::GpuPresenter::new(&window, size) {
            Ok(gpu) => {
                eprintln!("GPU presenter: {}", gpu.adapter_name());
                Some(gpu)
            }
            Err(why) => {
                eprintln!("GPU presenter unavailable ({why}); using the CPU presenter.");
                None
            }
        }
    } else {
        None
    };
    Ok(GameWindow {
        gpu,
        #[cfg(windows)]
        surface: None,
        #[cfg(windows)]
        messages: crate::modern_present::WindowMessages::install(&window).ok(),
        #[cfg(windows)]
        title: title.to_owned(),
        #[cfg(windows)]
        request,
        #[cfg(windows)]
        software_only: std::env::var_os("FFE_SOFTWARE_PRESENT").is_some(),
        #[cfg(windows)]
        recovering_surface: false,
        window,
        #[cfg(windows)]
        raw_mouse,
        #[cfg(windows)]
        cursor_confined: false,
    })
}

/// Give the window the icon embedded in `ffers.exe` (resource 1, see
/// `build.rs`) for its title bar and the taskbar; minifb's window class has
/// none. Nothing happens when the executable carries no icon.
#[cfg(windows)]
fn apply_window_icon(window: &Window) {
    use std::ptr::null;
    use winapi::shared::minwindef::{LPARAM, WPARAM};
    use winapi::shared::windef::HWND;
    use winapi::um::libloaderapi::GetModuleHandleW;
    use winapi::um::winuser::{
        GetSystemMetrics, LoadImageW, SendMessageW, ICON_BIG, ICON_SMALL, IMAGE_ICON,
        MAKEINTRESOURCEW, SM_CXICON, SM_CXSMICON, SM_CYICON, SM_CYSMICON, WM_SETICON,
    };
    let hwnd = window.get_window_handle() as HWND;
    if hwnd.is_null() {
        return;
    }
    // SAFETY: `hwnd` is the live window just created by minifb; the icon is a
    // shared resource of this executable (`LoadImageW` with an integer
    // resource id), which the system keeps for the process's lifetime.
    unsafe {
        let module = GetModuleHandleW(null());
        for (kind, width, height) in [
            (ICON_BIG, SM_CXICON, SM_CYICON),
            (ICON_SMALL, SM_CXSMICON, SM_CYSMICON),
        ] {
            // MAKEINTRESOURCE(1): the id `winresource::set_icon` gives the icon.
            let icon = LoadImageW(
                module,
                MAKEINTRESOURCEW(1),
                IMAGE_ICON,
                GetSystemMetrics(width),
                GetSystemMetrics(height),
                0,
            );
            if !icon.is_null() {
                SendMessageW(hwnd, WM_SETICON, kind as WPARAM, icon as LPARAM);
            }
        }
    }
}

#[cfg(not(windows))]
fn apply_window_icon(_window: &Window) {}

/// The desktop size for borderless full-screen. Windows only; the port's
/// release target. `GetSystemMetrics` takes and returns plain integers, so
/// this is the module's only foreign call and needs no pointer handling.
#[cfg(windows)]
fn desktop_size() -> Option<(usize, usize)> {
    use std::ffi::c_int;
    #[link(name = "user32")]
    extern "system" {
        fn GetSystemMetrics(index: c_int) -> c_int;
    }
    const SM_CXSCREEN: c_int = 0;
    const SM_CYSCREEN: c_int = 1;
    // SAFETY: `GetSystemMetrics` reads a system constant; it has no pointer
    // arguments and cannot retain anything.
    let (width, height) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    (width > 0 && height > 0).then_some((width as usize, height as usize))
}

#[cfg(not(windows))]
fn desktop_size() -> Option<(usize, usize)> {
    None
}

/// Whether Alt is held, for the Alt+Enter toggle.
///
/// minifb 0.28's Windows scan-code table maps only the *extended* Alt
/// (scancode `0x15d`) to `Key::Menu`, so the ordinary left Alt never appears in
/// `Window::get_keys`. Ask Win32 for the physical key state instead; the
/// caller still accepts minifb's Alt keys for platforms that report them.
#[cfg(windows)]
pub fn alt_held() -> bool {
    use std::ffi::c_int;
    #[link(name = "user32")]
    extern "system" {
        fn GetAsyncKeyState(key: c_int) -> i16;
    }
    const VK_MENU: c_int = 0x12;
    // SAFETY: `GetAsyncKeyState` takes a virtual-key code and has no pointer
    // arguments; the high bit is the held state.
    unsafe { (GetAsyncKeyState(VK_MENU) as u16 & 0x8000) != 0 }
}

#[cfg(not(windows))]
pub fn alt_held() -> bool {
    false
}

/// Whether Enter is down, asked of Windows itself. Alt+Enter is a system key: the window
/// library is told of it, but this gives the toggle its own edge to go by as well.
#[cfg(windows)]
pub fn enter_held() -> bool {
    use std::ffi::c_int;
    #[link(name = "user32")]
    extern "system" {
        fn GetAsyncKeyState(key: c_int) -> i16;
    }
    const VK_RETURN: c_int = 0x0d;
    // SAFETY: `GetAsyncKeyState` takes a virtual-key code and has no pointer
    // arguments; the high bit is the held state.
    unsafe { (GetAsyncKeyState(VK_RETURN) as u16 & 0x8000) != 0 }
}

#[cfg(not(windows))]
pub fn enter_held() -> bool {
    false
}

/// Keeps the client-sized presentation buffer between frames.
#[derive(Default)]
pub struct Presenter {
    buffer: Vec<u32>,
    modern: ModernRenderer,
    /// The modern engine's GPU 3-D view (`modern3d`).
    gpu: Gpu3d,
    size: (usize, usize),
    rect: Rect,
    valid: bool,
    panel: Option<crate::modern_panel::ModernPanel>,
    dashboard: Option<crate::modern_panel::Dashboard>,
    /// `enhancement-28`: the video frame to project over the next Modern frame.
    hologram: Option<crate::enhancements::holographic_video::Hologram>,
    /// The glass dashboard enhancement is on.
    glass: bool,
    /// The mouse in logical (320x200) coordinates, for the Modern Escape menu's
    /// hover highlight.
    pointer: Option<(i32, i32)>,
    owner_art: Option<crate::art_source::ArtSource>,
    graphics_notice: Option<(&'static str, std::time::Instant)>,
    #[cfg(windows)]
    startup_frame: bool,
    /// Modern's loading screen, and whether the swapchain is to show it now.
    loading: crate::loading_screen::LoadingScreen,
    #[cfg(windows)]
    loading_card: bool,
}

/// wgpu reports some validation and backend failures by unwinding. Keep the
/// boundary on engine transitions, where we still have a mode to fall back to.
fn try_engine_change<T>(operation: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(operation)).unwrap_or_else(|panic| {
        Err(panic
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| panic.downcast_ref::<&str>().map(|s| (*s).to_owned()))
            .unwrap_or_else(|| "renderer panicked".to_owned()))
    })
}

impl Presenter {
    pub fn new() -> Self {
        Self::default()
    }

    /// The modern engine, to give it replacement art.
    pub fn modern_mut(&mut self) -> &mut ModernRenderer {
        &mut self.modern
    }

    /// Read the GPU view's textures from the owner's images (`asset.bin` or `assets`).
    pub fn set_art_source(&mut self, source: crate::art_source::ArtSource) {
        self.owner_art = Some(source.clone());
        self.gpu.set_art_source(source);
    }

    pub fn reload_model_art(&mut self) {
        self.gpu.reload_model_art();
    }

    /// Draw the GPU view's textured faces with the FFED3D installed at `root`. Returns
    /// whether it has a texture folder.
    pub fn set_ffed3d_dir(&mut self, root: &std::path::Path) -> bool {
        let fallback = crate::art_source::ArtSource::Folder(root.to_path_buf());
        let sources: Vec<_> = self
            .owner_art
            .iter()
            .chain(std::iter::once(&fallback))
            .collect();
        let combined =
            crate::art_source::ArtSource::overlay(sources.iter().map(|source| (*source).clone()));
        match crate::ffed3d::Panel::from_source(&combined).and_then(|panel| {
            panel
                .map(|panel| crate::modern_panel::ModernPanel::load(&panel, &sources))
                .transpose()
        }) {
            Ok(panel) => self.panel = panel,
            Err(error) => eprintln!("Modern dashboard: {error}; using the plain modern console"),
        }
        self.gpu.set_ffed3d_dir(root)
    }

    /// A video frame to project over the next Modern frame only. Use it only
    /// while [`GameWindow::projects_holograms`] holds, which draws it.
    pub fn set_hologram(
        &mut self,
        hologram: Option<crate::enhancements::holographic_video::Hologram>,
    ) {
        self.hologram = hologram;
    }

    pub fn set_dashboard(&mut self, dashboard: Option<&crate::modern_panel::Dashboard>) {
        if let Some(dashboard) = dashboard {
            let art = &self.owner_art;
            let panel = self.panel.get_or_insert_with(|| {
                let mut panel = crate::modern_panel::ModernPanel::fallback();
                if let Some(art) = art {
                    panel.load_glass_art(&[art]);
                }
                panel
            });
            panel.update(&dashboard.console);
            panel.set_glass(self.glass);
        }
        self.dashboard = dashboard.cloned();
        if let (Some(menu), Some((x, y))) = (
            self.dashboard
                .as_mut()
                .and_then(|dashboard| dashboard.menu.as_mut()),
            self.pointer,
        ) {
            menu.hover = menu.click(x, y);
        }
    }

    /// The mouse in logical coordinates, for the next dashboard's hover.
    pub fn set_pointer(&mut self, point: Option<(i32, i32)>) {
        self.pointer = point;
    }

    /// Draw the glass dashboard instead of FFED3D's console (`enhancement.glass_dashboard`).
    pub fn set_glass(&mut self, on: bool) {
        self.glass = on;
    }

    /// Picking follows the dashboard actually shown on the previous frame. Classic and
    /// screens without a dashboard retain their original logical coordinates.
    pub fn dashboard_point(
        &self,
        settings: &DisplaySettings,
        x: i32,
        y: i32,
    ) -> Option<(i32, i32)> {
        if settings.graphics == Graphics::Modern {
            if let (Some(panel), Some(dashboard)) = (&self.panel, &self.dashboard) {
                return panel.logical_point(x, y, dashboard.top);
            }
        }
        Some((x, y))
    }

    /// Resolve station controls from the rows that were actually presented.
    pub fn projected_station_click(
        &self,
        rect: Rect,
        screen: crate::station::Screen,
        x: i32,
        y: i32,
    ) -> Option<crate::station::Hot> {
        let board = self.dashboard.as_ref()?.glass.as_ref()?.bulletin.as_ref()?;
        if !self.glass || board.view.screen != screen {
            return None;
        }
        crate::glass_dash::bulletin::click(rect, board, x, y)
    }

    /// The glass dashboard's ship-bay click, if one is waiting (see `ModernPanel`).
    pub fn take_glass_action(&self) -> Option<u8> {
        self.panel.as_ref()?.take_glass_action()
    }

    /// The glass dashboard's thrust lever with the left button `held` at logical row `y`.
    pub fn glass_lever(&self, y: Option<f32>, held: bool) -> i8 {
        self.panel
            .as_ref()
            .map_or(0, |panel| panel.glass_lever(y, held))
    }

    /// Whether FFED3D's 3-D console was read and will be drawn.
    pub fn has_panel(&self) -> bool {
        self.panel
            .as_ref()
            .is_some_and(crate::modern_panel::ModernPanel::uses_imported_art)
    }

    /// What went wrong reading upscaled or FFED3D textures since the last call.
    pub fn take_art_problems(&mut self) -> Vec<String> {
        self.gpu.take_art_problems()
    }

    /// Whether Modern graphics can draw the 3-D view on the GPU (opening it on first use). The
    /// game sets its model faces aside for the GPU only when this holds.
    pub fn gpu_available(&mut self) -> bool {
        self.gpu.available()
    }

    pub fn graphics_notice(&self) -> Option<&'static str> {
        self.graphics_notice.and_then(|(message, when)| {
            (when.elapsed() < std::time::Duration::from_secs(2)).then_some(message)
        })
    }

    /// Open the target GPU before capturing its first in-flight frame.
    pub fn prepare_engine_change(
        &mut self,
        settings: &mut DisplaySettings,
        active: Graphics,
    ) -> Option<String> {
        if active == settings.graphics || settings.graphics != Graphics::Modern {
            return None;
        }
        let result = try_engine_change(|| {
            self.gpu
                .renderer()
                .as_ref()
                .map(|_| ())
                .map_err(Clone::clone)
        });
        result.err().map(|error| {
            settings.graphics = active;
            self.graphics_notice = Some(("Graphics switch failed", std::time::Instant::now()));
            engine_change_error(Graphics::Modern, error)
        })
    }

    /// Keep the last working engine and its saved preference if the switch fails.
    pub fn present_engine_change(
        &mut self,
        window: &mut GameWindow,
        logical: &[u32],
        world: Option<&World>,
        settings: &mut DisplaySettings,
        active: &mut Graphics,
    ) -> Result<Option<String>, String> {
        let requested = settings.graphics;
        if requested == *active {
            self.present(window, logical, world, settings)?;
            return Ok(None);
        }
        match try_engine_change(|| self.present(window, logical, world, settings)) {
            Ok(presented) => {
                // A menu can draw before the target engine has rendered its 3-D view.
                if presented && (requested == Graphics::Classic || world.is_some()) {
                    *active = requested;
                    self.graphics_notice = Some((requested.label(), std::time::Instant::now()));
                    eprintln!("ENGINE SWITCH: active {}", requested.label());
                }
                Ok(None)
            }
            Err(error) => {
                settings.graphics = *active;
                self.graphics_notice = Some(("Graphics switch failed", std::time::Instant::now()));
                if requested == Graphics::Modern {
                    // The failed GPU work and its swapchain may be incomplete.
                    // Drop them in dependency order before the next frame.
                    #[cfg(windows)]
                    {
                        window.surface = None;
                        if let Some(messages) = &window.messages {
                            messages.set_direct(false);
                        }
                        window.recovering_surface = false;
                    }
                    self.gpu.reset_renderer();
                }
                self.reset();
                Ok(Some(engine_change_error(requested, error)))
            }
        }
    }

    /// The GPU adapter's name, or why there is none.
    pub fn gpu_description(&mut self) -> String {
        self.gpu.describe()
    }

    /// Forget the cached buffer (after the window is reopened).
    pub fn reset(&mut self) {
        self.valid = false;
    }

    #[cfg(windows)]
    fn present_live(
        &mut self,
        window: &mut GameWindow,
        logical: &[u32],
        world: Option<&World>,
        rect: Rect,
        size: (usize, usize),
    ) -> Result<Option<bool>, String> {
        use crate::modern_present::{Frame, WindowMessages, WindowSurface};
        if window.software_only
            || rect.width == 0
            || rect.height == 0
            || logical.len() < LOGICAL_WIDTH * LOGICAL_HEIGHT
        {
            return Ok(None);
        }
        if self.gpu.renderer_lost() {
            // Open a new device and swapchain; if that fails, Software takes over.
            eprintln!("The graphics device was lost; opening it again.");
            window.surface = None;
            self.gpu.reset_renderer();
        }
        let Ok(renderer) = self.gpu.renderer() else {
            return Ok(None);
        };
        if window.surface.is_none() {
            if window.messages.is_none() {
                match WindowMessages::install(&window.window) {
                    Ok(messages) => window.messages = Some(messages),
                    Err(error) => {
                        eprintln!(
                            "Modern window presentation: {error}; using the software presenter"
                        );
                        window.software_only = true;
                        return Ok(None);
                    }
                }
            }
            // SAFETY: GameWindow owns both objects and drops the surface first.
            match unsafe { WindowSurface::new(renderer, &window.window, size) } {
                Ok(surface) => {
                    window.surface = Some(surface);
                    window.messages.as_ref().unwrap().set_direct(true);
                    // FIFO controls presentation cadence. minifb only pumps input here.
                    window.window.set_target_fps(0);
                    if std::env::var_os("FFE_PROFILE_MODERN").is_some() {
                        eprintln!("MODERN presentation Vulkan swapchain");
                    }
                }
                Err(error) => {
                    eprintln!("Modern window presentation: {error}; using the software presenter");
                    window.software_only = true;
                    return Ok(None);
                }
            }
        }
        let surface = window.surface.as_mut().unwrap();
        let presented = match surface.acquire(renderer.device(), size) {
            Frame::Draw(frame) if self.loading_card => {
                window.recovering_surface = false;
                let renderer = self
                    .gpu
                    .renderer()
                    .as_ref()
                    .map_err(|error| error.clone())?;
                surface.draw_picture(renderer, frame, self.loading.frame(size.0, size.1));
                true
            }
            Frame::Draw(frame) => {
                window.recovering_surface = false;
                let profile = std::env::var_os("FFE_PROFILE_MODERN")
                    .is_some()
                    .then(std::time::Instant::now);
                let world = world.filter(|world| {
                    rect.height * world.rows() / LOGICAL_HEIGHT > 0
                        && world.snapshot.len() >= LOGICAL_WIDTH * LOGICAL_HEIGHT
                });
                let banner = world
                    .map(|world| self.gpu.render_intro_banner_live(world, rect))
                    .transpose()?
                    .flatten();
                let scene = world
                    .map(|world| self.gpu.render_live(world, rect, !self.startup_frame))
                    .transpose()?;
                if scene.is_some() {
                    self.startup_frame = false;
                }
                let scene_ms = profile.map(|start| start.elapsed().as_secs_f64() * 1000.0);
                let renderer = self
                    .gpu
                    .renderer()
                    .as_ref()
                    .map_err(|error| error.clone())?;
                surface.draw(
                    renderer,
                    frame,
                    world.zip(scene.as_ref()),
                    banner.as_ref(),
                    logical,
                    rect,
                    &mut self.modern,
                    self.panel.as_ref().zip(self.dashboard.as_ref()),
                    self.hologram.take().as_ref(),
                );
                if let (Some(start), Some(scene_ms)) = (profile, scene_ms) {
                    eprintln!(
                        "MODERN live ms scene+submit {scene_ms:.2} compose+present {:.2}",
                        start.elapsed().as_secs_f64() * 1000.0 - scene_ms
                    );
                }
                true
            }
            Frame::Retry => {
                std::thread::sleep(std::time::Duration::from_millis(16));
                false
            }
            Frame::Recreate => {
                window.surface = None;
                // Try recreating once before falling back to software for this window.
                window.software_only = window.recovering_surface;
                window.recovering_surface = true;
                return Ok((!window.software_only).then_some(false));
            }
        };
        window.window.update();
        Ok(Some(presented))
    }

    /// Decode and upload the opening scene's city art before presenting it.
    pub fn prepare_startup_frame(&mut self) {
        #[cfg(windows)]
        {
            self.startup_frame = true;
        }
    }

    /// Present Modern's loading screen, at the window's own size, while the
    /// scene renderer is being prepared.
    pub fn present_startup_loading(&mut self, window: &mut GameWindow) -> Result<(), String> {
        let (width, height) = window.get_size();
        if width == 0 || height == 0 {
            window.window.update();
            std::thread::sleep(std::time::Duration::from_millis(16));
            return Ok(());
        }
        // Keep it on the same swapchain that will present the scene.
        #[cfg(windows)]
        if !window.software_only && self.gpu.initialized() {
            self.modern.set_text(Default::default());
            self.dashboard = None;
            self.hologram = None;
            let whole = Rect {
                x: 0,
                y: 0,
                width,
                height,
            };
            // No page is drawn under it: `present_live` only wants one's size.
            let blank = vec![0; LOGICAL_WIDTH * LOGICAL_HEIGHT];
            self.loading_card = true;
            let shown = self.present_live(window, &blank, None, whole, (width, height));
            self.loading_card = false;
            match shown {
                Ok(Some(_)) => return Ok(()),
                Err(_) if self.gpu.renderer_lost() => return Ok(()),
                Err(error) => return Err(error),
                // A swapchain still holds the window: the next frame sorts it out.
                Ok(None) if window.surface.is_some() => {
                    window.window.update();
                    return Ok(());
                }
                Ok(None) => {}
            }
        }
        self.valid = false;
        window
            .window
            .update_with_buffer(self.loading.frame(width, height), width, height)
            .map_err(|error| format!("Window update: {error}"))
    }

    /// Scale the logical frame and present it. The black bars are only cleared
    /// when the window size or the fit rectangle changes.
    pub fn present(
        &mut self,
        window: &mut GameWindow,
        logical: &[u32],
        world: Option<&World>,
        settings: &DisplaySettings,
    ) -> Result<bool, String> {
        let size = window.get_size();
        if size.0 == 0 || size.1 == 0 {
            return Ok(false);
        }
        let rect = settings.rect(size);
        self.gpu.set_quality(settings.quality);
        #[cfg(not(windows))]
        if window.gpu.as_ref().is_some_and(|gpu| gpu.lost()) {
            eprintln!("The graphics device was lost; continuing with the CPU presenter.");
            window.gpu = None;
        }
        #[cfg(windows)]
        {
            let classic_lost = window.gpu.as_ref().is_some_and(|gpu| gpu.lost());
            if classic_lost {
                eprintln!("The graphics device was lost; continuing with the CPU presenter.");
            }
            if (settings.graphics == Graphics::Modern && window.gpu.is_some()) || classic_lost {
                *window = window.reopen_plain()?;
            }
            let was_direct = window.surface.is_some() || window.recovering_surface;
            if settings.graphics == Graphics::Modern {
                match self.present_live(window, logical, world, rect, size) {
                    Ok(Some(presented)) => return Ok(presented),
                    Ok(None) => {}
                    // Lost part-way through the frame: the next one reopens it.
                    Err(_) if self.gpu.renderer_lost() => return Ok(false),
                    Err(error) => return Err(error),
                }
            }
            if was_direct || window.surface.is_some() {
                // The Windows compositor can retain the last Vulkan image
                // over GDI when changing to Classic or recovering without Vulkan.
                let mut software = window.reopen_plain()?;
                self.present_software(&mut software, logical, world, settings, rect, size)?;
                *window = software;
                return Ok(true);
            }
        }
        self.present_software(window, logical, world, settings, rect, size)?;
        Ok(true)
    }

    fn present_software(
        &mut self,
        window: &mut GameWindow,
        logical: &[u32],
        world: Option<&World>,
        settings: &DisplaySettings,
        rect: Rect,
        size: (usize, usize),
    ) -> Result<(), String> {
        if settings.graphics == Graphics::Classic {
            self.size = size;
            self.rect = rect;
            self.valid = false;
            if let Some(gpu) = window.gpu.as_mut() {
                // The GPU scales into the same rectangle; minifb only pumps events and paces.
                gpu.present(logical, settings, size)?;
                window.window.update();
                return Ok(());
            }
            // Software mode offers Nearest alone (Hardware has the other filters, so a window
            // that asked for Hardware but found no GPU shows Nearest too).
            let software = DisplaySettings {
                filter: Filter::Nearest,
                ..*settings
            };
            compose(logical, &software, size.0, size.1, &mut self.buffer);
        } else {
            if !self.valid || self.size != size || self.rect != rect {
                self.buffer.clear();
                self.buffer.resize(size.0 * size.1, 0);
                self.size = size;
                self.rect = rect;
                self.valid = true;
            }
            if rect.width < size.0 {
                for row in self
                    .buffer
                    .chunks_exact_mut(size.0)
                    .skip(rect.y)
                    .take(rect.height)
                {
                    row[..rect.x].fill(0);
                    row[rect.x + rect.width..].fill(0);
                }
            }
            self.modern.render(logical, &mut self.buffer, size.0, rect);
            if let Some(world) = world {
                let frame = self.modern.frame(logical);
                self.gpu
                    .render(frame, world, &mut self.buffer, size.0, rect)?;
            }
            self.modern.finish(&mut self.buffer, size.0, rect);
            if let (Some(panel), Some(dashboard)) = (&self.panel, &self.dashboard) {
                panel.draw(&mut self.buffer, size.0, rect, dashboard, &mut self.modern);
            }
        }
        window
            .window
            .update_with_buffer(&self.buffer, size.0, size.1)
            .map_err(|error| format!("Window update: {error}"))?;
        Ok(())
    }
}

fn engine_change_error(requested: Graphics, error: String) -> String {
    eprintln!("ENGINE SWITCH: {}: {error}", requested.label());
    format!(
        "Could not switch to {}. Previous engine kept.",
        requested.label()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_change_reports_errors_and_renderer_panics() {
        assert_eq!(try_engine_change(|| Ok(42)), Ok(42));
        assert_eq!(
            try_engine_change(|| Err::<(), _>("surface unavailable".to_owned())),
            Err("surface unavailable".to_owned())
        );
        assert_eq!(
            try_engine_change::<()>(|| panic!("validation failure")),
            Err("validation failure".to_owned())
        );
    }

    #[test]
    fn the_engines_share_the_frame_and_only_modern_smooths_it() {
        // A frame with a diagonal staircase: the two engines show the same logical pixels,
        // the frame itself is never written, and a flat area stays the same colour.
        let mut logical = vec![0x0c0c4cu32; LOGICAL_WIDTH * LOGICAL_HEIGHT];
        for step in 0..100 {
            for x in 0..=step {
                logical[step * LOGICAL_WIDTH + x + 100] = 0xffffff;
            }
        }
        let before = logical.clone();
        let classic = DisplaySettings::default();
        let modern = DisplaySettings {
            graphics: Graphics::Modern,
            ..classic
        };
        let (mut a, mut b) = (Vec::new(), Vec::new());
        compose(&logical, &classic, 1280, 960, &mut a);
        compose(&logical, &modern, 1280, 960, &mut b);
        assert_eq!(logical, before);
        assert_ne!(a, b);
        // Far from the staircase the two agree exactly.
        assert_eq!(a[900 * 1280 + 40], b[900 * 1280 + 40]);
        // Classic is the original's blocky nearest scaling; Modern adds in-between shades on
        // the edge only.
        let shades = |image: &[u32]| {
            let mut seen: Vec<u32> = image.to_vec();
            seen.sort_unstable();
            seen.dedup();
            seen.len()
        };
        assert_eq!(shades(&a), 2);
        assert!(shades(&b) > 2);
    }

    #[test]
    fn the_two_pixel_shapes_are_4_3_dos_and_widescreen() {
        // The widescreen option was called `square`; files that say so still load.
        assert_eq!(PixelAspect::from_key("wide"), Some(PixelAspect::Wide));
        assert_eq!(PixelAspect::from_key("square"), Some(PixelAspect::Wide));
        assert_eq!(PixelAspect::from_key("dos-4:3"), Some(PixelAspect::Dos43));
        assert_eq!(
            PixelAspect::from_key(PixelAspect::Wide.key()),
            Some(PixelAspect::Wide)
        );
        assert_eq!(PixelAspect::from_key("tall"), None);
        // 320x200 shown as 4:3 (320x240) or as it is, 16:10.
        assert_eq!(PixelAspect::Dos43.base_height(), 240);
        assert_eq!(PixelAspect::Wide.base_height(), 200);
        assert_eq!(crate::prefs::ASPECT_LABELS, ["4:3 DOS", "Widescreen"]);
    }

    #[test]
    fn the_window_centre_is_not_the_old_fixed_steering_point() {
        // Classic mouse steering measures each frame's movement from where the
        // re-centred cursor lands. It used to assume logical (160, 79); the real
        // centre of the 320x200 picture is (160, 100), so the difference of
        // (0, 21) was read as mouse movement every frame and turned the ship on
        // its own. The centre of any window maps to the centre of the picture.
        let settings = DisplaySettings::default();
        for (width, height) in [(1280usize, 960usize), (1600, 1200), (1920, 1080)] {
            let centre = logical_point(
                &settings,
                (width / 2) as f32,
                (height / 2) as f32,
                (width, height),
            )
            .unwrap();
            assert_eq!(centre, (160, 100), "{width}x{height}");
            assert_ne!(centre, (160, 79));
        }
    }

    #[test]
    fn software_is_the_default_and_the_mode_decides_the_filters() {
        assert_eq!(DisplaySettings::default().render, RenderMode::Software);
        let software = [Filter::Nearest];
        let hardware_only = [
            Filter::Linear,
            Filter::XbrzX2,
            Filter::Scale2x,
            Filter::Sharp,
            Filter::Bicubic,
        ];
        for filter in software {
            assert!(filter.available(RenderMode::Software), "{filter:?}");
            assert!(filter.available(RenderMode::Hardware), "{filter:?}");
        }
        for filter in hardware_only {
            assert!(!filter.available(RenderMode::Software), "{filter:?}");
            assert!(filter.available(RenderMode::Hardware), "{filter:?}");
        }
        // The mode is saved with the other display options, and an old file without it is Software.
        let hardware = DisplaySettings {
            render: RenderMode::Hardware,
            ..DisplaySettings::default()
        };
        assert!(hardware.to_config().contains("render=hardware\n"));
        assert_eq!(
            DisplaySettings::from_config(&hardware.to_config()),
            Some(hardware)
        );
        assert_eq!(
            DisplaySettings::from_config("scale=3\n").map(|settings| settings.render),
            Some(RenderMode::Software)
        );
        assert_eq!(DisplaySettings::from_config("render=gpu\n"), None);
        // Only Hardware asks for a GPU surface.
        assert!(!window_request(&DisplaySettings::default(), false).gpu);
        assert!(window_request(&hardware, false).gpu);
    }

    #[test]
    fn the_defaults_are_the_ports_existing_1280x960_4_3_window() {
        let settings = DisplaySettings::default();
        assert_eq!(settings.unit_size(), (320, 240));
        assert_eq!(settings.window_size(), (1280, 960));
        assert_eq!(settings.scale, 4);
        assert_eq!(settings.filter, Filter::Nearest);
    }

    #[test]
    fn integer_fits_are_centred_with_letterbox_bars() {
        let settings = DisplaySettings::default();
        assert_eq!(
            settings.rect((1280, 960)),
            Rect {
                x: 0,
                y: 0,
                width: 1280,
                height: 960
            }
        );
        // 1920x1080: the largest 4:3 integer step is 4x, 1280x960.
        assert_eq!(
            settings.rect((1920, 1080)),
            Rect {
                x: 320,
                y: 60,
                width: 1280,
                height: 960
            }
        );
        // 1000x700: only 2x (640x480) fits.
        assert_eq!(
            settings.rect((1000, 700)),
            Rect {
                x: 180,
                y: 110,
                width: 640,
                height: 480
            }
        );
        // A window smaller than the frame falls back to the whole frame.
        assert_eq!(
            settings.rect((200, 150)),
            Rect {
                x: 0,
                y: 0,
                width: 200,
                height: 150
            }
        );
        // Square pixels at 1920x1080 give a 5x 1600x1000 fit.
        let square = DisplaySettings {
            aspect: PixelAspect::Wide,
            ..settings
        };
        assert_eq!(
            square.rect((1920, 1080)),
            Rect {
                x: 160,
                y: 40,
                width: 1600,
                height: 1000
            }
        );
    }

    #[test]
    fn modern_fills_the_window_whatever_the_fit_and_shape() {
        // The Modern dashboard is laid out for the window's shape, so neither
        // the fit nor the pixel shape may leave bars around it.
        for fit in [FitMode::PixelPerfect, FitMode::FillWindow] {
            for aspect in [PixelAspect::Dos43, PixelAspect::Wide] {
                let modern = DisplaySettings {
                    fit,
                    aspect,
                    graphics: Graphics::Modern,
                    ..DisplaySettings::default()
                };
                for (width, height) in [(1920, 1080), (1280, 960), (2560, 1080), (800, 600)] {
                    let rect = modern.rect((width, height));
                    assert_eq!(
                        rect,
                        Rect {
                            x: 0,
                            y: 0,
                            width,
                            height
                        },
                        "{fit:?} {aspect:?} {width}x{height}"
                    );
                    // The whole window maps onto the logical frame: no dead bars.
                    assert_eq!(
                        logical_point(&modern, 0.0, 0.0, (width, height)),
                        Some((0, 0))
                    );
                    assert_eq!(
                        logical_point(
                            &modern,
                            width as f32 - 1.0,
                            height as f32 - 1.0,
                            (width, height)
                        ),
                        Some((LOGICAL_WIDTH as i32 - 1, LOGICAL_HEIGHT as i32 - 1))
                    );
                }
            }
        }
        // Classic still letterboxes.
        let classic = DisplaySettings::default();
        assert_eq!(classic.rect((1920, 1080)).width, 1280);
    }

    #[test]
    fn fill_window_preserves_the_display_aspect() {
        let settings = DisplaySettings {
            fit: FitMode::FillWindow,
            ..DisplaySettings::default()
        };
        // 4:3 in a 16:9 window: full height, bars left and right.
        assert_eq!(
            settings.rect((1920, 1080)),
            Rect {
                x: 240,
                y: 0,
                width: 1440,
                height: 1080
            }
        );
        let square = DisplaySettings {
            aspect: PixelAspect::Wide,
            ..settings
        };
        // 16:10 in a 16:9 window: full height, narrower bars.
        assert_eq!(
            square.rect((1920, 1080)),
            Rect {
                x: 96,
                y: 0,
                width: 1728,
                height: 1080
            }
        );
        // A tall window: full width, bars above and below.
        assert_eq!(
            settings.rect((1000, 1000)),
            Rect {
                x: 0,
                y: 125,
                width: 1000,
                height: 750
            }
        );
    }

    #[test]
    fn nearest_scaling_repeats_each_logical_pixel() {
        let mut logical = vec![0u32; LOGICAL_WIDTH * LOGICAL_HEIGHT];
        for (index, pixel) in logical.iter_mut().enumerate() {
            *pixel = index as u32;
        }
        let settings = DisplaySettings {
            scale: 2,
            ..DisplaySettings::default()
        };
        let mut target = Vec::new();
        compose(&logical, &settings, 640, 480, &mut target);
        // The 4:3 correction stretches 200 rows to 480.
        assert_eq!(target[0], 0);
        assert_eq!(target[1], 0);
        assert_eq!(target[2], 1);
        assert_eq!(target[640], 0);
        assert_eq!(target[641], 0);
        // Row 2 samples source row 0 as well (2.4 rows per source row).
        assert_eq!(target[640 * 2], 0);
        assert_eq!(target[640 * 2 + 2], 1);
        // Every destination pixel is a source pixel value.
        assert!(target.iter().all(|pixel| (*pixel as usize) < logical.len()));
        assert_eq!(target.len(), 640 * 480);
    }

    #[test]
    fn linear_scaling_blends_a_fractional_fit() {
        let mut logical = vec![0u32; LOGICAL_WIDTH * LOGICAL_HEIGHT];
        for (index, pixel) in logical.iter_mut().enumerate() {
            *pixel = if index % LOGICAL_WIDTH < LOGICAL_WIDTH / 2 {
                0x00_00_00
            } else {
                0xff_ff_ff
            };
        }
        let settings = DisplaySettings {
            fit: FitMode::FillWindow,
            filter: Filter::Linear,
            ..DisplaySettings::default()
        };
        let mut target = Vec::new();
        // 1000x750 is a 3.125x fit of 4:3, so samples land between pixels.
        compose(&logical, &settings, 1000, 750, &mut target);
        assert_eq!(target.len(), 1000 * 750);
        assert!(target.contains(&0x00_00_00));
        assert!(target.contains(&0xff_ff_ff));
        assert!(
            target
                .iter()
                .any(|pixel| *pixel != 0 && *pixel != 0xff_ff_ff),
            "a linear fit produces intermediate channels"
        );
    }

    #[test]
    fn logical_points_follow_the_fit_and_ignore_the_bars() {
        let settings = DisplaySettings::default();
        assert_eq!(
            logical_point(&settings, 640.0, 480.0, (1280, 960)),
            Some((160, 100))
        );
        assert_eq!(
            logical_point(&settings, 300.0, 408.0, (1280, 960)),
            Some((75, 85))
        );
        // The 1920x1080 letterbox is 320 pixels wide.
        assert_eq!(logical_point(&settings, 100.0, 500.0, (1920, 1080)), None);
        assert_eq!(
            logical_point(&settings, 320.0 + 640.0, 60.0 + 480.0, (1920, 1080)),
            Some((160, 100))
        );
        // Square pixels change the vertical mapping.
        let square = DisplaySettings {
            aspect: PixelAspect::Wide,
            ..settings
        };
        assert_eq!(
            logical_point(&square, 640.0, 400.0, (1280, 960)),
            Some((160, 80))
        );
    }

    #[test]
    fn a_saved_xbrz_3x_loads_as_xbrz_2x() {
        let settings = DisplaySettings::from_config("filter=xbrz-3x\n").unwrap();
        assert_eq!(settings.filter, Filter::XbrzX2);
    }

    #[test]
    fn the_config_round_trips_and_rejects_bad_values() {
        for filter in [
            Filter::Nearest,
            Filter::Linear,
            Filter::XbrzX2,
            Filter::Scale2x,
            Filter::Sharp,
            Filter::Bicubic,
        ] {
            let settings = DisplaySettings {
                scale: 3,
                fit: FitMode::FillWindow,
                filter,
                aspect: PixelAspect::Wide,
                scanlines: true,
                render: RenderMode::Hardware,
                graphics: crate::modern::Graphics::Classic,
                quality: crate::quality::Quality::preset(crate::quality::Preset::Medium),
            };
            assert_eq!(
                DisplaySettings::from_config(&settings.to_config()),
                Some(settings)
            );
        }
        assert_eq!(
            DisplaySettings::from_config("scale=2\n"),
            Some(DisplaySettings {
                scale: 2,
                ..DisplaySettings::default()
            })
        );
        assert_eq!(DisplaySettings::from_config("scale=0\n"), None);
        assert_eq!(DisplaySettings::from_config("scale=7\n"), None);
        assert_eq!(DisplaySettings::from_config("filter=aniso\n"), None);
        assert_eq!(DisplaySettings::from_config("nonsense\n"), None);
        // Unknown keys are ignored so older builds can read newer files.
        assert_eq!(
            DisplaySettings::from_config("future=1\nscale=2\n"),
            Some(DisplaySettings {
                scale: 2,
                ..DisplaySettings::default()
            })
        );
    }

    #[test]
    fn modern_graphics_is_hardware_and_makes_its_own_surface() {
        let settings = DisplaySettings::from_config("graphics=modern\nrender=software\n").unwrap();
        assert_eq!(settings.graphics, crate::modern::Graphics::Modern);
        assert_eq!(settings.render, RenderMode::Hardware);
        // The Classic scaler's surface must not be on the window Modern draws to.
        assert!(!window_request(&settings, false).gpu);
    }

    #[test]
    fn every_scale_is_a_positive_window() {
        for scale in MIN_SCALE..=MAX_SCALE {
            let settings = DisplaySettings {
                scale,
                ..DisplaySettings::default()
            };
            assert_eq!(
                settings.window_size(),
                (320 * scale as usize, 240 * scale as usize)
            );
            assert_eq!(window_request(&settings, false).width, 320 * scale as usize);
        }
    }
}
