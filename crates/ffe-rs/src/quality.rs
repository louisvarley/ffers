//! The Modern engine's cost settings: what the picture asks of the graphics card. The launcher's
//! Display page offers them as a preset and as single switches, so a slower card can give up
//! the dearest touches first. Presentation only: nothing here reaches the simulation, its saves
//! or its random numbers.
//!
//! The default is `High` (the look Modern had before these settings existed).

/// Samples per pixel of the multisampled picture.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Msaa {
    Off,
    X2,
    X4,
}

impl Msaa {
    pub const ALL: [Self; 3] = [Self::Off, Self::X2, Self::X4];

    pub fn key(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::X2 => "2x",
            Self::X4 => "4x",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|value| value.key() == key)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::X2 => "2x",
            Self::X4 => "4x",
        }
    }

    pub fn samples(self) -> u32 {
        match self {
            Self::Off => 1,
            Self::X2 => 2,
            Self::X4 => 4,
        }
    }
}

/// How well the sun's shadows are drawn.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shadows {
    Off,
    Low,
    High,
    Ultra,
}

impl Shadows {
    pub const ALL: [Self; 4] = [Self::Off, Self::Low, Self::High, Self::Ultra];

    pub fn key(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Low => "low",
            Self::High => "high",
            Self::Ultra => "ultra",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|value| value.key() == key)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Low => "Low",
            Self::High => "High",
            Self::Ultra => "Ultra",
        }
    }

    /// The shadow map's side in texels (0 draws no shadows).
    pub fn size(self) -> u32 {
        match self {
            Self::Off => 0,
            Self::Low => 1024,
            Self::High => 2048,
            Self::Ultra => 4096,
        }
    }
}

/// How many times the picture's size the 3-D view is drawn at: below 1x it is drawn smaller and
/// enlarged (the cheap way to a smooth frame rate), above 1x larger and filtered down.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Detail {
    Half,
    ThreeQuarters,
    Native,
    Fine,
    Finest,
}

impl Detail {
    pub const ALL: [Self; 5] = [
        Self::Half,
        Self::ThreeQuarters,
        Self::Native,
        Self::Fine,
        Self::Finest,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::Half => "0.5x",
            Self::ThreeQuarters => "0.75x",
            Self::Native => "1x",
            Self::Fine => "1.5x",
            Self::Finest => "2x",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|value| value.key() == key)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Half => "0.5x",
            Self::ThreeQuarters => "0.75x",
            Self::Native => "Native",
            Self::Fine => "1.5x",
            Self::Finest => "2x",
        }
    }

    pub fn factor(self) -> f32 {
        match self {
            Self::Half => 0.5,
            Self::ThreeQuarters => 0.75,
            Self::Native => 1.0,
            Self::Fine => 1.5,
            Self::Finest => 2.0,
        }
    }
}

/// Whether the flight view's frames are blended over the last one, reprojected by the
/// eye's movement: edges stop shimmering and moving ships settle.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Taa {
    Off,
    On,
}

impl Taa {
    pub const ALL: [Self; 2] = [Self::Off, Self::On];

    pub fn key(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::On => "on",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|value| value.key() == key)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::On => "On",
        }
    }
}

/// The largest size of a texture drawn: smaller ones cost the graphics card less memory and
/// bandwidth (the city's art is held at 2048, 1024 or 512 pixels by distance).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Textures {
    Low,
    Medium,
    High,
}

impl Textures {
    pub const ALL: [Self; 3] = [Self::Low, Self::Medium, Self::High];

    pub fn key(self) -> &'static str {
        match self {
            Self::Low => "512",
            Self::Medium => "1024",
            Self::High => "2048",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|value| value.key() == key)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Low => "Low (512)",
            Self::Medium => "Medium (1024)",
            Self::High => "High (2048)",
        }
    }

    /// The side in pixels.
    pub fn size(self) -> u32 {
        match self {
            Self::Low => 512,
            Self::Medium => 1024,
            Self::High => 2048,
        }
    }
}

/// Whether the picture's size follows the frame rate: when frames run late the 3-D view is drawn
/// smaller (down to half size), and larger again when there is time to spare.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Dynamic {
    Off,
    /// Hold 60 frames a second.
    Fps60,
    /// Hold 30 frames a second.
    Fps30,
}

impl Dynamic {
    pub const ALL: [Self; 3] = [Self::Off, Self::Fps60, Self::Fps30];

