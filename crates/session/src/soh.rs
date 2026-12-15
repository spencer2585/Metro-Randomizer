//! Ship of Harkinian (OoT) at play time, through its Sail remote.
//!
//! Unlike the emulated games there's no memory to read: SoH runs as its own
//! program and tells us what happens through Sail hooks (see `sail.rs`). The
//! run's SoH folder (its working directory, so its config, saves and seed file live
//! in the run) is also on disk, so the save files themselves can be read.
//!
//! * **Checks:** a location is collected when SoH sets its collection flag
//!   (`soh_tables.json`, matched like SoH's own `GetRandomizerCheckFromFlag`).
//!   Live from the OnFlagSet / OnSceneFlagSet hooks; when a save is loaded we also
//!   read its flags from the save file, which catches anything done while the app
//!   wasn't listening.
//! * **Items from other games:** `give_item randomizer <id>`. SoH skips it silently
//!   when Link can't take an item right now (mid-jump, climbing, in a cutscene, ...),
//!   so an item counts as delivered only when the OnItemReceive hook follows; otherwise
//!   it's sent again.
//! * **Received count:** kept in the save, in randomizerInf word 34 (16 flags that
//!   belong to Master Quest pots, which never exist in our runs). Written with Sail's
//!   SetFlag/UnsetFlag right after each delivery, read from the save file on load.
//!   Loading an older save brings back the older count, so the rest is sent again,
//!   like the emulated games.
//! * **Goal:** beating Ganon ends in the Chamber of the Sages (scene 68) straight
//!   from his arena (scene 79).
//! * **Door runs:** doors between OoT places are SoH's own entrance overrides; the Metro
//!   build reports every entrance Link takes (`MetroEntrance`) and where he arrives
//!   (`MetroArrived`), so they're logged like any door and the run map follows Link.
//!   Doors into other games are `MetroDoor` (SoH freezes; we warp Link back later).
//! * **Picking up:** SoH can keep running between sessions. On every (re)connect we ask
//!   `metro_status` what's loaded instead of waiting for a load.

use crate::sail::{Hook, Sail};
use crate::{Adapter, DoorEnd, ExternalState, Incoming, Memory, MoveKind, Side, Transition, Whereabouts};
use std::collections::VecDeque;
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// randomizerInf word that holds the received-item count.
pub const COUNTER_WORD: i32 = 34;

/// SoH's FlagType numbers (include/z64player.h, starts with FLAG_NONE = 0), read
/// from soh_tables.json so they can't drift from the SoH version.
#[derive(Clone, Copy)]
struct FlagTypes {
    treasure: i64,
    collectible: i64,
    event_chk_inf: i64,
    item_get_inf: i64,
    inf_table: i64,
    randomizer_inf: i64,
    gs_token: i64,
}

impl FlagTypes {
    fn from(map: &HashMap<String, i64>) -> Result<FlagTypes, String> {
        let get = |k: &str| map.get(k).copied().ok_or_else(|| format!("soh_tables.json: no {k} (re-run export_soh_tables.py)"));
        Ok(FlagTypes {
            treasure: get("FLAG_SCENE_TREASURE")?,
            collectible: get("FLAG_SCENE_COLLECTIBLE")?,
            event_chk_inf: get("FLAG_EVENT_CHECK_INF")?,
            item_get_inf: get("FLAG_ITEM_GET_INF")?,
            inf_table: get("FLAG_INF_TABLE")?,
            randomizer_inf: get("FLAG_RANDOMIZER_INF")?,
            gs_token: get("FLAG_GS_TOKEN")?,
        })
    }
}

const SCENE_CHAMBER_OF_THE_SAGES: i64 = 68;
const SCENE_GANON_BOSS: i64 = 79;

/// How long to wait for SoH to hand an item to Link before sending it again.
const RESEND_AFTER: Duration = Duration::from_secs(4);
/// A check found this close before an item arrives makes that arrival ambiguous
/// (it may be the chest's item, not ours).
const LOCAL_CHECK_WINDOW: Duration = Duration::from_millis(2500);

#[derive(Deserialize)]
struct Tables {
    soh_version: String,
    items: HashMap<String, u32>,
    locations: HashMap<String, TableLocation>,
    #[serde(default)]
    flag_types: HashMap<String, i64>,
}

#[derive(Deserialize)]
struct TableLocation {
    #[serde(default)]
    quest: String,
    #[serde(default)]
    check: Option<Check>,
}

#[derive(Deserialize, Clone)]
struct Check {
    #[serde(rename = "type")]
    kind: String,
    scene: i64,
    flag: i64,
    #[serde(default)]
    params: Option<i64>,
}

