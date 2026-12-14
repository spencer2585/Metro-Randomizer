//! A Link to the Past, following AP's SNI client (Client.py):
//!   * only while the game mode is "in game" (or the end sequence, for the goal)
//!   * checks = room flags / overworld flags / NPC and misc bits in the save data
//!     in WRAM, plus the live flags of the room Link is standing in
//!   * goal   = the game-end byte
//!   * items  = the receive queue: write item + sender when the item byte is 0,
//!     with the received count (kept in the save data) bumped

use crate::{Adapter, DoorEnd, Incoming, Memory, MoveKind, PrepInput, Side, Transition, Whereabouts};
use serde::Deserialize;
use std::collections::HashMap;

#[derive(Deserialize)]
struct ClientInfo {
    wram_base: usize,
    savedata: usize,
    game_mode: usize,
    ingame_modes: Vec<u8>,
    endgame_modes: Vec<u8>,
    game_end: usize,
    recv_progress: usize,
    recv_item: usize,
    recv_player: usize,
    room_id: usize,
    room_data: usize,
    rom_player_limit: usize,
    uw: HashMap<String, (usize, u16)>,
    npc: HashMap<String, u16>,
    ow: HashMap<String, usize>,
    misc: HashMap<String, (usize, u8)>,
}

#[derive(Deserialize)]
struct Patch {
    client: ClientInfo,
}

#[derive(Deserialize)]
struct Door {
    name: String,
    entrance_id: u16,
    exit_room: u16,
    #[serde(default)]
    world: String,
}

#[derive(Deserialize)]
struct DoorFile {
    doors: Vec<Door>,
    #[serde(default)]
    places: Places,
}

/// Rooms on the run map: overworld areas ($8A), and what's behind each door by
/// the room you come out of it from ($A0) or the entrance that loads it ($010E).
#[derive(Deserialize, Default)]
struct Places {
    #[serde(default)]
    areas: HashMap<String, String>,
    #[serde(default)]
    rooms: HashMap<String, String>,
    #[serde(default)]
    entrances: HashMap<String, String>,
}

pub struct Alttp {
    c: ClientInfo,
    doors: Option<DoorFile>,
    last_mode: u8,
    prep_ingame_at: Option<u32>,
    /// Following the player (run map): the mode last frame, and the place
    /// behind the door the underworld was last loaded through.
    loc_mode: u8,
    inside: Option<String>,
}

// Ordinary play: overworld (09, and 0B for the special areas) and underworld (07).
const MODE_UNDERWORLD: u8 = 0x07;
const MODE_OVERWORLD: u8 = 0x09;
const MODE_OVERWORLD_SPECIAL: u8 = 0x0B;
const MODE_FALL_IN_HOLE: u8 = 0x11;

// Game modes around a door: the spotlight closes (0F), then the underworld (06)
// or overworld (08) loads. We act on the first frame of the load: entrance id
// ($010E) / room ($A0) are still free to change, and the game loads whatever
// they say (verified on every door by examples/zdoors.rs).
const MODE_SPOTLIGHT_CLOSE: u8 = 0x0F;
const MODE_LOAD_UNDERWORLD: u8 = 0x06;
const MODE_LOAD_OVERWORLD: u8 = 0x08;

const SAVE_LEN: usize = 0x500;

impl Alttp {
    pub fn new(patch_json: &str, doors_json: Option<&str>) -> Result<Alttp, String> {
        let p: Patch = serde_json::from_str(patch_json).map_err(|e| format!("ALttP patch.json: {e}"))?;
        let doors = match doors_json {
            Some(t) => Some(serde_json::from_str(t).map_err(|e| format!("ALttP doors.json: {e}"))?),
            None => None,
        };
        Ok(Alttp { c: p.client, doors, last_mode: 0, prep_ingame_at: None, loc_mode: 0, inside: None })
    }

    fn mode(&self, mem: &dyn Memory) -> Option<u8> {
        Some(mem.read(self.c.wram_base + self.c.game_mode, 1)?[0])
    }
    fn in_game(&self, mem: &dyn Memory) -> bool {
        self.mode(mem).is_some_and(|m| self.c.ingame_modes.contains(&m))
    }
    fn save(&self, mem: &dyn Memory) -> Option<Vec<u8>> {
        mem.read(self.c.wram_base + self.c.savedata, SAVE_LEN)
    }
    fn save_addr(&self, off: usize) -> usize {
        self.c.wram_base + self.c.savedata + off
    }

