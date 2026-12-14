//! Ship of Harkinian runs: the run's SoH folder and launching SoH there.
//!
//! On Windows SoH uses its working directory as its home: config
//! (shipofharkinian.json), saves and seed files all live there, while soh.o2r and
//! the game data (oot.o2r) are found next to soh.exe. So each run gets its own
//! folder (`runs/<id>/games/soh/`) and SoH is started inside it:
//!
//!   games/soh/shipofharkinian.json   the player's own SoH config (copied when the
//!                                    run is made) with Sail on and our seed file picked
//!   games/soh/Randomizer/er-seed.json  the seed (romgen::soh)
//!   games/soh/Save/                  this run's saves
//!
//! (On Linux/macOS SoH reads SHIP_HOME instead; we set both.)
//!
//! **Your SoH settings** (frame rate, controls, enhancements...) live in the app's data
//! folder (`soh/settings.json`) and new runs start from them. Changing settings inside a
//! run only changes that run; when play stops the app asks whether they should become
//! the settings for new runs too. Settings the app sets for runs (the connection, the
//! seed file, window size, ...) aren't part of them (`user_settings`).
//!
//! **Starting:** runs boot to the file select, and the Metro build opens file 1 itself
//! (made from the seed the first time).

use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::Mutex;

pub const SEED_FILE: &str = "er-seed.json";

/// The tag SoH stores in saves made from a run's seed file ("seed" in the spoiler).
pub fn seed_tag(seed: u64) -> String {
    format!("er-{seed}")
}

fn read_json(path: &Path) -> Option<Value> {
    std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).filter(Value::is_object)
}

/// A config without what the app sets for each run: the player's own settings.
pub fn user_settings(config: &Value) -> Value {
    let mut c = config.clone();
    let Some(top) = c.as_object_mut() else { return json!({}) };
    // Window size and place: the app's; the graphics and audio backends are the player's.
    if let Some(w) = top.get_mut("Window").and_then(Value::as_object_mut) {
        w.retain(|k, _| k == "Backend" || k == "AudioBackend");
    }
    if let Some(cv) = top.get_mut("CVars").and_then(Value::as_object_mut) {
        for k in ["gRemote", "gRandoSettings", "gOpenWindows"] {
            cv.remove(k);
        }
        if let Some(g) = cv.get_mut("gGeneral").and_then(Value::as_object_mut) {
            for k in ["SpoilerLog", "HasSeenPresetModal", "RandomizerNewFileDropped", "RandomizerDroppedFile", "OnFileSelectNameEntry"] {
                g.remove(k);
            }
        }
        if let Some(g) = cv.get_mut("gEnhancements").and_then(Value::as_object_mut) {
            g.remove("RememberSaveLocation");
        }
        if let Some(g) = cv.get_mut("gSettings").and_then(Value::as_object_mut) {
            g.remove("BootSequence");
        }
    }
    prune(&mut c);
    c
}

/// Drop empty objects (what's left of a group once the run's own settings are out).
fn prune(v: &mut Value) {
    if let Some(o) = v.as_object_mut() {
        for x in o.values_mut() {
            prune(x);
        }
        o.retain(|_, x| !x.as_object().is_some_and(|m| m.is_empty()));
    }
}

/// The settings new runs start from: the app's copy, or else the SoH install's own.
fn defaults(data_dir: &Path, exe: &Path) -> Value {
    read_json(&data_dir.join("soh").join("settings.json"))
        .or_else(|| exe.parent().and_then(|d| read_json(&d.join("shipofharkinian.json"))))
        .map(|c| user_settings(&c))
        .unwrap_or_else(|| json!({}))
}

/// The run's settings if they differ from the defaults (and from what the player
/// already chose to keep for this run only).
pub fn changed_settings(data_dir: &Path, exe: &Path, home: &Path) -> Option<Value> {
    let current = user_settings(&read_json(&home.join("shipofharkinian.json"))?);
    if current == defaults(data_dir, exe) || read_json(&home.join(KEPT_FILE)).as_ref() == Some(&current) {
        return None;
    }
    Some(current)
}

/// Where a run remembers "these settings are for this run only".
const KEPT_FILE: &str = "metro-run-settings.json";