/// Where a check's flag lives.
#[derive(Clone)]
enum FlagRef {
    /// eventChkInf / itemGetInf / infTable / randomizerInf bit
    Inf { array: &'static str, kind: i64, flag: i64 },
    Chest { scene: i64, flag: i64 },
    Collect { scene: i64, flag: i64 },
    /// gsFlags byte `scene`, bit mask `flag`; the live hook gives the actor params
    Skull { scene: i64, flag: i64, params: Option<i64> },
}

/// What we know about the save SoH has loaded.
#[derive(Clone, Debug, PartialEq)]
enum SaveState {
    /// Title screen / file select / not connected.
    None,
    /// A save is loaded but we didn't see it load (the app started while SoH was in game).
    Unknown,
    /// Loaded, and it's this run's seed. `ready` once gameplay has started.
    Ours { file: i64, ready: bool },
    /// Loaded, but made with another seed (or not a randomizer save).
    Foreign { file: i64, why: String },
}

struct Pending {
    index: usize,
    sent: Instant,
    /// OnItemReceive arrivals to skip (they belong to a check found meanwhile).
    skip: u32,
    /// Link got it; `deliver` reports it and counts it in the save.
    arrived: bool,
}

pub struct Soh {
    sail: Arc<Sail>,
    ft: FlagTypes,
    home: PathBuf,
    seed_tag: String,
    soh_version: String,
    item_ids: HashMap<String, u32>,
    flags: HashMap<String, FlagRef>,
    by_inf: HashMap<(i64, i64), String>,
    by_scene: HashMap<(i64, i64, i64), String>,
    by_skull_params: HashMap<i64, String>,
    save: SaveState,
    checked: HashSet<String>,
    received: Option<usize>,
    pending: Option<Pending>,
    last_local_check: Option<Instant>,
    last_scene: i64,
    goal: bool,
    warning: Option<String>,
    /// Frozen while another game is on screen; `pause_sent` is what SoH was last told.
    paused: bool,
    pause_sent: Option<bool>,
    // ---- door runs ----
    /// OoT's doors (doors.json order), then its one-ways: name, entrance in, entrance out
    /// (-1 for a one-way).
    doors: Vec<(String, i64, i64)>,
    /// Entrance number -> (door, side).
    by_entrance: HashMap<i64, (usize, Side)>,
    /// Entrances leading into another game (sent with `metro_doors` on every connect).
    foreign: Vec<i64>,
    foreign_sent: bool,
    /// Doors into other games Link took, waiting for the session.
    left_by: VecDeque<(usize, Side)>,
    /// Where to warp Link once a save of this run is playing (arrival from another game).
    warp: Option<i64>,
    /// `metro_status` sent since SoH (re)connected.
    status_sent: bool,
    /// Doors between OoT places Link took (SoH already sent him on), for the session to log.
    internal: VecDeque<(usize, Side)>,
    /// The session is about to point an internal door's transition somewhere: nothing to do.
    skip_redirect: bool,
    // ---- run map ----
    /// Each door's rooms (outside, inside).
    door_rooms: Vec<(String, String)>,
    /// Scene -> room, for scenes that are one room.
    scene_rooms: HashMap<i64, String>,
    jump_entrances: HashSet<i64>,
    /// Where the transition under way leads (an entrance number), if known.
    incoming: Option<i64>,
    place: Option<String>,
    hint: Option<MoveKind>,
    /// Link is in another game (or on his way back): SoH's own scene changes meanwhile
    /// (the hidden vanilla transition of the door he left by, loading the file) aren't
    /// where he is. Ends when the warp back lands.
    away: bool,
    /// The warp back has been sent: the next arrival is it.
    warp_landing: bool,
    /// SoH's answer to the last `metro_save`.
    saved: Option<bool>,
}

#[derive(Deserialize)]
struct DoorsFile {
    doors: Vec<DoorEntry>,
    /// Warp songs and owl drops: listed after the doors, one-way (no way out).
    #[serde(default)]
    oneways: Vec<OneWayEntry>,
    #[serde(default)]
    places: DoorPlaces,
}

#[derive(Deserialize)]
struct OneWayEntry {
    name: String,
    soh: i64,
}

#[derive(Deserialize, Default)]
struct DoorPlaces {
    #[serde(default)]
    scenes: HashMap<String, String>,
    #[serde(default)]
    jump_entrances: Vec<i64>,
}

#[derive(Deserialize)]
struct DoorEntry {
    name: String,
    soh: DoorNumbers,
    #[serde(default)]
    outside_place: String,
    #[serde(default)]
    inside_place: String,
}

#[derive(Deserialize)]
struct DoorNumbers {
    outside: i64,
    inside: i64,
}

impl Soh {
    /// `module_dir` holds soh_tables.json, `logic` is the preset's logic.json text
    /// (which locations are ours), `home` the run's SoH folder.
    /// With `doors_json` (door runs), OoT's doors from the preset's doors.json.
    pub fn new(
        sail: Arc<Sail>,
        module_dir: &Path,
        logic: &str,
        home: &Path,
        seed_tag: &str,
        doors_json: Option<&str>,
    ) -> Result<Soh, String> {
        let text = std::fs::read_to_string(module_dir.join("soh_tables.json")).map_err(|e| format!("soh_tables.json: {e}"))?;
        let tables: Tables = serde_json::from_str(&text).map_err(|e| format!("soh_tables.json: {e}"))?;
        let logic: serde_json::Value = serde_json::from_str(logic).map_err(|e| format!("logic.json: {e}"))?;
        let ours: Vec<String> = logic["locations"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter(|l| !l["id"].is_null())
                    .filter_map(|l| l["name"].as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();

        let ft = FlagTypes::from(&tables.flag_types)?;
        let mut s = Soh {
            sail,
            ft,
            home: home.to_path_buf(),
            seed_tag: seed_tag.to_string(),
            soh_version: tables.soh_version.clone(),
            item_ids: tables.items.clone(),
            flags: HashMap::new(),
            by_inf: HashMap::new(),
            by_scene: HashMap::new(),
            by_skull_params: HashMap::new(),
            save: SaveState::None,
            checked: HashSet::new(),
            received: None,
            pending: None,
            last_local_check: None,
            last_scene: -1,
            goal: false,
            warning: None,
            paused: false,
            pause_sent: None,
            doors: Vec::new(),
            by_entrance: HashMap::new(),
            foreign: Vec::new(),
            foreign_sent: false,
            left_by: VecDeque::new(),
            warp: None,
            status_sent: false,
            saved: None,
            internal: VecDeque::new(),
            skip_redirect: false,
            door_rooms: Vec::new(),
            scene_rooms: HashMap::new(),
            jump_entrances: HashSet::new(),
            incoming: None,
            place: None,
            hint: None,
            away: false,
            warp_landing: false,
        };
        if let Some(text) = doors_json {
            let file: DoorsFile = serde_json::from_str(text).map_err(|e| format!("doors.json: {e}"))?;
            for (i, d) in file.doors.into_iter().enumerate() {
                s.by_entrance.insert(d.soh.outside, (i, Side::Outside));
                s.by_entrance.insert(d.soh.inside, (i, Side::Inside));
                s.doors.push((d.name, d.soh.outside, d.soh.inside));
                s.door_rooms.push((d.outside_place, d.inside_place));
            }
            // One-ways come after the doors: their only side is "outside" (taking them).
            for o in file.oneways {
                s.by_entrance.insert(o.soh, (s.doors.len(), Side::Outside));
                s.doors.push((o.name, o.soh, -1));
                s.door_rooms.push((String::new(), String::new()));
            }
            s.scene_rooms = file.places.scenes.into_iter().filter_map(|(k, v)| Some((k.parse().ok()?, v))).collect();
            s.jump_entrances = file.places.jump_entrances.into_iter().collect();
        }
        for name in ours {
            let loc = tables.locations.get(&name).ok_or_else(|| format!("SoH has no location {name:?}"))?;
            if loc.quest == "mq" {
                continue;
            }
            let c = loc.check.clone().ok_or_else(|| format!("{name}: no collection flag"))?;
            let r = match c.kind.as_str() {
                "EVENT_CHK_INF" => FlagRef::Inf { array: "eventChkInf", kind: ft.event_chk_inf, flag: c.flag },
                "ITEM_GET_INF" => FlagRef::Inf { array: "itemGetInf", kind: ft.item_get_inf, flag: c.flag },
                "INF_TABLE" => FlagRef::Inf { array: "infTable", kind: ft.inf_table, flag: c.flag },
                "RANDOMIZER_INF" => FlagRef::Inf { array: "randomizerInf", kind: ft.randomizer_inf, flag: c.flag },
                "CHEST" => FlagRef::Chest { scene: c.scene, flag: c.flag },
                "COLLECTABLE" => FlagRef::Collect { scene: c.scene, flag: c.flag },
                "GOLD_SKULLTULA" => FlagRef::Skull { scene: c.scene, flag: c.flag, params: c.params },
                other => return Err(format!("{name}: unknown check type {other}")),
            };
            match &r {
                FlagRef::Inf { kind, flag, .. } => {
                    s.by_inf.insert((*kind, *flag), name.clone());
                }
                FlagRef::Chest { scene, flag } => {
                    s.by_scene.insert((*scene, ft.treasure, *flag), name.clone());
                }
                FlagRef::Collect { scene, flag } => {
                    s.by_scene.insert((*scene, ft.collectible, *flag), name.clone());
                }
                FlagRef::Skull { scene, flag, params } => {
                    s.by_scene.insert((*scene, ft.gs_token, *flag), name.clone());
                    if let Some(p) = params {
                        s.by_skull_params.insert(*p, name.clone());
                    }
                }
            }
            s.flags.insert(name, r);
        }
        Ok(s)
    }

    fn found(&mut self, name: Option<String>) {
        if let Some(n) = name {
            self.last_local_check = Some(Instant::now());
            if let Some(p) = self.pending.as_mut() {
                p.skip += 1;
            }
            if matches!(self.save, SaveState::Ours { .. } | SaveState::Unknown) {
                self.checked.insert(n);
            }
        }
    }

    /// Take in everything SoH has said since last time.
    fn pump(&mut self) {
        self.skip_redirect = false;
        for h in self.sail.drain() {
            match h {
                Hook::Connected => {
                    self.pause_sent = None;
                    self.foreign_sent = false;
                    self.status_sent = false;
                }
                Hook::MetroStatus { loaded, file, seed, counter, scene, entrance } => {
                    self.status(loaded, file, &seed, counter);
                    if !self.away {
                        self.hint = Some(MoveKind::Jump);
                        self.place = if loaded { self.room(entrance, scene) } else { None };
                    }
                }
                Hook::MetroEntrance { entrance, target } => {
                    if let Some(&end) = self.by_entrance.get(&entrance) {
                        if !self.foreign.contains(&entrance) {
                            self.internal.push_back(end);
                        }
                    }
                    self.incoming = Some(target);
                    let jump = self.jump_entrances.contains(&entrance) || self.jump_entrances.contains(&target);
                    self.hint = Some(if jump { MoveKind::Jump } else { MoveKind::Fixed });
                }
                Hook::MetroArrived { scene, entrance } => {
                    // Grottos all share a scene and arrive through a generic entrance: the
                    // entrance SoH was sent to (0x700 + grotto) tells them apart.
                    let incoming = self.incoming.take();
                    if self.away {
                        // Only the warp's own arrival (a late hook from before it, like the
                        // file's spawn, doesn't count; grottos arrive through a generic entrance).
                        let warp = incoming.filter(|&e| self.warp_landing && (e == entrance || e >= 0x700));
                        if warp.is_none() {
                            self.incoming = incoming;
                            continue;
                        }
                        self.warp_landing = false;
                        self.away = false;
                    }
                    self.place = incoming
                        .and_then(|e| self.door_room(e))
                        .or_else(|| self.room(entrance, scene));
                }
                Hook::MetroSaved { ok } => self.saved = Some(ok),
                Hook::MetroDoor { entrance } => {
                    if let Some(&end) = self.by_entrance.get(&entrance) {
                        // SoH froze itself once the (hidden) transition is done.
                        self.paused = true;
                        self.pause_sent = Some(true);
                        self.left_by.push_back(end);
                        self.away = true;
                        self.warp_landing = false;
                        self.place = None;
                    }
                }
                Hook::Disconnected => {
                    self.pause_sent = None;
                    self.save = SaveState::None;
                    self.received = None;
                    self.pending = None;
                }
                Hook::LoadGame { file } => {
                    self.loaded(file);
                    self.hint = Some(MoveKind::Jump);
                    self.place = None;
                }
                Hook::ExitGame { .. } => {
                    self.save = SaveState::None;
                    self.received = None;
                    self.pending = None;
                }
                Hook::TransitionEnd { scene } => {
                    match &mut self.save {
                        SaveState::Ours { ready, .. } => *ready = true,
                        SaveState::None => self.save = SaveState::Unknown,
                        _ => {}
                    }
                    if scene == SCENE_CHAMBER_OF_THE_SAGES && self.last_scene == SCENE_GANON_BOSS && self.is_ours() {
                        self.goal = true;
                    }
                    self.last_scene = scene;
                }
                Hook::FlagSet { kind, flag } => {
                    if self.save == SaveState::None {
                        self.save = SaveState::Unknown;
                    }
                    let name = if kind == self.ft.gs_token {
                        self.by_skull_params.get(&flag).cloned()
                    } else {
                        self.by_inf.get(&(kind, flag)).cloned()
                    };
                    self.found(name);
                }
                Hook::SceneFlagSet { scene, kind, flag } => {
                    if self.save == SaveState::None {
                        self.save = SaveState::Unknown;
                    }
                    let name = self.by_scene.get(&(scene, kind, flag)).cloned();
                    self.found(name);
                }
                Hook::ItemReceive { .. } => {
                    if let Some(p) = self.pending.as_mut() {
                        if p.skip > 0 {
                            p.skip -= 1;
                        } else {
                            p.arrived = true;
                        }
                    }
                }
            }
        }
    }

    /// Bring SoH up to date: the door list after (re)connecting, a waiting arrival once
    /// a save of the run is playing, and whether it's frozen.
    fn sync(&mut self) {
        // SoH may already be in game when it (re)connects (play stopped and started again
        // while it kept running): ask what's loaded instead of waiting for a load.
        if self.sail.connected() && !self.status_sent && self.sail.command("metro_status").is_some() {
            self.status_sent = true;
        }
        if self.sail.connected() && !self.foreign_sent && !self.foreign.is_empty() {
            let list: Vec<String> = self.foreign.iter().map(|e| e.to_string()).collect();
            if self.sail.command(&format!("metro_doors {}", list.join(" "))).is_some() {
                self.foreign_sent = true;
            }
        }
        if let Some(entrance) = self.warp {
            if self.ready() && self.sail.command(&format!("metro_warp {entrance}")).is_some() {
                self.incoming = Some(entrance);
                self.warp_landing = true;
                // metro_warp also resumes the game.
                self.warp = None;
                self.paused = false;
                self.pause_sent = Some(false);
            }
        }
        self.sync_pause();
    }

    /// Tell SoH whether it's frozen, if it doesn't know yet (also after it reconnects).
    fn sync_pause(&mut self) {
        if self.sail.connected() && self.pause_sent != Some(self.paused) {
            let cmd = format!("metro_pause {}", self.paused as u8);
            if self.sail.command(&cmd).is_some() {
                self.pause_sent = Some(self.paused);
            }
        }
    }

    /// Warp Link to an entrance once a save of the run is playing. Wherever SoH is now
    /// (the file select, or frozen where the door Link left by went), the map should
    /// only hear about where the warp lands.
    fn send_to(&mut self, entrance: i64) {
        self.warp = Some(entrance);
        self.away = true;
        self.warp_landing = false;
        self.place = None;
        self.hint = None;
        self.sync();
    }

    /// The room an entrance number lands in, if it's one of the doors.
    fn door_room(&self, entrance: i64) -> Option<String> {
        let &(i, side) = self.by_entrance.get(&entrance)?;
        let (outside, inside) = self.door_rooms.get(i)?;
        let r = if side == Side::Outside { inside } else { outside };
        (!r.is_empty()).then(|| r.clone())
    }

    fn room(&self, entrance: i64, scene: i64) -> Option<String> {
        self.door_room(entrance).or_else(|| self.scene_rooms.get(&scene).cloned())
    }

    fn is_ours(&self) -> bool {
        matches!(self.save, SaveState::Ours { .. })
    }

    /// A save was loaded: read it from disk to see whose it is, what's been found
    /// and how many items it has received.
    fn loaded(&mut self, file: i64) {
        self.pending = None;
        self.warning = None;
        let path = self.home.join("Save").join(format!("file{}.sav", file + 1));
        let save = match std::fs::read_to_string(&path) {
            Ok(text) => match serde_json::from_str::<serde_json::Value>(&text) {
                Ok(v) => v,
                Err(e) => {
                    self.warning = Some(format!("couldn't read save {}: {e}", path.display()));
                    self.save = SaveState::Unknown;
                    self.received = None;
                    return;
                }
            },
            Err(_) => {
                // A brand new file that hasn't been written yet: it was made from our seed file.
                self.save = SaveState::Ours { file, ready: false };
                self.received = Some(0);
                return;
            }
        };
        let sections = &save["sections"];
        let rando = &sections["randomizer"]["data"];
        let tag = rando["inputSeed"].as_str().unwrap_or("");
        if tag != self.seed_tag {
            let why = if rando.is_null() {
                "it isn't a randomizer save".to_string()
            } else {
                format!("it was made with seed {tag:?}, not this run's")
            };
            self.save = SaveState::Foreign { file, why };
            self.received = None;
            return;
        }
        let version = sections["sohStats"]["data"]["buildVersion"].as_str().unwrap_or("");
        if !version.is_empty() && version != self.soh_version {
            self.warning = Some(format!("this save was made by SoH {version}; the run expects {}", self.soh_version));
        }
        let base = &sections["base"]["data"];
        let found: Vec<String> =
            self.flags.iter().filter(|(_, r)| flag_in_save(base, r)).map(|(n, _)| n.clone()).collect();
        self.checked.extend(found);
        let word = base["randomizerInf"][COUNTER_WORD as usize].as_u64().unwrap_or(0) as usize;
        self.received = Some(word);
        self.save = SaveState::Ours { file, ready: false };
    }

    /// SoH's answer to `metro_status`. Its memory is newer than the save file (anything
    /// since the last save), so the received count comes from it; found checks are read
    /// from the save file as on a load, and the live hooks cover the rest.
    fn status(&mut self, loaded: bool, file: i64, seed: &str, counter: i64) {
        if !loaded {
            self.save = SaveState::None;
            self.received = None;
            self.pending = None;
            return;
        }
        if seed != self.seed_tag {
            let why = if seed.is_empty() {
                "it isn't a randomizer save".to_string()
            } else {
                format!("it was made with seed {seed:?}, not this run's")
            };
            self.save = SaveState::Foreign { file, why };
            self.received = None;
            self.pending = None;
            return;
        }
        if matches!(self.save, SaveState::Ours { file: f, ready: true } if f == file) {
            return; // already following it
        }
        self.loaded(file);
        self.save = SaveState::Ours { file, ready: true };
        self.received = Some(counter.max(0) as usize);
    }

    /// The item in flight reached Link: count it in the save.
    fn confirm(&mut self) {
        let Some(p) = self.pending.take() else { return };
        let old = self.received.unwrap_or(0);
        let new = p.index + 1;
        for bit in 0..16 {
            let (was, now) = ((old >> bit) & 1, (new >> bit) & 1);
            if was != now {
                let name = if now == 1 { "SetFlag" } else { "UnsetFlag" };
                self.sail.effect(name, &[self.ft.randomizer_inf as i32, COUNTER_WORD * 16 + bit]);
            }
        }
        self.received = Some(new);
    }

    fn ready(&self) -> bool {
        matches!(self.save, SaveState::Ours { ready: true, .. }) && self.sail.connected()
    }
}

impl Drop for Soh {
    fn drop(&mut self) {
        crate::sail::shutdown(&self.sail);
    }
}

/// Is this check's flag set in a save file's "base" section?
fn flag_in_save(base: &serde_json::Value, r: &FlagRef) -> bool {
    let word = |array: &str, i: i64| base[array][i as usize].as_u64().unwrap_or(0);
    match r {
        FlagRef::Inf { array, flag, .. } => word(array, flag >> 4) >> (flag & 15) & 1 == 1,
        FlagRef::Chest { scene, flag } => {
            base["sceneFlags"][*scene as usize]["chest"].as_u64().unwrap_or(0) >> flag & 1 == 1
        }
        FlagRef::Collect { scene, flag } => {
            *flag < 32 && base["sceneFlags"][*scene as usize]["collect"].as_u64().unwrap_or(0) >> flag & 1 == 1
        }
        FlagRef::Skull { scene, flag, .. } => {
            let byte = word("gsFlags", scene >> 2) >> ((scene & 3) * 8) & 0xFF;
            byte as i64 & flag != 0
        }
    }
}

impl Adapter for Soh {
    fn checked(&mut self, _mem: &mut dyn Memory) -> Option<Vec<String>> {
        self.pump();
        if self.is_ours() || self.save == SaveState::Unknown {
            Some(self.checked.iter().cloned().collect())
        } else {
            None
        }
    }

    fn goal(&mut self, _mem: &mut dyn Memory) -> Option<bool> {
        self.pump();
        Some(self.goal)
    }

    fn received(&mut self, _mem: &mut dyn Memory) -> Option<usize> {
        self.pump();
        if self.ready() {
            self.received
        } else {
            None
        }
    }

    fn deliver(&mut self, _mem: &mut dyn Memory, index: usize, item: &Incoming) -> bool {
        self.pump();
        if !self.ready() || self.received != Some(index) {
            return false;
        }
        if self.pending.as_ref().is_some_and(|p| p.index != index) {
            self.pending = None;
        }
        if self.pending.as_ref().is_some_and(|p| p.arrived) {
            self.confirm();
            return true;
        }
        let Some(&rg) = self.item_ids.get(&item.item) else {
            // Not an OoT item (shouldn't happen): count it so the queue doesn't stall.
            self.warning = Some(format!("unknown OoT item {:?}, skipped", item.item));
            self.pending = Some(Pending { index, sent: Instant::now(), skip: 0, arrived: true });
            self.confirm();
            return true;
        };
        let due = match &self.pending {
            None => true,
            Some(p) => p.sent.elapsed() >= RESEND_AFTER,
        };
        if due {
            let recent_check = self.last_local_check.is_some_and(|t| t.elapsed() < LOCAL_CHECK_WINDOW);
            if self.sail.command(&format!("give_item randomizer {rg}")).is_some() {
                // If Link is about to get a chest's item, the next arrival is that one.
                self.pending = Some(Pending { index, sent: Instant::now(), skip: recent_check as u32, arrived: false });
            }
        }
        false
    }

    fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
        self.sync();
    }

    fn door_names(&self) -> Vec<String> {
        self.doors.iter().map(|d| d.0.clone()).collect()
    }

    fn set_foreign_ends(&mut self, ends: Vec<(usize, Side)>) {
        self.foreign = ends
            .into_iter()
            .filter_map(|(i, side)| self.doors.get(i).map(|d| if side == Side::Outside { d.1 } else { d.2 }))
            .collect();
        self.foreign_sent = false;
        self.sync();
    }

    fn transition(&mut self, _mem: &mut dyn Memory) -> Option<Transition> {
        self.pump();
        if let Some(end) = self.left_by.pop_front() {
            return Some(Transition { door: Some(end) });
        }
        // A door between OoT places: SoH already sent Link where it leads.
        let end = self.internal.pop_front()?;
        self.skip_redirect = true;
        Some(Transition { door: Some(end) })
    }

    fn locate(&mut self, _mem: &mut dyn Memory) -> Option<Whereabouts> {
        self.pump();
        let hint = self.hint.take();
        if self.away {
            return Some(Whereabouts { place: None, normal: true, hint: None });
        }
        if !self.ready() {
            return Some(Whereabouts { place: None, normal: false, hint });
        }
        Some(Whereabouts { place: self.place.clone(), normal: true, hint })
    }

    /// Arrive from another game: `Outside` lands inside the door (its way in), `Inside`
    /// in front of it (its way out). Sent once a save of this run is playing (right away,
    /// or after the player loads/makes their file).
    fn redirect(&mut self, _mem: &mut dyn Memory, to: &DoorEnd) -> bool {
        if std::mem::take(&mut self.skip_redirect) {
            return true;
        }
        let Some(d) = self.doors.get(to.door) else { return false };
        let entrance = if to.side == Side::Outside { d.1 } else { d.2 };
        self.send_to(entrance);
        true
    }

    fn teleport_ready(&mut self, _mem: &mut dyn Memory) -> bool {
        self.pump();
        self.ready() && !self.away
    }

    /// `spawn`: {"entrance": n} or {"door": i, "side": ...}. Sent like an arrival
    /// (metro_warp works from ordinary play and from the black screen of a door).
    fn teleport(&mut self, mem: &mut dyn Memory, spawn: &serde_json::Value, mid_door: bool) -> bool {
        if let Some(door) = spawn["door"].as_u64() {
            let side = if spawn["side"] == "inside" { Side::Inside } else { Side::Outside };
            return self.redirect(mem, &DoorEnd { door: door as usize, side });
        }
        if !mid_door && !self.teleport_ready(mem) {
            return false;
        }
        let Some(entrance) = spawn["entrance"].as_i64() else { return false };
        self.send_to(entrance);
        true
    }

    fn save_now(&mut self, wait: Duration) -> bool {
        self.pump();
        if !self.is_ours() || !self.sail.connected() {
            return false;
        }
        self.saved = None;
        if self.sail.command("metro_save").is_none() {
            return false;
        }
        let start = Instant::now();
        while self.saved.is_none() && start.elapsed() < wait && self.sail.connected() {
            std::thread::sleep(Duration::from_millis(20));
            self.pump();
        }
        self.saved == Some(true)
    }

    fn notify(&mut self, text: &str) {
        // Console commands split on spaces and end at the line.
        let clean: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
        self.sail.command(&format!("metro_notify {clean}"));
    }

    fn external(&mut self) -> Option<ExternalState> {
        self.pump();
        self.sync();
        let connected = self.sail.connected();
        let (playing, message) = if !connected {
            (false, "Waiting for Ship of Harkinian to connect…".to_string())
        } else {
            match &self.save {
                SaveState::None if self.warp.is_some() => {
                    (false, "Load or start this run's file: you'll arrive at the door you came through.".into())
                }
                SaveState::None => (false, "Connected. Load or start a file for this run.".into()),
                SaveState::Unknown => (false, "Connected mid-game, checking which file is loaded…".into()),
                SaveState::Ours { file, ready } => (
                    *ready,
                    if *ready { format!("Playing file {}", file + 1) } else { format!("Loading file {}…", file + 1) },
                ),
                SaveState::Foreign { file, why } => (
                    false,
                    format!("File {} isn't from this run ({why}). Start a new file for this run.", file + 1),
                ),
            }
        };
        Some(ExternalState { connected, playing, message, warning: self.warning.clone() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpStream;

    fn module() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../modules/oot_soh")
    }

    struct FakeSoh(TcpStream);

    impl FakeSoh {
        fn hook(&mut self, hook: serde_json::Value) {
            let mut b = serde_json::to_vec(&serde_json::json!({ "id": 1, "type": "hook", "hook": hook })).unwrap();
            b.push(0);
            self.0.write_all(&b).unwrap();
            std::thread::sleep(Duration::from_millis(40));
        }
        /// Messages the app sent, as JSON.
        fn sent(&mut self) -> Vec<serde_json::Value> {
            self.0.set_read_timeout(Some(Duration::from_millis(100))).unwrap();
            let mut buf = Vec::new();
            let mut chunk = [0u8; 4096];
            while let Ok(n) = self.0.read(&mut chunk) {
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&chunk[..n]);
            }
            buf.split(|&b| b == 0).filter(|p| !p.is_empty()).map(|p| serde_json::from_slice(p).unwrap()).collect()
        }
    }

    fn incoming(item: &str) -> Incoming {
        Incoming {
            item: item.into(),
            item_id: 0,
            from_slot: 2,
            from_game: "FireRed".into(),
            location: "x".into(),
            progression: true,
        }
    }

    #[test]
    fn checks_saves_and_delivery() {
        let dir = std::env::temp_dir().join(format!("soh_adapter_test_{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Save")).unwrap();
        // A save from this run: Mido's top-left chest open, 2 items received.
        let mut scene_flags = vec![serde_json::json!({"chest": 0, "collect": 0}); 124];
        scene_flags[40] = serde_json::json!({"chest": 0, "collect": 0});
        let mut rinf = vec![0u64; 188];
        rinf[COUNTER_WORD as usize] = 2;
        let tables: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(module().join("soh_tables.json")).unwrap()).unwrap();
        let mido = &tables["locations"]["KF Mido Top Left Chest"]["check"];
        let (mscene, mflag) = (mido["scene"].as_u64().unwrap() as usize, mido["flag"].as_u64().unwrap());
        scene_flags[mscene]["chest"] = serde_json::json!(1u64 << mflag);
        let save = serde_json::json!({ "sections": {
            "base": { "data": { "sceneFlags": scene_flags, "randomizerInf": rinf,
                "eventChkInf": vec![0; 14], "itemGetInf": vec![0; 4], "infTable": vec![0; 30], "gsFlags": vec![0; 6] } },
            "randomizer": { "data": { "inputSeed": "er-7" } },
            "sohStats": { "data": { "buildVersion": "Dewey Charlie (9.3.2)" } },
        }});
        std::fs::write(dir.join("Save/file1.sav"), save.to_string()).unwrap();

        let sail = Sail::start(0).unwrap();
        let logic = std::fs::read_to_string(module().join("default/logic.json")).unwrap();
        let mut soh = Soh::new(sail.clone(), &module(), &logic, &dir, "er-7", None).unwrap();
        let mut mem = crate::NoMemory;
        let mut game = FakeSoh(TcpStream::connect(("127.0.0.1", sail.port)).unwrap());
        std::thread::sleep(Duration::from_millis(150));

        // Loading the save: the chest counts, 2 received, not ready until gameplay starts.
        game.hook(serde_json::json!({"type": "OnLoadGame", "fileNum": 0}));
        assert_eq!(soh.checked(&mut mem).unwrap(), vec!["KF Mido Top Left Chest".to_string()]);
        assert_eq!(soh.received(&mut mem), None);
        game.hook(serde_json::json!({"type": "OnTransitionEnd", "sceneNum": 85}));
        assert_eq!(soh.received(&mut mem), Some(2));

        // A live check: Mido's top-right chest.
        let tr = &tables["locations"]["KF Mido Top Right Chest"]["check"];
        game.hook(serde_json::json!({"type": "OnSceneFlagSet", "sceneNum": tr["scene"], "flagType": 2, "flag": tr["flag"]}));
        // Not a chest flag (a switch flag with the same number): no check.
        let tl = &tables["locations"]["KF Mido Bottom Left Chest"]["check"];
        game.hook(serde_json::json!({"type": "OnSceneFlagSet", "sceneNum": tl["scene"], "flagType": 1, "flag": tl["flag"]}));
        assert!(!soh.checked(&mut mem).unwrap().contains(&"KF Mido Bottom Left Chest".to_string()));
        assert!(soh.checked(&mut mem).unwrap().contains(&"KF Mido Top Right Chest".to_string()));

        // Deliver item 2. The chest was just opened, so the first arrival is the chest's.
        assert!(!soh.deliver(&mut mem, 2, &incoming("Progressive Hookshot")));
        let sent = game.sent();
        assert_eq!(sent[0]["command"], format!("give_item randomizer {}", tables["items"]["Progressive Hookshot"]));
        game.hook(serde_json::json!({"type": "OnItemReceive", "tableId": 0, "getItemId": 1}));
        assert!(!soh.deliver(&mut mem, 2, &incoming("Progressive Hookshot")));
        assert_eq!(soh.received(&mut mem), Some(2));
        game.hook(serde_json::json!({"type": "OnItemReceive", "tableId": 1, "getItemId": 2}));
        assert_eq!(soh.received(&mut mem), Some(2));
        assert!(soh.deliver(&mut mem, 2, &incoming("Progressive Hookshot")));
        assert_eq!(soh.received(&mut mem), Some(3));
        // Count 2 -> 3: bit 0 set.
        let sent = game.sent();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0]["effect"]["name"], "SetFlag");
        // FLAG_RANDOMIZER_INF is 9 (FLAG_NONE is 0).
        assert_eq!(sent[0]["effect"]["parameters"], serde_json::json!([9, COUNTER_WORD * 16]));

