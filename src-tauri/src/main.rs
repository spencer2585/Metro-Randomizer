// Hide the console window in release builds on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio;
mod emu;
mod games;
mod input;
mod pads;
mod map;
mod tracker;
mod tracking;
mod library;
mod runs;
mod soh;
mod embed;
#[cfg(test)]
mod module_check;

use emu::{Cmd, Emu, RegionInfo, Status};
use library::{GameEntry, Library, RomCheck};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::Mutex;
use tauri::ipc::Response;
use tauri::{AppHandle, Emitter, Manager, RunEvent, State};

type Lib<'a> = State<'a, Mutex<Library>>;

// ---------------- library ----------------

// Commands that read files or work things out are async: Tauri runs sync commands
// on the window thread, so a slow one stalls every window (dragging, the map).

#[tauri::command]
async fn library_list(lib: Lib<'_>) -> Result<Vec<GameEntry>, String> {
    Ok(lib.lock().unwrap().entries())
}

#[tauri::command]
fn library_data_dir(lib: Lib<'_>) -> String {
    lib.lock().unwrap().data_dir.display().to_string()
}

// ---------------- settings ----------------
// App options (controls, ...) as one JSON document owned by the UI, kept in
// settings.json in the data folder. Null if there is none yet.

// ---------------- run map ----------------

#[tauri::command]
async fn run_map(lib: Lib<'_>, id: String) -> Result<map::MapData, String> {
    runs::map(&lib.lock().unwrap(), &id)
}

#[tauri::command]
async fn run_room(lib: Lib<'_>, id: String, room: String) -> Result<tracker::RoomView, String> {
    runs::room(&lib.lock().unwrap(), &id, &room)
}

#[tauri::command]
async fn tracker_image(lib: Lib<'_>, id: String, game: String, img: String) -> Result<Response, String> {
    runs::tracker_image(&lib.lock().unwrap(), &id, &game, &img).map(Response::new)
}

/// Teleport to a spawn room (door runs): happens once the game being played is in
/// ordinary play. No game/spawn: cancel the one waiting.
#[tauri::command]
fn teleport(emu: State<'_, Emu>, game: Option<String>, spawn: Option<String>) -> Result<(), String> {
    emu.request(|r| emu::Cmd::Teleport(game.zip(spawn), r))
}

#[tauri::command]
async fn run_map_save(lib: Lib<'_>, id: String, positions: std::collections::HashMap<String, [f32; 2]>) -> Result<(), String> {
    runs::map_save_positions(&lib.lock().unwrap(), &id, &positions)
}

