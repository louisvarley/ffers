//! Recording and replaying a play session's input.
//!
//! Every frame the game takes one [`Frame`]: the frame time, the window size, whether
//! the window is active, the keys down and pressed, and the mouse. `--record FILE`
//! writes each frame as a line of text; `--replay FILE` feeds the recorded frames back
//! in place of the live input (and their frame times in place of the clock), so the
//! same keys, clicks and timings reach the game again.
//!
//! The file is plain text, one frame a line:
//! `dt|width,height|active|down|pressed|repeated|mouse|buttons`, with keys by name
//! (`Enter`, `A`, `LeftShift`), the mouse as `x,y` (or `-`) and the buttons as `L`/`R`.

use crate::display::GameWindow;
use minifb::{Key, KeyRepeat, MouseButton, MouseMode};
use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::Path;

const HEADER: &str = "ffe-rs input v1";
/// The prefix of a recording's preference lines (the `saves/config.cfg` text).
const CONFIG_PREFIX: &str = "# config: ";

#[rustfmt::skip]
const ALL_KEYS: &[Key] = &[
    Key::Key0, Key::Key1, Key::Key2, Key::Key3, Key::Key4, Key::Key5, Key::Key6, Key::Key7,
    Key::Key8, Key::Key9, Key::A, Key::B, Key::C, Key::D, Key::E, Key::F, Key::G, Key::H,
    Key::I, Key::J, Key::K, Key::L, Key::M, Key::N, Key::O, Key::P, Key::Q, Key::R, Key::S,
    Key::T, Key::U, Key::V, Key::W, Key::X, Key::Y, Key::Z, Key::F1, Key::F2, Key::F3,
    Key::F4, Key::F5, Key::F6, Key::F7, Key::F8, Key::F9, Key::F10, Key::F11, Key::F12,
    Key::F13, Key::F14, Key::F15, Key::Down, Key::Left, Key::Right, Key::Up, Key::Apostrophe,
    Key::Backquote, Key::Backslash, Key::Comma, Key::Equal, Key::LeftBracket, Key::Minus,
    Key::Period, Key::RightBracket, Key::Semicolon, Key::Slash, Key::Backspace, Key::Delete,
    Key::End, Key::Enter, Key::Escape, Key::Home, Key::Insert, Key::Menu, Key::PageDown,
    Key::PageUp, Key::Pause, Key::Space, Key::Tab, Key::NumLock, Key::CapsLock,
    Key::ScrollLock, Key::LeftShift, Key::RightShift, Key::LeftCtrl, Key::RightCtrl,
    Key::NumPad0, Key::NumPad1, Key::NumPad2, Key::NumPad3, Key::NumPad4, Key::NumPad5,
    Key::NumPad6, Key::NumPad7, Key::NumPad8, Key::NumPad9, Key::NumPadDot,
    Key::NumPadSlash, Key::NumPadAsterisk, Key::NumPadMinus, Key::NumPadPlus,
    Key::NumPadEnter, Key::LeftAlt, Key::RightAlt, Key::LeftSuper, Key::RightSuper,
];

pub fn key_name(key: Key) -> String {
    format!("{key:?}")
}

/// The `bind.<game key|action>=<physical key>` entries of `config.cfg`.
///
/// A game-key name is minifb's (`A`, `Up`, `LeftShift`, `NumPad8`, ...); an
/// action name is one of [`crate::input::Action`]'s (`pitch_up`, `fire`, ...)
/// and expands to the game key that action uses in each preset. Other entries
/// (an unknown name, or an unknown key on either side) are kept in the file but
/// have no effect.
pub fn bindings(remap: &std::collections::BTreeMap<String, String>) -> Vec<(Key, Key)> {
    let mut bindings: Vec<(Key, Key)> = Vec::new();
    for (game, physical) in remap {
        let Some(physical) = key_from(physical) else {
            continue;
        };
        let delivered: Vec<Key> = match key_from(game) {
            Some(key) => vec![key],
            None => match crate::input::Action::from_name(game) {
                Some(action) => action.keys().to_vec(),
                None => continue,
            },
        };
        for key in delivered {
            if key != physical && !bindings.contains(&(key, physical)) {
                bindings.push((key, physical));
            }
        }
    }
    bindings
}

pub fn key_from(name: &str) -> Option<Key> {
    ALL_KEYS.iter().copied().find(|key| key_name(*key) == name)
}