/// The player decided about the run's changed settings: the defaults for new runs too,
/// or this run only (don't ask again until they change again).
pub fn keep_settings(data_dir: &Path, exe: &Path, home: &Path, as_default: bool) -> Result<(), String> {
    let Some(current) = changed_settings(data_dir, exe, home) else { return Ok(()) };
    let text = serde_json::to_string_pretty(&current).unwrap();
    let path = if as_default {
        std::fs::create_dir_all(data_dir.join("soh")).map_err(|e| e.to_string())?;
        data_dir.join("soh").join("settings.json")
    } else {
        home.join(KEPT_FILE)
    };
    std::fs::write(path, text).map_err(|e| e.to_string())
}

/// Write a run's SoH folder: the seed file and a config from the player's SoH settings.
pub fn write_home(home: &Path, exe: &Path, data_dir: &Path, spoiler: &[u8], port: u16) -> Result<(), String> {
    std::fs::create_dir_all(home.join("Randomizer")).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(home.join("Save")).map_err(|e| e.to_string())?;
    std::fs::write(home.join("Randomizer").join(SEED_FILE), spoiler).map_err(|e| e.to_string())?;

    let mut config = defaults(data_dir, exe);
    if !config.is_object() {
        config = json!({});
    }
    if !config["CVars"].is_object() {
        config["CVars"] = json!({});
    }
    let cvars = &mut config["CVars"];
    for group in ["gGeneral", "gRemote", "gRandoSettings"] {
        if !cvars[group].is_object() {
            cvars[group] = json!({});
        }
    }
    cvars["gRemote"]["Sail"] = json!({ "Enabled": 1, "Host": "127.0.0.1", "Port": port });
    run_settings(cvars);
    let general = cvars["gGeneral"].as_object_mut().unwrap();
    general.insert("SpoilerLog".into(), json!(format!("./Randomizer/{SEED_FILE}")));
    general.insert("HasSeenPresetModal".into(), json!(1));
    general.remove("RandomizerNewFileDropped");
    general.remove("RandomizerDroppedFile");
    // This setting deletes the seed file once it's loaded.
    cvars["gRandoSettings"].as_object_mut().unwrap().remove("DontGenerateSpoiler");
    std::fs::write(home.join("shipofharkinian.json"), serde_json::to_string_pretty(&config).unwrap())
        .map_err(|e| e.to_string())
}

/// Settings every run needs (also applied to older runs' configs at launch).
fn run_settings(cvars: &mut Value) {
    if !cvars["gEnhancements"].is_object() {
        cvars["gEnhancements"] = json!({});
    }
    // Load where you saved (the last entrance taken), not at Link's House / the Temple of Time.
    cvars["gEnhancements"]["RememberSaveLocation"] = json!(1);
    // Straight to the file select (the Metro build opens the run's file from there).
    if !cvars["gSettings"].is_object() {
        cvars["gSettings"] = json!({});
    }
    cvars["gSettings"]["BootSequence"] = json!(2);
}

/// Bring an existing run's config up to date before SoH starts.
fn update_config(home: &Path) {
    let path = home.join("shipofharkinian.json");
    let Some(mut config) = std::fs::read_to_string(&path).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()) else {
        return;
    };
    if !config["CVars"].is_object() {
        return;
    }
    let before = config.clone();
    run_settings(&mut config["CVars"]);
    if config != before {
        let _ = std::fs::write(&path, serde_json::to_string_pretty(&config).unwrap());
    }
}

/// SoH programs we started, by run folder (so a run doesn't start a second copy).
static RUNNING: Mutex<Option<HashMap<PathBuf, Child>>> = Mutex::new(None);

