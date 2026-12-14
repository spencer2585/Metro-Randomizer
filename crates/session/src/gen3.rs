//! Gen 3 Pokémon (FireRed / LeafGreen, Emerald), following AP's BizHawk clients
//! (client.py), which work the same way for both; patch.json has the addresses:
//!   * checks = event flags in save block 1 (location id = flag number)
//!   * goal   = the champion flag
//!   * items  = one at a time through `gArchipelagoReceivedItem`; the game keeps
//!     how many it has received in save block 1
//! Everything is only read while the player is in the overworld, like AP.

use crate::{Adapter, DoorEnd, Incoming, Memory, MoveKind, PrepInput, Side, Transition, Whereabouts};
use serde::Deserialize;
use std::collections::HashMap;

#[derive(Deserialize)]
struct Ram {
    #[serde(rename = "gMain")]
    g_main: usize,
    #[serde(rename = "gSaveBlock1Ptr")]
    save_block1_ptr: usize,
    #[serde(rename = "gArchipelagoReceivedItem")]
    received_item: usize,
    #[serde(rename = "gSaveBlock2Ptr")]
    save_block2_ptr: usize,
    #[serde(rename = "gPlayerParty")]
    player_party: usize,
    /// sGlobalScriptContext (not in AP's symbols; found in RAM, see DESIGN.md §32).
    /// Its status byte is 8 bytes before it. Teleports need it.
    #[serde(rename = "sGlobalScriptContext", default)]
    script_ctx: Option<usize>,
}

#[derive(Deserialize)]
struct ClientInfo {
    ram: HashMap<String, Ram>,
    /// In the overworld: gMain + this offset holds `in_overworld_value` (u32,
    /// Emerald: the callback CB2_Overworld) or the byte 1 (FireRed).
    in_overworld_offset: usize,
    #[serde(default)]
    in_overworld_value: Option<u32>,
    /// What to subtract from AP's item id for the ROM's item id (Emerald's BASE_OFFSET).
    #[serde(default)]
    item_id_offset: i64,
    flags_offset: usize,
    flags_len: usize,
    /// sWarpDestination (also in doors.json; here so teleports work without doors).
    #[serde(default)]
    warp_destination: Option<usize>,
    received_count_offset: usize,
    goal_flag: usize,
}

#[derive(Deserialize)]
struct Loc {
    flag: usize,
}

#[derive(Deserialize)]
struct Patch {
    #[serde(default)]
    game_version: String,
    client: ClientInfo,
    locations: HashMap<String, Loc>,
    charmap: HashMap<String, u8>,
}

#[derive(Deserialize)]
struct DoorSide {
    dest: [u8; 3],
    dests: Vec<[u8; 3]>,
}

#[derive(Deserialize)]
struct Door {
    name: String,
    outside: DoorSide,
    inside: DoorSide,
}

#[derive(Deserialize)]
struct DoorRuntime {
    warp_destination: usize,
}

#[derive(Deserialize)]
struct DoorFile {
    doors: Vec<Door>,
    runtime: DoorRuntime,
    #[serde(default)]
    places: Places,
}

/// "group.number" -> the map's room on the run map.
#[derive(Deserialize, Default)]
struct Places {
    #[serde(default)]
    maps: HashMap<String, String>,
}

pub struct Gen3 {
    ram: Ram,
    c: ClientInfo,
    /// (location name, flag)
    locations: Vec<(String, usize)>,
    doors: Option<DoorFile>,
    /// Last warp destination seen (or written by us), to spot new warps.
    last_dest: Option<[u8; 3]>,
    /// The same, for following the player (run map).
    seen_dest: Option<[u8; 3]>,
    /// A door arrival that came after the game had already read its warp's
    /// destination (frozen once the next map was loading): the player lands there,
    /// then is warped on to this.
    late: Option<[u8; 3]>,
    /// The door hold's gate (armed, waiting, go), if the ROM has it (romgen
    /// gen3_hold.rs: the game waits at a door until told where it goes).
    gate: Option<usize>,
    /// We armed the hold (going through a door into another game).
    holding: bool,
    charmap: HashMap<String, u8>,
    player_name: String,
    /// Choices for the opening.
    girl: bool,
    starter: usize,
    /// Scripted opening progress.
    prep_overworld_at: Option<u32>,
    menu_t: u32,
    is_emerald: bool,
    /// Emerald's opening (None for FireRed / LeafGreen).
    emerald: Option<crate::emerald_opening::Opening>,
}

