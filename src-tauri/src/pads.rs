//! Controllers, read with SDL2's game controller API (as SoH and most emulators do).
//!
//! SDL knows Xbox, PlayStation and Switch Pro controllers directly, and many others from
//! its mapping database, and reports them all with one Xbox-style layout. Its names are
//! turned into the gilrs-style names the settings already use ("South", "LeftStickY", ...),
//! by position: South is the bottom face button on every controller.
//!
//! Controllers SDL has no layout for (not in its own list or the community database,
//! gamecontrollerdb.txt, bundled) are still read, as plain buttons, axes and hats
//! ("Button3", "Axis1", "Hat0Up"), so they can be bound in Options.
//!
//! SDL lives on a thread of its own (`spawn`), which hands the emulation thread the
//! latest reading: nothing SDL does (finding devices can be slow) can hold up emulation.

use crate::input::PadState;
use sdl2::controller::{Axis, Button, GameController};
use sdl2::event::Event;
use sdl2::joystick::{HatState, Joystick};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How SDL finds controllers (Options' "Controller mode").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Mode {
    /// Everything: HIDAPI drivers (Switch, PlayStation, ... spoken to directly), XInput,
    /// raw input, DirectInput, Windows.Gaming.Input.
    Standard = 0,
    /// No HIDAPI drivers: for adapters and clones that claim to be a Switch or PlayStation
    /// controller but don't answer like one (SDL can drop them).
    Compat = 1,
    /// No HIDAPI and no DirectInput: generic controllers through Windows.Gaming.Input.
    /// DirectInput's search can take a minute or more on some PCs (SDL's own notes say so).
    NoDirectInput = 2,
}

impl Mode {
    pub fn from_name(s: &str) -> Mode {
        match s {
            "compat" => Mode::Compat,
            "nodinput" => Mode::NoDirectInput,
            _ => Mode::Standard,
        }
    }
    fn name(self) -> &'static str {
        match self {
            Mode::Standard => "standard",
            Mode::Compat => "compat",
            Mode::NoDirectInput => "nodinput",
        }
    }
}

/// The controller thread's output, read by the emulation thread.
#[derive(Clone, Default)]
pub struct Feed {
    pub pads: Arc<Mutex<Vec<PadState>>>,
    /// Why controllers can't be read, if they can't.
    pub error: Arc<Mutex<Option<String>>>,
    /// What SDL sees right now (for Options).
    pub report: Arc<Mutex<Report>>,
    /// The mode SDL was started in (`Mode` as u8). Changing modes needs a restart of
    /// the app: starting SDL a second time in one process isn't safe on Windows.
    pub mode: Arc<AtomicU8>,
}