/// The map in its own window (e.g. for a second screen). It follows whatever run is being played.
/// Async on purpose: building a window from a sync command deadlocks on Windows.
#[tauri::command]
async fn open_map_window(app: AppHandle) -> Result<(), String> {
    if let Some(w) = app.get_webview_window("map") {
        let _ = w.unminimize();
        return w.set_focus().map_err(|e| e.to_string());
    }
    tauri::WebviewWindowBuilder::new(&app, "map", tauri::WebviewUrl::App("index.html".into()))
        .title("Metro · Map")
        .inner_size(900.0, 700.0)
        .build()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

// ---------------- options ----------------

#[tauri::command]
fn settings_get(emu: State<'_, Emu>) -> input::Settings {
    emu.shared.settings.lock().unwrap().clone()
}

/// Replace the settings (the emulator uses them from the next frame) and save them.
#[tauri::command]
fn settings_set(emu: State<'_, Emu>, lib: Lib<'_>, mut settings: input::Settings) -> Result<input::Settings, String> {
    settings.fill_defaults();
    settings.save(&lib.lock().unwrap().data_dir.join("settings.json"))?;
    *emu.shared.settings.lock().unwrap() = settings.clone();
    Ok(settings)
}

/// Settings back to defaults (everything, or just one console's / game's controls).
#[tauri::command]
fn settings_defaults() -> input::Settings {
    input::Settings::default()
}

#[tauri::command]
fn controls_info() -> input::ControlsInfo {
    input::controls_info()
}

/// Connected controllers and what they're pressing right now.
#[tauri::command]
fn input_devices(emu: State<'_, Emu>) -> Vec<input::PadState> {
    emu.shared.pads.lock().unwrap().clone()
}

/// What SDL sees: every device, with or without a known layout (Options' details).
#[tauri::command]
fn input_report(emu: State<'_, Emu>) -> Option<pads::Report> {
    emu.shared.pads_report.lock().unwrap().clone()
}

/// Why controllers can't be read (None when they can).
#[tauri::command]
fn input_error(emu: State<'_, Emu>) -> Option<String> {
    emu.shared.pads_error.lock().unwrap().clone()
}

#[tauri::command]
async fn library_check_rom(id: String, path: String) -> Result<RomCheck, String> {
    Library::check_rom(&id, &PathBuf::from(path)).map(|(c, _)| c)
}

#[tauri::command]
async fn library_install_rom(lib: Lib<'_>, id: String, path: String) -> Result<RomCheck, String> {
    lib.lock().unwrap().install_rom(&id, &PathBuf::from(path))
}

#[tauri::command]
async fn library_install_core(app: AppHandle, lib: Lib<'_>, id: String) -> Result<(), String> {
    let (cores_dir, core) = {
        let l = lib.lock().unwrap();
        let def = games::find(&id).ok_or("unknown game")?;
        (l.data_dir.join("cores"), def.core.to_string())
    };
    library::download_core(&app, &cores_dir, &core).await
}

// ---------------- Ship of Harkinian setup ----------------

/// Download the Metro build this app uses; returns its soh.exe.
#[tauri::command]
async fn soh_download(app: AppHandle, lib: Lib<'_>, id: String) -> Result<String, String> {
    let def = games::find(&id).ok_or("unknown game")?;
    let data_dir = lib.lock().unwrap().data_dir.clone();
    soh::download(&app, def, &data_dir).await.map(|p| p.display().to_string())
}

/// Whether SoH at `exe` still needs its game data made from an OoT ROM.
#[tauri::command]
async fn soh_needs_game_data(exe: String) -> bool {
    soh::needs_game_data(&PathBuf::from(exe))
}

/// Make SoH's game data from the player's ROM (SoH shows its own progress window).
#[tauri::command]
async fn soh_extract(exe: String, rom: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || soh::extract(&PathBuf::from(exe), &PathBuf::from(rom)))
        .await
        .map_err(|e| e.to_string())?
}

/// Box art for a game as a data: URL, downloaded and cached on first use.
/// Returns None if there's none to be had (the card falls back to its colours).
#[tauri::command]
async fn library_art(lib: Lib<'_>, id: String) -> Result<Option<String>, String> {
    use base64::Engine;
    let Some((def, title, file)) = lib.lock().unwrap().art_target(&id) else { return Ok(None) };
    match library::fetch_art(def, title, &file).await {
        Ok(png) => Ok(Some(format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(png)
        ))),
        Err(e) => {
            eprintln!("[{id}] no box art: {e}");
            Ok(None)
        }
    }
}

#[tauri::command]
async fn library_remove(emu: State<'_, Emu>, lib: Lib<'_>, id: String) -> Result<(), String> {
    emu.request(|r| Cmd::Unload(Some(r)))?;
    lib.lock().unwrap().remove(&id)
}

// ---------------- play sessions ----------------

