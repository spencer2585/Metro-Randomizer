//! Controllers, read with SDL2's game controller API (as SoH and most emulators do).
//!
//! SDL knows Xbox, PlayStation and Switch Pro controllers directly, and many others from
//! its mapping database, and reports them all with one Xbox-style layout. Its names are
//! turned into the gilrs-style names the settings already use ("South", "LeftStickY", ...),
//! by position: South is the bottom face button on every controller.
//!
//! Must live on one thread (the emulation thread): SDL isn't thread-safe here.

use crate::input::PadState;
use sdl2::controller::{Axis, Button, GameController};
use sdl2::event::Event;
use std::collections::BTreeMap;

pub struct Pads {
    _sdl: sdl2::Sdl,
    subsystem: sdl2::GameControllerSubsystem,
    events: sdl2::EventPump,
    /// Open controllers by SDL instance id (which also orders them by plugging order).
    open: BTreeMap<u32, GameController>,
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
    pub fn new() -> Result<Pads, String> {
        // Keep reading while another window has focus: whether input counts is decided
        // by the app (window focus, or the background input option).
        sdl2::hint::set("SDL_JOYSTICK_ALLOW_BACKGROUND_EVENTS", "1");
        // Buttons by position, not label (a Switch controller's A is on the right: East).
        sdl2::hint::set("SDL_GAMECONTROLLER_USE_BUTTON_LABELS", "0");
        let sdl = sdl2::init()?;
        let subsystem = sdl.game_controller()?;
        let events = sdl.event_pump()?;
        Ok(Pads { _sdl: sdl, subsystem, events, open: BTreeMap::new() })
    }

    /// Handle plugging and unplugging, then read every connected controller.
    pub fn read(&mut self) -> Vec<PadState> {
        for event in self.events.poll_iter() {
            match event {
                Event::ControllerDeviceAdded { which, .. } => match self.subsystem.open(which) {
                    Ok(c) => {
                        self.open.insert(c.instance_id(), c);
                    }
                    Err(e) => eprintln!("controller {which}: {e}"),
                },
                Event::ControllerDeviceRemoved { which, .. } => {
                    self.open.remove(&which);
                }
                _ => {}
            }
        }
        self.open
            .iter()
            .filter(|(_, c)| c.attached())
            .map(|(&id, c)| {
                let mut st = PadState {
                    index: id as usize,
                    name: c.name(),
                    // The mapping starts with the controller's GUID: model and connection.
                    uuid: c.mapping().split(',').next().unwrap_or_default().to_string(),
                    ..Default::default()
                };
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
            .collect()
    }
}

#[cfg(test)]
mod tests {
    /// SDL starts and reads (no controllers on a build machine, so nothing connected).
    #[test]
    fn starts_and_reads() {
        let mut p = super::Pads::new().expect("SDL controllers start");
        for _ in 0..3 {
            let _ = p.read();
        }
    }
}
