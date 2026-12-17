//! Game modules.
//!
//! A module is a folder in `modules/` with a `game.json` manifest and one folder per
//! preset (logic.json, doors.json, tracker.json, ...). The manifest holds everything
//! about a game that's data: its name, how it runs, how to recognise its ROM, its
//! presets and options, and the names of the code it uses (adapter, ROM builder,
//! runner), which the app and session look up in their own registries.
//!
//! Adding a game = a module folder + its code registered under the names its
//! manifest gives. Nothing else lists games.
//!
//! A game made in Metro Studio names its Studio game folder (`studio`): its logic and
//! doors are made from that for each run's settings (`logic_files`), and its Studio
//! settings become options here, next to any the manifest lists itself.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};

/// Newest format of each data file this build reads. A file with a higher number
/// was made for a newer app; one without a number is format 1.
pub mod formats {
    pub const GAME: u32 = 1;
    pub const LOGIC: u32 = 2;
    pub const DOORS: u32 = 1;
    pub const TRACKER: u32 = 1;
    pub const PATCH: u32 = 1;
}

/// Refuse a data file made for a newer app instead of misreading it.
pub fn check_format(what: &str, json: &Value, newest: u32) -> Result<(), String> {
    let f = json.get("format").and_then(Value::as_u64).unwrap_or(1);
    if f > newest as u64 {
        return Err(format!("{what} is format {f}, but this app only reads up to format {newest}: update the app"));
    }
    Ok(())
}

/// Read a module data file, refusing one made for a newer app.
pub fn read_data(path: &Path, newest: u32) -> Result<String, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let json: Value = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    check_format(&path.display().to_string(), &json, newest)?;
    Ok(text)
}

#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct Manifest {
    pub format: u32,
    /// Short id used everywhere (runs, saves, settings): "frlg".
    pub id: String,
    pub name: String,
    /// Bumped whenever the module's data changes meaning (renamed rooms, new
    /// locations...). Runs record it; opening an older run warns.
    pub data_version: u32,
    /// Card colours for the library grid.
    pub colors: [String; 2],
    pub runs: Runs,
    #[serde(default)]
    pub rom: RomInfo,
    #[serde(default)]
    pub art: Art,
    pub code: Code,
    pub presets: Vec<Preset>,
    #[serde(default)]
    pub options: Vec<OptionDef>,
    /// Shown under the options in the new-run screen.
    #[serde(default)]
    pub options_note: Option<String>,
    /// Rooms the player can teleport back to from the run map (door runs).
    #[serde(default)]
    pub spawns: Vec<Spawn>,
    /// A game made in Metro Studio: its Studio game folder, relative to the module.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub studio: Option<String>,
    /// The module's folder (set when loaded).
    #[serde(skip)]
    pub dir: PathBuf,
}

/// How the game runs.
#[derive(Deserialize, Serialize, Clone, Debug)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Runs {
    /// In the app, on a libretro core.
    Core {
        platform: String,
        /// libretro core name: "mgba" -> mgba_libretro.dll
        core: String,
        /// Console address of main RAM (used if the core has no memory map).
        #[serde(default)]
        ram_base: usize,
    },
    /// As its own program (a PC port, later standalone emulators).
    External {
        platform: String,
        /// The app's code for starting and talking to it.
        runner: String,
        /// What the player needs (shown when setting it up).
        #[serde(default)]
        requires: Option<String>,
        /// The oldest build of the program's mod this app works with (a Metro build's
        /// metro.txt: "metro <version> <commit>").
        #[serde(default)]
        min_version: Option<u32>,
        /// Where setup downloads the program from (a GitHub release asset).
        #[serde(default)]
        release: Option<Release>,
    },
}

/// A GitHub release asset: https://github.com/<repo>/releases/download/<tag>/<asset>
#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct Release {
    pub repo: String,
    pub tag: String,
    pub asset: String,
}

impl Release {
    pub fn url(&self) -> String {
        format!("https://github.com/{}/releases/download/{}/{}", self.repo, self.tag, self.asset)
    }
}

#[derive(Deserialize, Serialize, Clone, Debug, Default)]
pub struct RomInfo {
    /// File extensions; the first is used for the run's copy.
    #[serde(default)]
    pub exts: Vec<String>,
    #[serde(default)]
    pub known: Vec<KnownRom>,
    /// Header checks, first match wins.
    #[serde(default)]
    pub header: Vec<HeaderMatch>,
}

/// A ROM dump we recognise by hash.
#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct KnownRom {
    #[serde(default)]
    pub sha1: Option<String>,
    #[serde(default)]
    pub md5: Option<String>,
    pub label: String,
    /// Whether the randomizer can patch this version.
    pub rando_ready: bool,
    #[serde(default)]
    pub note: Option<String>,
}