/// Load every ready game (so switching works) and start `id`.
#[tauri::command]
async fn play_start(emu: State<'_, Emu>, lib: Lib<'_>, id: String) -> Result<(), String> {
    let specs = {
        let l = lib.lock().unwrap();
        if crate::games::find(&id).is_some_and(|d| d.external) {
            // Outside a run, a PC port just starts in its own folder.
            let exe = l.rom_path(&id).ok_or("not set up")?;
            let dir = exe.parent().map(|d| d.to_path_buf()).unwrap_or_default();
            std::process::Command::new(&exe).current_dir(dir).spawn().map_err(|e| e.to_string())?;
            return Ok(());
        }
        let mut ids = l.ready_emulated_ids();
        ids.retain(|g| g != &id);
        ids.insert(0, id.clone());
        ids.iter().map(|g| l.launch_spec(g)).collect::<Result<Vec<_>, _>>()?
    };
    emu.request(|reply| Cmd::Load { games: specs, active: id, session: None, reply })
}

#[tauri::command]
fn play_stop(emu: State<'_, Emu>) {
    emu.send(Cmd::Unload(None));
}

// ---------------- emulation ----------------

/// Latest frame as raw bytes: [width u16][height u16][counter u32] then RGBA.
/// If `since` equals the current counter, only the 8-byte header comes back.
#[tauri::command]
async fn get_frame(emu: State<'_, Emu>, since: u32) -> Result<Response, String> {
    let f = emu.shared.frame.lock().unwrap();
    let mut out = Vec::with_capacity(8 + if f.counter != since { f.rgba.len() } else { 0 });
    out.extend_from_slice(&(f.width as u16).to_le_bytes());
    out.extend_from_slice(&(f.height as u16).to_le_bytes());
    out.extend_from_slice(&f.counter.to_le_bytes());
    if f.counter != since {
        out.extend_from_slice(&f.rgba);
    }
    Ok(Response::new(out))
}

/// Keyboard keys held in the window, and whether it has focus.
#[tauri::command]
fn set_keys(emu: State<'_, Emu>, keys: Vec<String>, focused: bool) {
    *emu.shared.keys.lock().unwrap() = keys.into_iter().collect();
    emu.shared.focused.store(focused, Ordering::Relaxed);
}

/// External games whose settings the run changed (asked about when play stops).
#[tauri::command]
async fn run_changed_settings(lib: Lib<'_>, id: String) -> Result<Vec<String>, String> {
    runs::changed_settings(&lib.lock().unwrap(), &id)
}

#[tauri::command]
async fn run_keep_settings(lib: Lib<'_>, id: String, as_default: bool) -> Result<(), String> {
    runs::keep_settings(&lib.lock().unwrap(), &id, as_default)
}

/// The main window fullscreen (the play screen hides its bar meanwhile).
#[tauri::command]
async fn set_fullscreen(app: AppHandle, on: bool) -> Result<(), String> {
    let w = app.get_webview_window("main").ok_or("no main window")?;
    w.set_fullscreen(on).map_err(|e| e.to_string())
}

/// Options opened over the game: no game input or hotkeys until it's closed.
#[tauri::command]
fn set_input_blocked(emu: State<'_, Emu>, blocked: bool) {
    emu.shared.input_blocked.store(blocked, Ordering::Relaxed);
}

#[tauri::command]
async fn get_status(emu: State<'_, Emu>) -> Result<Status, String> {
    Ok(emu.shared.status.lock().unwrap().clone())
}

#[tauri::command]
async fn switch_game(emu: State<'_, Emu>, id: String) -> Result<(), String> {
    emu.request(|r| Cmd::Switch(id, r))
}

#[tauri::command]
fn set_paused(emu: State<'_, Emu>, paused: bool) {
    emu.send(Cmd::SetPaused(paused));
}

#[tauri::command]
fn reset_game(emu: State<'_, Emu>) {
    emu.send(Cmd::Reset);
}

#[tauri::command]
async fn save_state(emu: State<'_, Emu>, slot: u32) -> Result<(), String> {
    emu.request(|r| Cmd::SaveState(slot, r))
}

#[tauri::command]
async fn load_state(emu: State<'_, Emu>, slot: u32) -> Result<(), String> {
    emu.request(|r| Cmd::LoadState(slot, r))
}