/// Starter menu order with Skip Intro (AP's prompt during Oak's speech).
const STARTERS: [&str; 3] = ["BULBASAUR", "SQUIRTLE", "CHARMANDER"];
/// The door hold's gate address, from the header romgen's gen3_hold.rs puts at the
/// end of the ROM ("ERHOLD", version 1, pad, u32 gate).
fn hold_gate(rom: &[u8]) -> Option<usize> {
    let h = rom.get(0x00FF_FF00..0x00FF_FF0C)?;
    (&h[..6] == b"ERHOLD" && h[6] == 1).then(|| u32::from_le_bytes([h[8], h[9], h[10], h[11]]) as usize)
}

// The script context (pokeemerald / pokefirered script.c): u8 stackDepth, u8 mode,
// u8 comparisonResult, pad, nativePtr, scriptPtr (+8), stack[20] (+0xC), ...; the
// status byte (running 0 / waiting 1 / shut down 2) sits 8 bytes before it.
const SCRIPT_RUNNING: u8 = 0;
const SCRIPT_SHUTDOWN: u8 = 2;
const SCRIPT_MODE_BYTECODE: u8 = 1;
/// stack[10..20]: never reached by our one-command script, room for its 9 bytes.
const SCRIPT_SPARE: usize = 0xC + 10 * 4;

/// Emerald: the starters in Birch's bag, left to right.
const EMERALD_STARTERS: [&str; 3] = ["TREECKO", "TORCHIC", "MUDKIP"];

/// Menu frame color, and where each menu's frame is on screen.
const MENU_BORDER: [u8; 3] = [74, 73, 107];
const GENDER_MENU: [(u32, u32); 2] = [(221, 66), (221, 70)];
const STARTER_MENU: [(u32, u32); 1] = [(101, 10)];

impl Gen3 {
    /// Point the warp under way (the game frozen on a door) at `dest`. If the game
    /// already read the destination (the next map is loading), it lands there and
    /// is warped on from it (`late`).
    fn point_warp(&mut self, mem: &mut dyn Memory, dest: [u8; 3]) -> bool {
        let Some(at) = self.c.warp_destination.or(self.doors.as_ref().map(|d| d.runtime.warp_destination)) else {
            return false;
        };
        self.last_dest = Some(dest);
        self.holding = false;
        // x, y = -1: stand on the warp itself.
        if !mem.write(at, &[dest[0], dest[1], dest[2], 0, 0xFF, 0xFF, 0xFF, 0xFF]) {
            return false;
        }
        // Held (or about to be): let it go; it reads the destination again.
        if let Some(g) = self.gate.filter(|&g| mem.read(g, 1).is_some_and(|b| b[0] == 1)) {
            return mem.write(g + 2, &[1]);
        }
        if !self.in_overworld(mem) {
            self.late = Some(dest);
        }
        true
    }

