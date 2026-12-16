//! Super Metroid, following AP's SNI client (worlds/sm/Client.py) and its ROM
//! (the multiworld basepatch):
//!   * checks = the game's own "item collected" bits ($7E:D870, one bit per item
//!     location, numbered like AP's location ids), so loading a save or a state just
//!     shows that save's checks
//!   * goal   = Mother Brain beaten: the time bomb is set (event $0E), or the ending
//!   * items  = AP's receive queue in cartridge RAM: entry i (4 bytes: sender, item,
//!     location) at $70:2000 + 4i and the write count at $70:2602; the ROM hands them
//!     out in order and keeps its own count in the save data ($7E:D8AE)
//!   * doors  = every transition goes through the door header the game keeps in
//!     $078D (bank $83). The first frame of game state $09 ("hit a door") says which
//!     door it is; the header is only read when the next room loads (door transition
//!     step $E2F7, after the fade-out), so writing another door's header there sends
//!     Samus through that door instead. Leaving through a door of one direction into a
//!     door of another (only across games) also needs her position on the screen edge
//!     that door expects.

use crate::{Adapter, DoorEnd, Incoming, Memory, MoveKind, PrepInput, Side, Transition, Whereabouts};
use serde::Deserialize;
use std::collections::HashMap;

const WRAM: usize = 0x7E0000;
const SRAM: usize = retro_host::core::SNES_SRAM_BASE;
const GAME_STATE: usize = WRAM + 0x0998;
const ITEM_BITS: usize = WRAM + 0xD870;
const EVENTS: usize = WRAM + 0xD820;
const RECV_COUNT: usize = WRAM + 0xD8AE;
const RECV_QUEUE: usize = SRAM + 0x2000;
const RECV_WCOUNT: usize = SRAM + 0x2602;
/// AP's item ids are 83000 + the ROM's item number.
const ITEM_ID_BASE: i64 = 83000;
/// The ROM's player table holds at most this many entries; player 0 is "Archipelago".
const MAX_PLAYER: usize = 65535;

/// Game states ($0998): 07 fading in, 08 playing, 09-0B doors, 0C-12 pause screens.
const STATE_PLAYING: u8 = 0x08;
const ENDING: [u8; 2] = [0x26, 0x27];

#[derive(Deserialize)]
struct LocationInfo {
    id: Option<u16>,
    boss: bool,
}

#[derive(Deserialize)]
struct Patch {
    locations: HashMap<String, LocationInfo>,
}

#[derive(Deserialize)]
struct DoorSm {
    outside_door: String,
    inside_door: String,
    #[serde(default)]
    outside_dir: Option<String>,
    #[serde(default)]
    inside_dir: Option<String>,
}

#[derive(Deserialize)]
struct RawDoor {
    name: String,
    sm: DoorSm,
}

#[derive(Deserialize, Default)]
struct Places {
    /// Room header pointer ($079B, decimal) -> room name.
    #[serde(default)]
    rooms: HashMap<String, String>,
}

#[derive(Deserialize)]
struct DoorFile {
    doors: Vec<RawDoor>,
    #[serde(default)]
    places: Places,
}

struct Door {
    name: String,
    /// Door header (bank $83) for leaving through the outside / inside side's door.
    out_ptr: u16,
    in_ptr: u16,
    out_dir: Option<u8>,
    in_dir: Option<u8>,
}

/// "0x0018916" (file offset of a header in bank $83) -> $8916.
fn header_ptr(s: &str) -> Result<u16, String> {
    let pc = usize::from_str_radix(s.trim_start_matches("0x"), 16).map_err(|e| format!("door header {s}: {e}"))?;
    Ok(((pc & 0x7FFF) | 0x8000) as u16)
}

/// 0 right, 1 left, 2 down, 3 up (the door header's direction).
fn dir_of(s: &Option<String>) -> Option<u8> {
    match s.as_deref()? {
        "right" => Some(0),
        "left" => Some(1),
        "down" => Some(2),
        "up" => Some(3),
        _ => None,
    }
}

