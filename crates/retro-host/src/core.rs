//! One loaded libretro core + game.
//!
//! libretro callbacks are plain C functions with no "user data" pointer, so a
//! callback can't know which core called it. We solve that with a thread-local
//! pointer to the `CoreState` of whichever core we're currently calling into.
//! Every call into a core goes through `Core::enter`, which sets that pointer
//! for the duration of the call. Because each core is a different DLL with its
//! own globals, several cores can be loaded side by side this way, as long as
//! we only call into one at a time (we do: everything runs on the emu thread).
//!
//! Two games on the same core (FireRed and Emerald on mGBA) would share one DLL
//! and its globals, so each extra instance loads its own copy of the core file
//! (`instance_path`).

use crate::ffi::*;
use libloading::Library;
use std::cell::Cell;
use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_uint, c_void};
use std::path::{Path, PathBuf};
use std::ptr;

/// A memory region a core exposed through SET_MEMORY_MAPS, described for the UI.
#[derive(Clone, Debug)]
pub struct MemoryRegion {
    pub start: usize,
    pub len: usize,
    pub name: String,
}

/// Everything the C callbacks read or write. Lives in a Box so its address is stable.
struct CoreState {
    pixel_format: c_uint,
    /// Latest frame, converted to RGBA8888.
    rgba: Vec<u8>,
    width: u32,
    height: u32,
    frame_counter: u64,
    /// Interleaved stereo i16 samples produced since the last `take_audio`.
    audio: Vec<i16>,
    /// Joypad state for port 0, one bit per RETRO_DEVICE_ID_JOYPAD_* id.
    input_bits: u16,
    memory_descriptors: Vec<retro_memory_descriptor>,
    system_dir: CString,
    save_dir: CString,
    av_info: retro_system_av_info,
}

thread_local! {
    static CURRENT: Cell<*mut CoreState> = const { Cell::new(ptr::null_mut()) };
}

/// Which instances of each core file are loaded (index 0 = the file itself).
static INSTANCES: std::sync::Mutex<Vec<(PathBuf, Vec<bool>)>> = std::sync::Mutex::new(Vec::new());

/// Claim an instance of a core: the file itself if it isn't loaded yet, otherwise
/// a copy of it in the temp folder (a different file is a separate DLL with its
/// own globals). Returns the path to load and the instance index.
fn instance_path(core_path: &Path) -> Result<(PathBuf, usize), String> {
    let key = core_path.canonicalize().unwrap_or_else(|_| core_path.to_path_buf());
    let mut all = INSTANCES.lock().unwrap();
    let pos = match all.iter().position(|(p, _)| *p == key) {
        Some(i) => i,
        None => {
            all.push((key.clone(), Vec::new()));
            all.len() - 1
        }
    };
    let used = &mut all[pos].1;
    let n = used.iter().position(|u| !u).unwrap_or(used.len());
    if n == used.len() {
        used.push(false);
    }
    if n == 0 {
        used[0] = true;
        return Ok((core_path.to_path_buf(), 0));
    }
    let dir = std::env::temp_dir().join("errando-cores");
    std::fs::create_dir_all(&dir).map_err(|e| format!("couldn't make a core copy: {e}"))?;
    let stem = core_path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "core".into());
    let ext = core_path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    let copy = dir.join(format!("{stem}-{n}{ext}"));
    let same = std::fs::metadata(&copy).ok().map(|m| m.len()) == std::fs::metadata(core_path).ok().map(|m| m.len())
        && std::fs::read(&copy).ok() == std::fs::read(core_path).ok();
    if !same {
        std::fs::copy(core_path, &copy).map_err(|e| format!("couldn't make a core copy: {e}"))?;
    }
    used[n] = true;
    Ok((copy, n))
}