    pub fn key(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Fps60 => "60",
            Self::Fps30 => "30",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|value| value.key() == key)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Fps60 => "60 fps",
            Self::Fps30 => "30 fps",
        }
    }

    /// The frame time to hold, in milliseconds.
    pub fn target_ms(self) -> Option<f32> {
        match self {
            Self::Off => None,
            Self::Fps60 => Some(1000.0 / 60.0),
            Self::Fps30 => Some(1000.0 / 30.0),
        }
    }
}

/// A named set of the choices below.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Preset {
    Low,
    Medium,
    High,
    Ultra,
    /// Any other mix.
    Custom,
}

impl Preset {
    /// The ones that can be picked, cheapest first.
    pub const NAMED: [Self; 4] = [Self::Low, Self::Medium, Self::High, Self::Ultra];

    pub fn label(self) -> &'static str {
        match self {
            Self::Low => "Low",
            Self::Medium => "Medium",
            Self::High => "High",
            Self::Ultra => "Ultra",
            Self::Custom => "Custom",
        }
    }
}

/// Every cost choice. `Default` is [`Preset::High`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Quality {
    pub msaa: Msaa,
    pub shadows: Shadows,
    pub detail: Detail,
    /// Bright parts glow.
    pub bloom: bool,
    /// Buildings and craft take the sky's and the city's light, not only the sun's.
    pub ambient_light: bool,
    /// Buildings are shaded where their own shape and the ground shut out the sky (worked out
    /// when a model is first loaded, so it costs a moment then and nothing per frame).
    pub occlusion: bool,
    /// The flight view's frames are accumulated in a reprojected history.
    pub taa: Taa,
    /// The picture's size follows the frame rate.
    pub dynamic: Dynamic,
    /// The largest texture drawn.
    pub textures: Textures,
}

impl Default for Quality {
    fn default() -> Self {
        Self::preset(Preset::High)
    }
}

impl Quality {
    pub fn preset(preset: Preset) -> Self {
        match preset {
            Preset::Low => Self {
                msaa: Msaa::Off,
                shadows: Shadows::Off,
                detail: Detail::ThreeQuarters,
                bloom: false,
                ambient_light: false,
                occlusion: false,
                taa: Taa::Off,
                dynamic: Dynamic::Fps60,
                textures: Textures::Low,
            },
            Preset::Medium => Self {
                msaa: Msaa::X2,
                shadows: Shadows::Low,
                detail: Detail::Native,
                bloom: true,
                ambient_light: true,
                occlusion: true,
                taa: Taa::Off,
                dynamic: Dynamic::Fps60,
                textures: Textures::Medium,
            },
            Preset::High | Preset::Custom => Self {
                msaa: Msaa::X4,
                shadows: Shadows::High,
                detail: Detail::Native,
                bloom: true,
                ambient_light: true,
                occlusion: true,
                taa: Taa::On,
                dynamic: Dynamic::Off,
                textures: Textures::High,
            },
            Preset::Ultra => Self {
                msaa: Msaa::X4,
                shadows: Shadows::Ultra,
                detail: Detail::Fine,
                bloom: true,
                ambient_light: true,
                occlusion: true,
                taa: Taa::On,
                dynamic: Dynamic::Off,
                textures: Textures::High,
            },
        }
    }

    /// The preset these choices are exactly, else [`Preset::Custom`].
    pub fn preset_of(self) -> Preset {
        Preset::NAMED
            .into_iter()
            .find(|preset| Self::preset(*preset) == self)
            .unwrap_or(Preset::Custom)
    }

    /// What the renderer must be built with. The rest can change between frames.
    pub fn renderer(self) -> ffe_render::Quality {
        ffe_render::Quality {
            samples: self.msaa.samples(),
            shadow_size: self.shadows.size(),
            occlusion: self.occlusion,
            taa: self.taa == Taa::On,
        }
    }

    /// The persistable lines (`display.cfg` keys).
    pub fn to_config(self) -> String {
        format!(
            "msaa={}\nshadows={}\ndetail={}\nbloom={}\nambient_light={}\nocclusion={}\ntaa={}\ndynamic={}\ntextures={}\n",
            self.msaa.key(),
            self.shadows.key(),
            self.detail.key(),
            on_off(self.bloom),
            on_off(self.ambient_light),
            on_off(self.occlusion),
            self.taa.key(),
            self.dynamic.key(),
            self.textures.key(),
        )
    }

