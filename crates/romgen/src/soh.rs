//! Ship of Harkinian: instead of a patched ROM, a run gets a SoH spoiler file.
//!
//! SoH 9.3.2 loads a spoiler file (the one named by its `gGeneral.SpoilerLog` setting)
//! when it creates a randomizer save, and plays exactly what the file says: the
//! settings block and an item for every location. We write that file ourselves from
//! our placements, so SoH never runs its own generator.
//!
//! Preset files:
//! - `soh_base.json` (preset dir): the settings block and the vanilla contents of the
//!   locations SoH expects but our logic doesn't fill (tools/make_soh_preset.py)
//! - `soh_tables.json` (module dir): SoH's item names/ids and location table
//!   (tools/export_soh_tables.py)

use std::collections::HashMap;
use std::path::Path;

use serde::Deserialize;
use serde_json::{json, Map, Value};

use crate::{RomItem, Slots};

/// What another game's item looks like in OoT. A Green Rupee for now; a custom model
/// needs a modded SoH build.
pub const FOREIGN_ITEM: &str = "Green Rupee";

/// What Ice Traps disguise themselves as (SoH names). SoH's own seeds do the same.
const TRAP_LOOKS: &[&str] = &[
    "Progressive Hookshot", "Megaton Hammer", "Fairy Bow", "Silver Gauntlets", "Bomb Bag",
    "Boomerang", "Lens of Truth", "Iron Boots", "Hover Boots", "Mirror Shield", "Empty Bottle",
    "Piece of Heart", "Heart Container", "Fire Arrows", "Light Arrows", "Din's Fire",
];

#[derive(Deserialize)]
pub struct Tables {
    pub soh_version: String,
    pub git_commit: String,
    /// English item name -> RandomizerGet id
    pub items: HashMap<String, u32>,
    pub locations: HashMap<String, TableLocation>,
    #[serde(default)]
    pub scenes: HashMap<String, u32>,
}

#[derive(Deserialize, Clone)]
pub struct TableLocation {
    pub rc: u32,
    #[serde(default)]
    pub quest: String,
    pub vanilla: Option<String>,
    #[serde(default)]
    pub price: Option<u16>,
    #[serde(default)]
    pub check: Option<Check>,
}

/// The flag SoH sets when a location is collected (see tools/export_soh_tables.py).
#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct Check {
    #[serde(rename = "type")]
    pub kind: String,
    pub scene: u32,
    pub flag: u32,
    #[serde(default)]
    pub params: Option<i32>,
}

/// One OoT door from the preset's doors.json (tools/export_soh_doors.py).
#[derive(Deserialize, Clone, Debug)]
pub struct SohDoor {
    pub name: String,
    /// SoH's EntranceType name ("Interior", "Dungeon", ...).
    pub soh_kind: String,
    pub soh: SohEntrances,
}

/// SoH entrance numbers: `outside` enters the door, `inside` leaves it.
#[derive(Deserialize, Clone, Copy, Debug)]
pub struct SohEntrances {
    pub outside: i32,
    pub inside: i32,
}

/// One OoT one-way entrance (warp song, owl drop) from doors.json "oneways".
#[derive(Deserialize, Clone, Debug)]
pub struct SohOneWay {
    pub name: String,
    pub soh_kind: String,
    /// Its SoH entrance number.
    pub soh: i32,
}

#[derive(Deserialize)]
struct DoorsFile {
    doors: Vec<SohDoor>,
    #[serde(default)]
    oneways: Vec<SohOneWay>,
}

impl SohDoor {
    /// SoH's EntranceType numbers (soh/Enhancements/randomizer/entrance.h) for this door's
    /// way in and way out.
    fn types(&self) -> (u8, u8) {
        match self.soh_kind.as_str() {
            "Dungeon" => (5, 7),
            "GanonDungeon" => (6, 6),
            "Interior" => (15, 16),
            "SpecialInterior" => (17, 17),
            "GrottoGrave" => (20, 21),
            "Overworld" => (22, 22),
            _ => (0, 0),
        }
    }
}

