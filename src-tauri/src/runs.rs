//! Runs: generating them and keeping them on disk.
//!
//! Layout (decided Dec 2026, see DESIGN.md):
//!   runs/<id>/run.json        what this run is (seed, games, presets, versions)
//!   runs/<id>/spoiler.json    placements + playthrough (hidden in the UI by default)
//!   runs/<id>/events.jsonl    append-only event log
//!   runs/<id>/games/<game>/   patched ROM, in-game save, states/

use crate::games;
use crate::library::{LaunchSpec, Library};
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const GENERATOR_VERSION: &str = env!("CARGO_PKG_VERSION");

/// ROM builders `create` knows (game.json "code.builder"), and runners for external
/// games ("runs.runner"). Keep in step with the matches in `create`; the module check
/// makes sure every manifest names known ones.
#[allow(dead_code)] // read by the module check
pub const BUILDERS: &[&str] = &["gen3", "alttp", "sm", "soh"];
#[allow(dead_code)]
pub const RUNNERS: &[&str] = &["soh"];

/// A generation preset: exported logic + patch data for one option set.
#[derive(Serialize, Clone)]
pub struct PresetInfo {
    pub game: String,
    pub id: String,
    pub name: String,
    /// The game's options (the same for each of its presets), for the new-run form.
    pub options: Vec<modules::OptionDef>,
    pub options_note: Option<String>,
}

/// Every module's presets.
pub fn presets() -> Vec<PresetInfo> {
    games::all()
        .iter()
        .flat_map(|g| {
            g.manifest.presets.iter().map(|p| PresetInfo {
                game: g.id.into(),
                id: p.id.clone(),
                name: p.name.clone(),
                options: g.manifest.options.clone(),
                options_note: g.manifest.options_note.clone(),
            })
        })
        .collect()
}

/// Where module data lives: an installed app has it next to the program (the installer's
/// resources); a build from the source tree reads it straight from there.
pub fn modules_dir() -> PathBuf {
    match installed_dir() {
        Some(dir) => dir.join("modules"),
        None => Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("modules"),
    }
}

/// The program's folder, if it's an installed app (one with its modules beside it).
pub fn installed_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    dir.join("modules").is_dir().then(|| dir.to_path_buf())
}

fn preset_dir(game: &str, preset: &str) -> Result<PathBuf, String> {
    games::find(game).ok_or(format!("unknown game {game}"))?.manifest.preset_dir(preset)
}

#[derive(Serialize, Deserialize, Clone)]
pub struct RunGame {
    pub id: String,
    pub name: String,
    pub preset: String,
    pub logic_sha1: String,
    pub rom_label: String,
    /// What other games call this one in item text ("Hookshot for ALttP").
    #[serde(default)]
    pub slot_name: String,
    /// The player's options, resolved (game.json "options"; FireRed: gender, starter,
    /// level scaling...).
    #[serde(default)]
    pub options: serde_json::Value,
    /// The module's data_version when the run was made (None: made before versions).
    #[serde(default)]
    pub data_version: Option<u32>,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct RunInfo {
    pub format: u32,
    pub id: String,
    pub name: String,
    pub created: u64,
    #[serde(default)]
    pub last_played: Option<u64>,
    pub seed: u64,
    pub generator_version: String,
    pub player_name: String,
    pub games: Vec<RunGame>,
    pub settings: serde_json::Value,
    /// Filled in when listing; not stored.
    #[serde(skip_deserializing, default)]
    pub locations: usize,
    /// Warnings about this run (made with older game data...), worked out when read.
    #[serde(skip_deserializing, default)]
    pub notes: Vec<String>,
}

#[derive(Deserialize)]
pub struct NewRun {
    pub games: Vec<NewRunGame>,
    pub name: Option<String>,
    pub seed: Option<u64>,
    /// Shuffle every game's doors together (doors only: no free switching).
    #[serde(default)]
    pub doors: bool,
    /// Door runs: the game to start in, or "random".
    #[serde(default)]
    pub start: Option<String>,
}

#[derive(Deserialize)]
pub struct NewRunGame {
    pub id: String,
    pub preset: String,
    /// Choices for the game's opening (FireRed: gender, starter).
    #[serde(default)]
    pub options: serde_json::Value,
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn runs_dir(lib: &Library) -> PathBuf {
    lib.data_dir.join("runs")
}

pub use session::append_event;

/// Generate a run: fill items, build each game's ROM, write the run folder.
/// Runs without the library lock held for the slow parts (caller passes what it needs).
pub fn create(lib: &Library, req: NewRun) -> Result<RunInfo, String> {
    if req.games.is_empty() {
        return Err("pick at least one game".into());
    }
    for (i, g) in req.games.iter().enumerate() {
        if req.games[..i].iter().any(|o| o.id == g.id) {
            return Err("each game can only be in a run once (for now)".into());
        }
    }
    // Seeds stay below 2^53 so JavaScript numbers in the UI hold them exactly.
    const MAX_SEED: u64 = (1 << 53) - 1;
    let seed = req.seed.unwrap_or_else(|| {
        SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1)
    }) & MAX_SEED;