        // A save from another seed.
        let mut other = save.clone();
        other["sections"]["randomizer"]["data"]["inputSeed"] = "er-8".into();
        std::fs::write(dir.join("Save/file2.sav"), other.to_string()).unwrap();
        game.hook(serde_json::json!({"type": "OnExitGame", "fileNum": 0}));
        game.hook(serde_json::json!({"type": "OnLoadGame", "fileNum": 1}));
        assert_eq!(soh.checked(&mut mem), None);
        assert!(soh.external().unwrap().message.contains("isn't from this run"));

        // Goal.
        game.hook(serde_json::json!({"type": "OnExitGame", "fileNum": 1}));
        game.hook(serde_json::json!({"type": "OnLoadGame", "fileNum": 0}));
        game.hook(serde_json::json!({"type": "OnTransitionEnd", "sceneNum": 79}));
        assert_eq!(soh.goal(&mut mem), Some(false));
        game.hook(serde_json::json!({"type": "OnTransitionEnd", "sceneNum": 68}));
        assert_eq!(soh.goal(&mut mem), Some(true));

        crate::sail::shutdown(&sail);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn picks_up_after_reconnecting_and_saves() {
        let dir = std::env::temp_dir().join(format!("soh_status_test_{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Save")).unwrap();
        let sail = Sail::start(0).unwrap();
        let logic = std::fs::read_to_string(module().join("default/logic.json")).unwrap();
        let mut soh = Soh::new(sail.clone(), &module(), &logic, &dir, "er-7", None).unwrap();
        let mut mem = crate::NoMemory;
        // SoH was already in game (play stopped and started again): no OnLoadGame comes.
        let mut game = FakeSoh(TcpStream::connect(("127.0.0.1", sail.port)).unwrap());
        std::thread::sleep(Duration::from_millis(150));
        soh.external();
        assert!(game.sent().iter().any(|m| m["command"] == "metro_status"));
        game.hook(serde_json::json!({"type": "MetroStatus", "loaded": true, "fileNum": 1, "seed": "er-7", "counter": 5, "sceneNum": 85}));
        assert_eq!(soh.received(&mut mem), Some(5));
        assert!(soh.external().unwrap().playing);

        // Saving: SoH answers on another thread.
        let mut g2 = FakeSoh(game.0.try_clone().unwrap());
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            let asked = g2.sent().iter().any(|m| m["command"] == "metro_save");
            g2.hook(serde_json::json!({"type": "MetroSaved", "ok": true}));
            asked
        });
        assert!(soh.save_now(Duration::from_secs(2)));
        assert!(t.join().unwrap());

