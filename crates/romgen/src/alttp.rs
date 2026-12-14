//! A Link to the Past ROM building.
//!
//! Inputs: a preset folder made by tools/export_alttp_patch.py, the user's
//! Japanese v1.0 ROM, and item placements.
//!
//! Steps: base ROM -> static patch (everything that depends only on options) ->
//! the placement-dependent writes from AP's Rom.py patch_rom: item bytes, boss
//! prizes and their dungeon music, the dynamic text messages, the credits scenes,
//! the title-screen code and the SNES checksum. tools/verify_alttp_rom.py checks
//! the result against AP's own ROM.

use crate::alttp_text::{hud_name, TextEncoder};
use crate::ap_patch::apply_bsdiff4;
use crate::{RomItem, Slots};
use md5::{Digest, Md5};
use serde::Deserialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Deserialize)]
struct LocationInfo {
    dungeon: Option<String>,
    address: Option<usize>,
    prize_addresses: Option<Vec<usize>>,
    /// Where the ROM stores which player an item at this location is for.
    player_address: Option<usize>,
    music_addresses: Option<Vec<usize>>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Code {
    One(u32),
    Many(Vec<u32>),
}

#[derive(Deserialize)]
struct ItemInfo {
    code: Option<Code>,
    dungeon: Option<String>,
    native_code: Option<u8>,
    pendant: bool,
    progressive_bow: bool,
    silver_bow: bool,
    pedestal_text: String,
    zora_text: Option<String>,
    bottle_text: Option<String>,
}

#[derive(Deserialize)]
struct TextInfo {
    start: usize,
    size: usize,
    order: Vec<String>,
    #[serde(rename = "static")]
    static_: HashMap<String, String>,
    silver_by_location: HashMap<String, String>,
    silver_none: String,
    bomb_shop: HashMap<String, String>,
    sahasrahla: HashMap<String, String>,
}

#[derive(Deserialize)]
struct Scene {
    #[serde(rename = "static")]
    static_: String,
    location: Option<String>,
    /// Keyed by AP item code (AP looks these up by code, whatever game the item is from).
    #[serde(default)]
    by_code: HashMap<String, String>,
}

#[derive(Deserialize)]
struct CreditsInfo {
    data_address: usize,
    pointers_address: usize,
    order: Vec<String>,
    scenes: HashMap<String, Scene>,
}

/// Bytes that depend on whether one location holds one of some items.
#[derive(Deserialize)]
struct Condition {
    location: String,
    items: Vec<String>,
    if_true: HashMap<String, u8>,
    if_false: HashMap<String, u8>,
}

#[derive(Deserialize)]
struct PatchInfo {
    #[serde(default)]
    conditions: Vec<Condition>,
    format: u32,
    source_md5: String,
    locations: HashMap<String, LocationInfo>,
    items: HashMap<String, ItemInfo>,
    text: TextInfo,
    credits: CreditsInfo,
    title_code_address: usize,
    player_names_address: usize,
    rom_player_limit: usize,
    rom_name_prefix: String,
    rom_name_seed: String,
    text_encoder: TextEncoder,
}

/// One of this game's items that sits in another game (only used for hint text).
pub struct Elsewhere {
    pub slot: usize,
    pub location: String,
    pub item: String,
}

/// The sprite another game's item uses (Rom.py get_nonnative_item_sprite).
fn nonnative_sprite(code: Option<i64>) -> u8 {
    match code {
        Some(c) if (84007..=84173).contains(&c) => (c - 84000) as u8,
        _ => 0x6B, // power star
    }
}

/// BaseClasses hint text for a location of another game.
fn foreign_location_hint(location: &str, slot_name: &str) -> String {
    format!("at {} in {slot_name}'s world", location.replace(['_', '-'], " "))
}

pub struct Preset {
    info: PatchInfo,
    dir: PathBuf,
}

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len() / 2).map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap_or(0)).collect()
}