    // Load every game's logic and fill them together: items mix across games.
    struct Loaded {
        def: &'static games::GameDef,
        dir: PathBuf,
        logic_text: String,
        /// doors.json (a Studio game's is made with its logic).
        doors_text: Option<String>,
        slot_name: String,
    }
    // The player's options, made concrete (defaults, ranges, "random" from the seed).
    let mut resolved: Vec<(serde_json::Value, serde_json::Value)> = Vec::new();
    let mut loaded = Vec::new();
    for g in &req.games {
        let def = games::find(&g.id).ok_or("unknown game")?;
        let dir = preset_dir(&g.id, &g.preset)?;
        let r = def.manifest.resolve_options(&g.options, seed);
        // A Studio game's logic depends on its options.
        let (logic_text, doors_text) = def.manifest.logic_files(&dir, &r.0, seed)?;
        resolved.push(r);
        loaded.push(Loaded { def, dir, logic_text, doors_text, slot_name: slot_name(&g.id, &g.preset) });
        if def.manifest.code.builder.is_empty() {
            return Err(format!("{} can't be randomized yet", def.name));
        }
    }
    let pairs: Vec<(&str, &str)> = req.games.iter().zip(&loaded).map(|(g, l)| (g.id.as_str(), l.logic_text.as_str())).collect();
    let mut logic = generator::Logic::from_games(&pairs)?;
    let mut settings = generator::Settings { seed, ..Default::default() };
    // FireRed level scaling: the generator works out the order, romgen writes the levels.
    let rom_options: Vec<serde_json::Value> = resolved.iter().map(|r| r.0.clone()).collect();
    for ((g, l), o) in req.games.iter().zip(&loaded).zip(&rom_options) {
        if o["level_scaling"].as_bool() == Some(true) {
            let text = std::fs::read_to_string(l.dir.join("scaling.json"))
                .map_err(|_| format!("{} has no level scaling data for this preset", l.def.name))?;
            settings.scaling.push(generator::ScalingRequest::from_json(&g.id, &text)?);
        }
    }
    // Super Metroid's "round trip" (only counting places you can get back from) is a
    // door-run option; item runs always have it (there's no teleport home there).
    if req.doors {
        for (gi, o) in rom_options.iter().enumerate() {
            if o["round_trip"].as_bool() == Some(false) {
                logic.games[gi].round_trip = false;
            }
        }
    }
    let out = if req.doors {
        let mut doors = generator::Doors::default();
        for (gi, (l, o)) in loaded.iter().zip(&rom_options).enumerate() {
            let text = l.doors_text.as_ref().ok_or_else(|| format!("{} has no door data for this preset", l.def.name))?;
            doors.add_with(gi as u16, text, &door_options(o))?;
        }
        let start = match req.start.as_deref() {
            None | Some("random") => (seed % req.games.len() as u64) as u16,
            Some(id) => req.games.iter().position(|g| g.id == id).ok_or("start game isn't in the run")? as u16,
        };
        generator::generate_with_doors(&logic, &doors, start, &settings)?
    } else {
        generator::generate(&logic, &settings)?
    };
    let slot_names: Vec<String> = loaded.iter().map(|l| l.slot_name.clone()).collect();

