//! Super Metroid ROM building.
//!
//! Inputs: a preset folder made by tools/export_sm_patch.py, the user's JU ROM, and
//! item placements.
//!
//! Steps: base ROM -> static patch (AP's ROM for the preset: VARIA's patches and AP's
//! multiworld basepatch) -> the placement-dependent writes from AP's
//! worlds/sm/__init__.py APPostPatchRom and VARIA's RomPatcher: the item table, other
//! games' item names, the player tables, each location's item PLM, the Morph Ball eye
//! check, the credits spoiler and the SNES checksum. tools/verify_roms.py checks the
//! result against AP's own ROM.

use crate::ap_patch::apply_bsdiff4;
use crate::{RomItem, Slots};
use md5::{Digest, Md5};
use serde::Deserialize;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

#[derive(Deserialize)]
struct Addresses {
    rando_item_table: usize,
    message_item_names: usize,
    player_name_table: usize,
    player_id_table: usize,
    config_player_id: usize,
    morph_eye: Vec<usize>,
    credits_spoiler: usize,
    checksum: usize,
}

#[derive(Deserialize)]
struct LocationInfo {
    id: Option<u16>,
    boss: bool,
    #[serde(default)]
    miniboss: bool,
    plm: Vec<usize>,
    visibility: Option<String>,
    credits_name: String,
    /// What the vanilla game has here (used when a preset leaves the location out of logic).
    #[serde(default)]
    vanilla_item: Option<String>,
}

#[derive(Deserialize, Clone)]
struct ItemInfo {
    #[serde(rename = "type")]
    type_: String,
    id: Option<u16>,
    code: Option<u16>,
    category: String,
    item_bits: u16,
    beam_bits: u16,
    beam: bool,
}

#[derive(Deserialize)]
struct PatchInfo {
    format: u32,
    source_md5: String,
    addresses: Addresses,
    pre_checksum: Vec<u8>,
    player_limit: usize,
    vanilla_item_types: usize,
    archipelago_item_id: u16,
    location_order: Vec<String>,
    locations: HashMap<String, LocationInfo>,
    items: HashMap<String, ItemInfo>,
    credits_items: Vec<String>,
}

/// One of this game's items placed somewhere (here or in another game): for the
/// credits spoiler.
pub struct OwnItem {
    /// Slot of the game it's in.
    pub slot: usize,
    pub location: String,
    pub item: String,
    pub progression: bool,
}

pub struct Preset {
    info: PatchInfo,
    dir: PathBuf,
}

/// Strip a 512-byte copier header if present.
pub fn normalize(rom: &[u8]) -> &[u8] {
    if rom.len() % 1024 == 512 {
        &rom[512..]
    } else {
        rom
    }
}

fn put16(rom: &mut [u8], a: usize, v: u16) {
    rom[a] = v as u8;
    rom[a + 1] = (v >> 8) as u8;
}

/// Python's str.center (CPython puts the odd space on the left when the width is odd).
fn center(s: &str, width: usize) -> String {
    let n = s.chars().count();
    if n >= width {
        return s.to_string();
    }
    let marg = width - n;
    let left = marg / 2 + (marg & width & 1);
    format!("{}{}{}", " ".repeat(left), s, " ".repeat(marg - left))
}

/// AP's convertToROMItemName: 32 tiles, 2 bytes each.
fn rom_item_name(name: &str) -> Vec<u8> {
    let up: String = name.to_uppercase().chars().take(26).collect();
    let s = format!("___{}___", center(up.trim(), 26));
    let mut out = Vec::with_capacity(64);
    for c in s.chars() {
        let w: u16 = match c {
            'A'..='Z' => 0x3CE0 + (c as u16 - 'A' as u16),
            ' ' => 0x3C4E,
            '!' => 0x3CFF,
            '?' => 0x3CFE,
            '\'' => 0x3CFD,
            ',' => 0x3CFB,
            '.' => 0x3CFA,
            '-' => 0x3CCF,
            '_' => 0x000E,
            '1'..='9' => 0x3C00 + (c as u16 - '1' as u16),
            '0' => 0x3C09,
            '%' => 0x3C0A,
            _ => 0x3C4E,
        };
        out.push(w as u8);
        out.push((w >> 8) as u8);
    }
    out
}