    /// Start a warp from ordinary play, the game's own way: a tiny script (the
    /// `warp` command) written into an unused part of the script context's call
    /// stack, and the context set to run it.
    fn start_warp(&mut self, mem: &mut dyn Memory, dest: [u8; 3]) -> bool {
        if !self.teleport_ready(mem) {
            return false;
        }
        let Some(ctx) = self.ram.script_ctx else { return false };
        // Our own warp: not a door being taken.
        self.last_dest = Some(dest);
        // warp group, number, warp id, x = -1, y = -1 (on the warp itself); end
        let script = [0x39, dest[0], dest[1], dest[2], 0xFF, 0xFF, 0xFF, 0xFF, 0x02];
        let at = ctx + SCRIPT_SPARE;
        mem.write(at, &script)
            && mem.write(ctx, &[0, SCRIPT_MODE_BYTECODE, 0, 0])
            && mem.write(ctx + 8, &(at as u32).to_le_bytes())
            && mem.write(ctx - 8, &[SCRIPT_RUNNING])
    }
    /// `rom` is the run's patched ROM (byte 0xBC says which revision).
    /// `doors_json`: the preset's doors.json, for door-shuffled runs.
    /// `options`: {"gender": "boy"|"girl", "starter": "bulbasaur"|"squirtle"|"charmander"}.
    pub fn new(patch_json: &str, rom: &[u8], doors_json: Option<&str>, player_name: &str, options: &serde_json::Value) -> Result<Gen3, String> {
        let mut p: Patch = serde_json::from_str(patch_json).map_err(|e| format!("patch.json: {e}"))?;
        let emerald = p.game_version == "emerald";
        let starters: &[&str] = if emerald { &EMERALD_STARTERS } else { &STARTERS };
        let rev = if rom.get(0xBC) == Some(&1) { "rev1" } else { "rev0" };
        let ram = p.client.ram.remove(rev).ok_or("this preset has no client addresses")?;
        let mut locations: Vec<(String, usize)> = p.locations.into_iter().map(|(n, l)| (n, l.flag)).collect();
        locations.sort_by_key(|(_, f)| *f);
        let doors = match doors_json {
            Some(t) => Some(serde_json::from_str(t).map_err(|e| format!("doors.json: {e}"))?),
            None => None,
        };
        let girl = options["gender"].as_str() == Some("girl");
        let starter = options["starter"]
            .as_str()
            .and_then(|n| starters.iter().position(|s| s.eq_ignore_ascii_case(n)))
            .unwrap_or(0);
        Ok(Gen3 {
            ram,
            c: p.client,
            locations,
            doors,
            last_dest: None,
            late: None,
            gate: hold_gate(rom),
            holding: false,
            seen_dest: None,
            charmap: p.charmap,
            player_name: player_name.to_string(),
            girl,
            starter,
            prep_overworld_at: None,
            menu_t: 0,
            is_emerald: emerald,
            emerald: emerald.then(|| crate::emerald_opening::Opening::new(girl, starter)),
        })
    }

    /// Save block 1's address, if the player is in the overworld.
    pub(crate) fn save_block(&self, mem: &dyn Memory) -> Option<usize> {
        if !self.in_overworld(mem) {
            return None;
        }
        let p = mem.read_u32(self.ram.save_block1_ptr)? as usize;
        // Save block 1 lives in EWRAM.
        (0x0200_0000..0x0204_0000).contains(&p).then_some(p)
    }

    pub(crate) fn in_overworld(&self, mem: &dyn Memory) -> bool {
        let at = self.ram.g_main + self.c.in_overworld_offset;
        match self.c.in_overworld_value {
            Some(v) => mem.read_u32(at) == Some(v),
            None => mem.read(at, 1).is_some_and(|b| b[0] == 1),
        }
    }

    /// Save block 1, wherever the game is (menus and battles too).
    pub(crate) fn save_block_any(&self, mem: &dyn Memory) -> Option<usize> {
        let p = mem.read_u32(self.ram.save_block1_ptr)? as usize;
        (0x0200_0000..0x0204_0000).contains(&p).then_some(p)
    }

    pub(crate) fn party(&self) -> usize {
        self.ram.player_party
    }

    pub(crate) fn flags_offset(&self) -> usize {
        self.c.flags_offset
    }

    fn flags(&self, mem: &dyn Memory) -> Option<Vec<u8>> {
        let sb1 = self.save_block(mem)?;
        mem.read(sb1 + self.c.flags_offset, self.c.flags_len)
    }
}