fn release_instance(core_path: &Path, n: usize) {
    let key = core_path.canonicalize().unwrap_or_else(|_| core_path.to_path_buf());
    if let Some((_, used)) = INSTANCES.lock().unwrap().iter_mut().find(|(p, _)| *p == key) {
        if let Some(u) = used.get_mut(n) {
            *u = false;
        }
    }
}

/// Run `f` against the core state of the core currently being called, if any.
fn with_current<R>(f: impl FnOnce(&mut CoreState) -> R) -> Option<R> {
    CURRENT.with(|c| {
        let p = c.get();
        if p.is_null() {
            None
        } else {
            // SAFETY: the pointer is only set by `Core::enter` while it holds `&mut self`.
            Some(f(unsafe { &mut *p }))
        }
    })
}

/// Function pointers resolved from the core library.
struct Api {
    set_environment: unsafe extern "C" fn(retro_environment_t),
    set_video_refresh: unsafe extern "C" fn(retro_video_refresh_t),
    set_audio_sample: unsafe extern "C" fn(retro_audio_sample_t),
    set_audio_sample_batch: unsafe extern "C" fn(retro_audio_sample_batch_t),
    set_input_poll: unsafe extern "C" fn(retro_input_poll_t),
    set_input_state: unsafe extern "C" fn(retro_input_state_t),
    init: unsafe extern "C" fn(),
    deinit: unsafe extern "C" fn(),
    api_version: unsafe extern "C" fn() -> c_uint,
    get_system_info: unsafe extern "C" fn(*mut retro_system_info),
    get_system_av_info: unsafe extern "C" fn(*mut retro_system_av_info),
    set_controller_port_device: unsafe extern "C" fn(c_uint, c_uint),
    reset: unsafe extern "C" fn(),
    run: unsafe extern "C" fn(),
    serialize_size: unsafe extern "C" fn() -> usize,
    serialize: unsafe extern "C" fn(*mut c_void, usize) -> bool,
    unserialize: unsafe extern "C" fn(*const c_void, usize) -> bool,
    load_game: unsafe extern "C" fn(*const retro_game_info) -> bool,
    unload_game: unsafe extern "C" fn(),
    get_memory_data: unsafe extern "C" fn(c_uint) -> *mut c_void,
    get_memory_size: unsafe extern "C" fn(c_uint) -> usize,
}

impl Api {
    unsafe fn load(lib: &Library) -> Result<Self, String> {
        macro_rules! sym {
            ($name:literal) => {
                *lib.get(concat!($name, "\0").as_bytes())
                    .map_err(|e| format!("core is missing {}: {e}", $name))?
            };
        }
        Ok(Api {
            set_environment: sym!("retro_set_environment"),
            set_video_refresh: sym!("retro_set_video_refresh"),
            set_audio_sample: sym!("retro_set_audio_sample"),
            set_audio_sample_batch: sym!("retro_set_audio_sample_batch"),
            set_input_poll: sym!("retro_set_input_poll"),
            set_input_state: sym!("retro_set_input_state"),
            init: sym!("retro_init"),
            deinit: sym!("retro_deinit"),
            api_version: sym!("retro_api_version"),
            get_system_info: sym!("retro_get_system_info"),
            get_system_av_info: sym!("retro_get_system_av_info"),
            set_controller_port_device: sym!("retro_set_controller_port_device"),
            reset: sym!("retro_reset"),
            run: sym!("retro_run"),
            serialize_size: sym!("retro_serialize_size"),
            serialize: sym!("retro_serialize"),
            unserialize: sym!("retro_unserialize"),
            load_game: sym!("retro_load_game"),
            unload_game: sym!("retro_unload_game"),
            get_memory_data: sym!("retro_get_memory_data"),
            get_memory_size: sym!("retro_get_memory_size"),
        })
    }
}

/// Where SNES cartridge RAM is mapped when the core gives no memory map (see `load`).
pub const SNES_SRAM_BASE: usize = 0x700000;