/// One frame's input, in place of the window's own queries.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Frame {
    /// The frame time in seconds (already limited to a tenth of a second).
    pub dt: f64,
    pub size: (usize, usize),
    pub active: bool,
    pub down: Vec<Key>,
    pub pressed: Vec<Key>,
    /// Pressed with the OS key repeat (the model viewer's paging keys).
    pub repeated: Vec<Key>,
    pub mouse: Option<(f32, f32)>,
    /// The mouse's own counts since the last frame (`x` right, `y` down), where the window
    /// reports them (see [`GameWindow::take_raw_mouse`]); the steering uses them in place of the
    /// pointer's movement.
    pub raw_mouse: Option<(i32, i32)>,
    pub left: bool,
    pub right: bool,
    /// The middle button, which toggles Modern mouse steering.
    pub middle: bool,
    /// The scroll wheel since the last frame (`x`, `y`); `None` for a replay.
    pub wheel: Option<(f32, f32)>,
}

impl Frame {
    /// The live window's input.
    pub fn capture(window: &mut GameWindow, dt: f64) -> Self {
        let mut frame = Frame {
            dt,
            size: window.get_size(),
            active: window.is_active(),
            down: window.get_keys(),
            pressed: window.get_keys_pressed(KeyRepeat::No),
            repeated: window.get_keys_pressed(KeyRepeat::Yes),
            mouse: window.get_unscaled_mouse_pos(MouseMode::Pass),
            raw_mouse: window.take_raw_mouse(),
            left: window.get_mouse_down(MouseButton::Left),
            right: window.get_mouse_down(MouseButton::Right),
            middle: window.get_mouse_down(MouseButton::Middle),
            wheel: window.get_scroll_wheel(),
        };
        let keys: &[_] = match window.take_graphics_press() {
            Some(Key::Home) => &[Key::Home],
            Some(Key::G) => &[Key::LeftCtrl, Key::G],
            _ => &[],
        };
        for &key in keys {
            if !frame.pressed.contains(&key) {
                frame.pressed.push(key);
            }
        }
        // A fast click can be released while the GPU is presenting. Its
        // original client coordinates still belong to this input frame.
        if let Some((x, y)) = window.take_left_press() {
            frame.left = true;
            frame.mouse = Some((f32::from(x), f32::from(y)));
        }
        frame
    }

    /// Apply the player's key bindings: each `(game, physical)` pair makes
    /// the physical key act as the game key. A remapped physical key no longer
    /// acts as itself; a game key keeps its own physical key unless another
    /// binding takes it. An action binding contributes one pair per preset key,
    /// so the physical key delivers all of them (the presets read them
    /// disjointly). Recordings keep the raw keys, so a replay applies the same
    /// bindings from its recorded config.
    pub fn remap(&mut self, bindings: &[(Key, Key)]) {
        if bindings.is_empty() {
            return;
        }
        let map = |keys: &[Key]| -> Vec<Key> {
            let mut out: Vec<Key> = Vec::with_capacity(keys.len());
            for key in keys {
                let mut delivered = false;
                for (game, physical) in bindings {
                    if physical == key {
                        delivered = true;
                        if !out.contains(game) {
                            out.push(*game);
                        }
                    }
                }
                if !delivered && !out.contains(key) {
                    out.push(*key);
                }
            }
            out
        };
        self.down = map(&self.down);
        self.pressed = map(&self.pressed);
        self.repeated = map(&self.repeated);
    }

    pub fn is_key_down(&self, key: Key) -> bool {
        self.down.contains(&key)
    }

    /// Reserve the physical graphics shortcut before applying flight bindings.
    /// `home_toggles` is false while a map that uses Home is open; Ctrl+G always works.
    pub fn take_graphics_shortcut(&mut self, home_toggles: bool) -> bool {
        let home =
            home_toggles && (self.down.contains(&Key::Home) || self.pressed.contains(&Key::Home));
        let control = [Key::LeftCtrl, Key::RightCtrl]
            .into_iter()
            .any(|key| self.down.contains(&key) || self.pressed.contains(&key));
        let chord = control && (self.down.contains(&Key::G) || self.pressed.contains(&Key::G));
        for keys in [&mut self.down, &mut self.pressed, &mut self.repeated] {
            keys.retain(|&key| !(home && key == Key::Home || chord && key == Key::G));
        }
        home || chord
    }

