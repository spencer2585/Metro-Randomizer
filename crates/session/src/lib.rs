//! The play session of a run.
//!
//! Plays the part of AP's clients + server for a run on one machine:
//!   * every game is polled through its [`Adapter`] (RAM reads/writes only),
//!   * a location found in one game that holds another game's item puts that
//!     item in the other game's inbox,
//!   * each game's inbox is delivered in order using the game's own AP receive
//!     protocol. Games remember how many items they've received in their save, so
//!     loading an older save or state just makes the session send the rest again.
//!
//! The run's `events.jsonl` is the record: `check` events (in order) decide every
//! inbox, so reopening a run rebuilds the exact same state. Items a game finds
//! for itself are already in its ROM and don't go through here.

pub mod alttp;
pub mod emerald_opening;
pub mod gen3;
pub mod sail;
pub mod sm;
pub mod soh;

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Console memory, by the addresses the console sees.
pub trait Memory {
    fn read(&self, addr: usize, len: usize) -> Option<Vec<u8>>;
    fn write(&mut self, addr: usize, bytes: &[u8]) -> bool;

    fn read_u16(&self, addr: usize) -> Option<u16> {
        self.read(addr, 2).map(|b| u16::from_le_bytes([b[0], b[1]]))
    }
    fn read_u32(&self, addr: usize) -> Option<u32> {
        self.read(addr, 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    /// A pixel of the last frame (for scripted openings that need to see a menu).
    fn pixel(&self, _x: u32, _y: u32) -> Option<[u8; 3]> {
        None
    }
}

impl Memory for retro_host::Core {
    fn read(&self, addr: usize, len: usize) -> Option<Vec<u8>> {
        self.read_memory(addr, len)
    }
    fn write(&mut self, addr: usize, bytes: &[u8]) -> bool {
        self.write_memory(addr, bytes)
    }
    fn pixel(&self, x: u32, y: u32) -> Option<[u8; 3]> {
        let (rgba, w, h, _) = self.frame();
        if x >= w || y >= h {
            return None;
        }
        let i = ((y * w + x) * 4) as usize;
        rgba.get(i..i + 3).map(|p| [p[0], p[1], p[2]])
    }
}

/// What a game module does at play time. Every method returns `None` when the
/// game isn't in a state where that can be read (title screen, menus, ...).
pub trait Adapter: Send {
    /// Every location of this game currently marked as checked.
    fn checked(&mut self, mem: &mut dyn Memory) -> Option<Vec<String>>;
    fn goal(&mut self, mem: &mut dyn Memory) -> Option<bool>;
    /// How many items from other games this save has received so far.
    fn received(&mut self, mem: &mut dyn Memory) -> Option<usize>;
    /// Hand over item number `index` (0-based). False if the game isn't ready yet.
    fn deliver(&mut self, mem: &mut dyn Memory, index: usize, item: &Incoming) -> bool;
    /// Whether this location can be seen as checked (ALttP's boss prizes can't;
    /// they're never another game's item, so they don't need to be).
    fn trackable(&self, _location: &str) -> bool {
        true
    }
    /// Games that run as their own program (PC ports) say how their connection is
    /// doing; emulated games return None. External games are polled with `NoMemory`.
    fn external(&mut self) -> Option<ExternalState> {
        None
    }
    /// External games: freeze (while another game is on screen) or resume.
    fn set_paused(&mut self, _paused: bool) {}
    /// Door runs: this game's door ends that lead into another game (door index, side).
    /// Games that need to know where to stop (SoH) take note.
    fn set_foreign_ends(&mut self, _ends: Vec<(usize, Side)>) {}
    /// External games: show a message in the game itself (our overlay can't draw on its window).
    fn notify(&mut self, _text: &str) {}
    /// External games: save now (play is stopping or the app is closing), waiting up to
    /// `wait` for the game to say it did. False if it didn't or couldn't.
    fn save_now(&mut self, _wait: std::time::Duration) -> bool {
        false
    }

    // ---- doors (door-shuffled runs) ----

    /// Called every frame while this game runs. Returns once per transition, on
    /// the frame it starts (before the new area loads), saying which shuffled
    /// door it is if it is one. The game must not be run further before
    /// `redirect` if the transition is to go elsewhere.
    fn transition(&mut self, _mem: &mut dyn Memory) -> Option<Transition> {
        None
    }
    /// Point the transition that is starting (or frozen on its first frame) at a door end.
    fn redirect(&mut self, _mem: &mut dyn Memory, _to: &DoorEnd) -> bool {
        false
    }
    /// This game's shuffled door names, in the adapter's index order.
    /// Where the player is this frame (door runs, for the run map). None if
    /// the game can't tell.
    fn locate(&mut self, _mem: &mut dyn Memory) -> Option<Whereabouts> {
        None
    }
    fn door_names(&self) -> Vec<String> {
        Vec::new()
    }
    /// Playing this game's opening for the player: the buttons for frame `frame`
    /// of a new game from power-on (`attempt` counts restarts). With `to_door`,
    /// keep going to its first door (where `transition` fires and the game
    /// freezes until its first arrival); otherwise stop once the player has control.
    fn prep_input(&mut self, _mem: &mut dyn Memory, frame: u32, _attempt: u32, _to_door: bool) -> PrepInput {
        PrepInput::Press(mash(frame))
    }

    /// A door transition (`transition`) has started into another game: is its
    /// animation done (the screen faded out), so the game can be frozen there? Until
    /// then the game keeps running, so going into another game looks like going
    /// through the door, and coming back just loads where you arrive. (Gen 3 with the
    /// door hold: the game itself waits there until `redirect`.)
    fn door_faded(&mut self, _mem: &mut dyn Memory) -> bool {
        true
    }

    /// Whether the player is in ordinary play, so a teleport can start now (not in a
    /// battle, menu, cutscene or door).
    fn teleport_ready(&mut self, _mem: &mut dyn Memory) -> bool {
        false
    }

    /// Send the player to one of the game's spawn points (game.json "spawns": the
    /// adapter's own data). `mid_door`: the game was frozen going through a door
    /// (change where that goes) rather than in ordinary play (start a warp).
    /// False: can't right now (try again next frame).
    fn teleport(&mut self, _mem: &mut dyn Memory, _spawn: &serde_json::Value, _mid_door: bool) -> bool {
        false
    }

    /// Whether the scripted opening has got to the point where the next warp is
    /// its first door (Emerald's opening goes through several doors before that).
    fn opening_at_first_door(&self) -> bool {
        true
    }
}

/// How an external game (its own program, e.g. Ship of Harkinian) is doing.
#[derive(Clone, Debug, Serialize, Default)]
pub struct ExternalState {
    /// The game is talking to us.
    pub connected: bool,
    /// In a save of this run, with items flowing.
    pub playing: bool,
    /// What to tell the player.
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}

/// For the UI: an external game in the session.
#[derive(Clone, Debug, Serialize, Default)]
pub struct ExternalStatus {
    pub id: String,
    pub name: String,
    #[serde(flatten)]
    pub state: ExternalState,
}

/// Memory for games that have none we can reach (external games).
pub struct NoMemory;

impl Memory for NoMemory {
    fn read(&self, _addr: usize, _len: usize) -> Option<Vec<u8>> {
        None
    }
    fn write(&mut self, _addr: usize, _bytes: &[u8]) -> bool {
        false
    }
}

/// What a scripted opening wants this frame.
#[derive(Debug, PartialEq, Eq)]
pub enum PrepInput {
    Press(u16),
    /// The player has control now (only when not going to the first door).
    InControl,
    /// Something went differently than planned (e.g. a menu choice didn't take):
    /// reset the console and try again with the next attempt number.
    Restart,
}

/// Start now and then, A often: gets through most title screens and openings.
pub fn mash(frame: u32) -> u16 {
    use retro_host::joypad;
    if frame % 97 < 3 {
        joypad::START
    } else if frame % 10 < 2 {
        joypad::A
    } else {
        0
    }
}

/// One step of preparing a game.
#[derive(Debug, PartialEq, Eq)]
pub enum Prep {
    /// Run a frame with these buttons, then call again.
    Input(u16),
    /// Done: frozen on its first door, or (for the game being played) in control.
    Ready,
    /// Reset the console, then call again from frame 0 with `attempt + 1`.
    Restart,
}

/// Which side of a door the player went through.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    /// The outside door (going in).
    Outside,
    /// The way back out.
    Inside,
}

/// What a game reports about where the player is (for the run map).
#[derive(Clone, Debug, Default)]
pub struct Whereabouts {
    /// The room on the map (None: somewhere unnamed, e.g. an ALttP field with no doors).
    pub place: Option<String>,
    /// Ordinary play (walking around), as opposed to a transition, menu, battle, ...
    pub normal: bool,
    /// What's happening, if the game can tell: a door/stairs/hole (Fixed) or a
    /// teleport/respawn (Jump).
    pub hint: Option<MoveKind>,
}

/// How the player got from one room to another without a shuffled door.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MoveKind {
    /// Walked across (no transition in between).
    Walk,
    /// A door that isn't shuffled, stairs, a hole.
    Fixed,
    /// Save & quit, death/whiteout, Fly, Teleport, flute, mirror, ...
    Jump,
}

