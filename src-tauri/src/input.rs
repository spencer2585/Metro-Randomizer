//! Controls: keyboard + controllers -> console buttons, app hotkeys, fast forward.
//!
//! Settings (decided Dec 2026):
//!   * each console (GBA, SNES) has a controls profile: console button -> inputs
//!     (keyboard keys, controller buttons, stick directions);
//!   * a game can override single buttons; lookup is game, then console, then defaults;
//!   * each console, and optionally each game, can prefer a controller; if it's
//!     not connected, any controller works (and the UI says so);
//!   * hotkeys (switch game, debug, back, fast forward) are bindable too, also to
//!     controller combos (all inputs of a combo held);
//!   * controllers are read here in the backend (gilrs), keyboard keys come from
//!     the window; input while the window isn't focused is off unless enabled.
//!
//! Stored in the app data folder as settings.json (shared with other options).

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

/// One physical input.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Hash)]
#[serde(untagged)]
pub enum Input {
    /// A keyboard key, by KeyboardEvent.code ("KeyX", "ArrowUp", "Enter").
    Key { key: String },
    /// A controller button, by gilrs name ("South", "DPadUp", "RightTrigger2").
    Pad { pad: String },
    /// A stick pushed past half way: axis name and direction (+1/-1).
    Axis { axis: String, dir: i8 },
}

impl Input {
    fn key(k: &str) -> Input {
        Input::Key { key: k.into() }
    }
    fn pad(p: &str) -> Input {
        Input::Pad { pad: p.into() }
    }
    fn axis(a: &str, dir: i8) -> Input {
        Input::Axis { axis: a.into(), dir }
    }
}

/// Console button -> inputs that press it.
pub type Profile = BTreeMap<String, Vec<Input>>;