pub struct Core {
    api: Api,
    state: Box<CoreState>,
    library_name: String,
    // Kept alive for the core's lifetime: cores may hold pointers into these.
    _rom_data: Vec<u8>,
    _rom_path: CString,
    game_loaded: bool,
    /// Where the game's battery save (SRAM) is kept on disk.
    save_path: PathBuf,
    /// Hash of the SRAM as last written, so we only write when it changed.
    saved_hash: u64,
    /// The core file and which instance of it this is (see `instance_path`).
    instance: (PathBuf, usize),
    // Must be dropped last (after deinit), so it's the final field.
    _lib: Library,
}

impl Core {
    /// Load a core library and a ROM into it.
    ///
    /// `ram_base` is where the console's main RAM lives in its own address space
    /// (e.g. 0x02000000 for GBA EWRAM, 0x7E0000 for SNES WRAM). It's only used when
    /// the core doesn't publish a memory map (Snes9x doesn't): we then map the core's
    /// SYSTEM_RAM block at that address so `read_memory`/`write_memory` still work.
    pub fn load(core_path: &Path, rom_path: &Path, system_dir: &Path, save_dir: &Path, ram_base: usize) -> Result<Core, String> {
        std::fs::create_dir_all(system_dir).ok();
        std::fs::create_dir_all(save_dir).ok();

        let (load_path, n) = instance_path(core_path)?;
        let lib = match unsafe { Library::new(&load_path) } {
            Ok(l) => l,
            Err(e) => {
                release_instance(core_path, n);
                return Err(format!("couldn't load core {}: {e}", core_path.display()));
            }
        };
        let api = match unsafe { Api::load(&lib) } {
            Ok(a) => a,
            Err(e) => {
                release_instance(core_path, n);
                return Err(e);
            }
        };

        let to_c = |p: &Path| CString::new(p.to_string_lossy().as_bytes()).map_err(|e| e.to_string());
        let state = Box::new(CoreState {
            pixel_format: RETRO_PIXEL_FORMAT_0RGB1555, // libretro's default
            rgba: Vec::new(),
            width: 0,
            height: 0,
            frame_counter: 0,
            audio: Vec::with_capacity(4096),
            input_bits: 0,
            memory_descriptors: Vec::new(),
            system_dir: to_c(system_dir)?,
            save_dir: to_c(save_dir)?,
            av_info: Default::default(),
        });

        let rom_data = std::fs::read(rom_path).map_err(|e| format!("couldn't read ROM {}: {e}", rom_path.display()))?;
        let rom_path_c = to_c(rom_path)?;

        let mut core = Core {
            api,
            state,
            library_name: String::new(),
            _rom_data: rom_data,
            _rom_path: rom_path_c,
            game_loaded: false,
            save_path: save_dir.join(format!(
                "{}.srm",
                rom_path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "game".into())
            )),
            saved_hash: 0,
            instance: (core_path.to_path_buf(), n),
            _lib: lib,
        };

        core.enter(|api, state| unsafe {
            if (api.api_version)() != RETRO_API_VERSION {
                return Err("core uses an unsupported libretro API version".to_string());
            }
            (api.set_environment)(environment_cb);
            (api.init)();
            (api.set_video_refresh)(video_refresh_cb);
            (api.set_audio_sample)(audio_sample_cb);
            (api.set_audio_sample_batch)(audio_sample_batch_cb);
            (api.set_input_poll)(input_poll_cb);
            (api.set_input_state)(input_state_cb);
            let _ = state;
            Ok(())
        })?;

        // System info (name + whether the core insists on a file path).
        let mut info: retro_system_info = unsafe { std::mem::zeroed() };
        core.enter(|api, _| unsafe { (api.get_system_info)(&mut info) });
        core.library_name = cstr_or_empty(info.library_name);