/// A transition a game just started.
#[derive(Clone, Copy, Debug)]
pub struct Transition {
    /// (door index, side) if it's a shuffled door.
    pub door: Option<(usize, Side)>,
}

/// Where to send the player: `Outside` = where this door's outside door leads
/// (inside it), `Inside` = where its way out leads (in front of it).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DoorEnd {
    pub door: usize,
    pub side: Side,
}

/// An item on its way to a game.
#[derive(Clone, Debug, Serialize)]
pub struct Incoming {
    pub item: String,
    pub item_id: i64,
    /// Slot (1-based) of the game where it was found.
    pub from_slot: usize,
    pub from_game: String,
    pub location: String,
    pub progression: bool,
}

/// Something for the UI to show.
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Notice {
    /// Found in `from`, belongs to `to`.
    Sent { item: String, from: String, to: String },
    /// Arrived in `to`.
    Received { item: String, from: String, to: String },
    Goal { game: String },
    RunComplete,
    /// Went through a door into another game (or arrived after its opening).
    Door { from: String, to: String, door: String },
    /// Been to a spawn room for the first time: it can be teleported to now.
    SpawnUnlocked { game: String, name: String },
    /// Teleported to a spawn room.
    Teleport { game: String, name: String },
}

impl Notice {
    /// The message as one line of text (for games that show it themselves).
    pub fn text(&self) -> String {
        match self {
            Notice::Sent { item, to, .. } => format!("Found {item} for {to}"),
            Notice::Received { item, from, .. } => format!("Got {item} from {from}"),
            Notice::Goal { game } => format!("{game} goal complete!"),
            Notice::RunComplete => "Run complete!".into(),
            Notice::Door { to, door, .. } => format!("-> {to}: {door}"),
            Notice::SpawnUnlocked { game, name } => format!("Teleport unlocked: {name} ({game})"),
            Notice::Teleport { game, name } => format!("Teleport -> {game}: {name}"),
        }
    }
}

#[derive(Deserialize)]
struct SpoilerPlacement {
    game: String,
    location: String,
    item_game: String,
    item: String,
    #[serde(default)]
    progression: bool,
    #[serde(default)]
    item_id: Option<i64>,
}