impl Gen3 {
    fn encode(&self, text: &str, len: usize) -> Vec<u8> {
        let q = self.charmap.get("?").copied().unwrap_or(0xAC);
        let mut out: Vec<u8> = text.chars().take(len).map(|c| self.charmap.get(&c.to_string()).copied().unwrap_or(q)).collect();
        out.resize(len, 0xFF);
        out
    }

    /// Did the menus give the gender and starter asked for? (Save block 2 byte 8
    /// is the gender; the first party Pokémon's nickname, at +8, is its species name.)
    pub(crate) fn choices_took(&self, mem: &dyn Memory) -> bool {
        let Some(sb2) = mem.read_u32(self.ram.save_block2_ptr) else { return false };
        let gender_ok = mem.read(sb2 as usize + 8, 1).is_some_and(|b| b[0] == self.girl as u8);
        let names: &[&str] = if self.is_emerald { &EMERALD_STARTERS } else { &STARTERS };
        let want = self.encode(names[self.starter], 10);
        let starter_ok = mem.read(self.ram.player_party + 8, 10).is_some_and(|n| {
            let end = want.iter().position(|&b| b == 0xFF).unwrap_or(10);
            n[..end] == want[..end]
        });
        gender_ok && starter_ok
    }

    /// The player's name: save block 2 starts with it (7 characters + 0xFF), and
    /// the starter's original trainer name (party Pokémon +0x14) must match or
    /// the game treats it as traded.
    pub(crate) fn write_names(&self, mem: &mut dyn Memory) {
        let name = self.encode(&self.player_name, 8);
        if let Some(sb2) = mem.read_u32(self.ram.save_block2_ptr) {
            mem.write(sb2 as usize, &name);
        }
        mem.write(self.ram.player_party + 0x14, &name[..7]);
    }
}

fn flag_set(flags: &[u8], flag: usize) -> bool {
    flags.get(flag / 8).is_some_and(|b| b & (1 << (flag % 8)) != 0)
}

impl Adapter for Gen3 {
    fn checked(&mut self, mem: &mut dyn Memory) -> Option<Vec<String>> {
        let flags = self.flags(mem)?;
        Some(self.locations.iter().filter(|(_, f)| flag_set(&flags, *f)).map(|(n, _)| n.clone()).collect())
    }

    fn goal(&mut self, mem: &mut dyn Memory) -> Option<bool> {
        Some(flag_set(&self.flags(mem)?, self.c.goal_flag))
    }

    fn received(&mut self, mem: &mut dyn Memory) -> Option<usize> {
        let sb1 = self.save_block(mem)?;
        Some(mem.read_u16(sb1 + self.c.received_count_offset)? as usize)
    }

    fn transition(&mut self, mem: &mut dyn Memory) -> Option<Transition> {
        let doors = self.doors.as_ref()?;
        let addr = doors.runtime.warp_destination;
        let d = mem.read(addr, 3)?;
        let dest = [d[0], d[1], d[2]];
        let last = self.last_dest.replace(dest);
        if last.is_none() || last == Some(dest) {
            return None;
        }
        // A new destination while the player stands on another map: a warp is starting.
        let sb1 = self.save_block(mem)?;
        let here = mem.read(sb1 + 4, 3)?;
        if here[..] == dest[..] {
            return None;
        }
        let door = doors.doors.iter().enumerate().find_map(|(i, dr)| {
            if dest[2] == 0xFF {
                None // fly, whiteout etc. use coordinates, not a warp
            } else if dr.outside.dests.contains(&dest) {
                Some((i, Side::Outside))
            } else if dr.inside.dests.contains(&dest) {
                Some((i, Side::Inside))
            } else {
                None
            }
        });
        Some(Transition { door })
    }