/// Strip a 512-byte copier header if present.
pub fn normalize(rom: &[u8]) -> &[u8] {
    if rom.len() % 1024 == 512 {
        &rom[512..]
    } else {
        rom
    }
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
            Err("this needs the Japanese v1.0 A Link to the Past ROM (Zelda no Densetsu: Kamigami no Triforce)".into())
        }
    }

    /// `items` is every item location of this game; `elsewhere` lists this
    /// game's items that were placed in other games (the silver-arrow hint can
    /// point there).
    pub fn build(&self, base_rom: &[u8], items: &[RomItem], slots: &Slots, elsewhere: &[Elsewhere]) -> Result<Vec<u8>, String> {
        self.check_rom(base_rom)?;
        let patch = std::fs::read(self.dir.join("static.bsdiff4")).map_err(|e| format!("static.bsdiff4: {e}"))?;
        let mut rom = apply_bsdiff4(normalize(base_rom), &patch)?;
        let me = slots.me;
        let at: HashMap<&str, &RomItem> = items.iter().map(|it| (it.location.as_str(), it)).collect();
        let placed = |loc: &str| -> Result<&RomItem, String> { at.get(loc).copied().ok_or_else(|| format!("nothing placed at {loc}")) };
        let info_of = |it: &RomItem| -> Result<&ItemInfo, String> {
            self.info.items.get(&it.item).ok_or_else(|| format!("unknown item {}", it.item))
        };
        let enc = |text: &str| -> Result<String, String> {
            Ok(self.info.text_encoder.encode(text)?.iter().map(|b| format!("{b:02x}")).collect())
        };
        // Rom.py write_strings hint_text() for an item of another game.
        let foreign_hint = |it: &RomItem| format!("{} for {}", it.item.replace(['_', '-'], " "), slots.name(it.owner));

        // ---- items and prizes ----
        for it in items {
            let loc = self.info.locations.get(&it.location).ok_or_else(|| format!("unknown location {}", it.location))?;
            if it.owner != me {
                let Some(a) = loc.address else {
                    return Err(format!("{} can't hold another game's item", it.location));
                };
                let mut code = if it.trap { 0x5A } else { nonnative_sprite(it.code) };
                match loc.player_address {
                    Some(pa) => rom[pa] = it.owner.min(self.info.rom_player_limit) as u8,
                    None => code = 0x5A,
                }
                rom[a] = code;
                continue;
            }
            let item = info_of(it)?;
            if let Some(addrs) = &loc.prize_addresses {
                let Some(Code::Many(codes)) = &item.code else {
                    return Err(format!("{} can't be a boss prize", it.item));
                };
                for (a, v) in addrs.iter().zip(codes) {
                    rom[*a] = *v as u8;
                }
                let music = if item.pendant { 0x11 } else { 0x16 };
                for a in loc.music_addresses.iter().flatten() {
                    rom[*a] = music;
                }
            } else if let Some(a) = loc.address {
                let in_own_dungeon = item.dungeon.is_some() && item.dungeon == loc.dungeon;
                let code = match (&item.code, item.native_code) {
                    (_, Some(native)) if in_own_dungeon => native,
                    (Some(Code::One(c)), _) => *c as u8,
                    _ => 0x5A, // "nothing"
                };
                rom[a] = code;
            }
        }

        // ---- single writes that depend on one location's item ----
        for c in &self.info.conditions {
            let holds = at.get(c.location.as_str()).is_some_and(|it| it.owner == me && c.items.iter().any(|w| *w == it.item));
            for (addr, v) in if holds { &c.if_true } else { &c.if_false } {
                let a: usize = addr.parse().map_err(|_| "bad condition address")?;
                rom[a] = *v;
            }
        }

        // ---- player names (HUD) and the ROM's internal name ----
        let n = slots.names.len();
        for p in 1..=n.min(self.info.rom_player_limit) {
            let off = self.info.player_names_address + (p - 1) * 32;
            rom[off..off + 32].copy_from_slice(&hud_name(slots.name(p)));
        }
        if n > self.info.rom_player_limit {
            let off = self.info.player_names_address + (self.info.rom_player_limit - 1) * 32;
            rom[off..off + 32].copy_from_slice(&hud_name("Archipelago"));
        }
        let mut name = format!("{}{}_{}\0", self.info.rom_name_prefix, me, self.info.rom_name_seed).into_bytes();
        name.resize(21, 0);
        rom[0x7FC0..0x7FC0 + 21].copy_from_slice(&name);

        // ---- text ----
        let t = &self.info.text;
        // Locations (ours and other games') holding one of our items, as silver-hint text.
        let silver_hints = |pred: &dyn Fn(&ItemInfo) -> bool| -> Vec<String> {
            let mut v: Vec<String> = items
                .iter()
                .filter(|it| it.owner == me && info_of(it).is_ok_and(|i| pred(i)))
                .filter_map(|it| t.silver_by_location.get(&it.location).cloned())
                .collect();
            for e in elsewhere {
                if self.info.items.get(&e.item).is_some_and(|i| pred(i)) {
                    let hint = foreign_location_hint(&e.location, slots.name(e.slot)).replace("Ganon's", "my");
                    if let Ok(h) = enc(&format!("Did you find the silver arrows {hint}?")) {
                        v.push(h);
                    }
                }
            }
            v
        };
        let silvers = silver_hints(&|i| i.silver_bow);
        let bows = silver_hints(&|i| i.progressive_bow);
        // AP shuffles which bow each message names; we pick deterministically.
        let (silver_main, silver_alt) = if let Some(s) = silvers.first() {
            (s.clone(), s.clone())
        } else {
            (
                bows.last().cloned().unwrap_or_else(|| t.silver_none.clone()),
                bows.first().cloned().unwrap_or_else(|| t.silver_none.clone()),
            )
        };
        let prize_loc = |name: &str| -> Result<&str, String> {
            items
                .iter()
                .find(|it| it.owner == me && it.item == name)
                .map(|it| it.location.as_str())
                .ok_or_else(|| format!("{name} isn't placed"))
        };
        let pedestal = |loc: &str| -> Result<String, String> {
            let it = placed(loc)?;
            if it.owner == me {
                Ok(info_of(it)?.pedestal_text.clone())
            } else {
                enc(&format!("{}!", foreign_hint(it)))
            }
        };
        let mut text = Vec::with_capacity(t.size);
        for key in &t.order {
            let hex = match key.as_str() {
                "mastersword_pedestal_translated" => pedestal("Master Sword Pedestal")?,
                "tablet_ether_book" => pedestal("Ether Tablet")?,
                "tablet_bombos_book" => pedestal("Bombos Tablet")?,
                "ganon_phase_3_no_silvers" => silver_main.clone(),
                "ganon_phase_3_no_silvers_alt" => silver_alt.clone(),
                "bomb_shop" => {
                    let k = format!("{}|{}", prize_loc("Crystal 5")?, prize_loc("Crystal 6")?);
                    t.bomb_shop.get(&k).cloned().ok_or("bomb shop text missing")?
                }
                "sahasrahla_bring_courage" => {
                    t.sahasrahla.get(prize_loc("Green Pendant")?).cloned().ok_or("Sahasrahla text missing")?
                }
                // These two are static when the preset has scams on.
                "zora_tells_cost" if !t.static_.contains_key(key) => {
                    let it = placed("King Zora")?;
                    if it.owner == me {
                        info_of(it)?.zora_text.clone().ok_or("King Zora text missing")?
                    } else {
                        enc(&format!("You got 500 rupees to buy {}\n  ≥ Duh\n    Oh carp\n{{CHOICE}}", foreign_hint(it)))?
                    }
                }
                "bottle_vendor_choice" if !t.static_.contains_key(key) => {
                    let it = placed("Bottle Merchant")?;
                    if it.owner == me {
                        info_of(it)?.bottle_text.clone().ok_or("bottle merchant text missing")?
                    } else {
                        enc(&format!("I gots {}\nYous gots 100 rupees?\n  ≥ I want\n    no way!\n{{CHOICE}}", foreign_hint(it)))?
                    }
                }
                _ => t.static_.get(key).cloned().ok_or_else(|| format!("text {key} missing"))?,
            };
            text.extend(unhex(&hex));
        }
        if text.len() > t.size {
            return Err(format!("text is {} bytes, only {} fit", text.len(), t.size));
        }
        rom[t.start..t.start + text.len()].copy_from_slice(&text);

        // ---- credits ----
        let c = &self.info.credits;
        let mut data = Vec::new();
        let mut pointers = Vec::new();
        for scene_name in &c.order {
            let scene = c.scenes.get(scene_name).ok_or_else(|| format!("credits scene {scene_name} missing"))?;
            pointers.push(data.len() as u16);
            let hex = scene
                .location
                .as_deref()
                .and_then(|l| at.get(l))
                .and_then(|it| it.code)
                .and_then(|code| scene.by_code.get(&code.to_string()))
                .unwrap_or(&scene.static_);
            data.extend(unhex(hex));
        }
        pointers.push(data.len() as u16);
        rom[c.data_address..c.data_address + data.len()].copy_from_slice(&data);
        for (i, p) in pointers.iter().enumerate() {
            rom[c.pointers_address + i * 2..c.pointers_address + i * 2 + 2].copy_from_slice(&p.to_le_bytes());
        }

        // ---- title-screen code (cosmetic: a hash of the ROM) and checksum ----
        let h = Md5::digest(&rom);
        let hash = u128::from_be_bytes(h.into());
        let code = [(hash >> 20) & 0x1F, (hash >> 15) & 0x1F, (hash >> 10) & 0x1F, (hash >> 5) & 0x1F, hash & 0x1F];
        for (i, v) in code.iter().enumerate() {
            rom[self.info.title_code_address + i] = *v as u8;
        }
        let sum: u64 = rom[..0x7FDC].iter().chain(&rom[0x7FE0..]).map(|&b| b as u64).sum();
        let crc = ((sum + 0x01FE) & 0xFFFF) as u16;
        let inv = crc ^ 0xFFFF;
        rom[0x7FDC..0x7FE0].copy_from_slice(&[inv as u8, (inv >> 8) as u8, crc as u8, (crc >> 8) as u8]);
        Ok(rom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Our text encoder against AP's encodings, saved in the preset.
    #[test]
    fn text_encoder_matches_ap() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../modules/alttp/open");
        let preset = Preset::load(&dir).expect("preset");
        let enc = &preset.info.text_encoder;
        assert!(!enc.tests.is_empty());
        for (text, want) in &enc.tests {
            let got: String = enc.encode(text).unwrap().iter().map(|b| format!("{b:02x}")).collect();
            assert_eq!(&got, want, "text {text:?}");
        }
    }
}