/// VARIA's convertCreditsChar.
fn credits_char(color: u16, c: char) -> u16 {
    let ib: i32 = match c {
        ' ' => return 0x007F,
        '!' => 0x1F,
        ':' => 0x1E,
        '\\' => 0x1D,
        '_' => 0x1C,
        ',' => 0x1B,
        '.' => 0x1A,
        _ => c as i32 - 0x41,
    };
    ((color as i32) << 8).wrapping_add(ib) as u16
}

/// VARIA writeSpoiler's prepareString.
fn credits_string(s: &str, is_item: bool) -> String {
    let up = s.to_uppercase();
    let kept: String = up.chars().filter(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || ".,'!: ".contains(*c)).collect();
    let t: String = kept.trim().chars().take(30).collect();
    if is_item {
        format!("{:<32}", format!(" {t}"))
    } else {
        format!(" {:.>31}", format!(" {t} "))
    }
}

/// AP's checksum_mirror_sum.
fn mirror_sum(data: &[u8], mut mask: usize) -> u32 {
    let length = data.len();
    while length & mask == 0 && mask != 0 {
        mask >>= 1;
    }
    let part1: u32 = data[..mask.min(length)].iter().map(|&b| b as u32).sum::<u32>() & 0xFFFF;
    let mut part2: u32 = 0;
    let mut next = length - mask.min(length);
    if next != 0 {
        part2 = mirror_sum(&data[mask..], mask >> 1);
        while next < mask {
            next += next;
            part2 += part2;
        }
    }
    (part1 + part2) & 0xFFFF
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

    pub fn check_rom(&self, rom: &[u8]) -> Result<(), String> {
        let md5: String = Md5::digest(normalize(rom)).iter().map(|b| format!("{b:02x}")).collect();
        if md5 == self.info.source_md5 {
            Ok(())
        } else {
            Err("this needs the Super Metroid (Japan, USA) ROM".into())
        }
    }

    fn item(&self, name: &str) -> Result<&ItemInfo, String> {
        self.info.items.get(name).ok_or_else(|| format!("unknown Super Metroid item {name}"))
    }

    /// `items` is every item location of this game; `own` lists this game's items
    /// wherever they are (here or in other games), in spoiler order.
    pub fn build(&self, base_rom: &[u8], items: &[RomItem], slots: &Slots, own: &[OwnItem]) -> Result<Vec<u8>, String> {
        self.check_rom(base_rom)?;
        let patch = std::fs::read(self.dir.join("static.bsdiff4")).map_err(|e| format!("static.bsdiff4: {e}"))?;
        let mut rom = apply_bsdiff4(normalize(base_rom), &patch)?;
        let a = &self.info.addresses;
        let me = slots.me;
        let at: HashMap<&str, &RomItem> = items.iter().map(|it| (it.location.as_str(), it)).collect();
        let generic = self.item("Generic")?.clone();

        // ---- player tables: 0 ("Archipelago") + every slot we trade with ----
        let mut players: BTreeSet<usize> = BTreeSet::from([0]);
        for o in own {
            players.insert(o.slot);
        }
        for it in items {
            players.insert(it.owner);
        }
        let players: Vec<usize> = players.into_iter().take(self.info.player_limit).collect();
        let index: HashMap<usize, usize> = players.iter().enumerate().map(|(i, &p)| (p, i)).collect();
        for (i, &p) in players.iter().enumerate() {
            let name = if p == 0 { "Archipelago".to_string() } else { slots.name(p).to_string() };
            let up: String = name.chars().take(16).collect::<String>().to_uppercase();
            let bytes = center(&up, 16);
            let nb: Vec<u8> = bytes.chars().map(|c| if c.is_ascii() { c as u8 } else { b'?' }).collect();
            rom[a.player_name_table + i * 16..a.player_name_table + i * 16 + nb.len().min(16)].copy_from_slice(&nb[..nb.len().min(16)]);
            put16(&mut rom, a.player_id_table + i * 2, p as u16);
        }
        put16(&mut rom, a.config_player_id, me as u16);

        // ---- item table, other games' item names, item PLMs ----
        let mut foreign = 0usize;
        for name in &self.info.location_order {
            let loc = &self.info.locations[name];
            if loc.boss {
                continue;
            }
            let vanilla;
            let it = match at.get(name.as_str()) {
                Some(it) => *it,
                None => {
                    // Out of logic for this preset: the vanilla item stays.
                    let item = loc.vanilla_item.clone().ok_or_else(|| format!("nothing placed at {name}"))?;
                    vanilla = RomItem { location: name.clone(), item, owner: me, code: None, trap: false, progression: false };
                    &vanilla
                }
            };
            let (dest, id, info) = if it.owner == me {
                let info = self.item(&it.item)?.clone();
                (0u16, info.id.ok_or_else(|| format!("{} has no item id", it.item))?, info)
            } else {
                let off = a.message_item_names + (self.info.vanilla_item_types + foreign) * 64;
                let n = rom_item_name(&it.item);
                rom[off..off + 64].copy_from_slice(&n);
                foreign += 1;
                (1u16, self.info.archipelago_item_id + foreign as u16 - 1, generic.clone())
            };
            let id_ = loc.id.ok_or_else(|| format!("{name} has no location id"))? as usize;
            let e = a.rando_item_table + id_ * 8;
            put16(&mut rom, e, dest);
            put16(&mut rom, e + 2, id);
            put16(&mut rom, e + 4, index.get(&it.owner).copied().unwrap_or(0) as u16);
            put16(&mut rom, e + 6, if it.progression { 0 } else { 1 });

            let modifier = match (info.category.as_str(), loc.visibility.as_deref()) {
                ("Nothing", Some("Hidden")) => 4,
                ("Nothing", _) => 0,
                (_, Some("Chozo")) => 4,
                (_, Some("Hidden")) => 8,
                _ => 0,
            };
            let code = info.code.ok_or_else(|| format!("{} has no PLM code", it.item))?.wrapping_add(modifier);
            for &p in &loc.plm {
                put16(&mut rom, p, code);
            }
            if name == "Morphing Ball" {
                self.morph_eye(&mut rom, &info);
            }
        }

        // ---- credits spoiler ----
        self.credits(&mut rom, own, slots)?;

        // ---- checksum ----
        rom[a.checksum..a.checksum + 4].copy_from_slice(&self.info.pre_checksum);
        let crc = mirror_sum(&rom, 0x800000);
        let inv = crc ^ 0xFFFF;
        rom[a.checksum..a.checksum + 4].copy_from_slice(&[inv as u8, (inv >> 8) as u8, crc as u8, (crc >> 8) as u8]);
        Ok(rom)
    }

    /// VARIA patchMorphBallEye: the eye wakes once you have whatever item is at Morphing Ball.
    fn morph_eye(&self, rom: &mut [u8], item: &ItemInfo) {
        let ammo = item.category == "Ammo";
        let cat = if item.beam {
            0xA8
        } else {
            match item.type_.as_str() {
                "ETank" => 0xC4,
                "Reserve" => 0xD4,
                "Missile" => 0xC8,
                "Super" => 0xCC,
                "PowerBomb" => 0xD0,
                _ => 0xA4,
            }
        };
        let (comp, branch) = if item.category == "Energy" || ammo { (0xC9, 0x30) } else { (0x89, 0xF0) };
        let operand: u16 = if item.type_ == "ETank" {
            0x65
        } else if item.type_ == "Reserve" || ammo {
            1
        } else if item.beam {
            item.beam_bits
        } else {
            item.item_bits
        };
        for &o in &self.info.addresses.morph_eye {
            rom[o] = cat;
            rom[o + 2] = comp;
            put16(rom, o + 3, operand);
            rom[o + 5] = branch;
        }
    }

    /// VARIA writeSpoiler: each major's location (and the first missile/super/PB),
    /// progression items first and lettered in the order they're placed.
    fn credits(&self, rom: &mut [u8], own: &[OwnItem], slots: &Slots) -> Result<(), String> {
        // AP's order: slot by slot; this game's own locations in AP's location
        // order, with its minibosses (progression, not shown) in their places.
        let pos: HashMap<&str, usize> = self.info.location_order.iter().enumerate().map(|(i, l)| (l.as_str(), i)).collect();
        let mut list: Vec<(usize, usize, String, String, bool)> = own
            .iter()
            .map(|o| {
                let k = if o.slot == slots.me { pos.get(o.location.as_str()).copied().unwrap_or(usize::MAX) } else { 0 };
                (o.slot, k, o.location.clone(), o.item.clone(), o.progression)
            })
            .collect();
        for (i, l) in self.info.location_order.iter().enumerate() {
            if self.info.locations[l].miniboss {
                list.push((slots.me, i, l.clone(), "(miniboss)".into(), true));
            }
        }
        list.sort_by_key(|e| (e.0, e.1)); // stable: other slots keep spoiler order
        let loc_name = |slot: usize, loc: &str| -> String {
            if slot == slots.me {
                self.info.locations.get(loc).map(|l| l.credits_name.clone()).unwrap_or_else(|| loc.to_string())
            } else {
                format!("{} {}", slots.name(slot), loc)
            }
        };
        let category = |item: &str| self.info.items.get(item).map(|i| i.category.clone()).unwrap_or_default();
        let real: Vec<&(usize, usize, String, String, bool)> = list.iter().filter(|e| e.3 != "(miniboss)").collect();
        let mut shown: Vec<&(usize, usize, String, String, bool)> =
            real.iter().copied().filter(|e| !["Ammo", "Nothing", "Energy", "Boss"].contains(&category(&e.3).as_str())).collect();
        for t in ["Missile", "Super Missile", "Power Bomb"] {
            let first = real.iter().copied().find(|e| e.4 && e.3 == t).or_else(|| real.iter().copied().find(|e| e.3 == t));
            if let Some(e) = first {
                shown.push(e);
            }
        }
        let mut where_: HashMap<&str, String> = HashMap::new();
        for e in &shown {
            where_.insert(e.3.as_str(), loc_name(e.0, &e.2));
        }
        let mut order: Vec<String> = self.info.credits_items.clone();
        let mut display: HashMap<String, String> = HashMap::new();
        let prog: Vec<&str> = list.iter().filter(|e| e.4).map(|e| e.3.as_str()).collect();
        let mut idx = 0;
        for (i, item) in prog.iter().enumerate() {
            if order.iter().any(|x| x == item) && !display.contains_key(*item) {
                order.retain(|x| x != item);
                order.insert(idx, item.to_string());
                let letter = char::from_u32(0x41 + i as u32).unwrap_or('?');
                display.insert(item.to_string(), format!("{letter}: {item}"));
                idx += 1;
            }
        }
        let start = self.info.addresses.credits_spoiler;
        let mut addr = start;
        let write = |rom: &mut [u8], addr: usize, color: u16, s: &str| {
            for (k, c) in s.chars().enumerate() {
                put16(rom, addr + 2 * k, credits_char(color, c));
            }
        };
        for item in &order {
            let Some(loc) = where_.get(item.as_str()) else { continue };
            let d = display.get(item).cloned().unwrap_or_else(|| item.clone());
            write(rom, addr, 0x04, &credits_string(&d, true));
            write(rom, addr + 0x40, 0x18, &credits_string(loc, false));
            addr += 0x80;
        }
        while addr < start + order.len() * 0x80 {
            write(rom, addr, 0x04, &credits_string("", true));
            write(rom, addr + 0x40, 0x18, &credits_string("", false));
            addr += 0x80;
        }
        rom[addr..addr + 8].fill(0);
        Ok(())
    }
}

/// This game's items wherever they are, in spoiler order (for the credits spoiler).
pub fn own_items(spoiler: &generator::Spoiler, game: &str) -> Vec<OwnItem> {
    let slot_of = |g: &str| spoiler.games.iter().position(|x| x == g).map(|i| i + 1).unwrap_or(0);
    spoiler
        .placements
        .iter()
        .filter(|p| p.item_game == game)
        .map(|p| OwnItem { slot: slot_of(&p.game), location: p.location.clone(), item: p.item.clone(), progression: p.progression })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn python_center() {
        assert_eq!(center("ab", 5), "  ab ");
        assert_eq!(center("abc", 6), " abc  ");
        assert_eq!(center("SM", 16), "       SM       ");
    }

    #[test]
    fn prepare_string() {
        assert_eq!(credits_string("Bomb", true), format!("{:<32}", " BOMB"));
        assert_eq!(credits_string("Bomb", false), " ......................... BOMB ");
    }
}