/// Start SoH for a run (unless it's already running for it). With `parent` (a native
/// window handle), the Metro build draws inside that window.
pub fn launch(exe: &Path, home: &Path, parent: isize) -> Result<bool, String> {
    let exe = &current_exe(exe);
    let mut running = RUNNING.lock().unwrap();
    let running = running.get_or_insert_with(HashMap::new);
    if let Some(child) = running.get_mut(home) {
        if matches!(child.try_wait(), Ok(None)) {
            return Ok(false);
        }
    }
    if !home.join("shipofharkinian.json").exists() {
        return Err("this run's Ship of Harkinian folder is missing".into());
    }
    update_config(home);
    // The run's player name, for the save file the Metro build makes.
    let name = home
        .parent()
        .and_then(Path::parent)
        .and_then(|run| read_json(&run.join("run.json")))
        .and_then(|r| r["player_name"].as_str().map(String::from))
        .unwrap_or_default();
    // Metro 5+ (soh-metro.exe) shows and hides its own window when the app asks.
    crate::embed::set_self_shown(is_metro_exe(exe));
    let mut cmd = Command::new(exe);
    cmd.current_dir(home).env("SHIP_HOME", home).env("METRO_AUTOPLAY", "1").env("METRO_PLAYER_NAME", name);
    if parent != 0 {
        cmd.env("METRO_PARENT_HWND", parent.to_string());
    }
    let child = cmd.spawn()
        .map_err(|e| format!("couldn't start Ship of Harkinian: {e}"))?;
    // When it was started (its own log says when it got going: the gap is Windows
    // checking the program before it runs).
    if let Some(run) = home.parent().and_then(Path::parent) {
        session::append_event(run, serde_json::json!({ "event": "external_started", "game": "soh", "exe": exe.file_name().and_then(|n| n.to_str()) }));
    }
    running.insert(home.to_path_buf(), child);
    Ok(true)
}

/// Process ids of the SoH programs we started (to find their game windows).
#[cfg_attr(not(windows), allow(dead_code))]
pub fn pids() -> Vec<u32> {
    let mut running = RUNNING.lock().unwrap();
    let Some(r) = running.as_mut() else { return Vec::new() };
    r.values_mut().filter_map(|c| matches!(c.try_wait(), Ok(None)).then(|| c.id())).collect()
}

/// Close the SoH programs left running for other runs (each keeps running, hidden, after
/// its run stops, so coming back is quick). Their saves were written when they stopped.
/// Without this, an older run's SoH would still hold the connection and its save.
pub fn close_others(keep: &[PathBuf]) {
    if let Some(running) = RUNNING.lock().unwrap().as_mut() {
        running.retain(|home, child| {
            let mine = keep.contains(home);
            if !mine {
                let _ = child.kill();
                let _ = child.wait();
            }
            mine
        });
    }
}