#[derive(Deserialize)]
struct DoorLink {
    from_game: String,
    from: String,
    to_game: String,
    to: String,
}

/// A one-way entrance (OoT's warp songs, owls) pointed at a door end: "outside" lands
/// inside that door, "inside" in front of it.
#[derive(Deserialize)]
struct OneWayLink {
    from_game: String,
    from: String,
    to_game: String,
    to: String,
    side: String,
}

#[derive(Deserialize)]
struct Spoiler {
    #[serde(default)]
    games: Vec<String>,
    placements: Vec<serde_json::Value>,
    #[serde(default)]
    doors: Vec<DoorLink>,
    #[serde(default)]
    oneways: Vec<OneWayLink>,
    #[serde(default)]
    start_game: Option<String>,
}

/// Where a game is in a door run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
enum Mode {
    /// Not started this session (fresh boot or title screen).
    Fresh,
    /// Being played (or was, and is frozen mid-door since we left it).
    Playing,
    /// Frozen on the first frame of a door, waiting to be pointed somewhere.
    Frozen,
    /// Entered but still in its opening/title: its first transition goes here.
    Pending { door: usize, side: Side },
    /// Frozen in ordinary play (teleported out of it): arriving starts a warp.
    Idle,
}

/// A warp a game has to start itself (not one already under way through a door).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "to", rename_all = "snake_case")]
enum Jump {
    /// One of its spawn rooms (index into `Game::spawns`).
    Spawn { spawn: usize },
    /// Where a door end leads, as if through it (arriving in an `Idle` game).
    Door { end: DoorEnd },
}

/// One game in the session.
pub struct GameSetup {
    pub id: String,
    /// Which adapter plays it (the module's game.json "code.adapter").
    pub adapter: String,
    /// Short name shown in messages ("FireRed").
    pub name: String,
    pub preset_dir: PathBuf,
    pub rom_path: PathBuf,
    /// The run's player name (written into games whose opening the app plays).
    pub player_name: String,
    /// Per-game choices for its opening (FireRed: gender, starter).
    pub options: serde_json::Value,
}

struct Game {
    id: String,
    name: String,
    adapter: Box<dyn Adapter>,
    /// location -> (item's game, item, progression, id)
    contents: HashMap<String, SpoilerPlacement>,
    checked: HashSet<String>,
    inbox: Vec<Incoming>,
    /// Highest inbox index already announced/logged as received (so reloading a
    /// save doesn't announce items twice).
    announced: usize,
    /// Last count read from the game.
    received: Option<usize>,
    goal: bool,
    // ---- doors ----
    mode: Mode,
    /// Door name -> adapter index.
    door_index: HashMap<String, usize>,
    door_names: Vec<String>,
    /// Arrival waiting for when this game becomes active.
    arrival: Option<DoorEnd>,
    // ---- following the player (run map) ----
    /// The room the player was last seen in.
    here: Option<String>,
    /// Since then: the strongest hint seen, and whether play was interrupted.
    hint: Option<MoveKind>,
    left: bool,
    /// Frames of ordinary play in the same room since the last hint.
    calm: u32,
    /// A shuffled door was taken since (already logged as a door).
    via_door: bool,
    /// Going through a door into another game, but this game's door animation is
    /// still playing: (target game index, where to arrive there, door name, frames).
    leaving: Option<(usize, DoorEnd, String, u32)>,
    /// Preparing (door runs): the first door was taken, its animation still playing.
    prep_leaving: bool,
    prep_frames: u32,
    // ---- teleports ----
    /// Its spawn rooms (game.json "spawns", for this run's options).
    spawns: Vec<modules::Spawn>,
    /// Spawn ids been to (the run's start counts).
    unlocked: HashSet<String>,
    /// A warp to start once the game can (see `try_jump`).
    jump: Option<Jump>,
}

pub struct Session {
    run_dir: PathBuf,
    games: Vec<Game>,
    complete: bool,
    /// (game, door) -> (game, door): taking the first's outside door leads inside the second.
    door_links: HashMap<(String, String), (String, String)>,
    /// The reverse: whose outside door leads into this one.
    door_from: HashMap<(String, String), (String, String)>,
    /// (game, one-way) -> (game, door, side it lands at).
    oneway_links: HashMap<(String, String), (String, String, Side)>,
    current: Option<String>,
    /// Teleport asked for from the map: (game index, spawn index), done once the
    /// game being played is in ordinary play.
    teleport: Option<(usize, usize)>,
}

