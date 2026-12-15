//! The emulation thread.
//!
//! All cores live on this one thread (libretro cores aren't thread-safe, and our
//! callback routing assumes one caller). All games in a session are loaded together and
//! stay loaded; only the active one is run each frame, so switching is instant.
//! Games are loaded on request (`Cmd::Load`), e.g. when a run starts.
//!
//! The UI talks to this thread two ways:
//!   * `Shared` — latest frame, input bits and status, read/written lock-free-ish every frame
//!   * `Cmd`    — one-off requests (switch, save state, RAM read, ...) over a channel

use crate::audio::AudioOut;
use crate::library::LaunchSpec;
use retro_host::Core;
use session::{ExternalStatus, GameProgress, Notice, Session};
use serde::Serialize;
use crate::input::{PadState, Reader, Settings};
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long to wait for an external game (SoH) to confirm a save.
const EXTERNAL_SAVE_WAIT: Duration = Duration::from_secs(3);

#[derive(Default)]
pub struct FrameOut {
    pub width: u32,
    pub height: u32,
    pub counter: u32,
    pub rgba: Vec<u8>,
}

#[derive(Serialize, Clone, Default)]
pub struct GameStatus {
    pub id: String,
    pub name: String,
    pub core: String,
    /// "GBA", "SNES", ...: picks the control layout.
    pub platform: String,
}

#[derive(Serialize, Clone, Default)]
pub struct Status {
    pub games: Vec<GameStatus>,
    pub active: Option<String>,
    pub paused: bool,
    pub fps: f64,
    pub audio_ms: f64,
    pub audio_ok: bool,
    /// Run progress per game (empty outside a run).
    pub progress: Vec<GameProgress>,
    pub run_complete: bool,
    /// Door-shuffled run: games change only through doors; no save states.
    pub doors: bool,
    /// Door runs: a game being played to its first door in the background.
    pub preparing: Option<String>,
    pub fast_forward: bool,
    pub fast_forward_speed: f32,
    /// The game's preferred controller isn't connected (any controller works meanwhile).
    pub controller_missing: Option<String>,
    /// The run being played (its folder name), if any.
    pub run: Option<String>,
    /// Recent session messages, numbered so the UI shows each once.
    pub notices: Vec<(u64, Notice)>,
    /// Games in the run that run as their own program (Ship of Harkinian), and
    /// how their connection is doing.
    pub external: Vec<ExternalStatus>,
    /// The external game on screen instead of an emulated one (emulators wait meanwhile).
    pub shown_external: Option<String>,
    /// Door runs: a teleport waiting for ordinary play: (game, room).
    pub teleport: Option<(String, String)>,
    /// Slow loop iterations (a frame took over 30 ms of work): how many, and the last
    /// one's breakdown, for the debug panel.
    pub slow_count: u64,
    pub slow_last: Option<String>,
}

#[derive(Serialize, Clone)]
pub struct RegionInfo {
    pub start: usize,
    pub len: usize,
    pub name: String,
}

pub struct Shared {
    pub frame: Mutex<FrameOut>,
    /// Keyboard keys held in the window (KeyboardEvent.code).
    pub keys: Mutex<HashSet<String>>,
    pub focused: AtomicBool,
    /// The app's own screens have the controls (Options opened while playing): the games
    /// get no input and hotkeys do nothing.
    pub input_blocked: AtomicBool,
    pub settings: Mutex<Settings>,
    /// Connected controllers and what they're pressing (for Options).
    pub pads: Mutex<Vec<PadState>>,
    /// Why controllers can't be read, if they can't.
    pub pads_error: Mutex<Option<String>>,
    /// What SDL sees, for Options' controller details.
    pub pads_report: Mutex<Option<crate::pads::Report>>,
    pub status: Mutex<Status>,
}

type Reply<T> = Sender<Result<T, String>>;

