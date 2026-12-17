//! A Studio game on disk: a folder holding `project.json` and one file per area.
//!
//! ```text
//! <game folder>/
//!   project.json        { "format": 1, "name": "...", "areas": ["gateway", ...] }
//!   areas/gateway.json  { "id": "gateway", "name": "...", "rooms": [{ "id": ..., "name": ... }] }
//!   items.json          { "items": [{ "id", "name", "category", "quantity", "pool", "overrides" }], "trap_percentage": 0 }
//!   settings.json       { "settings": [{ "id", "name", "help", "type", "default", ... }] }
//!   helpers.json        { "helpers": [{ "id", "name", "rule" }] }
//! ```
//!
//! A room is split into zones (usually just one, "main") joined by connections, which
//! can be one-way. Locations (where items go) and events (reached = had, like an item)
//! sit in a zone and have a rule. Rules are trees: `{ "all": [...] }`, `{ "any": [...] }`,
//! `{ "item": id, "count": n }`, `{ "event": "area/room/event" }`, a setting condition
//! `{ "setting", "op", "value" }`, or `{ "helper": id }`. `{ "all": [] }` is "always".
//!
//! A game has as many items as locations (like AP): every item's `quantity` copies go
//! in, and the locations left over are filled from the fill pool (filler and trap
//! items marked `pool`, which have no fixed copies), `trap_percentage` of them with
//! traps.
//!
//! Settings are the game's options. Logic can use them (an item's overrides change
//! its category, quantity or pool membership when settings match), and so can the
//! game's integration, on its own; Studio doesn't mind a setting nothing uses. `items.json` may be
//! missing (no items yet).
//!
//! `project.json`'s `areas` list sets the order areas show in. Ids are made from the
//! name when something is created and never change after (renaming only changes the
//! name), so files and later references to them stay put.

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

/// The project format this Studio writes. Bumped when the files change shape.
pub const FORMAT: u32 = 1;

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Project {
    pub format: u32,
    pub name: String,
    /// Area ids, in display order.
    pub areas: Vec<String>,
    /// Places a run can start from (and, in door runs, teleport to).
    #[serde(default)]
    pub spawns: Vec<Spawn>,
    /// The spawn a run starts at by default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<String>,
    /// What finishes the game.
    #[serde(default = "never")]
    pub goal: Rule,
    /// The next unused item / location number. Numbers are never handed out twice,
    /// even after the thing that had one is deleted, so the game's integration can
    /// rely on them.
    #[serde(default = "one")]
    pub next_item_code: u32,
    #[serde(default = "one")]
    pub next_location_code: u32,
}

fn one() -> u32 {
    1
}

fn never() -> Rule {
    serde_json::json!({ "any": [] })
}

/// A place a run can start from: a zone (`"area/room/zone"`).
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Spawn {
    pub id: String,
    pub name: String,
    pub zone: String,
}

/// A logic rule (see the module notes). Kept as JSON here: Studio's frontend edits
/// it, and the shape is checked on export.
pub type Rule = serde_json::Value;