/// Per-game summary for the UI.
#[derive(Clone, Debug, Serialize, Default)]
pub struct GameProgress {
    pub id: String,
    pub name: String,
    pub checked: usize,
    pub locations: usize,
    /// Items found for this game that it hasn't received yet.
    pub pending: usize,
    pub goal: bool,
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Append one event to a run's log (adds the time).
pub fn append_event(run_dir: &Path, event: serde_json::Value) {
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(run_dir.join("events.jsonl")) {
        let mut line = serde_json::json!({ "t": now() });
        if let (Some(dst), Some(src)) = (line.as_object_mut(), event.as_object()) {
            dst.extend(src.clone());
        }
        let _ = writeln!(f, "{line}");
    }
}

/// Adapter names `adapter_for` knows (game.json "code.adapter"; the module check
/// makes sure every manifest names one of these). Keep in step with `adapter_for`.
pub const ADAPTERS: &[&str] = &["gen3", "alttp", "sm", "soh"];

/// The adapter a game's manifest names. Adding a game's play-time support = an
/// adapter here, under the name its game.json gives.
fn adapter_for(g: &GameSetup, doors: bool) -> Result<Box<dyn Adapter>, String> {
    if g.adapter == "soh" {
        let logic = std::fs::read_to_string(g.preset_dir.join("logic.json")).map_err(|e| format!("soh: logic.json: {e}"))?;
        let module_dir = g.preset_dir.parent().ok_or("soh: bad preset dir")?;
        let home = g.options["home"].as_str().ok_or("soh: no SoH folder for this run")?;
        let seed_tag = g.options["seed_tag"].as_str().ok_or("soh: no seed tag")?;
        let port = g.options["port"].as_u64().map(|p| p as u16).unwrap_or(sail::DEFAULT_PORT);
        let doors_json = if doors {
            Some(modules::read_data(&g.preset_dir.join("doors.json"), modules::formats::DOORS)?)
        } else {
            None
        };
        let link = sail::Sail::start(port)?;
        return Ok(Box::new(soh::Soh::new(link, module_dir, &logic, Path::new(home), seed_tag, doors_json.as_deref())?));
    }
    let patch = modules::read_data(&g.preset_dir.join("patch.json"), modules::formats::PATCH)?;
    let doors_json = if doors {
        Some(modules::read_data(&g.preset_dir.join("doors.json"), modules::formats::DOORS)?)
    } else {
        None
    };
    Ok(match g.adapter.as_str() {
        // "frlg": the name before Emerald joined (kept for old setups).
        "gen3" | "frlg" => {
            let rom = std::fs::read(&g.rom_path).map_err(|e| format!("{}: {e}", g.rom_path.display()))?;
            Box::new(gen3::Gen3::new(&patch, &rom, doors_json.as_deref(), &g.player_name, &g.options)?)
        }
        "alttp" => Box::new(alttp::Alttp::new(&patch, doors_json.as_deref())?),
        "sm" => Box::new(sm::Sm::new(&patch, doors_json.as_deref())?),
        other => return Err(format!("{}: no adapter called {other:?} in this app", g.id)),
    })
}

impl Session {
    /// Open a run's session: read the spoiler and replay the event log.
    pub fn open(run_dir: &Path, setups: &[GameSetup]) -> Result<Session, String> {
        let text = std::fs::read_to_string(run_dir.join("spoiler.json")).map_err(|e| format!("spoiler.json: {e}"))?;
        let spoiler: Spoiler = serde_json::from_str(&text).map_err(|e| format!("spoiler.json: {e}"))?;
        let doors_on = !spoiler.doors.is_empty();
        let mut games = Vec::new();
        for s in setups {
            let mut adapter = adapter_for(s, doors_on)?;
            // Spawns come from the module's game.json (the preset's parent folder).
            let spawns = s
                .preset_dir
                .parent()
                .and_then(|d| modules::Manifest::load(d).ok())
                .map(|m| m.spawns.into_iter().filter(|sp| sp.applies(&s.options)).collect())
                .unwrap_or_default();
            let door_names = adapter.door_names();
            // An external game has no opening for us to skip: its first transition is a real one.
            let mode = if adapter.external().is_some() { Mode::Playing } else { Mode::Fresh };
            games.push(Game {
                id: s.id.clone(),
                name: s.name.clone(),
                adapter,
                contents: HashMap::new(),
                checked: HashSet::new(),
                inbox: Vec::new(),
                announced: 0,
                received: None,
                goal: false,
                mode,
                door_index: door_names.iter().enumerate().map(|(i, n)| (n.clone(), i)).collect(),
                door_names,
                arrival: None,
                here: None,
                hint: None,
                left: false,
                calm: 0,
                via_door: false,
                leaving: None,
                prep_leaving: false,
                prep_frames: 0,
                spawns,
                unlocked: HashSet::new(),
                jump: None,
            });
        }
        let single = setups.first().map(|s| s.id.clone()).unwrap_or_default();
        for v in spoiler.placements {
            // Runs from before cross-game support stored [location, item] pairs.
            let p: SpoilerPlacement = if let Some(a) = v.as_array() {
                SpoilerPlacement {
                    game: single.clone(),
                    location: a.first().and_then(|x| x.as_str()).unwrap_or_default().into(),
                    item_game: single.clone(),
                    item: a.get(1).and_then(|x| x.as_str()).unwrap_or_default().into(),
                    progression: false,
                    item_id: None,
                }
            } else {
                serde_json::from_value(v).map_err(|e| format!("spoiler.json: {e}"))?
            };
            if let Some(g) = games.iter_mut().find(|g| g.id == p.game) {
                g.contents.insert(p.location.clone(), p);
            }
        }
        let _ = spoiler.games;
        let mut door_links = HashMap::new();
        let mut door_from = HashMap::new();
        for l in &spoiler.doors {
            door_links.insert((l.from_game.clone(), l.from.clone()), (l.to_game.clone(), l.to.clone()));
            door_from.insert((l.to_game.clone(), l.to.clone()), (l.from_game.clone(), l.from.clone()));
        }
        let mut oneway_links = HashMap::new();
        for l in &spoiler.oneways {
            let side = if l.side == "outside" { Side::Outside } else { Side::Inside };
            oneway_links.insert((l.from_game.clone(), l.from.clone()), (l.to_game.clone(), l.to.clone(), side));
        }
        // Tell each game which of its door ends lead into another game.
        for g in games.iter_mut() {
            let mut ends = Vec::new();
            for (di, name) in g.door_names.iter().enumerate() {
                let key = (g.id.clone(), name.clone());
                if door_links.get(&key).is_some_and(|(tg, _)| *tg != g.id) {
                    ends.push((di, Side::Outside));
                }
                if door_from.get(&key).is_some_and(|(fg, _)| *fg != g.id) {
                    ends.push((di, Side::Inside));
                }
                if oneway_links.get(&key).is_some_and(|(tg, _, _)| *tg != g.id) {
                    ends.push((di, Side::Outside));
                }
            }
            if doors_on {
                g.adapter.set_foreign_ends(ends);
            }
        }
        let current = if doors_on { spoiler.start_game.clone() } else { None };
        let mut s =
            Session { run_dir: run_dir.to_path_buf(), games, complete: false, door_links, door_from, oneway_links, current, teleport: None };
        s.replay();
        // The run's start counts as a spawn room been to: the start game's first one.
        if let Some(g) = spoiler.start_game.as_deref().and_then(|id| s.games.iter_mut().find(|g| g.id == id)) {
            if g.unlocked.is_empty() {
                if let Some(sp) = g.spawns.first() {
                    g.unlocked.insert(sp.id.clone());
                    append_event(
                        &s.run_dir,
                        serde_json::json!({ "event": "spawn", "game": g.id, "spawn": sp.id, "name": sp.name, "place": sp.place }),
                    );
                }
            }
        }
        // The game we're in plays from its own save; the others wait.
        if let Some(cur) = s.current.clone() {
            if let Some(g) = s.games.iter_mut().find(|g| g.id == cur) {
                g.mode = Mode::Playing;
            }
        }
        Ok(s)
    }