        let game = retro_game_info {
            path: core._rom_path.as_ptr(),
            // Give the data too unless the core wants to open the file itself.
            data: if info.need_fullpath { ptr::null() } else { core._rom_data.as_ptr() as *const c_void },
            size: if info.need_fullpath { 0 } else { core._rom_data.len() },
            meta: ptr::null(),
        };
        let ok = core.enter(|api, _| unsafe { (api.load_game)(&game) });
        if !ok {
            return Err(format!("{} refused to load {}", core.library_name, rom_path.display()));
        }
        core.game_loaded = true;

        core.enter(|api, state| unsafe {
            let mut av = retro_system_av_info::default();
            (api.get_system_av_info)(&mut av);
            state.av_info = av;
            (api.set_controller_port_device)(0, RETRO_DEVICE_JOYPAD);
        });

        core.load_save_ram();

        if core.state.memory_descriptors.is_empty() {
            let (p, len) = core.enter(|api, _| unsafe {
                ((api.get_memory_data)(RETRO_MEMORY_SYSTEM_RAM), (api.get_memory_size)(RETRO_MEMORY_SYSTEM_RAM))
            });
            if !p.is_null() && len > 0 {
                core.state.memory_descriptors.push(retro_memory_descriptor {
                    flags: 0,
                    ptr: p,
                    offset: 0,
                    start: ram_base,
                    select: 0,
                    disconnect: 0,
                    len,
                    addrspace: c"SYSTEM_RAM (fallback)".as_ptr(),
                });
            }
            // SNES cartridge RAM (snes9x gives no memory map): where a LoROM game sees
            // it, $70:0000 (Super Metroid's AP item queues live there).
            if ram_base == 0x7E0000 {
                let (p, len) = core.enter(|api, _| unsafe {
                    ((api.get_memory_data)(RETRO_MEMORY_SAVE_RAM), (api.get_memory_size)(RETRO_MEMORY_SAVE_RAM))
                });
                if !p.is_null() && len > 0 {
                    core.state.memory_descriptors.push(retro_memory_descriptor {
                        flags: 0,
                        ptr: p,
                        offset: 0,
                        start: SNES_SRAM_BASE,
                        select: 0,
                        disconnect: 0,
                        len,
                        addrspace: c"SAVE_RAM (fallback)".as_ptr(),
                    });
                }
            }
        }