        // Another run's file.
        game.hook(serde_json::json!({"type": "MetroStatus", "loaded": true, "fileNum": 0, "seed": "er-8", "counter": 0, "sceneNum": 85}));
        assert!(soh.external().unwrap().message.contains("isn't from this run"));
        crate::sail::shutdown(&sail);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn doors_into_other_games() {
        let dir = std::env::temp_dir().join(format!("soh_doors_test_{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Save")).unwrap();
        let sail = Sail::start(0).unwrap();
        let logic = std::fs::read_to_string(module().join("default/logic.json")).unwrap();
        let doors = std::fs::read_to_string(module().join("default/doors.json")).unwrap();
        let mut soh = Soh::new(sail.clone(), &module(), &logic, &dir, "er-7", Some(&doors)).unwrap();
        let mut mem = crate::NoMemory;
        let names = soh.door_names();
        let shop = names.iter().position(|n| n == "KF Kokiri Shop").unwrap();
        let file: serde_json::Value = serde_json::from_str(&doors).unwrap();
        let (shop_in, shop_out) = (file["doors"][shop]["soh"]["outside"].as_i64().unwrap(), file["doors"][shop]["soh"]["inside"].as_i64().unwrap());

        // The shop's way in leads to another game.
        soh.set_foreign_ends(vec![(shop, Side::Outside)]);
        let mut game = FakeSoh(TcpStream::connect(("127.0.0.1", sail.port)).unwrap());
        std::thread::sleep(Duration::from_millis(150));
        soh.external();
        let sent = game.sent();
        assert!(sent.iter().any(|m| m["command"] == format!("metro_doors {shop_in}")), "{sent:?}");

        // Link walks in: the session hears about it once.
        game.hook(serde_json::json!({"type": "MetroDoor", "entrance": shop_in}));
        assert_eq!(soh.transition(&mut mem).unwrap().door, Some((shop, Side::Outside)));
        assert!(soh.transition(&mut mem).is_none());
        // SoH finishes the (hidden) vanilla transition: not where Link is.
        game.hook(serde_json::json!({"type": "MetroArrived", "sceneNum": 44, "entrance": 0}));
        assert_eq!(soh.locate(&mut mem).unwrap().place, None);

        // Coming back out of the other game: lands in front of the shop, sent once a save plays.
        soh.redirect(&mut mem, &DoorEnd { door: shop, side: Side::Inside });
        soh.external();
        assert!(!game.sent().iter().any(|m| m["command"].as_str().is_some_and(|c| c.starts_with("metro_warp"))));
        game.hook(serde_json::json!({"type": "OnLoadGame", "fileNum": 0}));
        game.hook(serde_json::json!({"type": "OnTransitionEnd", "sceneNum": 85}));
        game.hook(serde_json::json!({"type": "MetroArrived", "sceneNum": 52, "entrance": 0}));
        assert_eq!(soh.locate(&mut mem).unwrap().place, None, "the file's spawn isn't where Link arrives");
        soh.external();
        assert!(game.sent().iter().any(|m| m["command"] == format!("metro_warp {shop_out}")));
        // Arriving there: in front of the shop.
        game.hook(serde_json::json!({"type": "MetroArrived", "sceneNum": 85, "entrance": shop_out}));
        assert_eq!(soh.locate(&mut mem).unwrap().place.as_deref(), Some("Kokiri Forest"));

        // Teleports: only from ordinary play (a save of the run loaded and Link there).
        assert!(soh.teleport_ready(&mut mem));
        assert!(soh.teleport(&mut mem, &serde_json::json!({"entrance": 83}), false));
        assert!(!soh.teleport_ready(&mut mem), "on the way");
        assert!(game.sent().iter().any(|m| m["command"] == "metro_warp 83"));
        game.hook(serde_json::json!({"type": "MetroArrived", "sceneNum": 67, "entrance": 83}));
        assert_eq!(soh.locate(&mut mem).unwrap().place.as_deref(), Some("Temple of Time"));
        assert!(soh.teleport_ready(&mut mem));

        // A door between OoT places (Mido's House shuffled to lead into Saria's House):
        // logged as a door, but SoH already handles where it goes.
        let num = |n: &str, side: &str| {
            let i = names.iter().position(|x| x == n).unwrap();
            (i, file["doors"][i]["soh"][side].as_i64().unwrap())
        };
        let (mido, mido_in) = num("KF Mido's House", "outside");
        let (_, saria_in) = num("KF Saria's House", "outside");
        game.hook(serde_json::json!({"type": "MetroEntrance", "entrance": mido_in, "target": saria_in}));
        let hint = soh.locate(&mut mem).unwrap().hint;
        assert_eq!(hint, Some(MoveKind::Fixed));
        assert_eq!(soh.transition(&mut mem).unwrap().door, Some((mido, Side::Outside)));
        assert!(soh.redirect(&mut mem, &DoorEnd { door: 0, side: Side::Outside }));
        game.hook(serde_json::json!({"type": "MetroArrived", "sceneNum": 41, "entrance": saria_in}));
        assert_eq!(soh.locate(&mut mem).unwrap().place.as_deref(), Some("KF Saria's House"));
        soh.external();
        assert!(!game.sent().iter().any(|m| m["command"].as_str().is_some_and(|c| c.starts_with("metro_warp"))));

        // A warp song into another game: listed after the doors, stopped like a door.
        let minuet = names.iter().position(|n| n == "Minuet of Forest Warp").unwrap();
        assert!(minuet >= file["doors"].as_array().unwrap().len());
        soh.set_foreign_ends(vec![(shop, Side::Outside), (minuet, Side::Outside)]);
        soh.external();
        assert!(game.sent().iter().any(|m| m["command"] == format!("metro_doors {shop_in} 1536")));
        game.hook(serde_json::json!({"type": "MetroDoor", "entrance": 1536}));
        assert_eq!(soh.transition(&mut mem).unwrap().door, Some((minuet, Side::Outside)));

        crate::sail::shutdown(&sail);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