    // One ROM per game. Other games' items show up as that game's "AP item".
    let mut roms = Vec::new();
    for ((g, l), o) in req.games.iter().zip(&loaded).zip(&rom_options) {
        let base_rom_path = lib.rom_path(&g.id).ok_or(format!("{} isn't set up", l.def.name))?;
        let (items, slots, elsewhere) = romgen::from_spoiler(&out.spoiler, &g.id, &slot_names);
        if l.def.manifest.code.builder == "soh" {
            // Ship of Harkinian: the "ROM" is the seed file SoH loads.
            let wiring = if req.doors {
                let links = out
                    .spoiler
                    .doors
                    .iter()
                    .filter(|d| d.from_game == g.id && d.to_game == g.id)
                    .map(|d| (d.from.clone(), d.to.clone()))
                    .collect();
                // One-ways within OoT are SoH overrides; ones into other games the app handles.
                let oneways = out
                    .spoiler
                    .oneways
                    .iter()
                    .filter(|d| d.from_game == g.id && d.to_game == g.id)
                    .map(|d| (d.from.clone(), d.to.clone(), d.side == "outside"))
                    .collect();
                let opts = door_options(o);
                Some(romgen::soh::DoorWiring {
                    doors: romgen::soh::load_doors(&l.dir)?,
                    oneways: romgen::soh::load_oneways(&l.dir)?,
                    links,
                    oneway_links: oneways,
                    overworld: opts.overworld,
                    warp_songs: opts.warp_songs.is_some(),
                    owls: opts.owls.is_some(),
                })
            } else {
                None
            };
            roms.push(romgen::soh::Preset::load(&l.dir)?.build(&items, &slots, seed, wiring.as_ref())?);
            continue;
        }
        let base_rom = std::fs::read(&base_rom_path).map_err(|e| e.to_string())?;
        let rom = match l.def.manifest.code.builder.as_str() {
            "gen3" | "frlg" => {
                let levels = romgen::gen3_levels::Levels {
                    order: out.spoiler.level_order.get(&g.id).cloned(),
                    trainer_percent: o["trainer_levels"].as_u64().unwrap_or(100) as u32,
                    exp_percent: o["exp_multiplier"].as_u64().unwrap_or(100) as u16,
                };
                romgen::gen3::Preset::load(&l.dir)?.build_for_play(&base_rom, &items, &slots, &levels)?
            }
            "alttp" => romgen::alttp::Preset::load(&l.dir)?.build(&base_rom, &items, &slots, &elsewhere)?,
            "sm" => romgen::sm::Preset::load(&l.dir)?.build(&base_rom, &items, &slots, &romgen::sm::own_items(&out.spoiler, &g.id))?,
            other => return Err(format!("{}: no ROM builder called {other:?} in this app", l.def.name)),
        };
        roms.push(rom);
    }

    // Folder name: date + games + short id from the seed.
    let created = now();
    let ids: Vec<&str> = req.games.iter().map(|g| g.id.as_str()).collect();
    let id = format!("{}_{}_{:06x}", date_string(created), ids.join("+"), seed & 0xFF_FFFF);
    let run_dir = runs_dir(lib).join(&id);
    let mut run_games = Vec::new();
    for (((g, l), rom), (ro, oo)) in req.games.iter().zip(&loaded).zip(&roms).zip(&resolved) {
        let game_dir = run_dir.join("games").join(&g.id);
        if let Some(runner) = l.def.runner() {
            let exe = lib.rom_path(&g.id).ok_or(format!("{} isn't set up", l.def.name))?;
            match runner {
                "soh" => crate::soh::write_home(&game_dir, &exe, &lib.data_dir, rom, session::sail::DEFAULT_PORT)?,
                other => return Err(format!("{}: no runner called {other:?} in this app", l.def.name)),
            }
        } else {
            std::fs::create_dir_all(game_dir.join("states")).map_err(|e| e.to_string())?;
            std::fs::write(game_dir.join(format!("rom.{}", l.def.rom_exts[0])), rom).map_err(|e| e.to_string())?;
        }
        run_games.push(RunGame {
            id: g.id.clone(),
            name: l.def.name.into(),
            preset: g.preset.clone(),
            logic_sha1: Sha1::digest(l.logic_text.as_bytes()).iter().map(|b| format!("{b:02x}")).collect(),
            rom_label: lib.entries().into_iter().find(|e| e.id == g.id).and_then(|e| e.rom).map(|r| r.label).unwrap_or_default(),
            slot_name: l.slot_name.clone(),
            options: merge(oo.clone(), ro),
            data_version: Some(l.def.manifest.data_version),
        });
    }
    std::fs::write(run_dir.join("spoiler.json"), serde_json::to_string_pretty(&out.spoiler).unwrap())
        .map_err(|e| e.to_string())?;