        Ok(core)
    }

    /// Call into the core with CURRENT pointing at our state.
    fn enter<R>(&mut self, f: impl FnOnce(&Api, &mut CoreState) -> R) -> R {
        let state_ptr: *mut CoreState = &mut *self.state;
        let prev = CURRENT.with(|c| c.replace(state_ptr));
        // SAFETY: state_ptr is valid for this call; callbacks access it through CURRENT
        // only while the core is executing inside `f`.
        let r = f(&self.api, unsafe { &mut *state_ptr });
        CURRENT.with(|c| c.set(prev));
        r
    }

    pub fn library_name(&self) -> &str {
        &self.library_name
    }
    pub fn fps(&self) -> f64 {
        self.state.av_info.timing.fps
    }
    pub fn sample_rate(&self) -> f64 {
        self.state.av_info.timing.sample_rate
    }

    /// Run one frame of emulation.
    pub fn run_frame(&mut self) {
        self.enter(|api, _| unsafe { (api.run)() });
    }

    pub fn reset(&mut self) {
        self.enter(|api, _| unsafe { (api.reset)() });
    }

    /// Latest frame as RGBA8888 plus its size and a counter that increases with every new frame.
    pub fn frame(&self) -> (&[u8], u32, u32, u64) {
        (&self.state.rgba, self.state.width, self.state.height, self.state.frame_counter)
    }

    /// Take the audio produced since the last call (interleaved stereo i16).
    pub fn take_audio(&mut self, out: &mut Vec<i16>) {
        out.clear();
        std::mem::swap(out, &mut self.state.audio);
    }

    /// Set joypad state for port 0. Bit n = RETRO_DEVICE_ID_JOYPAD id n.
    pub fn set_input(&mut self, bits: u16) {
        self.state.input_bits = bits;
    }

    // ---------- battery saves (SRAM) ----------

    /// Copy the .srm file (if any) into the core's save RAM. Called once after loading.
    fn load_save_ram(&mut self) {
        let path = self.save_path.clone();
        if let Some(block) = self.memory_block(RETRO_MEMORY_SAVE_RAM) {
            if let Ok(data) = std::fs::read(&path) {
                let n = data.len().min(block.len());
                block[..n].copy_from_slice(&data[..n]);
            }
            let h = hash(block);
            self.saved_hash = h;
        }
    }

    /// Write save RAM to disk if it changed since the last write.
    /// Returns Ok(true) if something was written. Cheap to call often.
    pub fn flush_save_ram(&mut self) -> Result<bool, String> {
        let path = self.save_path.clone();
        let last = self.saved_hash;
        let Some(block) = self.memory_block(RETRO_MEMORY_SAVE_RAM) else { return Ok(false) };
        let h = hash(block);
        if h == last {
            return Ok(false);
        }
        let data = block.to_vec();
        // Write to a temp file then rename, so a crash mid-write can't corrupt the save.
        let tmp = path.with_extension("srm.tmp");
        std::fs::write(&tmp, &data).map_err(|e| format!("couldn't write save: {e}"))?;
        std::fs::rename(&tmp, &path).map_err(|e| format!("couldn't write save: {e}"))?;
        self.saved_hash = h;
        Ok(true)
    }

    pub fn save_path(&self) -> &Path {
        &self.save_path
    }

    // ---------- save states ----------

    pub fn save_state(&mut self) -> Result<Vec<u8>, String> {
        self.enter(|api, _| unsafe {
            let size = (api.serialize_size)();
            if size == 0 {
                return Err("core doesn't support save states".into());
            }
            let mut buf = vec![0u8; size];
            if (api.serialize)(buf.as_mut_ptr() as *mut c_void, size) {
                Ok(buf)
            } else {
                Err("core failed to save state".into())
            }
        })
    }

    pub fn load_state(&mut self, data: &[u8]) -> Result<(), String> {
        self.enter(|api, _| unsafe {
            if (api.unserialize)(data.as_ptr() as *const c_void, data.len()) {
                Ok(())
            } else {
                Err("core rejected the save state".into())
            }
        })
    }

    // ---------- memory ----------

    /// Raw memory block by libretro id (RETRO_MEMORY_SYSTEM_RAM, SAVE_RAM, ...).
    pub fn memory_block(&mut self, id: c_uint) -> Option<&mut [u8]> {
        let (p, len) = self.enter(|api, _| unsafe { ((api.get_memory_data)(id), (api.get_memory_size)(id)) });
        if p.is_null() || len == 0 {
            None
        } else {
            // SAFETY: the core owns this memory and keeps it alive while the game is loaded.
            Some(unsafe { std::slice::from_raw_parts_mut(p as *mut u8, len) })
        }
    }

    /// Regions the core exposed through SET_MEMORY_MAPS (empty if it didn't).
    pub fn memory_regions(&self) -> Vec<MemoryRegion> {
        self.state
            .memory_descriptors
            .iter()
            .filter(|d| !d.ptr.is_null() && d.len > 0)
            .map(|d| MemoryRegion { start: d.start, len: d.len, name: cstr_or_empty(d.addrspace) })
            .collect()
    }

    /// Find the host pointer for a console address using the core's memory map.
    fn map_address(&self, addr: usize) -> Option<*mut u8> {
        for d in &self.state.memory_descriptors {
            if d.ptr.is_null() || d.len == 0 {
                continue;
            }
            let hit = if d.select != 0 {
                (addr & d.select) == (d.start & d.select)
            } else {
                addr >= d.start && addr < d.start + d.len
            };
            if !hit {
                continue;
            }
            let offset = reduce(addr.wrapping_sub(d.start), d.disconnect);
            if offset >= d.len {
                continue;
            }
            return Some(unsafe { (d.ptr as *mut u8).add(d.offset + offset) });
        }
        None
    }

    /// Read bytes at console addresses (e.g. 0x02000000 on GBA, 0x7E0000 on SNES).
    pub fn read_memory(&self, addr: usize, len: usize) -> Option<Vec<u8>> {
        (0..len)
            .map(|i| self.map_address(addr + i).map(|p| unsafe { *p }))
            .collect()
    }

    /// Write bytes at console addresses. Returns false if any byte isn't mapped.
    pub fn write_memory(&mut self, addr: usize, bytes: &[u8]) -> bool {
        let ptrs: Option<Vec<*mut u8>> = (0..bytes.len()).map(|i| self.map_address(addr + i)).collect();
        match ptrs {
            Some(ptrs) => {
                for (p, b) in ptrs.into_iter().zip(bytes) {
                    unsafe { *p = *b };
                }
                true
            }
            None => false,
        }
    }
}