    fn slot_of(&self, game: &str) -> usize {
        self.games.iter().position(|g| g.id == game).map(|i| i + 1).unwrap_or(0)
    }

    fn replay(&mut self) {
        let Ok(text) = std::fs::read_to_string(self.run_dir.join("events.jsonl")) else { return };
        for line in text.lines() {
            let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else { continue };
            let s = |k: &str| v[k].as_str().unwrap_or_default().to_string();
            match v["event"].as_str() {
                Some("check") => {
                    self.record_check(&s("game"), &s("location"));
                }
                Some("received") => {
                    if let Some(g) = self.games.iter_mut().find(|g| g.id == s("game")) {
                        g.announced = g.announced.max(v["index"].as_u64().unwrap_or(0) as usize + 1);
                    }
                }
                Some("goal") => {
                    if let Some(g) = self.games.iter_mut().find(|g| g.id == s("game")) {
                        g.goal = true;
                    }
                }
                Some("complete") => self.complete = true,
                Some("door") if v["to_game"].is_string() => self.current = Some(s("to_game")),
                Some("teleport") => self.current = Some(s("game")),
                Some("spawn") => {
                    if let Some(g) = self.games.iter_mut().find(|g| g.id == s("game")) {
                        g.unlocked.insert(s("spawn"));
                    }
                }
                _ => {}
            }
        }
    }

    /// Mark a location checked; if it holds another game's item, queue it there.
    /// Returns the item if it went to another game.
    fn record_check(&mut self, game: &str, location: &str) -> Option<(Incoming, String)> {
        let from_slot = self.slot_of(game);
        let gi = self.games.iter().position(|g| g.id == game)?;
        if !self.games[gi].checked.insert(location.to_string()) {
            return None;
        }
        let from_name = self.games[gi].name.clone();
        let p = self.games[gi].contents.get(location)?;
        if p.item_game == game {
            return None;
        }
        let inc = Incoming {
            item: p.item.clone(),
            item_id: p.item_id.unwrap_or(0),
            from_slot,
            from_game: from_name,
            location: location.to_string(),
            progression: p.progression,
        };
        let to = p.item_game.clone();
        let target = self.games.iter_mut().find(|g| g.id == to)?;
        target.inbox.push(inc.clone());
        Some((inc, target.name.clone()))
    }

    /// Poll one game. Call this every few frames for every loaded game
    /// (paused ones too, so items found elsewhere are counted right).
    pub fn tick(&mut self, game: &str, mem: &mut dyn Memory) -> Vec<Notice> {
        let mut out = Vec::new();
        let Some(gi) = self.games.iter().position(|g| g.id == game) else { return out };

        // ---- new checks ----
        if let Some(checked) = self.games[gi].adapter.checked(mem) {
            let mut new: Vec<String> = checked.into_iter().filter(|l| !self.games[gi].checked.contains(l)).collect();
            new.sort();
            for loc in new {
                let item = self.games[gi].contents.get(&loc).map(|p| (p.item_game.clone(), p.item.clone()));
                let sent = self.record_check(game, &loc);
                let mut ev = serde_json::json!({ "event": "check", "game": game, "location": loc });
                if let Some((item_game, item)) = item {
                    ev["item_game"] = item_game.into();
                    ev["item"] = item.into();
                }
                append_event(&self.run_dir, ev);
                if let Some((inc, to)) = sent {
                    out.push(Notice::Sent { item: inc.item, from: inc.from_game, to });
                }
            }
        }

        // ---- goal ----
        if !self.games[gi].goal && self.games[gi].adapter.goal(mem) == Some(true) {
            self.games[gi].goal = true;
            append_event(&self.run_dir, serde_json::json!({ "event": "goal", "game": game }));
            out.push(Notice::Goal { game: self.games[gi].name.clone() });
            if !self.complete && self.games.iter().all(|g| g.goal) {
                self.complete = true;
                append_event(&self.run_dir, serde_json::json!({ "event": "complete" }));
                out.push(Notice::RunComplete);
            }
        }

        // ---- delivery ----
        let g = &mut self.games[gi];
        let count = g.adapter.received(mem);
        g.received = count;
        if let Some(n) = count {
            if n < g.inbox.len() {
                let item = g.inbox[n].clone();
                if g.adapter.deliver(mem, n, &item) && n >= g.announced {
                    g.announced = n + 1;
                    append_event(
                        &self.run_dir,
                        serde_json::json!({ "event": "received", "game": game, "index": n,
                                            "item": item.item, "from": item.from_game, "location": item.location }),
                    );
                    out.push(Notice::Received { item: item.item, from: item.from_game, to: g.name.clone() });
                }
            }
        }
        out
    }