/// Close every SoH we started (when the app exits: their windows live inside ours).
pub fn kill_all() {
    if let Some(running) = RUNNING.lock().unwrap().as_mut() {
        for (_, mut child) in running.drain() {
            let _ = child.kill();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn home_keeps_player_settings_and_turns_on_sail() {
        let dir = std::env::temp_dir().join(format!("soh_home_test_{}", std::process::id()));
        let install = dir.join("install");
        std::fs::create_dir_all(&install).unwrap();
        std::fs::write(
            install.join("shipofharkinian.json"),
            r#"{"CVars":{"gGeneral":{"SpoilerLog":"./Randomizer/x.json","RandomizerNewFileDropped":1},
                "gRandoSettings":{"DontGenerateSpoiler":1,"Other":2},"gSettings":{"Volume":3}},"Window":{"Width":800}}"#,
        )
        .unwrap();
        let home = dir.join("run");
        let data = dir.join("data");
        write_home(&home, &install.join("soh.exe"), &data, b"{}", 43384).unwrap();
        let c: Value = serde_json::from_str(&std::fs::read_to_string(home.join("shipofharkinian.json")).unwrap()).unwrap();
        assert_eq!(c["CVars"]["gRemote"]["Sail"]["Enabled"], 1);
        assert_eq!(c["CVars"]["gGeneral"]["SpoilerLog"], "./Randomizer/er-seed.json");
        assert!(c["CVars"]["gGeneral"]["RandomizerNewFileDropped"].is_null());
        assert!(c["CVars"]["gRandoSettings"]["DontGenerateSpoiler"].is_null());
        assert_eq!(c["CVars"]["gSettings"]["Volume"], 3);
        assert_eq!(c["CVars"]["gSettings"]["BootSequence"], 2);
        assert!(c["Window"]["Width"].is_null(), "the app sizes the window");
        assert_eq!(c["CVars"]["gEnhancements"]["RememberSaveLocation"], 1);
        assert!(home.join("Randomizer/er-seed.json").exists());
        assert!(home.join("Save").is_dir());
        let exe = install.join("soh.exe");

        // Same settings as the install: nothing to ask.
        assert!(changed_settings(&data, &exe, &home).is_none());
        // Changing frame rate in the run: asked; "this run only" stops the asking.
        let mut c2 = c.clone();
        c2["CVars"]["gSettings"]["InterpolationFPS"] = json!(60);
        std::fs::write(home.join("shipofharkinian.json"), c2.to_string()).unwrap();
        assert!(changed_settings(&data, &exe, &home).is_some());
        keep_settings(&data, &exe, &home, false).unwrap();
        assert!(changed_settings(&data, &exe, &home).is_none());
        // "For new runs": the next run starts with it.
        c2["CVars"]["gSettings"]["InterpolationFPS"] = json!(120);
        std::fs::write(home.join("shipofharkinian.json"), c2.to_string()).unwrap();
        keep_settings(&data, &exe, &home, true).unwrap();
        let home2 = dir.join("run2");
        write_home(&home2, &exe, &data, b"{}", 43384).unwrap();
        let c3: Value = serde_json::from_str(&std::fs::read_to_string(home2.join("shipofharkinian.json")).unwrap()).unwrap();
        assert_eq!(c3["CVars"]["gSettings"]["InterpolationFPS"], 120);
        assert_eq!(c3["CVars"]["gRemote"]["Sail"]["Enabled"], 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// The Metro version of the build at `dir` (its metro.txt: "metro <version> <commit>").
pub fn metro_version(dir: &Path) -> Option<u32> {
    let text = std::fs::read_to_string(dir.join("metro.txt")).ok()?;
    let mut words = text.split_whitespace();
    (words.next()? == "metro").then_some(())?;
    words.next()?.parse().ok()
}

/// Whether SoH at `exe` still needs its game data made from the player's ROM.
pub fn needs_game_data(exe: &Path) -> bool {
    let dir = exe.parent().unwrap_or(Path::new("."));
    !dir.join("oot.o2r").exists() && !dir.join("oot-mq.o2r").exists()
}

fn min_version(def: &crate::games::GameDef) -> u32 {
    match &def.manifest.runs {
        modules::Runs::External { min_version: Some(v), .. } => *v,
        _ => 0,
    }
}

/// Whether `path` is a usable Ship of Harkinian: the Metro build's soh.exe (new enough
/// for this app) with soh.o2r and the game data it made from the player's ROM (oot.o2r
/// or oot-mq.o2r) beside it.
pub fn check_install(def: &crate::games::GameDef, path: &Path) -> crate::library::RomCheck {
    use crate::library::RomCheck;
    let fail = |message: String| RomCheck { ok: false, label: String::new(), verified: false, rando_ready: false, message };
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("").to_ascii_lowercase();
    if !name.starts_with("soh") || !name.ends_with(".exe") {
        return fail("Pick soh-metro.exe (soh.exe in older builds) from your Ship of Harkinian folder.".into());
    }
    let dir = path.parent().unwrap_or(Path::new("."));
    if !dir.join("metro.txt").exists() {
        return fail(
            "This is a regular Ship of Harkinian. Runs need the Metro build (soh-metro-windows), which draws inside the app."
                .into(),
        );
    }
    let need = min_version(def);
    match metro_version(dir) {
        Some(v) if v >= need => {}
        found => {
            let found = found.map(|v| format!("version {v}")).unwrap_or("an older version".into());
            return fail(format!(
                "This Metro build is {found}, and this app needs version {need} or newer. Use the automatic setup, or a newer build."
            ));
        }
    }
    if !dir.join("soh.o2r").exists() {
        return fail("soh.o2r isn't next to the program. Use the folder you extracted Ship of Harkinian into.".into());
    }
    if needs_game_data(path) {
        return fail("Ship of Harkinian hasn't made its game data from your OoT ROM yet.".into());
    }
    RomCheck {
        ok: true,
        label: format!("Ship of Harkinian, Metro {} ({})", metro_version(dir).unwrap_or(0), dir.display()),
        verified: false,
        rando_ready: true,
        message: "Found Ship of Harkinian and its game data.".into(),
    }
}

/// Download the Metro build this app uses (game.json "runs.release") into the data
/// folder, reporting progress as "core-progress" events. Returns its soh.exe.
pub async fn download(app: &tauri::AppHandle, def: &crate::games::GameDef, data_dir: &Path) -> Result<PathBuf, String> {
    use tauri::Emitter;
    let modules::Runs::External { release: Some(rel), .. } = &def.manifest.runs else {
        return Err(format!("{} has no download", def.name));
    };
    let dir = data_dir.join("soh-metro").join(&rel.tag);
    if let Some(exe) = find_exe(&dir) {
        return Ok(exe);
    }
    let mut resp = reqwest::get(rel.url()).await.map_err(|e| format!("download failed: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!(
            "couldn't download {} {} ({}). If you have a Metro build, use \"Use my own install\" instead.",
            rel.asset,
            rel.tag,
            resp.status()
        ));
    }
    let total = resp.content_length();
    let mut bytes = Vec::with_capacity(total.unwrap_or(100_000_000) as usize);
    let mut last = 0u64;
    while let Some(chunk) = resp.chunk().await.map_err(|e| format!("download failed: {e}"))? {
        bytes.extend_from_slice(&chunk);
        let n = bytes.len() as u64;
        if n - last > 512 * 1024 || Some(n) == total {
            last = n;
            let _ = app.emit("core-progress", crate::library::CoreProgress { core: "soh-metro".into(), downloaded: n, total });
        }
    }
    // Unpack next to where it goes, then move it in, so a broken download leaves nothing.
    let part = dir.with_extension("part");
    let _ = std::fs::remove_dir_all(&part);
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| format!("bad download: {e}"))?;
    zip.extract(&part).map_err(|e| format!("couldn't unpack the download: {e}"))?;
    std::fs::rename(&part, &dir).map_err(|e| e.to_string())?;
    find_exe(&dir).ok_or("soh-metro.exe isn't in the download".into())
}

/// The Metro build's program: soh-metro.exe from Metro 5 on (its own name and file
/// details, so it isn't taken for an altered copy of the official soh.exe), soh.exe before.
const EXE_NAMES: [&str; 2] = ["soh-metro.exe", "soh.exe"];

fn is_metro_exe(exe: &Path) -> bool {
    exe.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.eq_ignore_ascii_case(EXE_NAMES[0]))
}