/// Every device SDL lists, whether it has a layout, and what went wrong opening any.
#[derive(Clone, Default, Debug, serde::Serialize)]
pub struct Report {
    pub mode: String,
    /// Controller layouts SDL knows (its own and the database's).
    pub mappings: i32,
    pub devices: Vec<DeviceInfo>,
    pub errors: Vec<String>,
    /// Times SDL kept the controller thread busy for a while (finding devices), latest last.
    pub slow: Vec<String>,
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct DeviceInfo {
    pub name: String,
    pub guid: String,
    /// SDL knows its layout (read as a controller); otherwise read raw.
    pub layout: bool,
    /// Open and being read.
    pub open: bool,
}

/// Start reading controllers on a thread of their own (about 250 times a second), in
/// `mode` for as long as the app runs.
pub fn spawn(mode: Mode) -> Feed {
    let feed = Feed::default();
    feed.mode.store(mode as u8, Ordering::Relaxed);
    let out = feed.clone();
    let started = std::thread::Builder::new().name("controllers".into()).spawn(move || {
        let want = mode;
        let mut frame = 0u32;
        let t = Instant::now();
        let mut pads = match Pads::new(want) {
            Ok(mut p) => {
                p.timed("starting", t);
                Some(p)
            }
            Err(e) => {
                eprintln!("controllers unavailable: {e}");
                *out.error.lock().unwrap() = Some(e);
                None
            }
        };
        loop {
            pump_window_messages();
            if let Some(p) = pads.as_mut() {
                let t = Instant::now();
                let read = p.read();
                p.timed("finding devices", t);
                *out.pads.lock().unwrap() = read;
                frame = frame.wrapping_add(1);
                if frame % 50 == 0 {
                    *out.report.lock().unwrap() = p.report(want);
                }
            } else {
                out.pads.lock().unwrap().clear();
            }
            std::thread::sleep(Duration::from_millis(4));
        }
    });
    if let Err(e) = started {
        *feed.error.lock().unwrap() = Some(e.to_string());
    }
    feed
}

/// Windows: SDL finds plugged-in controllers (and reads raw-input ones) through messages
/// to hidden windows it made on this thread. An SDL app's window loop would deliver
/// them; we have none, so this thread does it.
#[cfg(windows)]
fn pump_window_messages() {
    #[repr(C)]
    struct Msg {
        hwnd: *mut std::ffi::c_void,
        message: u32,
        wparam: usize,
        lparam: isize,
        time: u32,
        pt: [i32; 2],
        private: u32,
    }
    #[link(name = "user32")]
    extern "system" {
        fn PeekMessageW(msg: *mut Msg, hwnd: *mut std::ffi::c_void, min: u32, max: u32, remove: u32) -> i32;
        fn TranslateMessage(msg: *const Msg) -> i32;
        fn DispatchMessageW(msg: *const Msg) -> isize;
    }
    const PM_REMOVE: u32 = 1;
    let mut msg = Msg { hwnd: std::ptr::null_mut(), message: 0, wparam: 0, lparam: 0, time: 0, pt: [0; 2], private: 0 };
    unsafe {
        while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

#[cfg(not(windows))]
fn pump_window_messages() {}

/// The SDL community controller database (zlib License), for controllers SDL doesn't
/// know itself (adapters, clones, ...).
const CONTROLLER_DB: &str = include_str!("../gamecontrollerdb.txt");

pub struct Pads {
    _sdl: sdl2::Sdl,
    subsystem: sdl2::GameControllerSubsystem,
    joysticks: sdl2::JoystickSubsystem,
    events: sdl2::EventPump,
    /// Open controllers by SDL instance id (which also orders them by plugging order),
    /// with their GUID string (asked once: SDL makes a new mapping string every time).
    open: BTreeMap<u32, (GameController, String)>,
    /// Devices with no known layout, with their GUID and each axis's resting value.
    raw: BTreeMap<u32, (Joystick, String, Vec<f32>)>,
    /// Devices that wouldn't open (for the report), latest last.
    errors: Vec<String>,
    slow: Vec<String>,
    started: Instant,
    reads: u32,
}

const BUTTONS: [(Button, &str); 15] = [
    (Button::A, "South"),
    (Button::B, "East"),
    (Button::X, "West"),
    (Button::Y, "North"),
    (Button::Back, "Select"),
    (Button::Guide, "Mode"),
    (Button::Start, "Start"),
    (Button::LeftStick, "LeftThumb"),
    (Button::RightStick, "RightThumb"),
    (Button::LeftShoulder, "LeftTrigger"),
    (Button::RightShoulder, "RightTrigger"),
    (Button::DPadUp, "DPadUp"),
    (Button::DPadDown, "DPadDown"),
    (Button::DPadLeft, "DPadLeft"),
    (Button::DPadRight, "DPadRight"),
];

/// Sticks: SDL's Y axes point down; ours point up.
const STICKS: [(Axis, &str, f32); 4] = [
    (Axis::LeftX, "LeftStickX", 1.0),
    (Axis::LeftY, "LeftStickY", -1.0),
    (Axis::RightX, "RightStickX", 1.0),
    (Axis::RightY, "RightStickY", -1.0),
];

/// Triggers: an axis (0..1) and, pressed past a third, a button.
const TRIGGERS: [(Axis, &str, &str); 2] = [(Axis::TriggerLeft, "LeftZ", "LeftTrigger2"), (Axis::TriggerRight, "RightZ", "RightTrigger2")];

impl Pads {
    pub fn new(mode: Mode) -> Result<Pads, String> {
        // Without HIDAPI drivers, Switch, PlayStation and other controllers are read the
        // ordinary Windows ways with the database's layouts; some adapters and clones only
        // work like that.
        sdl2::hint::set("SDL_JOYSTICK_HIDAPI", if mode == Mode::Standard { "1" } else { "0" });
        sdl2::hint::set("SDL_DIRECTINPUT_ENABLED", if mode == Mode::NoDirectInput { "0" } else { "1" });
        // SDL's Windows.Gaming.Input driver only when it has to find generic controllers
        // (without DirectInput): otherwise it asks DirectInput about every controller it
        // sees, a slow search each time on some PCs.
        sdl2::hint::set("SDL_JOYSTICK_WGI", if mode == Mode::NoDirectInput { "1" } else { "0" });
        // Keep reading while another window has focus: whether input counts is decided
        // by the app (window focus, or the background input option).
        sdl2::hint::set("SDL_JOYSTICK_ALLOW_BACKGROUND_EVENTS", "1");
        // Buttons by position, not label (a Switch controller's A is on the right: East).
        sdl2::hint::set("SDL_GAMECONTROLLER_USE_BUTTON_LABELS", "0");
        // The database goes in before SDL starts, so devices already plugged in get their
        // layout as they're found (added afterwards, SDL had already listed them as plain
        // joysticks and never announced them as controllers). Windows lines only.
        let db: String = CONTROLLER_DB.lines().filter(|l| l.contains("platform:Windows")).collect::<Vec<_>>().join("\n");
        sdl2::hint::set("SDL_GAMECONTROLLERCONFIG", &db);
        let sdl = sdl2::init()?;
        let subsystem = sdl.game_controller()?;
        let joysticks = sdl.joystick()?;
        let events = sdl.event_pump()?;
        Ok(Pads { _sdl: sdl, subsystem, joysticks, events, open: BTreeMap::new(), raw: BTreeMap::new(), errors: Vec::new(), slow: Vec::new(), started: Instant::now(), reads: 0 })
    }

    /// Open device `index` (SDL's list), as a controller if SDL knows its layout or raw,
    /// unless it's open already.
    fn open_device(&mut self, index: u32) {
        let id = unsafe { sdl2::sys::SDL_JoystickGetDeviceInstanceID(index as i32) };
        if id < 0 || self.open.contains_key(&(id as u32)) || self.raw.contains_key(&(id as u32)) {
            return;
        }
        let uuid = self.joysticks.device_guid(index).map(|g| g.to_string()).unwrap_or_default();
        if self.subsystem.is_game_controller(index) {
            match self.subsystem.open(index) {
                Ok(c) => {
                    self.open.insert(c.instance_id(), (c, uuid));
                }
                Err(e) => self.note(format!("controller {index}: {e}")),
            }
        } else {
            match self.joysticks.open(index) {
                Ok(j) => {
                    let rest = (0..j.num_axes()).map(|a| j.axis(a).unwrap_or(0) as f32 / 32767.0).collect();
                    self.raw.insert(j.instance_id(), (j, uuid, rest));
                }
                Err(e) => self.note(format!("device {index}: {e}")),
            }
        }
    }

    fn note(&mut self, e: String) {
        eprintln!("{e}");
        self.errors.push(e);
        if self.errors.len() > 10 {
            self.errors.remove(0);
        }
    }

    /// Note it if SDL took a while (over half a second) doing `what`.
    fn timed(&mut self, what: &str, since: Instant) {
        let d = since.elapsed();
        if d > Duration::from_millis(500) {
            let at = since.saturating_duration_since(self.started).as_secs_f32();
            self.slow.push(format!("{what}: {:.1} s (at {:.0} s)", d.as_secs_f32(), at));
            if self.slow.len() > 10 {
                self.slow.remove(0);
            }
        }
    }

    pub fn report(&self, mode: Mode) -> Report {
        let n = self.joysticks.num_joysticks().unwrap_or(0);
        let devices = (0..n)
            .map(|i| DeviceInfo {
                name: self.joysticks.name_for_index(i).unwrap_or_default(),
                guid: self.joysticks.device_guid(i).map(|g| g.to_string()).unwrap_or_default(),
                layout: self.subsystem.is_game_controller(i),
                open: {
                    let id = unsafe { sdl2::sys::SDL_JoystickGetDeviceInstanceID(i as i32) } as u32;
                    self.open.contains_key(&id) || self.raw.contains_key(&id)
                },
            })
            .collect();
        let mappings = unsafe { sdl2::sys::SDL_GameControllerNumMappings() };
        Report { mode: mode.name().into(), mappings, devices, errors: self.errors.clone(), slow: self.slow.clone() }
    }

    /// Handle plugging and unplugging, then read every connected controller.
    pub fn read(&mut self) -> Vec<PadState> {
        let events: Vec<Event> = self.events.poll_iter().collect();
        for event in events {
            match event {
                Event::ControllerDeviceAdded { which, .. } | Event::JoyDeviceAdded { which, .. } => self.open_device(which),
                Event::ControllerDeviceRemoved { which, .. } | Event::JoyDeviceRemoved { which, .. } => {
                    self.open.remove(&which);
                    self.raw.remove(&which);
                }
                _ => {}
            }
        }
        // Also go by what SDL lists (four times a second), not only its announcements: a
        // device whose announcement was missed is still opened, a gone one dropped.
        self.reads = self.reads.wrapping_add(1);
        if self.reads % 60 == 0 {
            let n = self.joysticks.num_joysticks().unwrap_or(0);
            for i in 0..n {
                self.open_device(i);
            }
            self.open.retain(|_, (c, _)| c.attached());
            self.raw.retain(|_, (j, _, _)| j.attached());
        }
        let mut pads: Vec<PadState> = self
            .open
            .iter()
            .filter(|(_, (c, _))| c.attached())
            .map(|(&id, (c, uuid))| {
                let mut st = PadState { index: id as usize, name: c.name(), uuid: uuid.clone(), ..Default::default() };
                for (b, name) in BUTTONS {
                    if c.button(b) {
                        st.buttons.push(name.into());
                    }
                }
                for (a, name, sign) in STICKS {
                    let v = sign * c.axis(a) as f32 / 32767.0;
                    if v.abs() > 0.05 {
                        st.axes.push((name.into(), v.clamp(-1.0, 1.0)));
                    }
                }
                for (a, axis, button) in TRIGGERS {
                    let v = c.axis(a) as f32 / 32767.0;
                    if v > 0.05 {
                        st.axes.push((axis.into(), v.min(1.0)));
                    }
                    if v > 0.33 {
                        st.buttons.push(button.into());
                    }
                }
                st
            })
            .collect();
        for (&id, (j, uuid, rest)) in &self.raw {
            if !j.attached() {
                continue;
            }
            let mut st = PadState { index: id as usize, name: j.name(), uuid: uuid.clone(), ..Default::default() };
            for b in 0..j.num_buttons() {
                if j.button(b).unwrap_or(false) {
                    st.buttons.push(format!("Button{b}"));
                }
            }
            // From where it rested when found: a trigger that rests at one end reads 0
            // until pressed, like a stick.
            for (a, r) in rest.iter().enumerate() {
                let v = (j.axis(a as u32).unwrap_or(0) as f32 / 32767.0 - r).clamp(-1.0, 1.0);
                if v.abs() > 0.05 {
                    st.axes.push((format!("Axis{a}"), v));
                }
            }
            for h in 0..j.num_hats() {
                let bits = j.hat(h).map(|s| s as u8).unwrap_or(0);
                for (bit, dir) in [(HatState::Up, "Up"), (HatState::Down, "Down"), (HatState::Left, "Left"), (HatState::Right, "Right")] {
                    if bits & bit as u8 != 0 {
                        st.buttons.push(format!("Hat{h}{dir}"));
                    }
                }
            }
            pads.push(st);
        }
        pads.sort_by_key(|p| p.index);
        pads
    }
}

#[cfg(test)]
mod tests {
    /// The controller thread starts without holding up its caller, SDL starts on it and it
    /// keeps reading (no controllers on a build machine). One test only: the sdl2 crate
    /// lets one thread per process start SDL.
    #[test]
    fn thread_feeds() {
        let t = std::time::Instant::now();
        let feed = super::spawn(super::Mode::Compat);
        assert!(t.elapsed() < std::time::Duration::from_millis(500));
        std::thread::sleep(std::time::Duration::from_millis(600));
        assert_eq!(*feed.error.lock().unwrap(), None);
        let _ = feed.pads.lock().unwrap().len();
        let r = feed.report.lock().unwrap().clone();
        assert_eq!(r.mode, "compat");
        assert!(r.mappings > 800, "the database's layouts went in: {}", r.mappings);
    }
}