    /// Read one key. `None` when the key is not one of these; `Some(false)` when it is but the
    /// value is bad (the file is then rejected, as for the other display keys).
    pub fn set(&mut self, key: &str, value: &str) -> Option<bool> {
        let ok = match key {
            "msaa" => Msaa::from_key(value).map(|v| self.msaa = v).is_some(),
            "shadows" => Shadows::from_key(value).map(|v| self.shadows = v).is_some(),
            "detail" => Detail::from_key(value).map(|v| self.detail = v).is_some(),
            "bloom" => on_off_value(value).map(|v| self.bloom = v).is_some(),
            "ambient_light" => on_off_value(value)
                .map(|v| self.ambient_light = v)
                .is_some(),
            "occlusion" => on_off_value(value).map(|v| self.occlusion = v).is_some(),
            "taa" => Taa::from_key(value).map(|v| self.taa = v).is_some(),
            "textures" => Textures::from_key(value)
                .map(|v| self.textures = v)
                .is_some(),
            "dynamic" => Dynamic::from_key(value).map(|v| self.dynamic = v).is_some(),
            _ => return None,
        };
        Some(ok)
    }
}

/// The sizes the picture steps through, largest first.
const SCALE_STEPS: [f32; 6] = [1.0, 0.9, 0.8, 0.7, 0.6, 0.5];
/// Frames looked at before a decision.
const WINDOW: usize = 24;
/// A gap longer than this is a pause (a menu, a stall), not a frame.
const PAUSE_MS: f32 = 250.0;

/// Chooses how large to draw the 3-D view so that frames keep their time, from the time between
/// frames the window sees. It steps down when frames run late and tries a step up when they have
/// kept their time for a while, backing off for longer each time a try fails. Presentation only.
#[derive(Debug)]
pub struct DynamicScale {
    step: usize,
    last: Option<std::time::Instant>,
    gaps: Vec<f32>,
    /// Seconds frames must keep their time before a step up is tried.
    wait: f32,
    /// Seconds frames have kept their time since the last change.
    calm: f32,
    /// Set after a step up: the first window then decides if it was too much.
    trying: bool,
}

impl Default for DynamicScale {
    fn default() -> Self {
        Self {
            step: 0,
            last: None,
            gaps: Vec::new(),
            wait: Self::FIRST_WAIT,
            calm: 0.0,
            trying: false,
        }
    }
}

impl DynamicScale {
    const FIRST_WAIT: f32 = 4.0;
    const LONGEST_WAIT: f32 = 32.0;

    /// The factor to draw the 3-D view at, 1 for its normal size.
    pub fn scale(&self) -> f32 {
        SCALE_STEPS[self.step]
    }

    /// A frame is being drawn at `now`; `target_ms` is the time to hold (`None`: leave the size).
    /// Returns the factor for it.
    pub fn frame(&mut self, now: std::time::Instant, target_ms: Option<f32>) -> f32 {
        let Some(target) = target_ms else {
            *self = Self::default();
            return 1.0;
        };
        let gap = self
            .last
            .replace(now)
            .map(|last| now.duration_since(last).as_secs_f32() * 1000.0);
        let Some(gap) = gap.filter(|gap| *gap < PAUSE_MS) else {
            self.gaps.clear();
            return self.scale();
        };
        self.gaps.push(gap);
        if self.gaps.len() < WINDOW {
            return self.scale();
        }
        let total = self.gaps.iter().sum::<f32>();
        let mean = total / self.gaps.len() as f32;
        let seconds = total / 1000.0;
        self.gaps.clear();
        if mean > target * 1.12 {
            // Late: smaller. A step up that was too much waits longer next time.
            if self.trying {
                self.wait = (self.wait * 2.0).min(Self::LONGEST_WAIT);
            }
            self.trying = false;
            self.calm = 0.0;
            self.step = (self.step + 1).min(SCALE_STEPS.len() - 1);
        } else {
            if self.trying {
                // The step up held: the wait can come back down.
                self.wait = Self::FIRST_WAIT;
                self.trying = false;
            }
            self.calm += seconds;
            if self.step > 0 && self.calm >= self.wait {
                self.step -= 1;
                self.calm = 0.0;
                self.trying = true;
            }
        }
        self.scale()
    }
}

fn on_off(value: bool) -> &'static str {
    if value {
        "on"
    } else {
        "off"
    }
}