impl Drop for Core {
    fn drop(&mut self) {
        if self.game_loaded {
            let _ = self.flush_save_ram();
        }
        let loaded = self.game_loaded;
        self.enter(|api, _| unsafe {
            if loaded {
                (api.unload_game)();
            }
            (api.deinit)();
        });
        release_instance(&self.instance.0, self.instance.1);
    }
}

fn hash(bytes: &[u8]) -> u64 {
    // FNV-1a
    bytes.iter().fold(0xcbf29ce484222325u64, |h, b| (h ^ *b as u64).wrapping_mul(0x100000001b3))
}

/// libretro's address "disconnect" reduction (removes bits that aren't wired up).
fn reduce(mut addr: usize, mut mask: usize) -> usize {
    while mask != 0 {
        let tmp = (mask - 1) & !mask;
        addr = (addr & tmp) | ((addr >> 1) & !tmp);
        mask = (mask & mask.wrapping_sub(1)) >> 1;
    }
    addr
}

fn cstr_or_empty(p: *const c_char) -> String {
    if p.is_null() {
        String::new()
    } else {
        unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
    }
}

pub fn default_dirs(base: &Path, game_id: &str) -> (PathBuf, PathBuf) {
    (base.join("system"), base.join("saves").join(game_id))
}

// ---------------- C callbacks ----------------

unsafe extern "C" fn environment_cb(cmd: c_uint, data: *mut c_void) -> bool {
    let cmd = cmd & !(RETRO_ENVIRONMENT_EXPERIMENTAL | RETRO_ENVIRONMENT_PRIVATE);
    with_current(|s| match cmd {
        ENV_GET_CAN_DUPE => {
            *(data as *mut bool) = true;
            true
        }
        ENV_GET_SYSTEM_DIRECTORY => {
            *(data as *mut *const c_char) = s.system_dir.as_ptr();
            true
        }
        ENV_GET_SAVE_DIRECTORY => {
            *(data as *mut *const c_char) = s.save_dir.as_ptr();
            true
        }
        ENV_SET_PIXEL_FORMAT => {
            let fmt = *(data as *const c_uint);
            if fmt <= RETRO_PIXEL_FORMAT_RGB565 {
                s.pixel_format = fmt;
                true
            } else {
                false
            }
        }
        ENV_SET_MEMORY_MAPS => {
            let map = &*(data as *const retro_memory_map);
            s.memory_descriptors = if map.descriptors.is_null() {
                Vec::new()
            } else {
                std::slice::from_raw_parts(map.descriptors, map.num_descriptors as usize).to_vec()
            };
            true
        }
        ENV_SET_SYSTEM_AV_INFO => {
            s.av_info = *(data as *const retro_system_av_info);
            true
        }
        ENV_SET_GEOMETRY => {
            s.av_info.geometry = *(data as *const retro_game_geometry);
            true
        }
        ENV_GET_INPUT_BITMASKS => true,
        ENV_GET_LANGUAGE => {
            *(data as *mut c_uint) = 0; // English
            true
        }
        // Accept these without doing anything.
        ENV_SET_PERFORMANCE_LEVEL | ENV_SET_INPUT_DESCRIPTORS | ENV_SET_CONTROLLER_INFO | ENV_SET_VARIABLES => true,
        // Everything else (core options, logging, messages, ...) is unsupported for now;
        // cores fall back to their defaults.
        _ => false,
    })
    .unwrap_or(false)
}