#[tauri::command]
async fn read_memory(emu: State<'_, Emu>, addr: usize, len: usize) -> Result<Vec<u8>, String> {
    emu.request(|reply| Cmd::ReadMem { addr, len: len.min(4096), reply })
}

#[tauri::command]
async fn write_memory(emu: State<'_, Emu>, addr: usize, bytes: Vec<u8>) -> Result<(), String> {
    emu.request(|reply| Cmd::WriteMem { addr, bytes, reply })
}

#[tauri::command]
async fn memory_regions(emu: State<'_, Emu>) -> Result<Vec<RegionInfo>, String> {
    emu.request(Cmd::Regions)
}

// ---------------- runs ----------------

#[tauri::command]
async fn presets_list() -> Vec<runs::PresetInfo> {
    runs::presets()
}

#[tauri::command]
async fn runs_list(lib: Lib<'_>) -> Result<Vec<runs::RunInfo>, String> {
    Ok(runs::list(&lib.lock().unwrap()))
}

#[tauri::command]
async fn run_create(lib: Lib<'_>, req: runs::NewRun) -> Result<runs::RunInfo, String> {
    runs::create(&lib.lock().unwrap(), req)
}

#[tauri::command]
async fn run_spoiler(lib: Lib<'_>, id: String) -> Result<serde_json::Value, String> {
    runs::spoiler(&lib.lock().unwrap(), &id)
}

#[tauri::command]
async fn run_delete(emu: State<'_, Emu>, lib: Lib<'_>, id: String) -> Result<(), String> {
    emu.request(|r| Cmd::Unload(Some(r)))?;
    runs::delete(&lib.lock().unwrap(), &id)
}

/// Load a run's games (its own patched ROMs and saves) and start the first one.
#[tauri::command]
async fn run_play(app: AppHandle, emu: State<'_, Emu>, lib: Lib<'_>, id: String) -> Result<(), String> {
    let (specs, first, session, external) = {
        let l = lib.lock().unwrap();
        let (specs, first) = runs::launch_specs(&l, &id)?;
        (specs, first, runs::open_session(&l, &id)?, runs::external_games(&l, &id)?)
    };
    // Wait out the last run's unload (it saves SoH) before closing that SoH.
    emu.request(|r| Cmd::Unload(Some(r)))?;
    soh::close_others(&external.iter().map(|(_, _, home)| home.clone()).collect::<Vec<_>>());
    emu.request(|reply| Cmd::Load { games: specs, active: first, session: Some(session), reply })?;
    // PC ports start once the session is listening for them, inside our window.
    let parent = app.get_webview_window("main").map(|w| embed::parent_handle(&w)).unwrap_or(0);
    for (_, exe, home) in external {
        soh::launch(&exe, &home, parent)?;
    }
    Ok(())
}

/// Where the external game's picture goes (physical pixels in the window), or None to hide it.
// async: off the UI thread, so the window never waits on SoH.
#[tauri::command]
async fn embed_place(app: AppHandle, rect: Option<embed::Rect>) -> bool {
    let parent = app.get_webview_window("main").map(|w| embed::parent_handle(&w)).unwrap_or(0);
    embed::place(parent, rect)
}

/// Keyboard to the external game's window (true) or back to the app.
#[tauri::command]
fn embed_focus(app: AppHandle, focus: bool) {
    let parent = app.get_webview_window("main").map(|w| embed::parent_handle(&w)).unwrap_or(0);
    let _ = app.run_on_main_thread(move || if focus { embed::focus(parent) } else { embed::unfocus(parent) });
}