fn on_off_value(value: &str) -> Option<bool> {
    match value {
        "on" | "true" | "1" => Some(true),
        "off" | "false" | "0" => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Feed `frames` frames `gap_ms` apart; returns the scale at the end and the clock.
    fn run(
        scale: &mut DynamicScale,
        mut now: std::time::Instant,
        frames: usize,
        gap_ms: f32,
        target: Option<f32>,
    ) -> (f32, std::time::Instant) {
        let mut factor = scale.scale();
        for _ in 0..frames {
            now += std::time::Duration::from_secs_f32(gap_ms / 1000.0);
            factor = scale.frame(now, target);
        }
        (factor, now)
    }

    #[test]
    fn late_frames_shrink_the_picture_and_calm_ones_grow_it_back() {
        let target = Some(1000.0 / 60.0);
        let mut scale = DynamicScale::default();
        let start = std::time::Instant::now();
        // Frames at 25 ms: smaller, step by step, never below half.
        let (factor, now) = run(&mut scale, start, WINDOW * 12, 25.0, target);
        assert_eq!(factor, 0.5);
        // Frames that keep their time: after a few seconds it grows a step, and on.
        let (factor, now) = run(&mut scale, now, 60 * 5, 16.6, target);
        assert!(factor > 0.5 && factor < 1.0, "{factor}");
        let (factor, _) = run(&mut scale, now, 60 * 120, 16.6, target);
        assert_eq!(factor, 1.0);
    }

    #[test]
    fn a_step_up_that_fails_backs_off_for_longer() {
        let target = Some(1000.0 / 60.0);
        let mut scale = DynamicScale::default();
        let now = std::time::Instant::now();
        let (_, now) = run(&mut scale, now, WINDOW * 2, 22.0, target);
        let low = scale.scale();
        assert!(low < 1.0);
        // Calm frames until the step up is tried.
        let mut now = now;
        while scale.scale() <= low {
            now += std::time::Duration::from_millis(17);
            scale.frame(now, target);
        }
        // The step up was too much.
        let (_, _) = run(&mut scale, now, WINDOW, 22.0, target);
        assert_eq!(scale.scale(), low);
        assert!(scale.wait > DynamicScale::FIRST_WAIT);
    }

    #[test]
    fn pauses_and_an_off_setting_leave_the_size_alone() {
        let mut scale = DynamicScale::default();
        let now = std::time::Instant::now();
        // A half-second gap is a pause, not a slow frame.
        let (factor, _) = run(&mut scale, now, WINDOW * 3, 500.0, Some(16.7));
        assert_eq!(factor, 1.0);
        // Off: always full size.
        let (factor, _) = run(&mut scale, now, WINDOW * 3, 40.0, None);
        assert_eq!(factor, 1.0);
    }

    #[test]
    fn the_default_is_the_high_preset_and_presets_are_distinct() {
        assert_eq!(Quality::default().preset_of(), Preset::High);
        let all: Vec<_> = Preset::NAMED.map(Quality::preset).to_vec();
        for (i, a) in all.iter().enumerate() {
            for b in &all[i + 1..] {
                assert_ne!(a, b);
            }
            assert_eq!(a.preset_of(), Preset::NAMED[i]);
        }
        let mixed = Quality {
            bloom: false,
            ..Quality::default()
        };
        assert_eq!(mixed.preset_of(), Preset::Custom);
    }

    #[test]
    fn the_choices_round_trip_through_their_keys() {
        for preset in Preset::NAMED {
            let wanted = Quality::preset(preset);
            let mut read = Quality::preset(Preset::Low);
            for line in wanted.to_config().lines() {
                let (key, value) = line.split_once('=').unwrap();
                assert_eq!(read.set(key, value), Some(true), "{line}");
            }
            assert_eq!(read, wanted);
        }
        let mut quality = Quality::default();
        assert_eq!(quality.set("msaa", "8x"), Some(false));
        assert_eq!(quality.set("scale", "2"), None);
        assert_eq!(quality, Quality::default());
    }

    #[test]
    fn the_renderer_gets_the_dear_choices_only() {
        let off = Quality::preset(Preset::Low).renderer();
        assert_eq!((off.samples, off.shadow_size), (1, 0));
        let high = Quality::default().renderer();
        assert_eq!((high.samples, high.shadow_size), (4, 2048));
    }
}