fn always() -> Rule {
    serde_json::json!({ "all": [] })
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Zone {
    pub id: String,
    pub name: String,
}

/// A way between two zones of the same room. Never shuffled.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Connection {
    pub from: String,
    pub to: String,
    /// Only from `from` to `to` (a ledge you can't climb back up).
    #[serde(default)]
    pub one_way: bool,
    #[serde(default = "always")]
    pub rule: Rule,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Location {
    pub id: String,
    pub name: String,
    /// Its number, for the game's integration (0 = not given one yet).
    #[serde(default)]
    pub code: u32,
    pub zone: String,
    #[serde(default = "always")]
    pub rule: Rule,
    /// What's there in the unrandomized game (optional for now).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vanilla_item: Option<String>,
    /// The map spot it's pinned to (see `Room::spots`), if it's on the map.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spot: Option<String>,
    /// Changes by settings: `{ "when": [conditions], "exists"?, "rule"?, "rule_mode"?
    /// ("replace" or "add"), "type"? (entrances) }`, applied top to bottom.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub overrides: Vec<serde_json::Value>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EntranceType {
    /// Two-way, shuffled: re-paired with another normal entrance.
    Normal,
    /// Leads somewhere with no way back; shuffled among one-way entrances.
    OneWay,
    /// Never shuffled: always goes where it does in the game.
    Fixed,
}

/// A door (or any transition) out of a room, as seen from this side.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Entrance {
    pub id: String,
    pub name: String,
    pub zone: String,
    #[serde(rename = "type")]
    pub kind: EntranceType,
    /// What it takes to use it from this side.
    #[serde(default = "always")]
    pub rule: Rule,
    /// Its other side in the game ("area/room/entrance"): where a normal (or fixed
    /// two-way) entrance goes, and the way back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub partner: Option<String>,
    /// Where a one-way (or fixed one-way) entrance drops you ("area/room/zone").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lands: Option<String>,
    /// Where its pin is on the room's map, as fractions of the picture's width and
    /// height (0–1), if it's on the map.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pin: Option<[f64; 2]>,
    /// Changes by settings: `{ "when": [conditions], "exists"?, "rule"?, "rule_mode"?
    /// ("replace" or "add"), "type"? (entrances) }`, applied top to bottom.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub overrides: Vec<serde_json::Value>,
}

/// Something that happens in a room; once it's reachable, rules can count on it.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Event {
    pub id: String,
    pub name: String,
    pub zone: String,
    #[serde(default = "always")]
    pub rule: Rule,
    /// The map spot it's pinned to, if it's on the map.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spot: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub overrides: Vec<serde_json::Value>,
}