/// "These bytes at this offset mean it's <label>."
#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct HeaderMatch {
    pub offset: usize,
    /// ASCII the header starts with at `offset`.
    pub text: String,
    pub label: String,
}

#[derive(Deserialize, Serialize, Clone, Debug, Default)]
pub struct Art {
    /// libretro thumbnail database system folder.
    #[serde(default)]
    pub system: String,
    /// (text the installed ROM's label must contain, No-Intro title); "" matches
    /// anything, so the default goes last.
    #[serde(default)]
    pub titles: Vec<(String, String)>,
}

/// Names of the code this game uses, registered in the app and session.
#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct Code {
    /// Play-time adapter (session crate).
    pub adapter: String,
    /// What makes the run's game files from the fill (romgen).
    pub builder: String,
}

#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct Preset {
    pub id: String,
    pub name: String,
    /// What other games call this one in item text ("Hookshot for ALttP"). Keep it
    /// plain: some games only show letters and digits.
    pub slot_name: String,
}

/// A room you can teleport back to from the run map once you've been there (a
/// safety valve for dead ends; logic never counts on it).
#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct Spawn {
    pub id: String,
    pub name: String,
    /// Its room on the run map (a place name from doors.json).
    pub place: String,
    /// Only with these option values (Emerald: the player's own house).
    #[serde(default)]
    pub when: std::collections::BTreeMap<String, String>,
    /// Where the game's adapter sends the player (its own format).
    pub target: Value,
}

impl Spawn {
    /// Whether it's there with a run's options for this game.
    pub fn applies(&self, options: &Value) -> bool {
        self.when.iter().all(|(k, v)| options[k].as_str() == Some(v.as_str()))
    }
}

/// An option the player picks when making a run.
#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct OptionDef {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub help: Option<String>,
    /// What it changes: the game files ("rom") or the opening the app plays ("opening").
    pub affects: Affects,
    /// Only matters when doors are shuffled (the new-run form hides it otherwise).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub doors_only: bool,
    #[serde(flatten)]
    pub kind: OptionKind,
}

#[derive(Deserialize, Serialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Affects {
    Rom,
    Opening,
}

#[derive(Deserialize, Serialize, Clone, Debug)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum OptionKind {
    /// One of `choices`; with `random`, "random" is offered too and picked from the seed.
    Choice {
        choices: Vec<Choice>,
        #[serde(default)]
        random: bool,
        default: String,
    },
    Number {
        min: f64,
        max: f64,
        #[serde(default = "one")]
        step: f64,
        #[serde(default)]
        unit: Option<String>,
        default: f64,
    },
    Bool {
        default: bool,
        /// Text next to the checkbox.
        #[serde(default)]
        text: Option<String>,
    },
}

fn one() -> f64 {
    1.0
}

#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct Choice {
    pub id: String,
    pub label: String,
}

impl Manifest {
    pub fn load(dir: &Path) -> Result<Manifest, String> {
        let path = dir.join("game.json");
        let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let json: Value = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        check_format(&path.display().to_string(), &json, formats::GAME)?;
        let mut m: Manifest = serde_json::from_value(json).map_err(|e| format!("{}: {e}", path.display()))?;
        m.dir = dir.to_path_buf();
        if m.studio.is_some() {
            let game = m.studio_game().map_err(|e| format!("{}: {e}", path.display()))?;
            m.options.extend(studio_options(&game));
        }
        m.validate().map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(m)
    }

    fn validate(&self) -> Result<(), String> {
        if self.presets.is_empty() {
            return Err("no presets".into());
        }
        if matches!(self.runs, Runs::Core { .. }) && self.rom.exts.is_empty() {
            return Err("a core game needs rom.exts".into());
        }
        for o in &self.options {
            match &o.kind {
                OptionKind::Choice { choices, random, default } => {
                    let ok = choices.iter().any(|c| &c.id == default) || (*random && default == "random");
                    if !ok {
                        return Err(format!("option {}: default {default:?} isn't a choice", o.id));
                    }
                }
                OptionKind::Number { min, max, default, step, .. } => {
                    if !(min <= default && default <= max) || *step <= 0.0 {
                        return Err(format!("option {}: bad range", o.id));
                    }
                }
                OptionKind::Bool { .. } => {}
            }
        }
        for sp in &self.spawns {
            if self.spawns.iter().filter(|x| x.id == sp.id).count() > 1 {
                return Err(format!("spawn {}: id used twice", sp.id));
            }
            for (k, v) in &sp.when {
                let ok = self.options.iter().any(|o| {
                    &o.id == k && matches!(&o.kind, OptionKind::Choice { choices, .. } if choices.iter().any(|c| &c.id == v))
                });
                if !ok {
                    return Err(format!("spawn {}: no option {k} with choice {v:?}", sp.id));
                }
            }
        }
        Ok(())
    }