    let default_name = if loaded.len() == 1 {
        format!("{} run", loaded[0].def.name)
    } else {
        format!("{} crossover", slot_names.join(" + "))
    };
    let info = RunInfo {
        format: 1,
        id: id.clone(),
        name: req.name.filter(|n| !n.trim().is_empty()).unwrap_or(default_name),
        created,
        last_played: None,
        seed,
        generator_version: GENERATOR_VERSION.into(),
        player_name: "Player".into(),
        games: run_games,
        settings: serde_json::json!({
            "doors": req.doors,
            "start_game": out.spoiler.start_game,
            "start_random": req.doors && matches!(req.start.as_deref(), None | Some("random")),
        }),
        locations: out.spoiler.placements.len(),
        notes: Vec::new(),
    };
    write_info(&run_dir, &info)?;
    append_event(&run_dir, serde_json::json!({ "event": "created", "seed": seed }));
    Ok(info)
}

fn merge(a: serde_json::Value, b: &serde_json::Value) -> serde_json::Value {
    match (a, b) {
        (serde_json::Value::Object(mut a), serde_json::Value::Object(b)) => {
            a.extend(b.clone());
            serde_json::Value::Object(a)
        }
        (serde_json::Value::Null, b) => b.clone(),
        (a, _) => a,
    }
}

/// Short name for a game in a run, used in in-game item text. ALttP's HUD
/// only shows letters and digits, so keep these plain.
fn slot_name(game: &str, preset: &str) -> String {
    games::find(game)
        .and_then(|g| g.manifest.preset(preset))
        .map(|p| p.slot_name.clone())
        .unwrap_or_else(|| game.into())
}

fn write_info(run_dir: &Path, info: &RunInfo) -> Result<(), String> {
    std::fs::write(run_dir.join("run.json"), serde_json::to_string_pretty(info).unwrap()).map_err(|e| e.to_string())
}

fn read_info(run_dir: &Path) -> Option<RunInfo> {
    let mut info: RunInfo = serde_json::from_str(&std::fs::read_to_string(run_dir.join("run.json")).ok()?).ok()?;
    if let Ok(s) = std::fs::read_to_string(run_dir.join("spoiler.json")) {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&s) {
            info.locations = v["placements"].as_array().map(|a| a.len()).unwrap_or(0);
        }
    }
    info.notes = notes(&info);
    Some(info)
}

/// What a player should know before playing an older run: the app keeps going
/// with the current data, it doesn't refuse.
fn notes(info: &RunInfo) -> Vec<String> {
    let mut out = Vec::new();
    for g in &info.games {
        match games::find(&g.id) {
            None => out.push(format!("{} isn't in this version of the app.", g.name)),
            Some(def) => {
                if let Some(v) = g.data_version.filter(|&v| v != def.manifest.data_version) {
                    out.push(format!(
                        "Made with {} data version {v} (now {}): it still plays, but some things, like the map, may look off.",
                        def.name, def.manifest.data_version
                    ));
                }
            }
        }
    }
    out
}

pub fn list(lib: &Library) -> Vec<RunInfo> {
    let mut runs: Vec<RunInfo> = std::fs::read_dir(runs_dir(lib))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| read_info(&e.path()))
        .collect();
    runs.sort_by_key(|r| std::cmp::Reverse(r.last_played.unwrap_or(r.created)));
    runs
}