pub enum Cmd {
    /// Unload whatever is running, load these games, make `active` the running one.
    /// `session` is the run's play session (none for a plain test play).
    Load { games: Vec<LaunchSpec>, active: String, session: Option<Session>, reply: Reply<()> },
    /// Unload everything (saves are flushed). Replies once done, if asked.
    Unload(Option<Reply<()>>),
    Switch(String, Reply<()>),
    /// Put an external game (Ship of Harkinian) on screen, or None to go back to the emulator.
    ShowExternal(Option<String>, Reply<()>),
    SetPaused(bool),
    Reset,
    SaveState(u32, Reply<()>),
    LoadState(u32, Reply<()>),
    ReadMem { addr: usize, len: usize, reply: Reply<Vec<u8>> },
    WriteMem { addr: usize, bytes: Vec<u8>, reply: Reply<()> },
    Regions(Reply<Vec<RegionInfo>>),
    /// Write every game's battery save to disk now (used on exit).
    FlushSaves(Reply<()>),
    /// Door runs: teleport to a spawn room (game, spawn id) once ordinary play
    /// allows; None cancels one waiting.
    Teleport(Option<(String, String)>, Reply<()>),
}

pub struct Emu {
    pub tx: Mutex<Sender<Cmd>>,
    pub shared: Arc<Shared>,
}

impl Emu {
    /// Send a command and wait for its reply.
    pub fn request<T>(&self, make: impl FnOnce(Reply<T>) -> Cmd) -> Result<T, String> {
        let (tx, rx) = mpsc::channel();
        self.tx.lock().unwrap().send(make(tx)).map_err(|_| "emulator thread stopped".to_string())?;
        rx.recv_timeout(Duration::from_secs(5)).map_err(|_| "emulator didn't answer".to_string())?
    }
    pub fn send(&self, cmd: Cmd) {
        let _ = self.tx.lock().unwrap().send(cmd);
    }
}

/// UI-side hotkeys ("debug", "back", ...) are passed to `emit`.
pub fn start(settings: Settings, emit: Box<dyn Fn(&str) + Send>) -> Emu {
    let shared = Arc::new(Shared {
        frame: Mutex::new(FrameOut::default()),
        keys: Mutex::new(HashSet::new()),
        focused: AtomicBool::new(true),
        input_blocked: AtomicBool::new(false),
        settings: Mutex::new(settings),
        pads: Mutex::new(Vec::new()),
        pads_error: Mutex::new(None),
        pads_report: Mutex::new(None),
        status: Mutex::new(Status::default()),
    });
    let (tx, rx) = mpsc::channel();
    let s = shared.clone();
    std::thread::Builder::new()
        .name("emu".into())
        .spawn(move || run(s, rx, emit))
        .expect("spawn emu thread");
    Emu { tx: Mutex::new(tx), shared }
}

struct Slot {
    id: String,
    name: String,
    /// "GBA", "SNES": which controls profile applies.
    console: String,
    states_dir: std::path::PathBuf,
    core: Core,
}