    /// The Studio game a Studio-made module plays.
    pub fn studio_game(&self) -> Result<studio::Game, String> {
        let folder = self.studio.as_ref().ok_or(format!("{} isn't a Studio game", self.name))?;
        studio::project::open(&self.dir.join(folder))
    }

    /// A preset's logic.json text, and its doors.json text if it has one. A Studio
    /// game's are made for these option values (the run's `rom` options) and seed
    /// (which picks the fill pool items), so the same run always gets the same.
    pub fn logic_files(&self, preset_dir: &Path, options: &Value, seed: u64) -> Result<(String, Option<String>), String> {
        if self.studio.is_some() {
            let game = self.studio_game()?;
            let mut values = studio::defaults(&game);
            if let Some(o) = options.as_object() {
                for (k, v) in o {
                    if values.contains_key(k) {
                        values.insert(k.clone(), v.clone());
                    }
                }
            }
            let c = studio::convert(&game, &values, seed).map_err(|e| format!("{}: {e}", self.name))?;
            return Ok((c.logic, Some(c.doors)));
        }
        let logic = read_data(&preset_dir.join("logic.json"), formats::LOGIC)?;
        let doors_file = preset_dir.join("doors.json");
        let doors = if doors_file.is_file() { Some(read_data(&doors_file, formats::DOORS)?) } else { None };
        Ok((logic, doors))
    }

    pub fn preset(&self, id: &str) -> Option<&Preset> {
        self.presets.iter().find(|p| p.id == id)
    }

    pub fn preset_dir(&self, preset: &str) -> Result<PathBuf, String> {
        self.preset(preset).ok_or(format!("{} has no preset {preset:?}", self.name))?;
        Ok(self.dir.join(preset))
    }

    pub fn platform(&self) -> &str {
        match &self.runs {
            Runs::Core { platform, .. } | Runs::External { platform, .. } => platform,
        }
    }

    pub fn external(&self) -> bool {
        matches!(self.runs, Runs::External { .. })
    }

    /// What the ROM header says this is, if it looks like this game.
    pub fn header_label(&self, rom: &[u8]) -> Option<&str> {
        self.rom.header.iter().find_map(|h| {
            let bytes = h.text.as_bytes();
            (rom.get(h.offset..h.offset + bytes.len())? == bytes).then_some(h.label.as_str())
        })
    }

    /// The player's choices made concrete: (options that change the game files,
    /// options for the opening). Missing or bad values get the default, numbers are
    /// clamped and rounded to their step, and "random" is picked from the seed.
    pub fn resolve_options(&self, asked: &Value, seed: u64) -> (Value, Value) {
        let mut rom = serde_json::Map::new();
        let mut opening = serde_json::Map::new();
        for o in &self.options {
            let v = resolve(o, asked.get(&o.id), seed);
            match o.affects {
                Affects::Rom => rom.insert(o.id.clone(), v),
                Affects::Opening => opening.insert(o.id.clone(), v),
            };
        }
        let obj = |m: serde_json::Map<String, Value>| if m.is_empty() { Value::Null } else { Value::Object(m) };
        (obj(rom), obj(opening))
    }
}

/// A Studio game's settings as options (they change the game, so `rom`), plus its
/// trap percentage when the fill pool has traps.
fn studio_options(game: &studio::Game) -> Vec<OptionDef> {
    use studio::project::SettingKind;
    let mut out: Vec<OptionDef> = game
        .settings
        .settings
        .iter()
        .map(|s| OptionDef {
            id: s.id.clone(),
            label: s.name.clone(),
            help: (!s.help.is_empty()).then(|| s.help.clone()),
            affects: Affects::Rom,
            doors_only: false,
            kind: match &s.kind {
                SettingKind::Toggle { default } => OptionKind::Bool { default: *default, text: None },
                SettingKind::Choice { choices, default } => OptionKind::Choice {
                    choices: choices.iter().map(|c| Choice { id: c.id.clone(), label: c.name.clone() }).collect(),
                    random: false,
                    default: default.clone(),
                },
                SettingKind::Number { min, max, default } => {
                    OptionKind::Number { min: *min as f64, max: *max as f64, step: 1.0, unit: None, default: *default as f64 }
                }
            },
        })
        .collect();
    if game.items.items.iter().any(|i| i.pool && i.category == studio::project::Category::Trap) {
        out.push(OptionDef {
            id: "trap_percentage".into(),
            label: "Trap percentage".into(),
            help: Some("How many of the locations filled from the fill pool get a trap.".into()),
            affects: Affects::Rom,
            doors_only: false,
            kind: OptionKind::Number { min: 0.0, max: 100.0, step: 1.0, unit: Some("%".into()), default: game.items.trap_percentage as f64 },
        });
    }
    out
}