pub fn spoiler(lib: &Library, id: &str) -> Result<serde_json::Value, String> {
    let text = std::fs::read_to_string(runs_dir(lib).join(safe(id)?).join("spoiler.json")).map_err(|e| e.to_string())?;
    serde_json::from_str(&text).map_err(|e| e.to_string())
}

pub fn delete(lib: &Library, id: &str) -> Result<(), String> {
    std::fs::remove_dir_all(runs_dir(lib).join(safe(id)?)).map_err(|e| e.to_string())
}

/// What the emulator needs to play a run (and marks it as played).
pub fn launch_specs(lib: &Library, id: &str) -> Result<(Vec<LaunchSpec>, String), String> {
    let run_dir = runs_dir(lib).join(safe(id)?);
    let mut info = read_info(&run_dir).ok_or("run not found")?;
    let mut specs = Vec::new();
    for g in &info.games {
        let def = games::find(&g.id).ok_or("unknown game")?;
        if def.external {
            continue; // runs as its own program (see external_games)
        }
        let base = lib.launch_spec(&g.id)?; // core path etc.
        let game_dir = run_dir.join("games").join(&g.id);
        specs.push(LaunchSpec {
            rom_path: game_dir.join(format!("rom.{}", def.rom_exts[0])),
            save_dir: game_dir.clone(),
            states_dir: game_dir.join("states"),
            ..base
        });
    }
    info.last_played = Some(now());
    write_info(&run_dir, &info)?;
    append_event(&run_dir, serde_json::json!({ "event": "session_start" }));
    let first = specs.first().map(|s| s.id.clone()).unwrap_or_default();
    Ok((specs, first))
}

/// A run's games that run as their own program: (game id, program, run folder for it).
pub fn external_games(lib: &Library, id: &str) -> Result<Vec<(String, PathBuf, PathBuf)>, String> {
    let run_dir = runs_dir(lib).join(safe(id)?);
    let info = read_info(&run_dir).ok_or("run not found")?;
    let mut out = Vec::new();
    for g in &info.games {
        let def = games::find(&g.id).ok_or("unknown game")?;
        if def.external {
            let exe = lib.rom_path(&g.id).ok_or(format!("{} isn't set up in the Library", def.name))?;
            out.push((g.id.clone(), exe, run_dir.join("games").join(&g.id)));
        }
    }
    Ok(out)
}

/// Ship of Harkinian settings a run changed (from the settings new runs start with):
/// which of its external games have them.
pub fn changed_settings(lib: &Library, id: &str) -> Result<Vec<String>, String> {
    Ok(external_games(lib, id)?
        .into_iter()
        .filter(|(g, exe, home)| g == "soh" && crate::soh::changed_settings(&lib.data_dir, exe, home).is_some())
        .map(|(g, _, _)| g)
        .collect())
}

/// Keep a run's changed SoH settings as the settings for new runs, or for this run only.
pub fn keep_settings(lib: &Library, id: &str, as_default: bool) -> Result<(), String> {
    for (g, exe, home) in external_games(lib, id)? {
        if g == "soh" {
            crate::soh::keep_settings(&lib.data_dir, &exe, &home, as_default)?;
        }
    }
    Ok(())
}

/// The play session for a run (location checks + item delivery between games).
pub fn open_session(lib: &Library, id: &str) -> Result<session::Session, String> {
    let run_dir = runs_dir(lib).join(safe(id)?);
    let info = read_info(&run_dir).ok_or("run not found")?;
    let mut setups = Vec::new();
    for g in &info.games {
        let def = games::find(&g.id).ok_or("unknown game")?;
        setups.push(session::GameSetup {
            id: g.id.clone(),
            adapter: def.manifest.code.adapter.clone(),
            name: if g.slot_name.is_empty() { slot_name(&g.id, &g.preset) } else { g.slot_name.clone() },
            preset_dir: preset_dir(&g.id, &g.preset)?,
            rom_path: run_dir.join("games").join(&g.id).join(format!("rom.{}", def.rom_exts[0])),
            player_name: info.player_name.clone(),
            options: if def.runner() == Some("soh") {
                // Where the run's SoH folder is and which saves belong to it.
                merge(
                    g.options.clone(),
                    &serde_json::json!({
                        "home": run_dir.join("games").join(&g.id).to_string_lossy(),
                        "seed_tag": crate::soh::seed_tag(info.seed),
                        "port": session::sail::DEFAULT_PORT,
                    }),
                )
            } else {
                g.options.clone()
            },
        });
    }
    session::Session::open(&run_dir, &setups)
}