fn run(shared: Arc<Shared>, rx: Receiver<Cmd>, emit: Box<dyn Fn(&str) + Send>) {
    let mut reader = Reader::new();
    let mut ff_toggled = false;
    let mut fast_forward = false;
    // Fractional speeds: frames owed, carried between loops.
    let mut ff_credit = 0.0f32;
    let mut fallback: Option<String> = None;
    let mut audio = AudioOut::start();
    shared.status.lock().unwrap().audio_ok = audio.is_some();
    let mut slots: Vec<Slot> = Vec::new();

    let mut active: Option<usize> = None;
    let mut paused = false;
    let mut last_counter: u64 = 0;
    let mut display_counter: u32 = 0;
    let mut audio_buf = Vec::new();
    let mut next = Instant::now();
    let mut fps_window = (Instant::now(), 0u32);
    let mut last_flush = Instant::now();
    let mut measured_fps = 0.0;
    let mut session: Option<Session> = None;
    let mut last_suspend = Instant::now();
    let mut loop_count: u64 = 0;
    let mut notices: Vec<(u64, Notice)> = Vec::new();
    let mut notice_seq: u64 = 0;
    let mut shown_external: Option<String> = None;
    let mut forwarded_seq: u64 = 0;
    let mut slow_count: u64 = 0;

    // Copy the active core's frame to the shared buffer if it's new (or if forced).
    let publish = |core: &Core, force: bool, last: &mut u64, display: &mut u32| {
        let (rgba, w, h, n) = core.frame();
        if (n != *last || force) && !rgba.is_empty() {
            *last = n;
            *display = display.wrapping_add(1);
            let mut f = shared.frame.lock().unwrap();
            f.width = w;
            f.height = h;
            f.counter = *display;
            f.rgba.clear();
            f.rgba.extend_from_slice(rgba);
        }
    };

    loop {
        let t_start = Instant::now();
        // Time spent per part of this iteration (ms), to find what makes a frame slow.
        let mut t_emu = 0.0f64;
        let mut t_watch = 0.0f64;
        let ms = |a: Instant| a.elapsed().as_secs_f64() * 1000.0;
        // ---- commands ----
        while let Ok(cmd) = rx.try_recv() {
            match cmd {
                Cmd::Load { games, active: want, session: new_session, reply } => {
                    suspend(&session, &mut slots);
                    slots.clear(); // dropping a Core flushes its save and unloads it
                    session = new_session;
                    notices.clear();
                    let mut errors = Vec::new();
                    for g in games {
                        match Core::load(&g.core_path, &g.rom_path, &g.system_dir, &g.save_dir, g.ram_base) {
                            Ok(core) => {
                                let console = crate::games::find(&g.id).map(|d| d.platform).unwrap_or("GBA").to_string();
                                slots.push(Slot { id: g.id, name: g.name, console, states_dir: g.states_dir, core })
                            }
                            Err(e) => errors.push(format!("{}: {e}", g.name)),
                        }
                    }
                    // A door run resumes in the game the player was last in.
                    let want = session.as_ref().and_then(|s| s.current_game()).unwrap_or(want);
                    active = slots.iter().position(|s| s.id == want).or(if slots.is_empty() { None } else { Some(0) });
                    paused = false;
                    if let Some(a) = audio.as_mut() {
                        a.clear();
                    }
                    if let Some(i) = active {
                        publish(&slots[i].core, true, &mut last_counter, &mut display_counter);
                    }
                    next = Instant::now();
                    let ok = errors.is_empty();
                    let _ = reply.send(if ok { Ok(()) } else { Err(errors.join("\n")) });
                    shown_external = None;
                    if ok {
                        if let Some(sess) = session.as_mut() {
                            // A run of only external games shows the first one; a door run
                            // whose current game is external shows that one.
                            let externals: Vec<String> = sess.external_status().into_iter().map(|x| x.id).collect();
                            if let Some(cur) = sess.current_game().filter(|c| externals.contains(c)) {
                                shown_external = Some(cur);
                            } else if slots.is_empty() {
                                shown_external = externals.first().cloned();
                            }
                            sess.show_external(shown_external.as_deref());
                            if !(sess.doors_on() && resume(sess, &mut slots)) {
                                prepare(sess, &mut slots, &shared);
                            }
                            if let Some(cur) = sess.current_game() {
                                active = slots.iter().position(|s| s.id == cur).or(active);
                            }
                            if shown_external.is_some() {
                                active = None; // the emulated games wait
                            }
                            suspend(&session, &mut slots);
                            if let Some(i) = active {
                                publish(&slots[i].core, true, &mut last_counter, &mut display_counter);
                            }
                            next = Instant::now();
                        }
                    }
                }
                Cmd::Unload(reply) => {
                    suspend(&session, &mut slots);
                    if let Some(sess) = session.as_mut() {
                        // SoH keeps running (hidden and frozen) for the next time; save it
                        // anyway in case the app or SoH is closed meanwhile.
                        sess.save_external(EXTERNAL_SAVE_WAIT);
                        sess.show_external(None);
                    }
                    shown_external = None;
                    active = None;
                    slots.clear();
                    session = None;
                    if let Some(a) = audio.as_mut() {
                        a.clear();
                    }
                    if let Some(r) = reply {
                        let _ = r.send(Ok(()));
                    }
                }
                Cmd::Teleport(to, reply) => {
                    let r = match (session.as_mut(), to) {
                        (Some(sess), Some((game, spawn))) => sess.request_teleport(&game, &spawn),
                        (Some(sess), None) => {
                            sess.cancel_teleport();
                            Ok(())
                        }
                        (None, _) => Err("no run is being played".into()),
                    };
                    let _ = reply.send(r);
                }
                Cmd::Switch(id, reply) => {
                    let r = match slots.iter().position(|s| s.id == id) {
                        _ if session.as_ref().is_some_and(|s| s.doors_on()) => Err("in a door run, games change through doors".into()),
                        Some(i) => {
                            active = Some(i);
                            shown_external = None;
                            if let Some(sess) = session.as_mut() {
                                sess.show_external(None);
                            }
                            paused = false;
                            if let Some(a) = audio.as_mut() {
                                a.clear();
                            }
                            publish(&slots[i].core, true, &mut last_counter, &mut display_counter);
                            next = Instant::now();
                            Ok(())
                        }
                        None => Err(format!("{id} isn't loaded")),
                    };
                    let _ = reply.send(r);
                }
                Cmd::ShowExternal(id, reply) => {
                    let known = session.as_mut().map(|s| s.external_status()).unwrap_or_default();
                    let r = match (&id, session.as_mut()) {
                        (_, None) => Err("not in a run".to_string()),
                        (_, Some(sess)) if sess.doors_on() => Err("in a door run, games change through doors".into()),
                        (Some(x), Some(_)) if !known.iter().any(|e| &e.id == x) => {
                            Err(format!("{x} isn't an external game in this run"))
                        }
                        (_, Some(sess)) => {
                            sess.show_external(id.as_deref());
                            if id.is_some() {
                                // The emulator waits while the external game is on screen.
                                active = None;
                                if let Some(a) = audio.as_mut() {
                                    a.clear();
                                }
                            } else if active.is_none() && !slots.is_empty() {
                                active = Some(0);
                                publish(&slots[0].core, true, &mut last_counter, &mut display_counter);
                            }
                            shown_external = id;
                            next = Instant::now();
                            Ok(())
                        }
                    };
                    let _ = reply.send(r);
                }
                Cmd::SetPaused(p) => {
                    paused = p;
                    // The external game on screen pauses too.
                    if let Some(sess) = session.as_mut() {
                        sess.show_external(if p { None } else { shown_external.as_deref() });
                    }
                }
                Cmd::Reset => {
                    if let Some(i) = active {
                        slots[i].core.reset();
                    }
                }
                Cmd::SaveState(_, reply) | Cmd::LoadState(_, reply) if session.as_ref().is_some_and(|s| s.doors_on()) => {
                    let _ = reply.send(Err("save states are off in door runs".into()));
                }
                Cmd::SaveState(slot, reply) => {
                    let r = with_active(&mut slots, active, |s| {
                        let data = s.core.save_state()?;
                        let dir = s.states_dir.clone();
                        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
                        std::fs::write(dir.join(format!("slot{slot}.state")), data).map_err(|e| e.to_string())
                    });
                    let _ = reply.send(r);
                }
                Cmd::LoadState(slot, reply) => {
                    let r = with_active(&mut slots, active, |s| {
                        let file = s.states_dir.join(format!("slot{slot}.state"));
                        let data = std::fs::read(&file).map_err(|_| format!("no save state in slot {slot}"))?;
                        s.core.load_state(&data)
                    });
                    if r.is_ok() {
                        if let Some(a) = audio.as_mut() {
                            a.clear();
                        }
                    }
                    let _ = reply.send(r);
                }
                Cmd::ReadMem { addr, len, reply } => {
                    let r = with_active(&mut slots, active, |s| {
                        s.core.read_memory(addr, len).ok_or_else(|| format!("0x{addr:X} (+{len}) isn't mapped"))
                    });
                    let _ = reply.send(r);
                }
                Cmd::WriteMem { addr, bytes, reply } => {
                    let r = with_active(&mut slots, active, |s| {
                        if s.core.write_memory(addr, &bytes) { Ok(()) } else { Err(format!("0x{addr:X} isn't mapped")) }
                    });
                    let _ = reply.send(r);
                }
                Cmd::FlushSaves(reply) => {
                    suspend(&session, &mut slots);
                    if let Some(sess) = session.as_mut() {
                        sess.save_external(EXTERNAL_SAVE_WAIT);
                    }
                    flush_all(&mut slots);
                    let _ = reply.send(Ok(()));
                }
                Cmd::Regions(reply) => {
                    let r = with_active(&mut slots, active, |s| {
                        Ok(s.core.memory_regions()
                            .into_iter()
                            .map(|r| RegionInfo { start: r.start, len: r.len, name: r.name })
                            .collect())
                    });
                    let _ = reply.send(r);
                }
            }
        }

        // ---- input: controllers + keyboard -> buttons; hotkeys ----
        let mode = shared.settings.lock().unwrap().controller_mode.clone();
        reader.poll(&mode);
        if loop_count % 6 == 0 {
            *shared.pads.lock().unwrap() = reader.pads.clone();
            *shared.pads_error.lock().unwrap() = reader.error.clone();
            *shared.pads_report.lock().unwrap() = reader.report();
        }
        let mut buttons = 0u16;
        let mut speed = 1.0f32;
        if let Some(i) = active.filter(|_| !shared.input_blocked.load(Ordering::Relaxed)) {
            let settings = shared.settings.lock().unwrap();
            let keys = shared.keys.lock().unwrap().clone();
            // The page says whether it has focus; Windows says too (the page can miss
            // focus coming back from SoH, which left controllers ignored).
            let focused = shared.focused.load(Ordering::Relaxed) || crate::embed::app_foreground();
            let f = reader.frame(&settings, &slots[i].console, &slots[i].id, &keys, focused || settings.background_input);
            speed = settings.fast_forward.speed.max(1.5);
            drop(settings);
            buttons = f.buttons;
            fallback = f.fallback;
            for action in &f.pressed {
                match action.as_str() {
                    "fast_forward_toggle" => ff_toggled = !ff_toggled,
                    "switch_game" => {
                        if session.as_ref().is_some_and(|s| s.doors_on()) {
                            emit("switch_blocked");
                        } else if slots.len() > 1 {
                            let j = (i + 1) % slots.len();
                            active = Some(j);
                            if let Some(a) = audio.as_mut() {
                                a.clear();
                            }
                            publish(&slots[j].core, true, &mut last_counter, &mut display_counter);
                            emit("switched");
                        }
                    }
                    other => emit(other), // debug, back: the window handles those
                }
            }
            let ff = ff_toggled || f.held.contains("fast_forward");
            if ff && !fast_forward {
                if let Some(a) = audio.as_mut() {
                    a.clear();
                }
            }
            fast_forward = ff;
        } else {
            fast_forward = false;
        }

        // ---- run the active game: one frame, or several when fast forwarding ----
        let mut period = 1.0 / 60.0;
        if active.is_none() {
            measured_fps = 0.0;
        }
        if let (Some(i0), false) = (active, paused) {
            let mut door_switched = false;
            let frames = if fast_forward {
                ff_credit += speed;
                let n = ff_credit.floor();
                ff_credit -= n;
                n as u32
            } else {
                ff_credit = 0.0;
                1
            };
            let mut i = i0;
            for _ in 0..frames {
                let t0 = Instant::now();
                let core = &mut slots[i].core;
                core.set_input(buttons);
                core.run_frame();
                t_emu += ms(t0);
                core.take_audio(&mut audio_buf);
                let rate = core.sample_rate();
                period = 1.0 / core.fps();
                if fast_forward {
                    audio_buf.clear(); // no sound while fast forwarding
                } else if let Some(a) = audio.as_mut() {
                    a.push(&audio_buf, rate);
                    // Nudge speed by ±0.5% to keep ~60 ms of audio buffered: no crackle, no drift.
                    let buffered = a.buffered_secs();
                    if buffered > 0.09 {
                        period *= 1.005;
                    } else if buffered < 0.03 {
                        period *= 0.995;
                    }
                }

                // Door runs: watch for doors every frame; a door into another game
                // freezes this one right there and switches.
                if let Some(sess) = session.as_mut().filter(|s| s.doors_on()) {
                    let slot = &mut slots[i];
                    let t0 = Instant::now();
                    let (to, notes) = sess.watch(&slot.id, &mut slot.core);
                    t_watch += ms(t0);
                    for n in notes {
                        notice_seq += 1;
                        notices.push((notice_seq, n));
                    }
                    if let Some(j) = to.as_ref().and_then(|id| slots.iter().position(|s| &s.id == id)) {
                        let target = &mut slots[j];
                        for n in sess.arrive(&target.id, &mut target.core) {
                            notice_seq += 1;
                            notices.push((notice_seq, n));
                        }
                        active = Some(j);
                        i = j;
                        door_switched = true;
                        if let Some(a) = audio.as_mut() {
                            a.clear();
                        }
                        break;
                    } else if let Some(x) = to {
                        // Into a game that runs as its own program (SoH): it takes the screen.
                        sess.show_external(Some(&x));
                        for n in sess.arrive(&x, &mut session::NoMemory) {
                            notice_seq += 1;
                            notices.push((notice_seq, n));
                        }
                        shown_external = Some(x);
                        active = None;
                        door_switched = true;
                        if let Some(a) = audio.as_mut() {
                            a.clear();
                        }
                        break;
                    }
                }
            }
            publish(&slots[i].core, door_switched, &mut last_counter, &mut display_counter);

            if door_switched {
                suspend(&session, &mut slots);
                last_suspend = Instant::now();
            }

            fps_window.1 += 1;
            let el = fps_window.0.elapsed().as_secs_f64();
            if el >= 1.0 {
                measured_fps = fps_window.1 as f64 / el;
                fps_window = (Instant::now(), 0);
            }
        }

        let t_frames = ms(t_start);
        let t0 = Instant::now();
        // ---- door runs: the external game on screen (SoH) reports its own doors ----
        if let (Some(sess), Some(x)) = (session.as_mut().filter(|s| s.doors_on()), shown_external.clone()) {
            let (to, notes) = sess.watch(&x, &mut session::NoMemory);
            for n in notes {
                notice_seq += 1;
                notices.push((notice_seq, n));
            }
            if let Some(j) = to.and_then(|id| slots.iter().position(|s| s.id == id)) {
                sess.show_external(None);
                shown_external = None;
                let target = &mut slots[j];
                for n in sess.arrive(&target.id, &mut target.core) {
                    notice_seq += 1;
                    notices.push((notice_seq, n));
                }
                active = Some(j);
                paused = false;
                if let Some(a) = audio.as_mut() {
                    a.clear();
                }
                publish(&slots[j].core, true, &mut last_counter, &mut display_counter);
                next = Instant::now();
                suspend(&session, &mut slots);
                last_suspend = Instant::now();
            }
        }

        let t_ext = ms(t0);
        let t0 = Instant::now();
        // ---- run session: look for checks, hand over items (4x a second, every game) ----
        loop_count += 1;
        if let (Some(sess), true) = (session.as_mut(), loop_count % 15 == 0) {
            for slot in slots.iter_mut() {
                for n in sess.tick(&slot.id, &mut slot.core) {
                    notice_seq += 1;
                    notices.push((notice_seq, n));
                }
            }
            for n in sess.tick_external() {
                notice_seq += 1;
                notices.push((notice_seq, n));
            }
            // The external game on screen covers our overlay: it shows the new messages itself.
            if let Some(x) = shown_external.as_deref() {
                for (seq, n) in notices.iter() {
                    if *seq > forwarded_seq {
                        sess.notify_external(x, &n.text());
                    }
                }
            }
            forwarded_seq = notice_seq;
            if notices.len() > 30 {
                notices.drain(..notices.len() - 30);
            }
        }

        let t_tick = ms(t0);
        let t0 = Instant::now();
        // ---- door runs: keep the suspend point fresh in case the app dies ----
        if last_suspend.elapsed() >= Duration::from_secs(120) {
            suspend(&session, &mut slots);
            last_suspend = Instant::now();
        }

        // ---- battery saves: write any that changed, every 2 seconds ----
        if last_flush.elapsed() >= Duration::from_secs(2) {
            flush_all(&mut slots);
            last_flush = Instant::now();
        }

        let t_disk = ms(t0);
        let t0 = Instant::now();
        // ---- status ----
        {
            let mut st = shared.status.lock().unwrap();
            st.active = active.map(|i| slots[i].id.clone());
            if st.games.len() != slots.len() || st.games.iter().zip(&slots).any(|(g, s)| g.id != s.id) {
                st.games = slots
                    .iter()
                    .map(|s| GameStatus {
                        id: s.id.clone(),
                        name: s.name.clone(),
                        core: s.core.library_name().into(),
                        platform: crate::games::find(&s.id).map(|g| g.platform.to_string()).unwrap_or_default(),
                    })
                    .collect();
            }
            st.paused = paused;
            st.fps = if paused { 0.0 } else { measured_fps };
            st.audio_ms = audio.as_ref().map(|a| a.buffered_secs() * 1000.0).unwrap_or(0.0);
            st.fast_forward = fast_forward;
            st.fast_forward_speed = speed;
            st.controller_missing = fallback.clone();
            if loop_count % 15 == 0 || session.is_none() {
                st.progress = session.as_ref().map(|s| s.progress()).unwrap_or_default();
                st.run_complete = session.as_ref().is_some_and(|s| s.complete());
                st.doors = session.as_ref().is_some_and(|s| s.doors_on());
                st.run = session.as_ref().and_then(|s| s.run_dir().file_name()).map(|n| n.to_string_lossy().into_owned());
                st.external = session.as_mut().map(|s| s.external_status()).unwrap_or_default();
                st.shown_external = shown_external.clone();
                st.teleport = session.as_ref().and_then(|s| s.teleport_pending());
                if st.notices.last().map(|n| n.0) != notices.last().map(|n| n.0) {
                    st.notices = notices.clone();
                }
            }
        }

        let t_status = ms(t0);
        let total = ms(t_start);
        if total > 30.0 {
            slow_count += 1;
            let line = format!(
                "{total:.0} ms: commands+frames {t_frames:.0} (emulator {t_emu:.0}, doors {t_watch:.0}), external {t_ext:.0}, session {t_tick:.0}, disk {t_disk:.0}, status {t_status:.0}"
            );
            eprintln!("[slow frame] {line}");
            let mut st = shared.status.lock().unwrap();
            st.slow_count = slow_count;
            st.slow_last = Some(line);
        }

        // ---- pace ----
        next += Duration::from_secs_f64(period);
        let now = Instant::now();
        if next + Duration::from_millis(100) < now {
            next = now; // fell far behind (e.g. a breakpoint); don't try to catch up
        }
        if next > now {
            let wait = next - now;
            if wait > Duration::from_millis(2) {
                std::thread::sleep(wait - Duration::from_millis(1));
            }
            while Instant::now() < next {
                std::hint::spin_loop();
            }
        }
    }
}