fn resolve(o: &OptionDef, asked: Option<&Value>, seed: u64) -> Value {
    match &o.kind {
        OptionKind::Choice { choices, random, default } => {
            let want = asked.and_then(Value::as_str).unwrap_or(default);
            if let Some(c) = choices.iter().find(|c| c.id == want) {
                return Value::from(c.id.clone());
            }
            if *random && (want == "random" || default == "random") {
                // Different options get different picks from the same seed.
                let mut h = seed ^ 0x9E37_79B9_7F4A_7C15;
                for b in o.id.bytes() {
                    h = (h ^ b as u64).wrapping_mul(0x0100_0000_01B3);
                }
                h ^= h >> 29;
                return Value::from(choices[(h % choices.len() as u64) as usize].id.clone());
            }
            Value::from(default.clone())
        }
        OptionKind::Number { min, max, step, default, .. } => {
            let x = asked.and_then(Value::as_f64).unwrap_or(*default);
            let x = (min + ((x.clamp(*min, *max) - min) / step).round() * step).clamp(*min, *max);
            if x.fract() == 0.0 && step.fract() == 0.0 {
                Value::from(x as i64)
            } else {
                Value::from(x)
            }
        }
        OptionKind::Bool { default, .. } => Value::from(asked.and_then(Value::as_bool).unwrap_or(*default)),
    }
}

/// Every module in `modules_dir` (folders with a game.json), sorted by id.
pub fn discover(modules_dir: &Path) -> Result<Vec<Manifest>, String> {
    let mut out = Vec::new();
    let entries = std::fs::read_dir(modules_dir).map_err(|e| format!("{}: {e}", modules_dir.display()))?;
    for e in entries.flatten() {
        if e.path().join("game.json").is_file() {
            out.push(Manifest::load(&e.path())?);
        }
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    for w in out.windows(2) {
        if w[0].id == w[1].id {
            return Err(format!("two modules use the id {:?}", w[0].id));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn modules_dir() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../modules")
    }

    #[test]
    fn the_shipped_modules_load() {
        let all = discover(&modules_dir()).unwrap();
        let ids: Vec<&str> = all.iter().map(|m| m.id.as_str()).collect();
        assert!(ids.contains(&"frlg") && ids.contains(&"alttp") && ids.contains(&"soh"), "{ids:?}");
        let frlg = all.iter().find(|m| m.id == "frlg").unwrap();
        let mut rom = vec![0u8; 0x100];
        rom[0xAC..0xB0].copy_from_slice(b"BPGE");
        assert_eq!(frlg.header_label(&rom), Some("LeafGreen"));
        assert!(frlg.preset_dir("firered").unwrap().join("logic.json").is_file());
    }

    #[test]
    fn options_resolve() {
        let m = discover(&modules_dir()).unwrap().into_iter().find(|m| m.id == "frlg").unwrap();
        let (rom, opening) = m.resolve_options(&serde_json::json!({"exp_multiplier": 247, "trainer_levels": 999, "gender": "girl"}), 5);
        assert_eq!(rom["exp_multiplier"], 250);
        assert_eq!(rom["trainer_levels"], 200);
        assert_eq!(rom["level_scaling"], true);
        assert_eq!(opening["gender"], "girl");
        let s = opening["starter"].as_str().unwrap();
        assert!(["bulbasaur", "squirtle", "charmander"].contains(&s));
        // Same seed, same pick; picks vary with the seed.
        let picks: std::collections::HashSet<String> =
            (0..30).map(|seed| m.resolve_options(&Value::Null, seed).1["starter"].as_str().unwrap().to_string()).collect();
        assert_eq!(picks.len(), 3);
        assert_eq!(m.resolve_options(&Value::Null, 7).1, m.resolve_options(&Value::Null, 7).1);
    }

    #[test]
    fn newer_formats_are_refused() {
        assert!(check_format("x", &serde_json::json!({"format": 3}), 2).is_err());
        assert!(check_format("x", &serde_json::json!({"format": 2}), 2).is_ok());
        assert!(check_format("x", &serde_json::json!({}), 1).is_ok());
    }
}