/// A remembered controller.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct DeviceRef {
    pub name: String,
    /// Same for identical models; plugging order picks between those.
    pub uuid: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Controls {
    pub consoles: BTreeMap<String, Profile>,
    /// Per game: only the buttons that differ from its console.
    pub games: BTreeMap<String, Profile>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Controllers {
    pub consoles: BTreeMap<String, DeviceRef>,
    pub games: BTreeMap<String, DeviceRef>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct FastForward {
    /// Game speed while fast forwarding (1.5 = three frames every two).
    pub speed: f32,
}

impl Default for FastForward {
    fn default() -> Self {
        FastForward { speed: 2.0 }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Settings {
    pub version: u32,
    /// Keep reading controllers when the window isn't focused.
    pub background_input: bool,
    pub controls: Controls,
    pub controllers: Controllers,
    /// Action -> combos (each combo: all of its inputs held).
    pub hotkeys: BTreeMap<String, Vec<Vec<Input>>>,
    pub fast_forward: FastForward,
}

impl Default for Settings {
    fn default() -> Self {
        let mut s = Settings {
            version: 1,
            background_input: false,
            controls: Controls::default(),
            controllers: Controllers::default(),
            hotkeys: default_hotkeys(),
            fast_forward: FastForward::default(),
        };
        s.fill_defaults();
        s
    }
}

pub const CONSOLES: [&str; 2] = ["GBA", "SNES"];

/// The buttons a console has, in display order.
pub fn console_buttons(console: &str) -> &'static [&'static str] {
    match console {
        "SNES" => &["UP", "DOWN", "LEFT", "RIGHT", "A", "B", "X", "Y", "L", "R", "START", "SELECT"],
        _ => &["UP", "DOWN", "LEFT", "RIGHT", "A", "B", "L", "R", "START", "SELECT"],
    }
}

/// Hotkey actions, in display order.
pub const HOTKEYS: [&str; 6] = ["fast_forward", "fast_forward_toggle", "switch_game", "map", "debug", "back"];

fn default_profile(console: &str) -> Profile {
    let mut p = Profile::new();
    let mut set = |b: &str, v: Vec<Input>| {
        p.insert(b.into(), v);
    };
    set("UP", vec![Input::key("ArrowUp"), Input::pad("DPadUp"), Input::axis("LeftStickY", 1)]);
    set("DOWN", vec![Input::key("ArrowDown"), Input::pad("DPadDown"), Input::axis("LeftStickY", -1)]);
    set("LEFT", vec![Input::key("ArrowLeft"), Input::pad("DPadLeft"), Input::axis("LeftStickX", -1)]);
    set("RIGHT", vec![Input::key("ArrowRight"), Input::pad("DPadRight"), Input::axis("LeftStickX", 1)]);
    // Nintendo positions: bottom face = B, right face = A (and for SNES left = Y, top = X).
    set("A", vec![Input::key("KeyX"), Input::pad("East")]);
    set("B", vec![Input::key("KeyZ"), Input::pad("South")]);
    if console == "SNES" {
        set("X", vec![Input::key("KeyS"), Input::pad("North")]);
        set("Y", vec![Input::key("KeyA"), Input::pad("West")]);
    }
    set("L", vec![Input::key("KeyQ"), Input::pad("LeftTrigger")]);
    set("R", vec![Input::key("KeyW"), Input::pad("RightTrigger")]);
    set("START", vec![Input::key("Enter"), Input::pad("Start")]);
    set("SELECT", vec![Input::key("Backspace"), Input::pad("Select")]);
    p
}

fn default_hotkeys() -> BTreeMap<String, Vec<Vec<Input>>> {
    let mut h = BTreeMap::new();
    h.insert("fast_forward".into(), vec![vec![Input::key("Space")], vec![Input::pad("RightTrigger2")]]);
    h.insert("fast_forward_toggle".into(), vec![]);
    h.insert("switch_game".into(), vec![vec![Input::key("Tab")]]);
    h.insert("debug".into(), vec![vec![Input::key("F1")]]);
    h.insert("map".into(), vec![vec![Input::key("KeyM")]]);
    h.insert("back".into(), vec![vec![Input::key("Escape")]]);
    h
}

impl Settings {
    /// Make sure every console has a full profile and every hotkey an entry.
    pub fn fill_defaults(&mut self) {
        for c in CONSOLES {
            let d = default_profile(c);
            let p = self.controls.consoles.entry(c.to_string()).or_default();
            for (b, v) in d {
                p.entry(b).or_insert(v);
            }
        }
        for (k, v) in default_hotkeys() {
            self.hotkeys.entry(k).or_insert(v);
        }
        self.fast_forward.speed = self.fast_forward.speed.clamp(1.5, 16.0);
    }

    /// Inputs for a button of a game (game override, else its console's).
    fn inputs<'a>(&'a self, console: &str, game: &str, button: &str) -> &'a [Input] {
        self.controls
            .games
            .get(game)
            .and_then(|p| p.get(button))
            .or_else(|| self.controls.consoles.get(console).and_then(|p| p.get(button)))
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    pub fn load(path: &std::path::Path) -> Settings {
        let mut s: Settings = std::fs::read_to_string(path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        s.fill_defaults();
        s
    }

    pub fn save(&self, path: &std::path::Path) -> Result<(), String> {
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, path).map_err(|e| e.to_string())
    }
}

/// libretro joypad bit of a console button name.
fn button_bit(button: &str) -> Option<u16> {
    use retro_host::joypad as j;
    Some(match button {
        "B" => j::B,
        "Y" => j::Y,
        "SELECT" => j::SELECT,
        "START" => j::START,
        "UP" => j::UP,
        "DOWN" => j::DOWN,
        "LEFT" => j::LEFT,
        "RIGHT" => j::RIGHT,
        "A" => j::A,
        "X" => j::X,
        "L" => j::L,
        "R" => j::R,
        _ => return None,
    })
}

/// What a controller is doing right now (also shown in Options).
#[derive(Serialize, Clone, Debug, Default)]
pub struct PadState {
    /// Position among connected controllers (plugging order).
    pub index: usize,
    pub name: String,
    pub uuid: String,
    pub buttons: Vec<String>,
    pub axes: Vec<(String, f32)>,
}

impl PadState {
    fn held(&self, input: &Input) -> bool {
        match input {
            Input::Pad { pad } => self.buttons.iter().any(|b| b == pad),
            Input::Axis { axis, dir } => self
                .axes
                .iter()
                .any(|(a, v)| a == axis && if *dir > 0 { *v > 0.5 } else { *v < -0.5 }),
            Input::Key { .. } => false,
        }
    }
}

/// Reads controllers (gilrs) and turns everything into buttons and hotkeys.
pub struct Reader {
    gilrs: Option<gilrs::Gilrs>,
    pub pads: Vec<PadState>,
    hotkeys_held: HashSet<String>,
}

/// One frame's input for the game being played.
pub struct Frame {
    pub buttons: u16,
    /// Hotkeys that went down this frame.
    pub pressed: Vec<String>,
    /// Hotkeys held now.
    pub held: HashSet<String>,
    /// The game's preferred controller isn't connected (any controller is used).
    pub fallback: Option<String>,
}

impl Reader {
    pub fn new() -> Reader {
        let gilrs = match gilrs::Gilrs::new() {
            Ok(g) => Some(g),
            Err(e) => {
                eprintln!("controllers unavailable: {e}");
                None
            }
        };
        Reader { gilrs, pads: Vec::new(), hotkeys_held: HashSet::new() }
    }

    /// Read controller events and refresh `pads`.
    pub fn poll(&mut self) {
        let Some(g) = self.gilrs.as_mut() else { return };
        while g.next_event().is_some() {}
        let mut pads: Vec<PadState> = Vec::new();
        for (id, pad) in g.gamepads() {
            if !pad.is_connected() {
                continue;
            }
            let mut st = PadState {
                index: usize::from(id),
                name: pad.name().to_string(),
                uuid: pad.uuid().iter().map(|b| format!("{b:02x}")).collect(),
                ..Default::default()
            };
            use gilrs::{Axis, Button};
            for b in [
                Button::South, Button::East, Button::North, Button::West, Button::LeftTrigger, Button::LeftTrigger2,
                Button::RightTrigger, Button::RightTrigger2, Button::Select, Button::Start, Button::Mode,
                Button::LeftThumb, Button::RightThumb, Button::DPadUp, Button::DPadDown, Button::DPadLeft, Button::DPadRight,
            ] {
                if pad.is_pressed(b) {
                    st.buttons.push(format!("{b:?}"));
                }
            }
            for a in [Axis::LeftStickX, Axis::LeftStickY, Axis::RightStickX, Axis::RightStickY, Axis::LeftZ, Axis::RightZ] {
                let v = pad.value(a);
                if v.abs() > 0.05 {
                    st.axes.push((format!("{a:?}"), v));
                }
            }
            pads.push(st);
        }
        pads.sort_by_key(|p| p.index);
        self.pads = pads;
    }

    /// Buttons + hotkeys for `game` (on `console`) given the keyboard keys held.
    pub fn frame(&mut self, s: &Settings, console: &str, game: &str, keys: &HashSet<String>, pads_allowed: bool) -> Frame {
        // Which controllers count: the preferred one if it's connected, else any.
        let pref = s.controllers.games.get(game).or_else(|| s.controllers.consoles.get(console));
        let mut fallback = None;
        let pads: Vec<&PadState> = if !pads_allowed {
            Vec::new()
        } else {
            match pref {
                Some(d) => {
                    let found = self.pads.iter().find(|p| p.uuid == d.uuid).or_else(|| self.pads.iter().find(|p| p.name == d.name));
                    match found {
                        Some(p) => vec![p],
                        None => {
                            fallback = Some(d.name.clone());
                            self.pads.iter().collect()
                        }
                    }
                }
                None => self.pads.iter().collect(),
            }
        };
        let held = |i: &Input| match i {
            Input::Key { key } => keys.contains(key),
            _ => pads.iter().any(|p| p.held(i)),
        };

        // Hotkeys first: inputs used by a held hotkey combo don't reach the game
        // (so Select+L for "back" doesn't also press Select and L).
        let mut used: HashSet<&Input> = HashSet::new();
        let mut now = HashSet::new();
        for (action, combos) in &s.hotkeys {
            for combo in combos {
                if !combo.is_empty() && combo.iter().all(|i| held(i)) {
                    now.insert(action.clone());
                    if combo.len() > 1 {
                        used.extend(combo.iter());
                    }
                }
            }
        }
        let pressed: Vec<String> = now.iter().filter(|a| !self.hotkeys_held.contains(*a)).cloned().collect();
        self.hotkeys_held = now.clone();

        let mut buttons = 0u16;
        for b in console_buttons(console) {
            if s.inputs(console, game, b).iter().any(|i| !used.contains(i) && held(i)) {
                buttons |= button_bit(b).unwrap_or(0);
            }
        }
        Frame { buttons, pressed, held: now, fallback }
    }
}

/// For the Options page: everything about controls in one go.
#[derive(Serialize)]
pub struct ControlsInfo {
    pub consoles: Vec<(String, Vec<String>)>,
    pub hotkeys: Vec<String>,
}

pub fn controls_info() -> ControlsInfo {
    ControlsInfo {
        consoles: CONSOLES.iter().map(|c| (c.to_string(), console_buttons(c).iter().map(|b| b.to_string()).collect())).collect(),
        hotkeys: HOTKEYS.iter().map(|h| h.to_string()).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use retro_host::joypad;

    fn keys(k: &[&str]) -> HashSet<String> {
        k.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn defaults_and_overrides() {
        let mut s = Settings::default();
        let mut r = Reader { gilrs: None, pads: Vec::new(), hotkeys_held: HashSet::new() };
        // default keyboard
        let f = r.frame(&s, "SNES", "alttp", &keys(&["KeyX", "ArrowUp", "KeyS"]), true);
        assert_eq!(f.buttons, joypad::A | joypad::UP | joypad::X);
        // GBA has no X button
        let f = r.frame(&s, "GBA", "frlg", &keys(&["KeyS"]), true);
        assert_eq!(f.buttons, 0);
        // a game override for one button; others still follow the console
        s.controls.games.insert("frlg".into(), [("A".to_string(), vec![Input::key("KeyK")])].into_iter().collect());
        let f = r.frame(&s, "GBA", "frlg", &keys(&["KeyK", "KeyZ"]), true);
        assert_eq!(f.buttons, joypad::A | joypad::B);
        let f = r.frame(&s, "GBA", "frlg", &keys(&["KeyX"]), true);
        assert_eq!(f.buttons, 0, "KeyX no longer presses A in FireRed");
        // hotkeys: edge then held
        let f = r.frame(&s, "GBA", "frlg", &keys(&["Space"]), true);
        assert!(f.pressed.contains(&"fast_forward".to_string()) && f.held.contains("fast_forward"));
        let f = r.frame(&s, "GBA", "frlg", &keys(&["Space"]), true);
        assert!(f.pressed.is_empty() && f.held.contains("fast_forward"));
    }

    #[test]
    fn controller_preference_and_combos() {
        let mut s = Settings::default();
        let pad = |i: usize, name: &str, uuid: &str, buttons: &[&str]| PadState {
            index: i, name: name.into(), uuid: uuid.into(), buttons: buttons.iter().map(|b| b.to_string()).collect(), axes: vec![("LeftStickX".into(), -0.9)],
        };
        let mut r = Reader { gilrs: None, pads: vec![pad(0, "Xbox", "aa", &["East"]), pad(1, "8BitDo", "bb", &["South"])], hotkeys_held: HashSet::new() };
        // any controller: both count
        let f = r.frame(&s, "SNES", "alttp", &keys(&[]), true);
        assert_eq!(f.buttons, joypad::A | joypad::B | joypad::LEFT);
        // SNES prefers the 8BitDo
        s.controllers.consoles.insert("SNES".into(), DeviceRef { name: "8BitDo".into(), uuid: "bb".into() });
        let f = r.frame(&s, "SNES", "alttp", &keys(&[]), true);
        assert_eq!(f.buttons, joypad::B | joypad::LEFT);
        assert!(f.fallback.is_none());
        // preferred not connected: any controller, and say so
        s.controllers.consoles.insert("SNES".into(), DeviceRef { name: "Pro".into(), uuid: "cc".into() });
        let f = r.frame(&s, "SNES", "alttp", &keys(&[]), true);
        assert_eq!(f.fallback.as_deref(), Some("Pro"));
        // window not focused, background input off
        let f = r.frame(&s, "SNES", "alttp", &keys(&[]), false);
        assert_eq!(f.buttons, 0);
        // a two-button hotkey combo doesn't press those buttons in the game
        s.controllers.consoles.clear();
        s.hotkeys.insert("back".into(), vec![vec![Input::pad("East"), Input::pad("South")]]);
        let f = r.frame(&s, "SNES", "alttp", &keys(&[]), true);
        assert!(f.pressed.contains(&"back".to_string()));
        assert_eq!(f.buttons, joypad::LEFT);
    }
}