/// Door runs keep every game exactly where it is (frozen mid-door) across app
/// restarts: each game's state goes to games/<id>/suspend.state, the session's
/// view of them to session.json. Not a user save state; those stay off.
fn suspend(session: &Option<Session>, slots: &mut [Slot]) {
    let Some(sess) = session.as_ref().filter(|s| s.doors_on()) else { return };
    let dir = sess.run_dir().to_path_buf();
    for slot in slots.iter_mut() {
        if let Ok(data) = slot.core.save_state() {
            let _ = std::fs::write(dir.join("games").join(&slot.id).join("suspend.state"), data);
        }
    }
    let _ = std::fs::write(dir.join("session.json"), serde_json::to_string_pretty(&sess.suspend_info()).unwrap_or_default());
}

/// Put a door run back where it was suspended. False if there's nothing to resume.
fn resume(sess: &mut Session, slots: &mut [Slot]) -> bool {
    let dir = sess.run_dir().to_path_buf();
    let Ok(text) = std::fs::read_to_string(dir.join("session.json")) else { return false };
    let Ok(info) = serde_json::from_str::<serde_json::Value>(&text) else { return false };
    let states: Option<Vec<Vec<u8>>> = slots
        .iter()
        .map(|s| std::fs::read(dir.join("games").join(&s.id).join("suspend.state")).ok())
        .collect();
    let Some(states) = states else { return false };
    for (slot, data) in slots.iter_mut().zip(states) {
        if let Err(e) = slot.core.load_state(&data) {
            eprintln!("[{}] couldn't resume: {e}", slot.id);
            return false;
        }
    }
    sess.resume(&info);
    true
}