/// What a game's door run shuffles, from its resolved options (OoT's "overworld",
/// "warp_songs", "owls"; other games have none and get the defaults).
fn door_options(o: &serde_json::Value) -> generator::DoorOptions {
    let scope = |k: &str| match o[k].as_str() {
        Some("game") => Some(generator::Scope::Game),
        Some("all") => Some(generator::Scope::All),
        _ => None,
    };
    generator::DoorOptions { overworld: o["overworld"].as_bool().unwrap_or(true), warp_songs: scope("warp_songs"), owls: scope("owls") }
}

/// The run map (door runs): rooms visited and the doors found, from the event log.
pub fn map(lib: &Library, id: &str) -> Result<crate::map::MapData, String> {
    let run_dir = runs_dir(lib).join(safe(id)?);
    let info = read_info(&run_dir).ok_or("run not found")?;
    let games: Vec<(String, String, PathBuf)> = info
        .games
        .iter()
        .map(|g| {
            let name = if g.slot_name.is_empty() { slot_name(&g.id, &g.preset) } else { g.slot_name.clone() };
            Ok((g.id.clone(), name, preset_dir(&g.id, &g.preset)?))
        })
        .collect::<Result<_, String>>()?;
    let tgames: Vec<crate::tracking::Game> = games
        .iter()
        .zip(&info.games)
        .map(|((id, _, dir), g)| crate::tracking::Game {
            id: id.clone(),
            dir: dir.clone(),
            round_trip: round_trip(g),
            options: g.options.clone(),
            seed: info.seed,
        })
        .collect();
    // What's in logic: worth showing even if it fails (old run, changed preset).
    let status = crate::tracking::status(&run_dir, &tgames).map_err(|e| eprintln!("run map logic: {e}")).ok();
    let with_maps = crate::tracker::rooms_with_maps(&games.iter().map(|(id, _, d)| (id.clone(), d.clone())).collect::<Vec<_>>());
    crate::map::build(&run_dir, &games, status.as_deref(), &with_maps)
}

/// Super Metroid's "round trip" door-run option (on unless the run turned it off).
fn round_trip(g: &RunGame) -> bool {
    g.options["round_trip"].as_bool() != Some(false)
}

/// The run's games: (id, preset dir).
fn run_game_dirs(lib: &Library, id: &str) -> Result<(PathBuf, Vec<crate::tracking::Game>), String> {
    let run_dir = runs_dir(lib).join(safe(id)?);
    let info = read_info(&run_dir).ok_or("run not found")?;
    let games = info
        .games
        .iter()
        .map(|g| {
            Ok(crate::tracking::Game {
                id: g.id.clone(),
                dir: preset_dir(&g.id, &g.preset)?,
                round_trip: round_trip(g),
                options: g.options.clone(),
                seed: info.seed,
            })
        })
        .collect::<Result<_, String>>()?;
    Ok((run_dir, games))
}

/// A room of the run map, with its real map(s) and pins ("game|place").
pub fn room(lib: &Library, id: &str, room: &str) -> Result<crate::tracker::RoomView, String> {
    let (run_dir, games) = run_game_dirs(lib, id)?;
    let (game, place) = room.split_once('|').ok_or("bad room id")?;
    let g = games.iter().find(|g| g.id == game).ok_or("game isn't in the run")?;
    let status = crate::tracking::status(&run_dir, &games).ok();
    crate::tracker::room_view(game, &g.dir, place, status.as_deref())
}

/// An image from a game's tracker pack.
pub fn tracker_image(lib: &Library, id: &str, game: &str, img: &str) -> Result<Vec<u8>, String> {
    let (_, games) = run_game_dirs(lib, id)?;
    let g = games.iter().find(|g| g.id == game).ok_or("game isn't in the run")?;
    crate::tracker::image(&g.dir, img)
}