    /// Poll the games that run as their own program (call as often as `tick`).
    pub fn tick_external(&mut self) -> Vec<Notice> {
        let ids: Vec<String> =
            self.games.iter_mut().filter_map(|g| g.adapter.external().map(|_| g.id.clone())).collect();
        let mut out = Vec::new();
        for id in ids {
            out.extend(self.tick(&id, &mut NoMemory));
        }
        out
    }

    /// Freeze every external game except `shown` (None: freeze them all).
    pub fn show_external(&mut self, shown: Option<&str>) {
        for g in self.games.iter_mut() {
            if g.adapter.external().is_some() {
                g.adapter.set_paused(Some(g.id.as_str()) != shown);
            }
        }
    }

    /// Show a message inside an external game.
    /// Save every external game (before play stops or the app closes).
    pub fn save_external(&mut self, wait: std::time::Duration) {
        for g in self.games.iter_mut() {
            if g.adapter.external().is_some() {
                g.adapter.save_now(wait);
            }
        }
    }

    pub fn notify_external(&mut self, game: &str, text: &str) {
        if let Some(g) = self.games.iter_mut().find(|g| g.id == game) {
            g.adapter.notify(text);
        }
    }

    /// How each external game's connection is doing.
    pub fn external_status(&mut self) -> Vec<ExternalStatus> {
        self.games
            .iter_mut()
            .filter_map(|g| g.adapter.external().map(|state| ExternalStatus { id: g.id.clone(), name: g.name.clone(), state }))
            .collect()
    }

    /// Door-shuffled run? (No free switching, no save states.)
    pub fn doors_on(&self) -> bool {
        !self.door_links.is_empty()
    }

    /// The game the player is in (door runs): where to resume.
    pub fn current_game(&self) -> Option<String> {
        self.current.clone()
    }

    /// Call every frame for the game being played (door runs). Returns the game
    /// to switch to if the player just went through a door into another game;
    /// this game is then frozen on that frame and must not run until the
    /// session points it somewhere (`arrive`).
    pub fn watch(&mut self, game: &str, mem: &mut dyn Memory) -> (Option<String>, Vec<Notice>) {
        let mut notes = Vec::new();
        let Some(gi) = self.games.iter().position(|g| g.id == game) else { return (None, notes) };
        self.follow(gi, mem, &mut notes);
        if self.games[gi].jump.is_some() {
            self.try_jump(gi, mem, &mut notes);
        }
        if let Some(to) = self.start_teleport(gi, mem, &mut notes) {
            return (Some(to), notes);
        }
        // Through a door into another game: once its animation has played, freeze
        // here and switch (at most ~2 s, in case the screen never goes dark).
        if let Some((ti, end, to_door, frames)) = self.games[gi].leaving.take() {
            if frames < 120 && !self.games[gi].adapter.door_faded(mem) {
                self.games[gi].leaving = Some((ti, end, to_door, frames + 1));
                return (None, notes);
            }
            self.games[gi].mode = Mode::Frozen;
            self.games[ti].arrival = Some(end);
            let to_game = self.games[ti].id.clone();
            self.current = Some(to_game.clone());
            notes.push(Notice::Door { from: self.games[gi].name.clone(), to: self.games[ti].name.clone(), door: to_door });
            return (Some(to_game), notes);
        }
        let Some(t) = self.games[gi].adapter.transition(mem) else { return (None, notes) };
        let g = &mut self.games[gi];
        match g.mode {
            // First transition after its opening / title screen: off to where the door led.
            Mode::Pending { door, side } => {
                let end = DoorEnd { door, side };
                g.adapter.redirect(mem, &end);
                g.mode = Mode::Playing;
                g.via_door = true;
                let door = g.door_names.get(end.door).cloned().unwrap_or_default();
                append_event(&self.run_dir, serde_json::json!({ "event": "arrived", "game": game, "door": door }));
                (None, notes)
            }
            Mode::Fresh | Mode::Frozen | Mode::Idle => {
                g.mode = Mode::Playing;
                (None, notes)
            }
            Mode::Playing => {
                let Some((di, side)) = t.door else { return (None, notes) };
                let door = g.door_names[di].clone();
                let key = (game.to_string(), door.clone());
                // Outside door: leads inside its linked door. Way out: leads to the
                // outside of the door whose outside leads in here.
                let oneway = self.oneway_links.get(&key).cloned();
                let (to_game, to_door, to_side) = match side {
                    Side::Outside if oneway.is_some() => oneway.clone().unwrap(),
                    Side::Outside => match self.door_links.get(&key) {
                        Some((tg, td)) => (tg.clone(), td.clone(), Side::Outside),
                        None => return (None, notes),
                    },
                    Side::Inside => match self.door_from.get(&key) {
                        Some((fg, fd)) => (fg.clone(), fd.clone(), Side::Inside),
                        None => return (None, notes),
                    },
                };
                let Some(ti) = self.games.iter().position(|x| x.id == to_game) else { return (None, notes) };
                let Some(&tdi) = self.games[ti].door_index.get(&to_door) else { return (None, notes) };
                let end = DoorEnd { door: tdi, side: to_side };
                self.games[gi].via_door = true;
                append_event(
                    &self.run_dir,
                    if oneway.is_some() {
                        // A warp song or owl: lands at (to_door, to_side), no way back.
                        serde_json::json!({ "event": "door", "game": game, "door": door, "side": side, "oneway": true,
                                            "to_game": to_game, "to_door": to_door, "to_side": to_side })
                    } else {
                        serde_json::json!({ "event": "door", "game": game, "door": door, "side": side,
                                            "to_game": to_game, "to_door": to_door })
                    },
                );
                if ti == gi {
                    self.games[gi].adapter.redirect(mem, &end);
                    return (None, notes);
                }
                self.games[gi].leaving = Some((ti, end, to_door, 0));
                self.watch(game, mem)
            }
        }
    }