    pub fn is_key_pressed(&self, key: Key, repeat: KeyRepeat) -> bool {
        match repeat {
            KeyRepeat::No => self.pressed.contains(&key),
            KeyRepeat::Yes => self.repeated.contains(&key),
        }
    }

    pub fn get_keys(&self) -> Vec<Key> {
        self.down.clone()
    }

    pub fn get_keys_pressed(&self, repeat: KeyRepeat) -> Vec<Key> {
        match repeat {
            KeyRepeat::No => self.pressed.clone(),
            KeyRepeat::Yes => self.repeated.clone(),
        }
    }

    pub fn get_mouse_down(&self, button: MouseButton) -> bool {
        match button {
            MouseButton::Left => self.left,
            MouseButton::Right => self.right,
            MouseButton::Middle => self.middle,
        }
    }

    /// The scroll wheel since the last frame (`x`, `y`); `None` for a replay.
    pub fn get_scroll_wheel(&self) -> Option<(f32, f32)> {
        self.wheel
    }

    pub fn get_unscaled_mouse_pos(&self, _mode: MouseMode) -> Option<(f32, f32)> {
        self.mouse
    }

    /// The mouse's own counts since the last frame, when they were recorded or read.
    pub fn raw_mouse_counts(&self) -> Option<(i32, i32)> {
        self.raw_mouse
    }

    pub fn get_size(&self) -> (usize, usize) {
        self.size
    }

    pub fn is_active(&self) -> bool {
        self.active
    }

    fn line(&self) -> String {
        let keys = |list: &[Key]| {
            if list.is_empty() {
                "-".to_owned()
            } else {
                list.iter()
                    .map(|key| key_name(*key))
                    .collect::<Vec<_>>()
                    .join(",")
            }
        };
        let mouse = self
            .mouse
            .map_or_else(|| "-".to_owned(), |(x, y)| format!("{x},{y}"));
        let buttons = format!(
            "{}{}{}",
            if self.left { "L" } else { "" },
            if self.right { "R" } else { "" },
            if self.middle { "M" } else { "" }
        );
        // The counts are a ninth field, only when there are some.
        let counts = self
            .raw_mouse
            .map_or_else(String::new, |(x, y)| format!("|{x},{y}"));
        format!(
            "{:.6}|{},{}|{}|{}|{}|{}|{}|{}{counts}",
            self.dt,
            self.size.0,
            self.size.1,
            u8::from(self.active),
            keys(&self.down),
            keys(&self.pressed),
            keys(&self.repeated),
            mouse,
            if buttons.is_empty() { "-" } else { &buttons }
        )
    }

    /// One recorded frame line (the format [`Session`] writes).
    pub fn parse(line: &str) -> Result<Self, String> {
        let parts: Vec<&str> = line.split('|').collect();
        if parts.len() != 8 && parts.len() != 9 {
            return Err(format!("expected 8 or 9 fields, found {}", parts.len()));
        }
        let keys = |text: &str| -> Result<Vec<Key>, String> {
            if text == "-" {
                return Ok(Vec::new());
            }
            text.split(',')
                .map(|name| key_from(name).ok_or_else(|| format!("unknown key {name}")))
                .collect()
        };
        let pair = |text: &str| -> Result<(f64, f64), String> {
            let (a, b) = text.split_once(',').ok_or("expected x,y")?;
            Ok((
                a.parse().map_err(|_| format!("bad number {a}"))?,
                b.parse().map_err(|_| format!("bad number {b}"))?,
            ))
        };
        let size = pair(parts[1])?;
        Ok(Frame {
            dt: parts[0].parse().map_err(|_| "bad frame time".to_owned())?,
            size: (size.0 as usize, size.1 as usize),
            active: parts[2] == "1",
            down: keys(parts[3])?,
            pressed: keys(parts[4])?,
            repeated: keys(parts[5])?,
            mouse: if parts[6] == "-" {
                None
            } else {
                let (x, y) = pair(parts[6])?;
                Some((x as f32, y as f32))
            },
            raw_mouse: match parts.get(8) {
                Some(text) => {
                    let (x, y) = pair(text)?;
                    Some((x as i32, y as i32))
                }
                None => None,
            },
            left: parts[7].contains('L'),
            right: parts[7].contains('R'),
            middle: parts[7].contains('M'),
            wheel: None,
        })
    }
}