/// A door run's OoT doors: SoH's door list and the OoT-to-OoT links (by name: taking
/// `.0`'s outside door leads inside `.1`). Links to other games aren't overridden in SoH:
/// the Metro build stops at those and the app takes over.
pub struct DoorWiring {
    pub doors: Vec<SohDoor>,
    pub oneways: Vec<SohOneWay>,
    pub links: Vec<(String, String)>,
    /// One-ways that stay in OoT: (one-way, door, true = where its outside door leads /
    /// false = where its way out leads).
    pub oneway_links: Vec<(String, String, bool)>,
    /// What the run shuffles (SoH settings that switch on its own handling for them).
    pub overworld: bool,
    pub warp_songs: bool,
    pub owls: bool,
}

fn load_file(preset_dir: &Path) -> Result<DoorsFile, String> {
    let text = std::fs::read_to_string(preset_dir.join("doors.json")).map_err(|e| format!("doors.json: {e}"))?;
    serde_json::from_str(&text).map_err(|e| format!("doors.json: {e}"))
}

pub fn load_doors(preset_dir: &Path) -> Result<Vec<SohDoor>, String> {
    Ok(load_file(preset_dir)?.doors)
}

pub fn load_oneways(preset_dir: &Path) -> Result<Vec<SohOneWay>, String> {
    Ok(load_file(preset_dir)?.oneways)
}

impl DoorWiring {
    /// SoH's "entrances" list: one override per shuffled direction, like SoH's own
    /// EntranceShuffler::CreateEntranceOverrides writes them.
    fn entrances(&self) -> Result<Vec<Value>, String> {
        let by_name: HashMap<&str, &SohDoor> = self.doors.iter().map(|d| (d.name.as_str(), d)).collect();
        let mut out = Vec::new();
        for (a, b) in &self.links {
            let da = by_name.get(a.as_str()).ok_or_else(|| format!("OoT has no door {a:?}"))?;
            let db = by_name.get(b.as_str()).ok_or_else(|| format!("OoT has no door {b:?}"))?;
            if a == b {
                continue; // leads where it always did
            }
            // a's way in now lands inside b...
            out.push(json!({ "type": da.types().0, "index": da.soh.outside, "destination": da.soh.inside,
                             "override": db.soh.outside, "overrideDestination": db.soh.inside }));
            // ...and b's way out lands outside a.
            out.push(json!({ "type": db.types().1, "index": db.soh.inside, "destination": db.soh.outside,
                             "override": da.soh.inside, "overrideDestination": da.soh.outside }));
        }
        for (o, d, outside) in &self.oneway_links {
            let ow = self.oneways.iter().find(|x| &x.name == o).ok_or_else(|| format!("OoT has no one-way {o:?}"))?;
            let d = by_name.get(d.as_str()).ok_or_else(|| format!("OoT has no door {d:?}"))?;
            let (to, back) = if *outside { (d.soh.outside, d.soh.inside) } else { (d.soh.inside, d.soh.outside) };
            // SoH's EntranceType: OwlDrop 1, WarpSong 3. One-ways have no way back.
            let kind = if ow.soh_kind == "OwlDrop" { 1 } else { 3 };
            out.push(json!({ "type": kind, "index": ow.soh, "destination": -1, "override": to, "overrideDestination": back }));
        }
        Ok(out)
    }
}

/// SoH settings for door runs: SoH's own entrance handling switched on (grotto returns,
/// save warps, ...) while every pairing comes from us.
const DOOR_SETTINGS: &[(&str, &str)] = &[
    ("Shuffle Entrances", "On"),
    ("Dungeon Entrances", "On + Ganon"),
    ("Interior Entrances", "All"),
    ("Grottos Entrances", "On"),
];

#[derive(Deserialize)]
struct Base {
    format: u32,
    settings: Map<String, Value>,
    fixed: Map<String, Value>,
}