const DOOR_PTR: usize = WRAM + 0x078D;
const ROOM_PTR: usize = WRAM + 0x079B;
const DOOR_STEP: usize = WRAM + 0x099C;
const SAMUS_X: usize = WRAM + 0x0AF6;
const SAMUS_Y: usize = WRAM + 0x0AFA;
const STATE_HIT_DOOR: u8 = 0x09;
/// Door transition step that loads the next room (it reads $078D).
const STEP_LOAD_ROOM: u16 = 0xE2F7;
/// The step a door transition starts at ("Samus hit a door"). Setting it with game
/// state $09 starts a transition from anywhere (teleports).
const STEP_HIT_DOOR: u16 = 0xE17D;

pub struct Sm {
    /// Item location name -> its bit in $D870.
    bits: Vec<(String, u16)>,
    /// Scripted opening: the frame Samus was first seen playing.
    prep_playing_at: Option<u32>,
    doors: Vec<Door>,
    rooms: HashMap<u16, String>,
    last_state: u8,
    /// Door header -> (door, side).
    by_ptr: HashMap<u16, (usize, Side)>,
}

impl Sm {
    pub fn new(patch_json: &str, doors_json: Option<&str>) -> Result<Sm, String> {
        let p: Patch = serde_json::from_str(patch_json).map_err(|e| format!("Super Metroid patch.json: {e}"))?;
        let mut bits: Vec<(String, u16)> =
            p.locations.into_iter().filter(|(_, l)| !l.boss).filter_map(|(n, l)| l.id.map(|id| (n, id))).collect();
        bits.sort();
        let mut doors = Vec::new();
        let mut rooms = HashMap::new();
        if let Some(t) = doors_json {
            let f: DoorFile = serde_json::from_str(t).map_err(|e| format!("Super Metroid doors.json: {e}"))?;
            for d in f.doors {
                doors.push(Door {
                    name: d.name,
                    out_ptr: header_ptr(&d.sm.outside_door)?,
                    in_ptr: header_ptr(&d.sm.inside_door)?,
                    out_dir: dir_of(&d.sm.outside_dir),
                    in_dir: dir_of(&d.sm.inside_dir),
                });
            }
            for (k, v) in f.places.rooms {
                if let Ok(ptr) = k.parse::<u16>() {
                    rooms.insert(ptr, v);
                }
            }
        }
        let mut by_ptr = HashMap::new();
        for (i, d) in doors.iter().enumerate() {
            by_ptr.insert(d.out_ptr, (i, Side::Outside));
            by_ptr.insert(d.in_ptr, (i, Side::Inside));
        }
        Ok(Sm { bits, prep_playing_at: None, doors, rooms, last_state: 0, by_ptr })
    }

    /// Mother Brain is dead: the escape plays with the vanilla doors.
    fn escaping(&self, mem: &dyn Memory) -> bool {
        mem.read(EVENTS + 1, 1).is_some_and(|b| b[0] & 0x40 != 0)
    }

    fn state(&self, mem: &dyn Memory) -> Option<u8> {
        Some(mem.read(GAME_STATE, 1)?[0])
    }

    /// In a game (playing, a door, or the pause screens): save data in WRAM is the file's.
    fn in_game(&self, mem: &dyn Memory) -> bool {
        self.state(mem).is_some_and(|s| (0x07..=0x12).contains(&s))
    }
}

impl Adapter for Sm {
    fn checked(&mut self, mem: &mut dyn Memory) -> Option<Vec<String>> {
        if !self.in_game(mem) {
            return None;
        }
        let bits = mem.read(ITEM_BITS, 0x40)?;
        Some(
            self.bits
                .iter()
                .filter(|(_, id)| bits.get(*id as usize >> 3).is_some_and(|b| b & (1 << (id & 7)) != 0))
                .map(|(n, _)| n.clone())
                .collect(),
        )
    }