/// Where the frames come from and go to.
pub struct Session {
    record: Option<BufWriter<File>>,
    replay: Option<(Vec<Frame>, usize)>,
    /// The preferences the recording was made with (`# config:` lines).
    recorded_config: Option<String>,
    /// Seconds of game time so far (the sum of the frame times).
    pub total: f64,
    start: std::time::Instant,
    exit_when_done: bool,
    written: u32,
}

impl Session {
    pub fn new(
        record: Option<&Path>,
        replay: Option<&Path>,
        arguments: &str,
        config: &str,
        exit_when_done: bool,
    ) -> Result<Self, String> {
        let record = match record {
            Some(path) => {
                if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
                    std::fs::create_dir_all(parent)
                        .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
                }
                let mut file = BufWriter::new(
                    File::create(path)
                        .map_err(|e| format!("cannot create {}: {e}", path.display()))?,
                );
                writeln!(file, "{HEADER}").map_err(|e| e.to_string())?;
                writeln!(file, "# args: {arguments}").map_err(|e| e.to_string())?;
                // The display and controls preferences decide where a click lands
                // and what a key does, so a replay uses the recording's.
                for line in config.lines() {
                    writeln!(file, "{CONFIG_PREFIX}{line}").map_err(|e| e.to_string())?;
                }
                Some(file)
            }
            None => None,
        };
        let mut recorded_config: Option<String> = None;
        let replay = match replay {
            Some(path) => {
                let file =
                    File::open(path).map_err(|e| format!("cannot open {}: {e}", path.display()))?;
                let mut frames = Vec::new();
                for (number, line) in BufReader::new(file).lines().enumerate() {
                    let line = line.map_err(|e| e.to_string())?;
                    if number == 0 {
                        if line != HEADER {
                            return Err(format!("{} is not an ffe-rs input file", path.display()));
                        }
                        continue;
                    }
                    if let Some(setting) = line.strip_prefix(CONFIG_PREFIX) {
                        let text = recorded_config.get_or_insert_with(String::new);
                        text.push_str(setting);
                        text.push('\n');
                        continue;
                    }
                    if line.is_empty() || line.starts_with('#') {
                        continue;
                    }
                    frames.push(
                        Frame::parse(&line)
                            .map_err(|e| format!("{}:{}: {e}", path.display(), number + 1))?,
                    );
                }
                Some((frames, 0))
            }
            None => None,
        };
        Ok(Session {
            record,
            replay,
            recorded_config,
            total: 0.0,
            start: std::time::Instant::now(),
            exit_when_done,
            written: 0,
        })
    }

    /// The preferences (`saves/config.cfg` text) the replayed recording was made
    /// with; `None` when not replaying or for a recording that has none.
    pub fn recorded_config(&self) -> Option<&str> {
        self.recorded_config.as_deref()
    }

    /// `--replay-exit`: the recording has ended and the window should close.
    pub fn should_exit(&self) -> bool {
        self.exit_when_done && self.finished()
    }

    pub fn replaying(&self) -> bool {
        self.replay.is_some()
    }

    /// Every recorded frame has been played.
    pub fn finished(&self) -> bool {
        self.replay
            .as_ref()
            .is_some_and(|(frames, next)| *next >= frames.len())
    }

    /// This frame's input: the next recorded frame when replaying, else the window's.
    pub fn frame(&mut self, window: &mut GameWindow, dt: f64) -> Frame {
        self.frame_with(window, dt, |_| {})
    }

    /// [`Self::frame`], with `live` adding to a live frame before it is
    /// recorded (the game controller's keys), so a replay sees them too.
    pub fn frame_with(
        &mut self,
        window: &mut GameWindow,
        dt: f64,
        live: impl FnOnce(&mut Frame),
    ) -> Frame {
        let frame = match self.replay.as_mut() {
            Some((frames, next)) => match frames.get(*next) {
                Some(frame) => {
                    *next += 1;
                    frame.clone()
                }
                // Past the end: no input, the live frame time.
                None => Frame {
                    dt,
                    size: window.get_size(),
                    active: true,
                    ..Frame::default()
                },
            },
            None => {
                let mut frame = Frame::capture(window, dt);
                live(&mut frame);
                frame
            }
        };
        if let Some(file) = self.record.as_mut() {
            let _ = writeln!(file, "{}", frame.line());
            // A crash must not lose the last moments: flush every half second or so.
            self.written += 1;
            if self.written % 30 == 0 {
                let _ = file.flush();
            }
        }
        self.total += frame.dt;
        frame
    }

    /// The game clock as an `Instant`: the start plus the frame times so far, so a held
    /// key lasts the same in a replay as when it was played.
    pub fn now(&self) -> std::time::Instant {
        self.start + std::time::Duration::from_secs_f64(self.total)
    }

    pub fn flush(&mut self) {
        if let Some(file) = self.record.as_mut() {
            let _ = file.flush();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bindings_make_a_physical_key_act_as_a_game_key() {
        let mut remap = std::collections::BTreeMap::new();
        remap.insert("A".to_owned(), "Up".to_owned());
        remap.insert("pitch_up".to_owned(), "KeyZ".to_owned());
        let bindings = bindings(&remap);
        assert_eq!(bindings, [(Key::A, Key::Up)]);
        let mut frame = Frame {
            down: vec![Key::Up, Key::W],
            pressed: vec![Key::Up],
            ..Frame::default()
        };
        frame.remap(&bindings);
        assert_eq!(frame.down, [Key::A, Key::W]);
        assert_eq!(frame.pressed, [Key::A]);
    }

    #[test]
    fn graphics_chord_consumes_g_even_without_a_new_g_press() {
        let mut frame = Frame {
            down: vec![Key::G, Key::RightCtrl, Key::W],
            pressed: vec![Key::RightCtrl],
            repeated: vec![Key::G],
            ..Frame::default()
        };
        assert!(frame.take_graphics_shortcut(true));
        frame.remap(&[(Key::N, Key::G)]);
        assert_eq!(frame.down, [Key::RightCtrl, Key::W]);
        assert!(frame.repeated.is_empty());
        frame.down = vec![Key::G];
        frame.pressed.clear();
        assert!(!frame.take_graphics_shortcut(true));
        assert!(frame.is_key_down(Key::G));
        frame.down.clear();
        frame.pressed = vec![Key::LeftCtrl, Key::G];
        assert!(
            frame.take_graphics_shortcut(true),
            "a latched tap may already be released"
        );
        frame.pressed = vec![Key::Home];
        assert!(!frame.take_graphics_shortcut(false), "a map keeps Home");
        assert!(frame.take_graphics_shortcut(true));
        assert!(frame.pressed.is_empty());
    }

    #[test]
    fn frames_round_trip_through_their_text() {
        let frame = Frame {
            dt: 0.0166,
            size: (1280, 960),
            active: true,
            down: vec![Key::W, Key::LeftShift],
            pressed: vec![Key::W],
            repeated: vec![],
            mouse: Some((512.5, 300.0)),
            raw_mouse: Some((-7, 3)),
            left: true,
            right: false,
            middle: true,
            wheel: Some((0.0, 1.0)),
        };
        let again = Frame::parse(&frame.line()).unwrap();
        assert_eq!(again.down, frame.down);
        assert_eq!(again.pressed, frame.pressed);
        assert_eq!(again.size, frame.size);
        assert_eq!(again.mouse, frame.mouse);
        assert_eq!(again.raw_mouse, Some((-7, 3)));
        // A line from before the counts were recorded still reads.
        let old_line = frame.line().rsplit_once('|').unwrap().0.to_owned();
        assert_eq!(Frame::parse(&old_line).unwrap().raw_mouse, None);
        assert!(again.left && !again.right && again.middle && again.active);
        assert!((again.dt - frame.dt).abs() < 1e-6);
        let idle = Frame::default();
        assert_eq!(Frame::parse(&idle.line()).unwrap().down, Vec::<Key>::new());
    }

    #[test]
    fn a_recording_carries_its_preferences() {
        let dir = std::env::temp_dir().join(format!("ffe-session-{}", std::process::id()));
        let path = dir.join("prefs.ffe-input");
        let config = "version=2\naspect=square\nscale=4\n";
        let mut session = Session::new(Some(&path), None, "--record x", config, false).unwrap();
        session.flush();
        drop(session);
        let replay = Session::new(None, Some(&path), "", "", false).unwrap();
        assert_eq!(replay.recorded_config(), Some(config));
        assert!(replay.replaying());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn every_key_name_parses_back() {
        for key in ALL_KEYS {
            assert_eq!(key_from(&key_name(*key)), Some(*key));
        }
    }
}