/// Put an external game on screen (or None for the emulator) and give it the keyboard.
#[tauri::command]
async fn show_external(app: AppHandle, emu: State<'_, Emu>, id: Option<String>) -> Result<(), String> {
    let shown = id.is_some();
    emu.request(|r| Cmd::ShowExternal(id, r))?;
    let parent = app.get_webview_window("main").map(|w| embed::parent_handle(&w)).unwrap_or(0);
    // Focus belongs to the UI thread, which owns the window.
    let _ = app.run_on_main_thread(move || if shown { embed::focus(parent) } else { embed::unfocus(parent) });
    Ok(())
}

/// Start a run's PC-port game again (e.g. after closing it). Does nothing if it's running.
#[tauri::command]
async fn run_launch_external(app: AppHandle, lib: Lib<'_>, id: String, game: String) -> Result<bool, String> {
    let external = runs::external_games(&lib.lock().unwrap(), &id)?;
    let (_, exe, home) = external.into_iter().find(|(g, _, _)| *g == game).ok_or("that game isn't external")?;
    let parent = app.get_webview_window("main").map(|w| embed::parent_handle(&w)).unwrap_or(0);
    soh::launch(&exe, &home, parent)
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let data_dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&data_dir)?;
            // A panic on any thread goes into errors.log too (there's no console to see it).
            let log = data_dir.join("errors.log");
            let default_hook = std::panic::take_hook();
            std::panic::set_hook(Box::new(move |info| {
                use std::io::Write;
                let thread = std::thread::current().name().unwrap_or("?").to_string();
                let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
                if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&log) {
                    let _ = writeln!(f, "[{secs}] panic on thread {thread}: {info}");
                }
                default_hook(info);
            }));
            let settings = input::Settings::load(&data_dir.join("settings.json"));
            app.manage(Mutex::new(Library::open(data_dir)));
            let handle = app.handle().clone();
            app.manage(emu::start(settings, Box::new(move |action: &str| {
                let _ = handle.emit("hotkey", action.to_string());
            })));
            // Keep SoH's game window over the main window as it moves and comes forward.
            if let Some(w) = app.get_webview_window("main") {
                embed::install(embed::parent_handle(&w));
            }
            let handle = app.handle().clone();
            embed::on_fullscreen_key(Box::new(move || {
                let _ = handle.emit("hotkey", "fullscreen".to_string());
            }));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            library_list,
            library_data_dir,
            run_map,
            run_launch_external,
            embed_place,
            embed_focus,
            show_external,
            run_map_save,
            teleport,
            run_room,
            tracker_image,
            open_map_window,
            settings_get,
            settings_set,
            settings_defaults,
            controls_info,
            input_devices,
            input_error,
            input_report,
            library_check_rom,
            library_install_rom,
            library_install_core,
            library_art,
            library_remove,
            play_start,
            play_stop,
            get_frame,
            set_keys,
            set_input_blocked,
            set_fullscreen,
            run_changed_settings,
            soh_download,
            soh_needs_game_data,
            soh_extract,
            run_keep_settings,
            get_status,
            switch_game,
            set_paused,
            reset_game,
            save_state,
            load_state,
            read_memory,
            write_memory,
            memory_regions,
            presets_list,
            runs_list,
            run_create,
            run_spoiler,
            run_delete,
            run_play
        ])
        .build(tauri::generate_context!())
        .expect("error while building the app")
        .run(|app, event| {
            // Closing the main window: save while SoH is still running, then quit the whole
            // app (a popped-out map window would otherwise keep it, and SoH, alive).
            if let RunEvent::WindowEvent { label, event: tauri::WindowEvent::CloseRequested { .. }, .. } = &event {
                if let Some(emu) = app.try_state::<Emu>() {
                    let _ = emu.request(Cmd::FlushSaves);
                }
                if label == "main" {
                    app.exit(0);
                }
            }
            // Make sure battery saves hit the disk before the process exits.
            if let RunEvent::Exit = event {
                if let Some(emu) = app.try_state::<Emu>() {
                    let _ = emu.request(Cmd::FlushSaves);
                }
                // SoH is shown over our window; it can't outlive it.
                soh::kill_all();
            }
        });
}