    /// Follow the player around for the run map: log moves between rooms that
    /// didn't go through a shuffled door (those are logged as doors already).
    fn follow(&mut self, gi: usize, mem: &mut dyn Memory, notes: &mut Vec<Notice>) {
        let g = &mut self.games[gi];
        let Some(w) = g.adapter.locate(mem) else { return };
        if let Some(h) = w.hint {
            g.hint = g.hint.max(Some(h));
            g.calm = 0;
        }
        if !w.normal {
            g.left = true;
            g.calm = 0;
            return;
        }
        // Unnamed spots (fields between rooms): keep going.
        let Some(place) = w.place else { return };
        if g.here.as_deref() == Some(place.as_str()) && !g.via_door {
            // Still here: a battle or menu is over. A door/warp hint can come a
            // few frames before the game leaves ordinary play, so it's kept a
            // while (and dropped if nothing happens: stairs within the room).
            g.left = false;
            g.calm += 1;
            if g.calm > 180 {
                g.hint = None;
            }
            return;
        }
        if !g.via_door && g.here.is_some() {
            let how = match g.hint {
                Some(MoveKind::Jump) => MoveKind::Jump,
                Some(MoveKind::Fixed) => MoveKind::Fixed,
                _ if g.left => MoveKind::Jump,
                _ => MoveKind::Walk,
            };
            append_event(
                &self.run_dir,
                serde_json::json!({ "event": "moved", "game": g.id, "from": g.here, "to": place, "how": how }),
            );
        }
        // A spawn room for the first time: it can be teleported to from now on.
        for sp in g.spawns.iter().filter(|sp| sp.place == place) {
            if g.unlocked.insert(sp.id.clone()) {
                append_event(
                    &self.run_dir,
                    serde_json::json!({ "event": "spawn", "game": g.id, "spawn": sp.id, "name": sp.name, "place": sp.place }),
                );
                notes.push(Notice::SpawnUnlocked { game: g.name.clone(), name: sp.name.clone() });
            }
        }
        g.here = Some(place);
        g.hint = None;
        g.left = false;
        g.calm = 0;
        g.via_door = false;
    }

    /// Ask for a teleport to one of `game`'s spawn rooms (it must have been to it).
    /// It happens once the game being played is in ordinary play; asking again
    /// replaces it. Door runs only.
    pub fn request_teleport(&mut self, game: &str, spawn: &str) -> Result<(), String> {
        if !self.doors_on() {
            return Err("teleports are for door runs".into());
        }
        let gi = self.games.iter().position(|g| g.id == game).ok_or("no such game in this run")?;
        let g = &self.games[gi];
        let si = g.spawns.iter().position(|s| s.id == spawn).ok_or("no such spawn room")?;
        if !g.unlocked.contains(spawn) {
            return Err(format!("you haven't been to {} yet", g.spawns[si].name));
        }
        self.teleport = Some((gi, si));
        Ok(())
    }

    pub fn cancel_teleport(&mut self) {
        self.teleport = None;
    }

    /// The teleport waiting to happen: (game name, room name).
    pub fn teleport_pending(&self) -> Option<(String, String)> {
        let (gi, si) = self.teleport?;
        let g = &self.games[gi];
        Some((g.name.clone(), g.spawns.get(si)?.name.clone()))
    }

    /// The asked-for teleport, if game `gi` (being played) can go now. Within the
    /// game: it warps there. Into another: this game is left frozen where it is
    /// (`Idle`) and the game to switch to is returned; `arrive` warps it.
    fn start_teleport(&mut self, gi: usize, mem: &mut dyn Memory, notes: &mut Vec<Notice>) -> Option<String> {
        let (ti, si) = self.teleport?;
        let g = &mut self.games[gi];
        if g.mode != Mode::Playing || g.leaving.is_some() || g.jump.is_some() || self.current.as_deref() != Some(g.id.as_str()) {
            return None;
        }
        if !g.adapter.teleport_ready(mem) {
            return None;
        }
        self.teleport = None;
        let from = self.games[gi].id.clone();
        let (to, sp) = (self.games[ti].id.clone(), self.games[ti].spawns[si].clone());
        append_event(
            &self.run_dir,
            serde_json::json!({ "event": "teleport", "game": to, "spawn": sp.id, "place": sp.place, "from_game": from }),
        );
        self.games[ti].jump = Some(Jump::Spawn { spawn: si });
        if ti == gi {
            self.try_jump(gi, mem, notes);
            return None;
        }
        self.games[gi].mode = Mode::Idle;
        self.current = Some(to.clone());
        Some(to)
    }

    /// Start game `gi`'s waiting warp, if it can now (else it's tried again next frame).
    fn try_jump(&mut self, gi: usize, mem: &mut dyn Memory, notes: &mut Vec<Notice>) {
        let g = &mut self.games[gi];
        let Some(j) = g.jump else { return };
        let target = match j {
            Jump::Spawn { spawn } => match g.spawns.get(spawn) {
                Some(sp) => sp.target.clone(),
                None => {
                    g.jump = None;
                    return;
                }
            },
            Jump::Door { end } => serde_json::json!({ "door": end.door, "side": end.side }),
        };
        // Frozen on a door: that warp is under way already (it's pointed elsewhere).
        if !g.adapter.teleport(mem, &target, g.mode == Mode::Frozen) {
            return;
        }
        g.jump = None;
        g.mode = Mode::Playing;
        match j {
            Jump::Spawn { spawn } => {
                g.hint = Some(MoveKind::Jump);
                g.calm = 0;
                notes.push(Notice::Teleport { game: g.name.clone(), name: g.spawns[spawn].name.clone() });
            }
            Jump::Door { .. } => g.via_door = true,
        }
    }