pub struct Preset {
    base: Base,
    pub tables: Tables,
}

impl Tables {
    pub fn load(module_dir: &Path) -> Result<Tables, String> {
        let text = std::fs::read_to_string(module_dir.join("soh_tables.json")).map_err(|e| format!("soh_tables.json: {e}"))?;
        serde_json::from_str(&text).map_err(|e| format!("soh_tables.json: {e}"))
    }
}

impl Preset {
    pub fn load(dir: &Path) -> Result<Preset, String> {
        let text = std::fs::read_to_string(dir.join("soh_base.json")).map_err(|e| format!("soh_base.json: {e}"))?;
        let base: Base = serde_json::from_str(&text).map_err(|e| format!("soh_base.json: {e}"))?;
        if base.format != 1 {
            return Err(format!("unsupported soh_base format {}", base.format));
        }
        let module_dir = dir.parent().ok_or("preset dir has no parent")?;
        Ok(Preset { base, tables: Tables::load(module_dir)? })
    }

    /// The spoiler file for this run's OoT, as JSON bytes. `doors`: the run shuffles doors.
    pub fn build(&self, items: &[RomItem], slots: &Slots, seed: u64, doors: Option<&DoorWiring>) -> Result<Vec<u8>, String> {
        let mut rng = Rng(seed ^ 0x5348_4950); // "SHIP"
        let mut locations = self.base.fixed.clone();
        for it in items {
            if !self.tables.locations.contains_key(&it.location) {
                return Err(format!("SoH has no location {:?}", it.location));
            }
            let value = if it.owner != slots.me {
                json!(FOREIGN_ITEM)
            } else {
                if !self.tables.items.contains_key(&it.item) {
                    return Err(format!("SoH has no item {:?}", it.item));
                }
                if it.item == "Ice Trap" {
                    let looks = TRAP_LOOKS[rng.below(TRAP_LOOKS.len())];
                    json!({ "item": "Ice Trap", "model": looks, "trickName": looks, "trickArticle": article(looks) })
                } else {
                    json!(it.item)
                }
            };
            locations.insert(it.location.clone(), value);
        }

        let hash: Vec<u32> = (0..5).map(|_| rng.below(100) as u32).collect();
        let mut settings = self.base.settings.clone();
        let mut entrances = Vec::new();
        if let Some(w) = doors {
            for (k, v) in DOOR_SETTINGS {
                if !settings.contains_key(*k) {
                    return Err(format!("SoH has no setting {k:?}"));
                }
                settings.insert((*k).into(), json!(v));
            }
            for (k, on) in [("Overworld Entrances", w.overworld), ("Warp Songs", w.warp_songs), ("Owl Drops", w.owls)] {
                if !settings.contains_key(k) {
                    return Err(format!("SoH has no setting {k:?}"));
                }
                settings.insert(k.into(), json!(if on { "On" } else { "Off" }));
            }
            entrances = w.entrances()?;
        }
        let doc = json!({
            "version": self.tables.soh_version,
            "fileType": 3,
            "git_branch": "er-randomizer",
            "git_commit": self.tables.git_commit,
            "seed": format!("er-{seed}"),
            "finalSeed": (seed & 0xFFFF_FFFF) as u32,
            "file_hash": hash,
            "settings": settings,
            "entrances": entrances,
            "requiredTrials": [],
            "SelectedStartingAge": settings.get("Selected Starting Age").cloned().unwrap_or(json!("Child")),
            "locations": locations,
        });
        Ok(serde_json::to_vec_pretty(&doc).unwrap())
    }
}

fn article(name: &str) -> &'static str {
    match name.chars().next() {
        Some('A' | 'E' | 'I' | 'O' | 'U') => "an ",
        _ if name.ends_with('s') => "",
        _ => "a ",
    }
}