unsafe extern "C" fn video_refresh_cb(data: *const c_void, width: c_uint, height: c_uint, pitch: usize) {
    with_current(|s| {
        if data.is_null() {
            return; // duplicate frame: keep the previous one
        }
        let (w, h) = (width as usize, height as usize);
        s.rgba.resize(w * h * 4, 0);
        let src = data as *const u8;
        for y in 0..h {
            let row = src.add(y * pitch);
            let out = &mut s.rgba[y * w * 4..(y + 1) * w * 4];
            match s.pixel_format {
                RETRO_PIXEL_FORMAT_XRGB8888 => {
                    for x in 0..w {
                        let p = row.add(x * 4);
                        // little-endian XRGB8888 is stored B, G, R, X
                        out[x * 4] = *p.add(2);
                        out[x * 4 + 1] = *p.add(1);
                        out[x * 4 + 2] = *p;
                        out[x * 4 + 3] = 255;
                    }
                }
                RETRO_PIXEL_FORMAT_RGB565 => {
                    for x in 0..w {
                        let v = (row.add(x * 2) as *const u16).read_unaligned();
                        let r = ((v >> 11) & 0x1f) as u8;
                        let g = ((v >> 5) & 0x3f) as u8;
                        let b = (v & 0x1f) as u8;
                        out[x * 4] = (r << 3) | (r >> 2);
                        out[x * 4 + 1] = (g << 2) | (g >> 4);
                        out[x * 4 + 2] = (b << 3) | (b >> 2);
                        out[x * 4 + 3] = 255;
                    }
                }
                _ => {
                    // 0RGB1555
                    for x in 0..w {
                        let v = (row.add(x * 2) as *const u16).read_unaligned();
                        let r = ((v >> 10) & 0x1f) as u8;
                        let g = ((v >> 5) & 0x1f) as u8;
                        let b = (v & 0x1f) as u8;
                        out[x * 4] = (r << 3) | (r >> 2);
                        out[x * 4 + 1] = (g << 3) | (g >> 2);
                        out[x * 4 + 2] = (b << 3) | (b >> 2);
                        out[x * 4 + 3] = 255;
                    }
                }
            }
        }
        s.width = width;
        s.height = height;
        s.frame_counter += 1;
    });
}

unsafe extern "C" fn audio_sample_cb(left: i16, right: i16) {
    with_current(|s| {
        s.audio.push(left);
        s.audio.push(right);
    });
}

unsafe extern "C" fn audio_sample_batch_cb(data: *const i16, frames: usize) -> usize {
    with_current(|s| {
        s.audio.extend_from_slice(std::slice::from_raw_parts(data, frames * 2));
    });
    frames
}

unsafe extern "C" fn input_poll_cb() {}

unsafe extern "C" fn input_state_cb(port: c_uint, device: c_uint, _index: c_uint, id: c_uint) -> i16 {
    with_current(|s| {
        if port != 0 || (device & 0xff) != RETRO_DEVICE_JOYPAD {
            return 0;
        }
        if id == RETRO_DEVICE_ID_JOYPAD_MASK {
            s.input_bits as i16
        } else if id < 16 {
            ((s.input_bits >> id) & 1) as i16
        } else {
            0
        }
    })
    .unwrap_or(0)
}