    /// Load the inside of an entrance (by entrance id) in its own world. The game
    /// keeps whatever world you came from (a bunny from the Dark World would stay a
    /// bunny inside a Light World dungeon), so set it like walking in there normally
    /// would: Dark World without the Moon Pearl = bunny, Light World = never.
    fn enter(&self, mem: &mut dyn Memory, entrance: u16, dark: bool) -> bool {
        let w = self.c.wram_base;
        let pearl = mem.read(self.save_addr(0x357), 1).is_some_and(|b| b[0] != 0);
        let bunny = dark && !pearl;
        let state = mem.read(w + 0x5D, 1).map(|b| b[0]).unwrap_or(0);
        let new_state = if bunny { 0x17 } else if state == 0x17 || state == 0x1C { 0x00 } else { state };
        mem.write(self.save_addr(0x3CA), &[if dark { 0x40 } else { 0x00 }])
            && mem.write(w + 0x5D, &[new_state])
            && mem.write(w + 0x02E0, &[bunny as u8])
            && mem.write(w + 0x56, &[bunny as u8])
            && mem.write(w + 0x010E, &entrance.to_le_bytes())
            && mem.write(w + 0x10, &[MODE_LOAD_UNDERWORLD])
    }
}

fn u16_at(b: &[u8], off: usize) -> u16 {
    b[off] as u16 | (b[off + 1] as u16) << 8
}

impl Adapter for Alttp {
    fn checked(&mut self, mem: &mut dyn Memory) -> Option<Vec<String>> {
        if !self.in_game(mem) {
            return None;
        }
        let s = self.save(mem)?;
        let (room, roomdata) = (u16_at(&s, self.c.room_id) as usize, s[self.c.room_data] as u16);
        let mut out = Vec::new();
        for (name, &(roomid, mask)) in &self.c.uw {
            let saved = roomid * 2 + 1 < SAVE_LEN && u16_at(&s, roomid * 2) & mask != 0;
            let live = roomid == room && (roomdata << 4) & mask != 0;
            if saved || live {
                out.push(name.clone());
            }
        }
        for (name, &screen) in &self.c.ow {
            if s[0x280 + screen] & 0x40 != 0 {
                out.push(name.clone());
            }
        }
        let npc = u16_at(&s, 0x410);
        for (name, &mask) in &self.c.npc {
            if npc & mask != 0 {
                out.push(name.clone());
            }
        }
        for (name, &(off, mask)) in &self.c.misc {
            if s[off] & mask != 0 {
                out.push(name.clone());
            }
        }
        Some(out)
    }

    fn goal(&mut self, mem: &mut dyn Memory) -> Option<bool> {
        let m = self.mode(mem)?;
        if !self.c.ingame_modes.contains(&m) && !self.c.endgame_modes.contains(&m) {
            return None;
        }
        Some(mem.read(self.save_addr(self.c.game_end), 1)?[0] != 0)
    }

    fn received(&mut self, mem: &mut dyn Memory) -> Option<usize> {
        if !self.in_game(mem) {
            return None;
        }
        Some(mem.read_u16(self.save_addr(self.c.recv_progress))? as usize)
    }

    fn deliver(&mut self, mem: &mut dyn Memory, index: usize, item: &Incoming) -> bool {
        if !self.in_game(mem) || mem.read(self.save_addr(self.c.recv_item), 1).is_none_or(|b| b[0] != 0) {
            return false;
        }
        let player = item.from_slot.min(self.c.rom_player_limit) as u8;
        mem.write(self.save_addr(self.c.recv_progress), &((index + 1) as u16).to_le_bytes())
            && mem.write(self.save_addr(self.c.recv_item), &[item.item_id as u8])
            && mem.write(self.save_addr(self.c.recv_player), &[player])
    }

    fn transition(&mut self, mem: &mut dyn Memory) -> Option<Transition> {
        let doors = self.doors.as_ref()?;
        let mode = self.mode(mem)?;
        let prev = std::mem::replace(&mut self.last_mode, mode);
        if prev != MODE_SPOTLIGHT_CLOSE || (mode != MODE_LOAD_UNDERWORLD && mode != MODE_LOAD_OVERWORLD) {
            return None;
        }
        let door = if mode == MODE_LOAD_UNDERWORLD {
            let id = mem.read_u16(self.c.wram_base + 0x010E)?;
            doors.doors.iter().position(|d| d.entrance_id == id).map(|i| (i, Side::Outside))
        } else {
            let room = mem.read_u16(self.c.wram_base + 0x00A0)?;
            doors.doors.iter().position(|d| d.exit_room == room).map(|i| (i, Side::Inside))
        };
        Some(Transition { door })
    }

