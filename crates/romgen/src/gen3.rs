//! Pokemon Gen 3 ROM building (FireRed / LeafGreen, Emerald). AP builds both the
//! same way; they differ only in data (addresses, table layout), which the preset's
//! patch.json carries.
//!
//! Inputs: a preset folder made by tools/export_frlg_patch.py or
//! export_emerald_patch.py, the user's ROM,
//! and item placements. Output: the same ROM AP would produce for those
//! placements (checked byte-for-byte by tools/verify_frlg_rom.py).
//!
//! Steps: base ROM -> bsdiff4 base patch -> static tokens (option-dependent,
//! precomputed) -> placement-dependent writes, reproduced from AP's rom.py
//! write_tokens: the item id at each location, the player name, and the item
//! name tables the game uses for "found X" text boxes.

use crate::ap_patch::{apply_bsdiff4, apply_tokens, parse_tokens};
use crate::{RomItem, Slots};
use md5::{Digest, Md5};
use serde::Deserialize;
use std::collections::HashMap;
use std::path::Path;

#[derive(Deserialize)]
struct Addresses {
    player_names: usize,
    item_names: usize,
    name_table: usize,
    /// gArchipelagoOptions.expMultiplier (u16, percent).
    #[serde(default)]
    exp_multiplier: Option<usize>,
}

#[derive(Deserialize)]
struct LocationInfo {
    flag: u32,
    item_address: HashMap<String, Vec<usize>>,
}

#[derive(Deserialize)]
struct ExtraWrite {
    location: String,
    address: usize,
}

/// How the "found X's ITEM" tables are laid out (rom.py). FireRed's are the defaults.
#[derive(Deserialize)]
struct NameTables {
    /// Bytes per name table entry: u16 flag, u16 name offset, then the player as
    /// u16 (FireRed, 6) or u8 (Emerald, 5).
    entry_size: usize,
    max_players: usize,
    item_names_bytes: usize,
    /// Whether the player's own items get an entry too (FireRed) or only other
    /// games' items (Emerald).
    own_items: bool,
    /// Whether the player's own name is written as player 0 (FireRed) or not (Emerald).
    own_name: bool,
}

impl Default for NameTables {
    fn default() -> NameTables {
        NameTables { entry_size: 6, max_players: 1000, item_names_bytes: 36 * 2000, own_items: true, own_name: true }
    }
}

#[derive(Deserialize)]
struct PatchInfo {
    format: u32,
    /// Places besides a location's item_address that also get its item id (e.g. the PC item).
    #[serde(default)]
    extra_item_writes: HashMap<String, Vec<ExtraWrite>>,
    game_version: String,
    #[serde(default)]
    name_tables: NameTables,
    source_md5: HashMap<String, String>,
    addresses: HashMap<String, Addresses>,
    charmap: HashMap<String, u8>,
    locations: HashMap<String, LocationInfo>,
    item_codes: HashMap<String, u32>,
    /// ITEM_ARCHIPELAGO_PROGRESSION: what another game's item is in this ROM.
    foreign_item_code: u32,
}

pub struct Preset {
    info: PatchInfo,
    dir: std::path::PathBuf,
}

impl Preset {
    pub fn load(dir: &Path) -> Result<Preset, String> {
        let text = std::fs::read_to_string(dir.join("patch.json")).map_err(|e| format!("patch.json: {e}"))?;
        let info: PatchInfo = serde_json::from_str(&text).map_err(|e| format!("patch.json: {e}"))?;
        if info.format != 1 {
            return Err(format!("unsupported patch format {}", info.format));
        }
        Ok(Preset { info, dir: dir.to_path_buf() })
    }

    pub fn game_version(&self) -> &str {
        &self.info.game_version
    }