    fn goal(&mut self, mem: &mut dyn Memory) -> Option<bool> {
        let s = self.state(mem)?;
        if ENDING.contains(&s) {
            return Some(true);
        }
        if !self.in_game(mem) {
            return None;
        }
        // Event $0E: Zebes' time bomb is set (Mother Brain is dead).
        Some(mem.read(EVENTS + 1, 1)?[0] & 0x40 != 0)
    }

    fn received(&mut self, mem: &mut dyn Memory) -> Option<usize> {
        if !self.in_game(mem) {
            return None;
        }
        Some(mem.read_u16(RECV_COUNT)? as usize)
    }

    fn deliver(&mut self, mem: &mut dyn Memory, index: usize, item: &Incoming) -> bool {
        if self.state(mem) != Some(STATE_PLAYING) {
            return false;
        }
        // Only one at a time: wait for the ROM to take the last one.
        let Some(written) = mem.read_u16(RECV_WCOUNT) else { return false };
        let Some(taken) = mem.read_u16(RECV_COUNT) else { return false };
        if (written as usize) > index && taken < written {
            return false;
        }
        let item_no = (item.item_id - ITEM_ID_BASE).clamp(0, 255) as u8;
        let player = if item.from_slot <= MAX_PLAYER { item.from_slot as u16 } else { 0 };
        let entry = [player as u8, (player >> 8) as u8, item_no, 0xFF];
        mem.write(RECV_QUEUE + index * 4, &entry) && mem.write(RECV_WCOUNT, &((index + 1) as u16).to_le_bytes())
    }

    /// Title, file A, new game (AP's ROM starts at the Landing Site, no Ceres), then
    /// leave Samus be (mashing would pause). To the first door: walk left off the
    /// ship into the Parlor door.
    fn prep_input(&mut self, mem: &mut dyn Memory, frame: u32, attempt: u32, to_door: bool) -> PrepInput {
        if frame == 0 {
            self.prep_playing_at = None;
        }
        let Some(t) = self.prep_playing_at else {
            if frame > 300 && self.state(mem) == Some(STATE_PLAYING) {
                self.prep_playing_at = Some(frame);
            }
            // Start/A only (no B: it backs out of menus).
            let m = crate::mash(frame + attempt * 7);
            return PrepInput::Press(m & (retro_host::joypad::START | retro_host::joypad::A));
        };
        if self.state(mem) != Some(STATE_PLAYING) && frame - t < 30 {
            return PrepInput::Press(0);
        }
        if !to_door {
            return if frame - t >= 60 { PrepInput::InControl } else { PrepInput::Press(0) };
        }
        // Blue doors open when shot.
        use retro_host::joypad::{LEFT, X};
        PrepInput::Press(if frame - t < 60 { 0 } else if (frame - t) % 16 < 2 { LEFT | X } else { LEFT })
    }

    fn transition(&mut self, mem: &mut dyn Memory) -> Option<Transition> {
        if self.doors.is_empty() {
            return None;
        }
        let state = self.state(mem)?;
        let prev = std::mem::replace(&mut self.last_state, state);
        if state != STATE_HIT_DOOR || prev == STATE_HIT_DOOR {
            return None;
        }
        if self.escaping(mem) {
            return Some(Transition { door: None });
        }
        let ptr = mem.read_u16(DOOR_PTR)?;
        Some(Transition { door: self.by_ptr.get(&ptr).copied() })
    }

    /// Going into another game: let the door's fade-out play, and stop on the step
    /// before the next room loads.
    fn door_faded(&mut self, mem: &mut dyn Memory) -> bool {
        let s = self.state(mem).unwrap_or(0);
        if !(0x09..=0x0B).contains(&s) {
            return true;
        }
        mem.read_u16(DOOR_STEP).is_none_or(|step| step == STEP_LOAD_ROOM)
    }