/// Play the opening of every game that has no in-game save yet, without showing
/// it, using the run's choices: games you're not in (door runs) are taken to
/// their first door and frozen there; the others until the player has control.
fn prepare(sess: &mut Session, slots: &mut [Slot], shared: &Shared) {
    for slot in slots.iter_mut() {
        let has_save = std::fs::metadata(slot.core.save_path()).map(|m| m.len() > 0).unwrap_or(false);
        if has_save || sess.prep_goal(&slot.id).is_none() {
            continue;
        }
        shared.status.lock().unwrap().preparing = Some(slot.name.clone());
        let t = Instant::now();
        let mut audio = Vec::new();
        let (mut frame, mut attempt) = (0u32, 0u32);
        let mut ready = false;
        while frame < 30_000 {
            match sess.prep_step(&slot.id, &mut slot.core, frame, attempt) {
                session::Prep::Ready => {
                    ready = true;
                    break;
                }
                session::Prep::Restart => {
                    slot.core.reset();
                    attempt += 1;
                    frame = 0;
                    continue;
                }
                session::Prep::Input(buttons) => {
                    slot.core.set_input(buttons);
                    slot.core.run_frame();
                    slot.core.take_audio(&mut audio);
                    audio.clear();
                }
            }
            frame += 1;
        }
        // If the opening didn't go as scripted, the player plays it (door runs:
        // the game's first door then goes where they were heading).
        eprintln!("[{}] opening played: {ready} ({} tries, {:.1} s)", slot.id, attempt + 1, t.elapsed().as_secs_f64());
    }
    shared.status.lock().unwrap().preparing = None;
}

fn flush_all(slots: &mut [Slot]) {
    for slot in slots.iter_mut() {
        match slot.core.flush_save_ram() {
            Ok(true) => eprintln!("[{}] saved {}", slot.id, slot.core.save_path().display()),
            Ok(false) => {}
            Err(e) => eprintln!("[{}] {e}", slot.id),
        }
    }
}

fn with_active<T>(
    slots: &mut [Slot],
    active: Option<usize>,
    f: impl FnOnce(&mut Slot) -> Result<T, String>,
) -> Result<T, String> {
    let i = active.ok_or("no game is running")?;
    f(&mut slots[i])
}