    /// Call right after switching to `game` because of `watch`. If the game is
    /// frozen on a door, it's pointed at the arrival now; otherwise (not started
    /// yet) its first transition will be.
    /// A teleport arrives the same way (its warp is started here, or as soon as the
    /// game can).
    pub fn arrive(&mut self, game: &str, mem: &mut dyn Memory) -> Vec<Notice> {
        let mut notes = Vec::new();
        let Some(gi) = self.games.iter().position(|g| g.id == game) else { return notes };
        if self.games[gi].jump.is_some() {
            self.try_jump(gi, mem, &mut notes);
            return notes;
        }
        let g = &mut self.games[gi];
        let Some(end) = g.arrival.take() else { return notes };
        g.via_door = true;
        // External games (SoH) queue the arrival themselves until a save of the run is playing.
        if g.mode == Mode::Frozen || g.adapter.external().is_some() {
            g.adapter.redirect(mem, &end);
            g.mode = Mode::Playing;
        } else if g.mode == Mode::Idle {
            // Left in ordinary play: nothing under way to point elsewhere, so warp.
            g.jump = Some(Jump::Door { end });
            self.try_jump(gi, mem, &mut notes);
        } else {
            g.mode = Mode::Pending { door: end.door, side: end.side };
        }
        notes
    }

    /// Whether the app should play `game`'s opening (call only for a game with
    /// no in-game save yet), and how far: Some(true) = to its first door (door
    /// runs, games you're not in), Some(false) = until you have control.
    pub fn prep_goal(&self, game: &str) -> Option<bool> {
        let g = self.games.iter().find(|g| g.id == game)?;
        if g.mode != Mode::Fresh && g.mode != Mode::Playing {
            return None;
        }
        Some(self.doors_on() && self.current.as_deref() != Some(game))
    }

    /// One frame of playing `game`'s opening: call before running the frame.
    pub fn prep_step(&mut self, game: &str, mem: &mut dyn Memory, frame: u32, attempt: u32) -> Prep {
        let to_door = self.prep_goal(game) == Some(true);
        let Some(g) = self.games.iter_mut().find(|g| g.id == game) else { return Prep::Ready };
        if g.prep_leaving || (to_door && frame > 0 && g.adapter.opening_at_first_door() && g.adapter.transition(mem).is_some()) {
            // Let the door's animation play out first (see `door_faded`).
            if !g.prep_leaving {
                g.prep_leaving = true;
                g.prep_frames = 0;
            }
            g.prep_frames += 1;
            if g.prep_frames < 120 && !g.adapter.door_faded(mem) {
                return Prep::Input(0);
            }
            g.prep_leaving = false;
            g.mode = Mode::Frozen;
            append_event(&self.run_dir, serde_json::json!({ "event": "prepared", "game": game, "frames": frame }));
            return Prep::Ready;
        }
        match g.adapter.prep_input(mem, frame, attempt, to_door) {
            PrepInput::Press(b) => Prep::Input(b),
            PrepInput::InControl => {
                append_event(&self.run_dir, serde_json::json!({ "event": "opening_played", "game": game, "frames": frame }));
                Prep::Ready
            }
            PrepInput::Restart => Prep::Restart,
        }
    }

    pub fn run_dir(&self) -> &Path {
        &self.run_dir
    }

    /// Where every game is (for suspending a door run; saved with the games' states).
    pub fn suspend_info(&self) -> serde_json::Value {
        let modes: HashMap<&str, Mode> = self.games.iter().map(|g| (g.id.as_str(), g.mode)).collect();
        let arrivals: HashMap<&str, DoorEnd> = self.games.iter().filter_map(|g| g.arrival.map(|a| (g.id.as_str(), a))).collect();
        let jumps: HashMap<&str, Jump> = self.games.iter().filter_map(|g| g.jump.map(|j| (g.id.as_str(), j))).collect();
        serde_json::json!({ "modes": modes, "arrivals": arrivals, "jumps": jumps, "current": self.current })
    }

    /// Restore `suspend_info` (after the games' states were loaded back).
    pub fn resume(&mut self, info: &serde_json::Value) {
        if let Ok(modes) = serde_json::from_value::<HashMap<String, Mode>>(info["modes"].clone()) {
            for g in &mut self.games {
                if let Some(m) = modes.get(&g.id) {
                    g.mode = *m;
                }
            }
        }
        if let Ok(arr) = serde_json::from_value::<HashMap<String, DoorEnd>>(info["arrivals"].clone()) {
            for g in &mut self.games {
                g.arrival = arr.get(&g.id).copied();
            }
        }
        if let Ok(j) = serde_json::from_value::<HashMap<String, Jump>>(info["jumps"].clone()) {
            for g in &mut self.games {
                g.jump = j.get(&g.id).copied();
            }
        }
        if let Some(c) = info["current"].as_str() {
            self.current = Some(c.to_string());
        }
    }

    pub fn progress(&self) -> Vec<GameProgress> {
        self.games
            .iter()
            .map(|g| GameProgress {
                id: g.id.clone(),
                name: g.name.clone(),
                checked: g.checked.iter().filter(|l| g.contents.contains_key(*l)).count(),
                locations: g.contents.keys().filter(|l| g.adapter.trackable(l)).count(),
                pending: g.inbox.len().saturating_sub(g.received.unwrap_or(g.announced)),
                goal: g.goal,
            })
            .collect()
    }

    pub fn complete(&self) -> bool {
        self.complete
    }
}