    /// Which revision a base ROM is, if it's one this preset accepts.
    pub fn check_rom(&self, rom: &[u8]) -> Result<&'static str, String> {
        let md5: String = Md5::digest(rom).iter().map(|b| format!("{b:02x}")).collect();
        for rev in ["rev0", "rev1"] {
            if self.info.source_md5.get(rev) == Some(&md5) {
                return Ok(rev);
            }
        }
        if self.info.source_md5.len() == 1 {
            return Err(format!("this ROM isn't the {} dump AP needs", self.info.game_version));
        }
        Err(format!("this ROM isn't a {} v1.0 or v1.1 dump", self.info.game_version))
    }

    fn encode(&self, s: &str, len: Option<usize>) -> Vec<u8> {
        // util.encode_string: unknown characters become '?', pad with 0xFF to `len`.
        let q = self.info.charmap.get("?").copied().unwrap_or(0xAC);
        let chars: Vec<char> = s.chars().collect();
        let n = len.unwrap_or(chars.len());
        (0..n)
            .map(|i| match chars.get(i) {
                Some(c) => self.info.charmap.get(&c.to_string()).copied().unwrap_or(q),
                None => 0xFF,
            })
            .collect()
    }

    /// Build the ROM. `items` covers every item location of this game; items
    /// owned by another slot become the AP item and are delivered at runtime.
    /// `levels`: level scaling / trainer level % (`Levels::vanilla()` for neither).
    pub fn build(&self, base_rom: &[u8], items: &[RomItem], slots: &Slots, levels: &crate::gen3_levels::Levels) -> Result<Vec<u8>, String> {
        let rev = self.check_rom(base_rom)?;
        let read = |name: &str| std::fs::read(self.dir.join(name)).map_err(|e| format!("{name}: {e}"));
        let mut rom = apply_bsdiff4(base_rom, &read(&format!("base_patch_{rev}.bsdiff4"))?)?;
        apply_tokens(&mut rom, &parse_tokens(&read(&format!("static_tokens_{rev}.bin"))?)?)?;

        let mut write = |off: usize, bytes: &[u8]| {
            if rom.len() < off + bytes.len() {
                rom.resize(off + bytes.len(), 0);
            }
            rom[off..off + bytes.len()].copy_from_slice(bytes);
        };
        let code_of = |it: &RomItem| -> Result<u32, String> {
            if it.owner != slots.me {
                return Ok(self.info.foreign_item_code);
            }
            self.info.item_codes.get(&it.item).copied().ok_or_else(|| format!("unknown item {}", it.item))
        };

        // Item ids at each location.
        let mut info: Vec<(u32, usize, &str)> = Vec::with_capacity(items.len());
        for it in items {
            let l = self.info.locations.get(&it.location).ok_or_else(|| format!("unknown location {}", it.location))?;
            let code = code_of(it)?;
            for &addr in &l.item_address[rev] {
                write(addr, &(code as u16).to_le_bytes());
            }
            if it.owner != slots.me || self.info.name_tables.own_items {
                info.push((l.flag, it.owner, it.item.as_str()));
            }
        }
        for extra in self.info.extra_item_writes.get(rev).into_iter().flatten() {
            if let Some(it) = items.iter().find(|it| it.location == extra.location) {
                write(extra.address, &(code_of(it)? as u16).to_le_bytes());
            }
        }

        let nt = &self.info.name_tables;
        // Player names (17 bytes each): us first, then other slots in the order
        // their items first appear in the name table.
        let a = &self.info.addresses[rev];
        let mut player_ids: HashMap<&str, usize> = HashMap::new();
        player_ids.insert(slots.name(slots.me), 0);
        if nt.own_name {
            write(a.player_names, &self.encode(slots.name(slots.me), Some(17)));
        }

        // Item name table, sorted by location flag (mirrors rom.py, quirks included:
        // names over 35 characters are truncated and, because the lookup uses the
        // untruncated name, written again each time they appear).
        info.sort_by_key(|(flag, _, _)| *flag);
        let mut offsets: HashMap<String, usize> = HashMap::new();
        let mut next = 0usize;
        for (i, (flag, owner, name)) in info.iter().enumerate() {
            let pname = slots.name(*owner);
            if !player_ids.contains_key(pname) {
                if player_ids.len() >= nt.max_players {
                    continue;
                }
                let id = player_ids.len();
                player_ids.insert(pname, id);
                write(a.player_names + id * 17, &self.encode(pname, Some(17)));
            }
            let mut name = name.to_string();
            if !offsets.contains_key(&name) {
                if name.chars().count() > 35 {
                    name = name.chars().take(34).collect::<String>() + "…";
                }
                let len = name.chars().count();
                if next + len + 1 > nt.item_names_bytes {
                    continue;
                }
                offsets.insert(name.clone(), next);
                let mut bytes = self.encode(&name, None);
                bytes.push(0xFF);
                write(a.item_names + next, &bytes);
                next += len + 1;
            }
            let off = offsets[&name];
            let e = a.name_table + i * nt.entry_size;
            write(e, &(*flag as u16).to_le_bytes());
            write(e + 2, &(off as u16).to_le_bytes());
            let p = (player_ids[pname] as u16).to_le_bytes();
            write(e + 4, &p[..nt.entry_size - 4]);
        }
        crate::gen3_levels::apply(&mut rom, &self.dir, rev, levels)?;
        if levels.exp_percent != 100 {
            let at = a.exp_multiplier.ok_or("this preset can't set the exp multiplier (re-export patch.json)")?;
            rom[at..at + 2].copy_from_slice(&levels.exp_percent.to_le_bytes());
        }
        Ok(rom)
    }

    /// `build`, plus the door hold (gen3_hold.rs) the play session uses for doors into
    /// other games. (`build` alone is what AP would make, for checking against it.)
    pub fn build_for_play(&self, base_rom: &[u8], items: &[RomItem], slots: &Slots, levels: &crate::gen3_levels::Levels) -> Result<Vec<u8>, String> {
        let mut rom = self.build(base_rom, items, slots, levels)?;
        crate::gen3_hold::install(&mut rom)?;
        Ok(rom)
    }
}