    /// Overworld: the area. Underworld: worked out when it's entered (the room
    /// you're in if it's a door's exit room, else the entrance that loaded it)
    /// and kept while you move around inside. A door (spotlight) or a hole says
    /// "fixed"; anything else that interrupts play (flute, mirror, death, save &
    /// quit, menus) counts as a jump unless you end up where you were.
    fn locate(&mut self, mem: &mut dyn Memory) -> Option<Whereabouts> {
        let places = &self.doors.as_ref()?.places;
        let w = self.c.wram_base;
        let mode = self.mode(mem)?;
        let prev = std::mem::replace(&mut self.loc_mode, mode);
        let hint = matches!(mode, MODE_SPOTLIGHT_CLOSE | MODE_FALL_IN_HOLE).then_some(MoveKind::Fixed);
        match mode {
            MODE_OVERWORLD | MODE_OVERWORLD_SPECIAL => {
                let area = mem.read(w + 0x8A, 1)?[0];
                Some(Whereabouts { place: places.areas.get(&area.to_string()).cloned(), normal: true, hint })
            }
            MODE_UNDERWORLD => {
                if prev != MODE_UNDERWORLD {
                    let room = mem.read_u16(w + 0xA0)?;
                    let entrance = mem.read_u16(w + 0x010E)?;
                    self.inside = places
                        .rooms
                        .get(&room.to_string())
                        .or_else(|| places.entrances.get(&entrance.to_string()))
                        .cloned();
                }
                Some(Whereabouts { place: self.inside.clone(), normal: true, hint })
            }
            _ => Some(Whereabouts { place: None, normal: false, hint }),
        }
    }

    fn redirect(&mut self, mem: &mut dyn Memory, to: &DoorEnd) -> bool {
        let Some(d) = self.doors.as_ref().and_then(|x| x.doors.get(to.door)) else { return false };
        let w = self.c.wram_base;
        let ok = match to.side {
            // Into the door: its inside, in the door's own world.
            Side::Outside => self.enter(mem, d.entrance_id, d.world == "dark"),
            // Out of it: leave as its room, the game finds the exit.
            Side::Inside => mem.write(w + 0x00A0, &d.exit_room.to_le_bytes()) && mem.write(w + 0x10, &[MODE_LOAD_OVERWORLD]),
        };
        self.last_mode = if to.side == Side::Outside { MODE_LOAD_UNDERWORLD } else { MODE_LOAD_OVERWORLD };
        ok && mem.write(w + 0x11, &[0])
    }

    /// Walking around (overworld or underworld) with nothing else going on.
    fn teleport_ready(&mut self, mem: &mut dyn Memory) -> bool {
        let w = self.c.wram_base;
        let Some(b) = mem.read(w + 0x10, 2) else { return false };
        // Link's state: 0 ground, 0x17 bunny (not swimming, falling, ...).
        let link = mem.read(w + 0x5D, 1).map(|b| b[0]).unwrap_or(0xFF);
        matches!(b[0], MODE_OVERWORLD | MODE_OVERWORLD_SPECIAL | MODE_UNDERWORLD) && b[1] == 0 && matches!(link, 0x00 | 0x17)
    }

    /// `spawn`: {"entrance": id} (loads that entrance's inside, Light World), or
    /// {"door": i, "side": ...} (arrive at a door as if through it). From ordinary
    /// play or frozen on a door's load alike: the underworld is loaded from scratch.
    fn teleport(&mut self, mem: &mut dyn Memory, spawn: &serde_json::Value, mid_door: bool) -> bool {
        if !mid_door && !self.teleport_ready(mem) {
            return false;
        }
        let w = self.c.wram_base;
        // The loads expect a dark screen and no HDMA (a door's spotlight leaves it so).
        if !mid_door && !(mem.write(w + 0x13, &[0x80]) && mem.write(w + 0x9B, &[0])) {
            return false;
        }
        if let Some(door) = spawn["door"].as_u64() {
            let side = if spawn["side"] == "inside" { Side::Inside } else { Side::Outside };
            return self.redirect(mem, &DoorEnd { door: door as usize, side });
        }
        let Some(entrance) = spawn["entrance"].as_u64() else { return false };
        let ok = self.enter(mem, entrance as u16, false) && mem.write(w + 0x11, &[0]);
        self.last_mode = MODE_LOAD_UNDERWORLD;
        ok
    }

    /// File select -> Link's house (mashing), then walk out the front door.
    fn prep_input(&mut self, mem: &mut dyn Memory, frame: u32, attempt: u32, to_door: bool) -> PrepInput {
        if frame == 0 {
            self.prep_ingame_at = None;
        }
        let Some(t) = self.prep_ingame_at else {
            if frame > 300 && self.in_game(mem) {
                self.prep_ingame_at = Some(frame);
            }
            return PrepInput::Press(crate::mash(frame + attempt * 7));
        };
        if !to_door {
            return if frame - t >= 60 { PrepInput::InControl } else { PrepInput::Press(0) };
        }
        PrepInput::Press(if frame - t < 120 { 0 } else { retro_host::joypad::DOWN })
    }

    fn door_names(&self) -> Vec<String> {
        self.doors.as_ref().map(|d| d.doors.iter().map(|x| x.name.clone()).collect()).unwrap_or_default()
    }

    fn trackable(&self, location: &str) -> bool {
        self.c.uw.contains_key(location) || self.c.ow.contains_key(location)
            || self.c.npc.contains_key(location) || self.c.misc.contains_key(location)
    }
}