pub fn map_save_positions(lib: &Library, id: &str, positions: &std::collections::HashMap<String, [f32; 2]>) -> Result<(), String> {
    crate::map::save_positions(&runs_dir(lib).join(safe(id)?), positions)
}

fn safe(id: &str) -> Result<&str, String> {
    if id.is_empty() || id.contains(['/', '\\']) || id.contains("..") {
        Err("bad run id".into())
    } else {
        Ok(id)
    }
}

/// YYYY-MM-DD from a unix timestamp (UTC), no date library needed.
fn date_string(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    // Civil-from-days (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!("{y:04}-{m:02}-{d:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Needs the dev data dir with both ROMs installed; skipped otherwise.
    #[test]
    fn two_game_run_is_created() {
        let Some(home) = std::env::var_os("ERRANDO_TEST_DATA") else { return };
        let lib = Library::open(PathBuf::from(home));
        let req = NewRun {
            games: vec![
                NewRunGame { id: "frlg".into(), preset: "firered".into(), options: serde_json::Value::Null },
                NewRunGame { id: "alttp".into(), preset: "open".into(), options: serde_json::Value::Null },
            ],
            name: None,
            seed: Some(42),
            doors: false,
            start: None,
        };
        let t = std::time::Instant::now();
        let info = create(&lib, req).expect("create");
        println!("created {} in {:.0} ms", info.id, t.elapsed().as_secs_f64() * 1e3);
        let dir = runs_dir(&lib).join(&info.id);
        assert!(dir.join("games/frlg/rom.gba").exists() && dir.join("games/alttp/rom.sfc").exists());
        assert_eq!(info.games.iter().map(|g| g.slot_name.as_str()).collect::<Vec<_>>(), ["FireRed", "ALttP"]);
        let (specs, first) = launch_specs(&lib, &info.id).expect("launch");
        assert_eq!((specs.len(), first.as_str()), (2, "frlg"));
        let sess = open_session(&lib, &info.id).expect("session");
        let p = sess.progress();
        assert_eq!(p.iter().map(|g| g.name.as_str()).collect::<Vec<_>>(), ["FireRed", "ALttP"]);
        println!("session: {}", serde_json::to_string(&p).unwrap());
        delete(&lib, &info.id).unwrap();

        // Same with doors shuffled, random start.
        let req = NewRun {
            games: vec![
                NewRunGame { id: "frlg".into(), preset: "firered".into(), options: serde_json::Value::Null },
                NewRunGame { id: "alttp".into(), preset: "open".into(), options: serde_json::Value::Null },
            ],
            name: None,
            seed: Some(7),
            doors: true,
            start: Some("random".into()),
        };
        let info = create(&lib, req).expect("create door run");
        let sess = open_session(&lib, &info.id).expect("session");
        assert!(sess.doors_on());
        println!("door run starts in {:?}", sess.current_game());
        delete(&lib, &info.id).unwrap();
    }

    /// Makes a FireRed + Emerald door run (start FireRed) for crates/session's
    /// gen3sim example and leaves it in place. Needs ERRANDO_TEST_DATA and
    /// ERRANDO_EMERALD_ROM; skipped otherwise.
    #[test]
    fn emerald_door_run_for_sim() {
        let (Some(home), Some(rom)) = (std::env::var_os("ERRANDO_TEST_DATA"), std::env::var_os("ERRANDO_EMERALD_ROM")) else { return };
        let mut lib = Library::open(PathBuf::from(home));
        lib.install_rom("emerald", Path::new(&rom)).expect("install Emerald");
        let req = NewRun {
            games: vec![
                NewRunGame { id: "frlg".into(), preset: "firered".into(), options: serde_json::Value::Null },
                NewRunGame { id: "emerald".into(), preset: "emerald".into(), options: serde_json::json!({"gender": "girl", "starter": "mudkip"}) },
            ],
            name: None,
            seed: Some(11),
            doors: true,
            start: Some("frlg".into()),
        };
        let info = create(&lib, req).expect("create door run");
        println!("RUN {}", runs_dir(&lib).join(&info.id).display());
    }
}