    /// The room is the map the player is on (floors of a building are one
    /// room). Ordinary play = the overworld callback. A new warp destination
    /// with a warp id = a door/stairs is starting. One without (warp id 0xFF)
    /// is set both when walking across to the next map (no transition: a walk)
    /// and for Fly, whiteout, Teleport, Dig, Escape Rope, which all leave
    /// ordinary play (menus, battle, fades): so it isn't a hint by itself.
    fn locate(&mut self, mem: &mut dyn Memory) -> Option<Whereabouts> {
        let doors = self.doors.as_ref()?;
        let d = mem.read(doors.runtime.warp_destination, 3)?;
        let dest = [d[0], d[1], d[2]];
        let hint = match self.seen_dest.replace(dest) {
            Some(old) if old != dest && dest[2] != 0xFF => Some(MoveKind::Fixed),
            _ => None,
        };
        // Held at a door nobody is waiting on (a leftover arm): let it go as it is.
        if let Some(g) = self.gate {
            if !self.holding && mem.read(g, 2).is_some_and(|b| b[0] == 1 && b[1] == 1) {
                mem.write(g + 2, &[1]);
            }
        }
        if let Some(late) = self.late {
            // Landed where the door first led: on to where it leads now (unseen by the map).
            if self.start_warp(mem, late) {
                self.late = None;
            }
            return Some(Whereabouts { place: None, normal: false, hint: None });
        }
        let Some(sb1) = self.save_block(mem) else { return Some(Whereabouts { place: None, normal: false, hint }) };
        let here = mem.read(sb1 + 4, 2)?;
        let place = doors.places.maps.get(&format!("{}.{}", here[0], here[1])).cloned();
        Some(Whereabouts { place, normal: true, hint })
    }

    /// Teleports start from ordinary play: the overworld with no script running.
    fn teleport_ready(&mut self, mem: &mut dyn Memory) -> bool {
        let Some(ctx) = self.ram.script_ctx else { return false };
        self.save_block(mem).is_some() && mem.read(ctx - 8, 1).is_some_and(|b| b[0] == SCRIPT_SHUTDOWN)
    }

    /// Send the player to `spawn`: {"warp": [group, number, warp id]}, or {"door": i,
    /// "side": ...} (where that door end leads, as if through it). Mid-door
    /// (frozen with a warp under way): change where that warp goes. Otherwise start one.
    fn teleport(&mut self, mem: &mut dyn Memory, spawn: &serde_json::Value, mid_door: bool) -> bool {
        let dest: Vec<u8> = if let Some(i) = spawn["door"].as_u64() {
            let Some(d) = self.doors.as_ref().and_then(|x| x.doors.get(i as usize)) else { return false };
            (if spawn["side"] == "inside" { d.inside.dest } else { d.outside.dest }).to_vec()
        } else {
            let Some(w) = spawn["warp"].as_array().filter(|w| w.len() == 3) else { return false };
            w.iter().map(|v| v.as_u64().unwrap_or(0) as u8).collect()
        };
        let dest = [dest[0], dest[1], dest[2]];
        if mid_door {
            return self.point_warp(mem, dest);
        }
        self.start_warp(mem, dest)
    }

    fn redirect(&mut self, mem: &mut dyn Memory, to: &DoorEnd) -> bool {
        let Some(doors) = self.doors.as_ref() else { return false };
        let Some(d) = doors.doors.get(to.door) else { return false };
        let dest = match to.side {
            Side::Outside => d.outside.dest,
            Side::Inside => d.inside.dest,
        };
        self.point_warp(mem, dest)
    }