/// The program to run for a saved path: a newer build copied over an older one leaves
/// both soh.exe and soh-metro.exe there, and the newer one is meant.
fn current_exe(exe: &Path) -> PathBuf {
    let newer = exe.with_file_name(EXE_NAMES[0]);
    if newer.is_file() { newer } else { exe.to_path_buf() }
}

/// The program in `dir` or one folder down (a zip may hold a folder).
fn find_exe(dir: &Path) -> Option<PathBuf> {
    for name in EXE_NAMES {
        let direct = dir.join(name);
        if direct.is_file() {
            return Some(direct);
        }
    }
    let subdirs: Vec<PathBuf> = std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).collect();
    EXE_NAMES.iter().find_map(|name| subdirs.iter().map(|d| d.join(name)).find(|p| p.is_file()))
}

/// Make SoH's game data (oot.o2r) from the player's ROM: the Metro build's extract-only
/// mode, which shows SoH's own progress window and then quits.
pub fn extract(exe: &Path, rom: &Path) -> Result<(), String> {
    let exe = &current_exe(exe);
    let dir = exe.parent().ok_or("bad path")?;
    let status = Command::new(exe)
        .arg(rom)
        .current_dir(dir)
        .env("METRO_EXTRACT_ONLY", "1")
        .status()
        .map_err(|e| format!("couldn't start Ship of Harkinian: {e}"))?;
    match status.code() {
        Some(0) if !needs_game_data(exe) => Ok(()),
        Some(3) => Err("That file isn't an OoT ROM Ship of Harkinian supports. See ship.equipment for the list.".into()),
        Some(2) => Err("Ship of Harkinian couldn't extract that ROM (its log has the details).".into()),
        _ => Err("Ship of Harkinian closed without making its game data.".into()),
    }
}