    /// Point the door being taken at another door: arrive where `to` leads.
    fn redirect(&mut self, mem: &mut dyn Memory, to: &DoorEnd) -> bool {
        let Some(d) = self.doors.get(to.door) else { return false };
        // Outside: arrive inside, as if through the outside side's door (its header);
        // inside: arrive at the outside side, through the inside side's door.
        let (ptr, dir) = match to.side {
            Side::Outside => (d.out_ptr, d.out_dir),
            Side::Inside => (d.in_ptr, d.in_dir),
        };
        // Samus' position on the screen (only the low byte matters to the transition):
        // where she'd touch a door of that direction.
        let set_low = |mem: &mut dyn Memory, addr: usize, low: u16| match mem.read_u16(addr) {
            Some(v) => mem.write(addr, &((v & 0xFF00) | low).to_le_bytes()),
            None => false,
        };
        let pos_ok = match dir {
            Some(0) => set_low(mem, SAMUS_X, 236) && set_low(mem, SAMUS_Y, 139),
            Some(1) => set_low(mem, SAMUS_X, 19) && set_low(mem, SAMUS_Y, 139),
            Some(2) => set_low(mem, SAMUS_Y, 210),
            Some(3) => set_low(mem, SAMUS_Y, 32),
            _ => true,
        };
        pos_ok && mem.write(DOOR_PTR, &ptr.to_le_bytes())
    }

    /// Playing, with no transition going on (and not in the escape).
    fn teleport_ready(&mut self, mem: &mut dyn Memory) -> bool {
        !self.doors.is_empty() && self.state(mem) == Some(STATE_PLAYING) && !self.escaping(mem)
    }

    /// `spawn`: {"door": index or name, "side": "outside"/"inside"}: arrive as if
    /// through that door end. Frozen on a door, that transition is pointed there; from
    /// ordinary play a transition is started (game state $09 + the "hit a door" step).
    fn teleport(&mut self, mem: &mut dyn Memory, spawn: &serde_json::Value, mid_door: bool) -> bool {
        let door = match &spawn["door"] {
            serde_json::Value::Number(n) => n.as_u64().map(|i| i as usize),
            serde_json::Value::String(name) => self.doors.iter().position(|d| &d.name == name),
            _ => None,
        };
        let Some(door) = door else { return false };
        let side = if spawn["side"] == "inside" { Side::Inside } else { Side::Outside };
        if mid_door {
            return self.redirect(mem, &DoorEnd { door, side });
        }
        if !self.teleport_ready(mem) || !self.redirect(mem, &DoorEnd { door, side }) {
            return false;
        }
        // Our own transition: `transition` mustn't take it for a door Samus walked into.
        self.last_state = STATE_HIT_DOOR;
        mem.write(DOOR_STEP, &STEP_HIT_DOOR.to_le_bytes()) && mem.write(GAME_STATE, &[STATE_HIT_DOOR, 0])
    }

    fn door_names(&self) -> Vec<String> {
        self.doors.iter().map(|d| d.name.clone()).collect()
    }

    /// The room Samus is in ($079B). A door (state 09-0B) says "fixed" (the few
    /// transitions that aren't shuffled: sand pits, Tourian, the morph tunnel);
    /// anything else that interrupts play (death, loading a save) is a jump.
    fn locate(&mut self, mem: &mut dyn Memory) -> Option<Whereabouts> {
        let s = self.state(mem)?;
        let hint = (0x09..=0x0B).contains(&s).then_some(MoveKind::Fixed);
        if s != STATE_PLAYING {
            return Some(Whereabouts { place: None, normal: false, hint });
        }
        let room = mem.read_u16(ROOM_PTR)?;
        Some(Whereabouts { place: self.rooms.get(&room).cloned(), normal: true, hint })
    }

    fn trackable(&self, location: &str) -> bool {
        self.bits.iter().any(|(n, _)| n == location)
    }
}