    /// Emerald: see emerald_opening.rs.
    ///
    /// FireRed / LeafGreen, new game with Skip Intro: Oak's speech asks boy/girl, the name, the
    /// rival's name and the starter, then you're in Pallet Town in front of your
    /// house. Text is mashed through; the two menus are answered by looking for
    /// their frames on screen. Afterwards the choices are checked and the names
    /// written; if a choice didn't take, start over.
    fn prep_input(&mut self, mem: &mut dyn Memory, frame: u32, attempt: u32, to_door: bool) -> PrepInput {
        use retro_host::joypad;
        if let Some(mut op) = self.emerald.take() {
            let r = op.input(self, mem, frame, attempt, to_door);
            self.emerald = Some(op);
            return r;
        }
        if frame == 0 {
            self.prep_overworld_at = None;
            self.menu_t = 0;
        }
        if let Some(t) = self.prep_overworld_at {
            let since = frame - t;
            return if !to_door {
                if since >= 30 { PrepInput::InControl } else { PrepInput::Press(0) }
            } else if since < 60 {
                PrepInput::Press(0)
            } else {
                PrepInput::Press(joypad::UP) // into your house: the first door
            };
        }
        if frame > 600 && self.save_block(mem).is_some() {
            if !self.choices_took(mem) && attempt < 4 {
                return PrepInput::Restart;
            }
            self.write_names(mem);
            self.prep_overworld_at = Some(frame);
            return PrepInput::Press(0);
        }
        let on = |pts: &[(u32, u32)]| pts.iter().all(|&(x, y)| mem.pixel(x, y) == Some(MENU_BORDER));
        let downs = if on(&GENDER_MENU) {
            Some(self.girl as u32)
        } else if on(&STARTER_MENU) {
            Some(self.starter as u32)
        } else {
            None
        };
        let Some(downs) = downs else {
            self.menu_t = 0;
            return PrepInput::Press(crate::mash(frame + attempt * 7));
        };
        // In a menu: (down, release) x downs, then A.
        self.menu_t += 1;
        let t = self.menu_t;
        let press = if t >= 6 && t < 6 + 8 * downs && (t - 6) % 8 < 2 {
            joypad::DOWN
        } else if t == 10 + 8 * downs || t == 11 + 8 * downs {
            joypad::A
        } else {
            0
        };
        PrepInput::Press(press)
    }

    /// The door has faded to black, or the game has left ordinary play to load
    /// the new map (before it reads the warp destination: arriving can still
    /// change it).
    fn door_faded(&mut self, mem: &mut dyn Memory) -> bool {
        // With the hold: arm it, then wait for the game to be waiting at the door.
        if let Some(g) = self.gate {
            if !self.holding {
                self.holding = mem.write(g, &[1, 0, 0]);
            }
            return mem.read(g + 1, 1).is_some_and(|b| b[0] == 1);
        }
        if !self.in_overworld(mem) {
            return true;
        }
        // Faded to black, or to white (some warps, e.g. into the Sky Pillar).
        let px: Vec<[u8; 3]> = [(8, 8), (120, 8), (232, 8), (8, 80), (120, 80), (232, 80), (8, 152), (120, 152), (232, 152)]
            .iter()
            .filter_map(|&(x, y)| mem.pixel(x, y).map(|p| [p[0], p[1], p[2]]))
            .collect();
        px.len() == 9
            && (px.iter().all(|p| p.iter().map(|&c| c as u32).sum::<u32>() < 24) || px.iter().all(|p| p.iter().all(|&c| c > 235)))
    }

    fn opening_at_first_door(&self) -> bool {
        self.emerald.as_ref().is_none_or(|o| o.done())
    }

    fn door_names(&self) -> Vec<String> {
        self.doors.as_ref().map(|d| d.doors.iter().map(|x| x.name.clone()).collect()).unwrap_or_default()
    }

    fn deliver(&mut self, mem: &mut dyn Memory, index: usize, item: &Incoming) -> bool {
        if self.save_block(mem).is_none() {
            return false;
        }
        let r = self.ram.received_item;
        // Slot still holds the previous item until the game takes it.
        if mem.read(r + 4, 1).is_none_or(|b| b[0] != 0) {
            return false;
        }
        let display = item.progression as u8; // AP shows progression items (flag 0b001)
        mem.write(r, &((item.item_id - self.c.item_id_offset) as u16).to_le_bytes())
            && mem.write(r + 2, &((index + 1) as u16).to_le_bytes())
            && mem.write(r + 4, &[1])
            && mem.write(r + 5, &[display])
    }
}