/// A place on a room's map holding one or more locations and events (a pin). `x`
/// and `y` are fractions of the picture's width and height (0–1).
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Spot {
    pub id: String,
    pub x: f64,
    pub y: f64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Room {
    pub id: String,
    pub name: String,
    /// Never empty: a room without any gets one, "main".
    #[serde(default)]
    pub zones: Vec<Zone>,
    #[serde(default)]
    pub connections: Vec<Connection>,
    #[serde(default)]
    pub locations: Vec<Location>,
    #[serde(default)]
    pub events: Vec<Event>,
    #[serde(default)]
    pub entrances: Vec<Entrance>,
    /// The room's picture, relative to the game folder (`maps/<area>/<room>.png`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub map: Option<String>,
    #[serde(default)]
    pub spots: Vec<Spot>,
}

#[cfg(test)]
impl Room {
    pub fn new(id: &str, name: &str) -> Room {
        Room {
            id: id.into(),
            name: name.into(),
            zones: vec![Zone { id: "main".into(), name: "Main".into() }],
            connections: vec![],
            locations: vec![],
            events: vec![],
            entrances: vec![],
            map: None,
            spots: vec![],
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Helper {
    pub id: String,
    pub name: String,
    #[serde(default = "always")]
    pub rule: Rule,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Helpers {
    #[serde(default)]
    pub helpers: Vec<Helper>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Area {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub rooms: Vec<Room>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Category {
    /// Can be needed to reach something.
    Progression,
    /// Helps, never needed.
    Useful,
    Filler,
    /// Does something bad to the player.
    Trap,
}

/// A number of copies: fixed, or worked out from a number setting's value: value +
/// `add`, or with `minus`, `add` − value (e.g. 120 − stars needed). Never below 0.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(untagged)]
pub enum Amount {
    Fixed(u32),
    Setting {
        setting: String,
        #[serde(default)]
        add: i64,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        minus: bool,
    },
}

/// One test on a setting. `op`: `is`/`is_not` (toggles: `value` true/false;
/// choices: a choice id) or `eq`, `ne`, `lt`, `le`, `gt`, `ge` (numbers).
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Cond {
    pub setting: String,
    pub op: String,
    pub value: serde_json::Value,
}

/// When every condition in `when` holds, the fields given here replace the item's.
/// Overrides apply top to bottom; for each field the last matching one wins.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Override {
    pub when: Vec<Cond>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<Category>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quantity: Option<Amount>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pool: Option<bool>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Item {
    pub id: String,
    pub name: String,
    /// Its number, for the game's integration (0 = not given one yet). Two items may
    /// share one (the same thing in the game, e.g. progression and extra stars).
    #[serde(default)]
    pub code: u32,
    pub category: Category,
    /// Copies of it in every seed (0 is fine: e.g. one an override turns on).
    pub quantity: Amount,
    /// Used to fill the locations the fixed items don't. Only counts while the item
    /// is filler or a trap; its quantity doesn't count while it's in the pool.
    #[serde(default)]
    pub pool: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub overrides: Vec<Override>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Items {
    #[serde(default)]
    pub items: Vec<Item>,
    /// The default for the game's "trap percentage" option: how many of the leftover
    /// locations get a trap from the pool instead of filler. Only offered to players
    /// when the pool has traps.
    #[serde(default)]
    pub trap_percentage: u32,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Choice {
    pub id: String,
    pub name: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum SettingKind {
    Toggle { default: bool },
    Choice { choices: Vec<Choice>, default: String },
    Number { min: i64, max: i64, default: i64 },
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Setting {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub help: String,
    #[serde(flatten)]
    pub kind: SettingKind,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Settings {
    #[serde(default)]
    pub settings: Vec<Setting>,
}

/// Everything the editor needs about an open game.
#[derive(Serialize, Clone, Debug)]
pub struct Game {
    pub path: String,
    pub project: Project,
    /// In `project.areas` order.
    pub areas: Vec<Area>,
    pub items: Items,
    pub settings: Settings,
    pub helpers: Helpers,
}

/// Ids name files, so only lowercase letters, digits and dashes.
pub fn check_id(id: &str) -> Result<(), String> {
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-') {
        return Err(format!("bad id {id:?}: use lowercase letters, digits and dashes"));
    }
    Ok(())
}

fn area_file(dir: &Path, id: &str) -> Result<PathBuf, String> {
    check_id(id)?;
    Ok(dir.join("areas").join(format!("{id}.json")))
}

/// Write JSON (pretty, trailing newline) through a temporary file, so a crash
/// mid-write can't leave a half-written file behind.
fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    let mut text = serde_json::to_string_pretty(value).map_err(|e| e.to_string())?;
    text.push('\n');
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, text).map_err(|e| format!("{}: {e}", tmp.display()))?;
    fs::rename(&tmp, path).map_err(|e| format!("{}: {e}", path.display()))
}

fn read_json<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<T, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
}

/// A folder name for a new game: the name without characters Windows won't take.
fn folder_name(name: &str) -> String {
    let cleaned: String =
        name.chars().map(|c| if c.is_control() || r#"<>:"/\|?*"#.contains(c) { ' ' } else { c }).collect();
    cleaned.split_whitespace().collect::<Vec<_>>().join(" ").trim_end_matches('.').to_string()
}

/// Make a new, empty game in its own folder inside `parent`.
pub fn create(parent: &Path, name: &str) -> Result<Game, String> {
    let name = name.trim();
    let folder = folder_name(name);
    if folder.is_empty() {
        return Err("give the game a name".into());
    }
    let dir = parent.join(&folder);
    if dir.exists() && fs::read_dir(&dir).map(|mut d| d.next().is_some()).unwrap_or(true) {
        return Err(format!("{} already exists and isn't empty", dir.display()));
    }
    let project = Project {
        format: FORMAT,
        name: name.to_string(),
        areas: Vec::new(),
        spawns: Vec::new(),
        start: None,
        goal: never(),
        next_item_code: 1,
        next_location_code: 1,
    };
    write_json(&dir.join("project.json"), &project)?;
    fs::create_dir_all(dir.join("areas")).map_err(|e| e.to_string())?;
    Ok(Game {
        path: dir.to_string_lossy().into_owned(),
        project,
        areas: Vec::new(),
        items: Items::default(),
        settings: Settings::default(),
        helpers: Helpers::default(),
    })
}

/// Read a game folder (the folder itself, or its `project.json`).
pub fn open(path: &Path) -> Result<Game, String> {
    let dir = if path.file_name().is_some_and(|f| f == "project.json") { path.parent().unwrap_or(path) } else { path };
    let project: Project = read_json(&dir.join("project.json"))?;
    if project.format > FORMAT {
        return Err(format!("this game was made by a newer Studio (format {}; this one reads up to {FORMAT})", project.format));
    }
    let mut areas = project.areas.iter().map(|id| read_json::<Area>(&area_file(dir, id)?)).collect::<Result<Vec<_>, _>>()?;
    for r in areas.iter_mut().flat_map(|a| a.rooms.iter_mut()) {
        if r.zones.is_empty() {
            r.zones.push(Zone { id: "main".into(), name: "Main".into() });
        }
    }
    let items_file = dir.join("items.json");
    let mut items: Items = if items_file.exists() { read_json(&items_file)? } else { Items::default() };
    let before = (project.next_item_code, project.next_location_code);
    let mut project = project;
    // Give numbers to things from before they had them (and save that).
    let top_item = items.items.iter().map(|i| i.code).max().unwrap_or(0);
    project.next_item_code = project.next_item_code.max(top_item + 1);
    if items.items.iter().any(|i| i.code == 0) {
        for it in items.items.iter_mut().filter(|i| i.code == 0) {
            it.code = project.next_item_code;
            project.next_item_code += 1;
        }
        write_json(&items_file, &items)?;
    }
    let top_loc = areas.iter().flat_map(|a| a.rooms.iter()).flat_map(|r| r.locations.iter()).map(|l| l.code).max().unwrap_or(0);
    project.next_location_code = project.next_location_code.max(top_loc + 1);
    for a in areas.iter_mut() {
        let mut changed = false;
        for l in a.rooms.iter_mut().flat_map(|r| r.locations.iter_mut()).filter(|l| l.code == 0) {
            l.code = project.next_location_code;
            project.next_location_code += 1;
            changed = true;
        }
        if changed {
            write_json(&area_file(dir, &a.id)?, a)?;
        }
    }
    if (project.next_item_code, project.next_location_code) != before {
        write_json(&dir.join("project.json"), &project)?;
    }
    let settings_file = dir.join("settings.json");
    let settings = if settings_file.exists() { read_json(&settings_file)? } else { Settings::default() };
    let helpers_file = dir.join("helpers.json");
    let helpers = if helpers_file.exists() { read_json(&helpers_file)? } else { Helpers::default() };
    Ok(Game { path: dir.to_string_lossy().into_owned(), project, areas, items, settings, helpers })
}

pub fn save_project(dir: &Path, project: &Project) -> Result<(), String> {
    for id in &project.areas {
        check_id(id)?;
    }
    for s in &project.spawns {
        check_id(&s.id)?;
    }
    // Never move the next numbers back (the editor's copy may be behind the file's).
    let mut project = project.clone();
    if let Ok(on_disk) = read_json::<Project>(&dir.join("project.json")) {
        project.next_item_code = project.next_item_code.max(on_disk.next_item_code);
        project.next_location_code = project.next_location_code.max(on_disk.next_location_code);
    }
    write_json(&dir.join("project.json"), &project)
}

/// Make sure project.json's next numbers are past `item` / `location`.
fn bump_codes(dir: &Path, item: u32, location: u32) -> Result<(), String> {
    let file = dir.join("project.json");
    let mut p: Project = read_json(&file)?;
    if p.next_item_code > item && p.next_location_code > location {
        return Ok(());
    }
    p.next_item_code = p.next_item_code.max(item + 1);
    p.next_location_code = p.next_location_code.max(location + 1);
    write_json(&file, &p)
}

pub fn save_area(dir: &Path, area: &Area) -> Result<(), String> {
    for r in &area.rooms {
        check_id(&r.id)?;
        let zones: Vec<&str> = r.zones.iter().map(|z| z.id.as_str()).collect();
        if zones.is_empty() {
            return Err(format!("{}: a room needs at least one zone", r.name));
        }
        let in_zone = |what: &str, name: &str, z: &str| {
            if zones.contains(&z) { Ok(()) } else { Err(format!("{}: {what} {name} is in a zone the room doesn't have ({z})", r.name)) }
        };
        for z in &r.zones {
            check_id(&z.id)?;
        }
        for c in &r.connections {
            in_zone("a connection", "", &c.from)?;
            in_zone("a connection", "", &c.to)?;
        }
        let mut ids = std::collections::HashSet::new();
        for l in &r.locations {
            check_id(&l.id)?;
            in_zone("location", &l.name, &l.zone)?;
            if !ids.insert(&l.id) {
                return Err(format!("{}: two locations have the id {:?}", r.name, l.id));
            }
        }
        let mut ids = std::collections::HashSet::new();
        for e in &r.entrances {
            check_id(&e.id)?;
            in_zone("entrance", &e.name, &e.zone)?;
            if !ids.insert(&e.id) {
                return Err(format!("{}: two entrances have the id {:?}", r.name, e.id));
            }
        }
        let mut ids = std::collections::HashSet::new();
        for e in &r.events {
            check_id(&e.id)?;
            in_zone("event", &e.name, &e.zone)?;
            if !ids.insert(&e.id) {
                return Err(format!("{}: two events have the id {:?}", r.name, e.id));
            }
        }
    }
    write_json(&area_file(dir, &area.id)?, area)?;
    let top = area.rooms.iter().flat_map(|r| r.locations.iter()).map(|l| l.code).max().unwrap_or(0);
    bump_codes(dir, 0, top)
}

pub fn save_helpers(dir: &Path, helpers: &Helpers) -> Result<(), String> {
    let mut ids = std::collections::HashSet::new();
    for h in &helpers.helpers {
        check_id(&h.id)?;
        if !ids.insert(&h.id) {
            return Err(format!("two helpers have the id {:?}", h.id));
        }
    }
    write_json(&dir.join("helpers.json"), helpers)
}

pub fn save_items(dir: &Path, items: &Items) -> Result<(), String> {
    let mut ids = std::collections::HashSet::new();
    for it in &items.items {
        check_id(&it.id)?;
        if !ids.insert(&it.id) {
            return Err(format!("two items have the id {:?}", it.id));
        }
    }
    if items.trap_percentage > 100 {
        return Err("the trap percentage can't be over 100".into());
    }
    write_json(&dir.join("items.json"), items)?;
    bump_codes(dir, items.items.iter().map(|i| i.code).max().unwrap_or(0), 0)
}

pub fn save_settings(dir: &Path, settings: &Settings) -> Result<(), String> {
    let mut ids = std::collections::HashSet::new();
    for s in &settings.settings {
        check_id(&s.id)?;
        if !ids.insert(&s.id) {
            return Err(format!("two settings have the id {:?}", s.id));
        }
        match &s.kind {
            SettingKind::Toggle { .. } => {}
            SettingKind::Choice { choices, default } => {
                for c in choices {
                    check_id(&c.id)?;
                }
                if !choices.is_empty() && !choices.iter().any(|c| &c.id == default) {
                    return Err(format!("{}: the default isn't one of its choices", s.name));
                }
            }
            SettingKind::Number { min, max, default } => {
                if min > max || default < min || default > max {
                    return Err(format!("{}: needs min ≤ default ≤ max", s.name));
                }
            }
        }
    }
    write_json(&dir.join("settings.json"), settings)
}

/// Copy a picture into the game folder as a room's map; returns its path relative
/// to the game folder (what goes in `Room::map`).
pub fn set_room_map(dir: &Path, area: &str, room: &str, source: &Path) -> Result<String, String> {
    check_id(area)?;
    check_id(room)?;
    let ext = source.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).unwrap_or_default();
    if !["png", "jpg", "jpeg", "webp", "gif", "bmp"].contains(&ext.as_str()) {
        return Err(format!("{}: not a picture Studio can show (png, jpg, webp, gif, bmp)", source.display()));
    }
    let rel = format!("maps/{area}/{room}.{ext}");
    let dest = dir.join(&rel);
    fs::create_dir_all(dest.parent().unwrap()).map_err(|e| e.to_string())?;
    // Drop an older picture of this room with another extension.
    for old in ["png", "jpg", "jpeg", "webp", "gif", "bmp"] {
        if old != ext {
            let _ = fs::remove_file(dir.join(format!("maps/{area}/{room}.{old}")));
        }
    }
    fs::copy(source, &dest).map_err(|e| format!("{}: {e}", source.display()))?;
    Ok(rel)
}

/// A picture in the game folder as a data URL, for showing it.
pub fn read_image(dir: &Path, rel: &str) -> Result<String, String> {
    use base64::Engine;
    if rel.contains("..") || Path::new(rel).is_absolute() {
        return Err(format!("bad picture path {rel:?}"));
    }
    let bytes = fs::read(dir.join(rel)).map_err(|e| format!("{rel}: {e}"))?;
    let mime = match Path::new(rel).extension().and_then(|e| e.to_str()).unwrap_or("") {
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "bmp" => "image/bmp",
        _ => "image/png",
    };
    Ok(format!("data:{mime};base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes)))
}

/// Remove an area's file (the caller takes it out of `project.json` too).
pub fn delete_area(dir: &Path, id: &str) -> Result<(), String> {
    let f = area_file(dir, id)?;
    match fs::remove_file(&f) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("{}: {e}", f.display())),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn create_save_open() {
        let tmp = std::env::temp_dir().join(format!("studio-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let g = create(&tmp, "Super Mario Galaxy: Test?").unwrap();
        assert!(g.path.ends_with("Super Mario Galaxy Test"));
        let dir = PathBuf::from(&g.path);
        let mut room = Room::new("start", "Start Planet");
        room.zones.push(Zone { id: "north".into(), name: "North".into() });
        room.connections.push(Connection { from: "north".into(), to: "main".into(), one_way: true, rule: always() });
        room.locations.push(Location {
            id: "tree".into(),
            name: "Behind the tree".into(),
            code: 0,
            zone: "north".into(),
            rule: serde_json::json!({ "all": [{ "helper": "can-cut" }] }),
            vanilla_item: None,
            spot: None,
            overrides: vec![],
        });
        room.events.push(Event { id: "parcel".into(), name: "Parcel delivered".into(), zone: "main".into(), rule: always(), spot: None, overrides: vec![] });
        room.entrances.push(Entrance {
            id: "ledge".into(),
            name: "Ledge".into(),
            zone: "north".into(),
            kind: EntranceType::OneWay,
            rule: always(),
            partner: None,
            lands: Some("gateway/start/main".into()),
            pin: Some([0.25, 0.5]),
            overrides: vec![serde_json::json!({ "when": [{ "setting": "x", "op": "is", "value": true }], "type": "normal" })],
        });
        let area = Area { id: "gateway".into(), name: "Gateway Galaxy".into(), rooms: vec![room] };
        save_area(&dir, &area).unwrap();
        save_project(&dir, &Project { areas: vec!["gateway".into()], ..g.project.clone() }).unwrap();
        let back = open(&dir).unwrap();
        // Numbers handed out on open, and never going back.
        assert_eq!(back.areas[0].rooms[0].locations[0].code, 1);
        assert_eq!(back.project.next_location_code, 2);
        save_project(&dir, &Project { next_location_code: 1, ..back.project.clone() }).unwrap();
        assert_eq!(read_json::<Project>(&dir.join("project.json")).unwrap().next_location_code, 2);
        assert_eq!(back.project.name, "Super Mario Galaxy: Test?");
        assert_eq!(back.areas[0].rooms[0].name, "Start Planet");
        assert!(back.areas[0].rooms[0].connections[0].one_way);
        assert_eq!(back.areas[0].rooms[0].entrances[0].kind, EntranceType::OneWay);
        assert_eq!(back.areas[0].rooms[0].entrances[0].pin, Some([0.25, 0.5]));
        let pic = tmp.join("pic.PNG");
        fs::write(&pic, [137u8, 80, 78, 71]).unwrap();
        let rel = set_room_map(&dir, "gateway", "start", &pic).unwrap();
        assert_eq!(rel, "maps/gateway/start.png");
        assert!(read_image(&dir, &rel).unwrap().starts_with("data:image/png;base64,iVBO"));
        assert!(read_image(&dir, "../x.png").is_err());
        let text = fs::read_to_string(dir.join("areas/gateway.json")).unwrap();
        assert!(text.contains("\"type\": \"one_way\""), "{text}");
        assert_eq!(back.areas[0].rooms[0].locations[0].rule["all"][0]["helper"], "can-cut");
        let mut bad = area.clone();
        bad.rooms[0].locations[0].zone = "nowhere".into();
        assert!(save_area(&dir, &bad).is_err());
        save_helpers(&dir, &Helpers { helpers: vec![Helper { id: "can-cut".into(), name: "Can Cut".into(), rule: always() }] }).unwrap();
        assert_eq!(open(&dir).unwrap().helpers.helpers[0].name, "Can Cut");
        // Rooms from before zones get "main".
        fs::write(dir.join("areas/gateway.json"), r#"{"id":"gateway","name":"G","rooms":[{"id":"a","name":"A"}]}"#).unwrap();
        assert_eq!(open(&dir).unwrap().areas[0].rooms[0].zones[0].id, "main");
        assert!(create(&tmp, "Super Mario Galaxy: Test?").is_err());
        assert!(save_area(&dir, &Area { id: "../x".into(), name: String::new(), rooms: vec![] }).is_err());
        let items = Items {
            items: vec![
                Item {
                    id: "star".into(),
                    name: "Power Star".into(),
                    code: 0,
                    category: Category::Progression,
                    quantity: Amount::Fixed(120),
                    pool: false,
                    overrides: vec![Override {
                        when: vec![Cond { setting: "goal".into(), op: "is".into(), value: "bowser".into() }],
                        category: None,
                        quantity: Some(Amount::Setting { setting: "stars-needed".into(), add: 120, minus: true }),
                        pool: None,
                    }],
                },
                Item {
                    id: "coins".into(),
                    name: "Coins".into(),
                    code: 0,
                    category: Category::Filler,
                    quantity: Amount::Fixed(0),
                    pool: true,
                    overrides: vec![],
                },
            ],
            trap_percentage: 10,
        };
        save_items(&dir, &items).unwrap();
        let back = open(&dir).unwrap();
        assert_eq!(back.items.items[0].category, Category::Progression);
        assert_eq!(back.items.trap_percentage, 10);
        assert_eq!(back.items.items[0].overrides[0].quantity, Some(Amount::Setting { setting: "stars-needed".into(), add: 120, minus: true }));
        let mut bad = items.clone();
        bad.items[1].id = "star".into();
        assert!(save_items(&dir, &bad).is_err());
        let settings = Settings {
            settings: vec![
                Setting {
                    id: "goal".into(),
                    name: "Goal".into(),
                    help: String::new(),
                    kind: SettingKind::Choice {
                        choices: vec![Choice { id: "bowser".into(), name: "Bowser".into() }],
                        default: "bowser".into(),
                    },
                },
                Setting { id: "stars-needed".into(), name: "Stars needed".into(), help: String::new(), kind: SettingKind::Number { min: 0, max: 120, default: 60 } },
            ],
        };
        save_settings(&dir, &settings).unwrap();
        let text = fs::read_to_string(dir.join("settings.json")).unwrap();
        assert!(text.contains("\"type\": \"choice\""), "{text}");
        assert_eq!(open(&dir).unwrap().settings.settings.len(), 2);
        let mut bad = settings.clone();
        bad.settings[1].kind = SettingKind::Number { min: 0, max: 10, default: 60 };
        assert!(save_settings(&dir, &bad).is_err());
        delete_area(&dir, "gateway").unwrap();
        let _ = fs::remove_dir_all(&tmp);
    }
}