/// Small deterministic generator (splitmix64), so a run's spoiler file is reproducible.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        (z % n as u64) as usize
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn module() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../modules/oot_soh")
    }

    #[test]
    fn spoiler_covers_soh_locations_and_names_exist() {
        let preset = Preset::load(&module().join("default")).unwrap();
        let logic = std::fs::read_to_string(module().join("default/logic.json")).unwrap();
        let logic = generator::Logic::from_games(&[("soh", logic.as_str())]).unwrap();
        let out = generator::generate(&logic, &generator::Settings { seed: 7, ..Default::default() }).unwrap();
        let (items, slots, _) = crate::from_spoiler(&out.spoiler, "soh", &["OoT".into()]);
        let bytes = preset.build(&items, &slots, 7, None).unwrap();
        let doc: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(doc["version"], "Dewey Charlie (9.3.2)");
        let locs = doc["locations"].as_object().unwrap();
        // every location SoH lists in its own default seed, and nothing else
        assert_eq!(locs.len(), 442);
        for (name, v) in locs {
            assert!(preset.tables.locations.contains_key(name), "{name}");
            let item = v.as_str().or_else(|| v["item"].as_str()).unwrap();
            assert!(preset.tables.items.contains_key(item), "{name}: {item}");
            if let Some(m) = v.get("model") {
                assert!(preset.tables.items.contains_key(m.as_str().unwrap()), "{name}: model {m}");
            }
        }
        // same seed, same file
        assert_eq!(bytes, preset.build(&items, &slots, 7, None).unwrap());
    }

    #[test]
    fn door_overrides_both_ways() {
        let preset = Preset::load(&module().join("default")).unwrap();
        let doors = load_doors(&module().join("default")).unwrap();
        let get = |n: &str| doors.iter().find(|d| d.name == n).unwrap().clone();
        let (house, shop) = (get("KF Link's House"), get("KF Kokiri Shop"));
        let w = DoorWiring {
            doors: doors.clone(),
            oneways: load_oneways(&module().join("default")).unwrap(),
            links: vec![("KF Kokiri Shop".into(), "KF Link's House".into())],
            oneway_links: vec![("Minuet of Forest Warp".into(), "KF Link's House".into(), false)],
            overworld: true,
            warp_songs: true,
            owls: false,
        };
        let doc: Value = serde_json::from_slice(&preset.build(&[], &Slots { me: 1, names: vec!["OoT".into()] }, 1, Some(&w)).unwrap()).unwrap();
        let e = doc["entrances"].as_array().unwrap();
        assert_eq!(e.len(), 3);
        // Minuet now lands in front of Link's house
        assert_eq!(e[2]["type"], 3);
        assert_eq!(e[2]["index"], 0x600);
        assert_eq!(e[2]["override"], house.soh.inside);
        assert_eq!(doc["settings"]["Warp Songs"], "On");
        assert_eq!(doc["settings"]["Owl Drops"], "Off");
        assert_eq!(doc["settings"]["Overworld Entrances"], "On");
        assert_eq!(e[0]["index"], shop.soh.outside);
        assert_eq!(e[0]["override"], house.soh.outside);
        assert_eq!(e[1]["index"], house.soh.inside);
        assert_eq!(e[1]["override"], shop.soh.inside);
        assert_eq!(doc["settings"]["Interior Entrances"], "All");
    }

    #[test]
    fn foreign_items_are_green_rupees() {
        let preset = Preset::load(&module().join("default")).unwrap();
        let items = vec![RomItem {
            location: "KF Mido Top Left Chest".into(),
            item: "Hookshot".into(),
            owner: 2,
            code: None,
            trap: false,
            progression: true,
        }];
        let slots = Slots { me: 1, names: vec!["OoT".into(), "ALttP".into()] };
        let doc: Value = serde_json::from_slice(&preset.build(&items, &slots, 1, None).unwrap()).unwrap();
        assert_eq!(doc["locations"]["KF Mido Top Left Chest"], FOREIGN_ITEM);
    }
}
