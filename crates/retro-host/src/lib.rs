//! retro-host: a minimal libretro frontend library.
//!
//! Loads libretro cores (emulators packaged as DLLs), runs them frame by frame,
//! and exposes video (RGBA), audio (stereo i16), input, RAM access and save states.

pub mod core;
mod ffi;

pub use crate::core::{default_dirs, Core, MemoryRegion};

/// Joypad button bits, matching RETRO_DEVICE_ID_JOYPAD_* ids.
pub mod joypad {
    pub const B: u16 = 1 << 0;
    pub const Y: u16 = 1 << 1;
    pub const SELECT: u16 = 1 << 2;
    pub const START: u16 = 1 << 3;
    pub const UP: u16 = 1 << 4;
    pub const DOWN: u16 = 1 << 5;
    pub const LEFT: u16 = 1 << 6;
    pub const RIGHT: u16 = 1 << 7;
    pub const A: u16 = 1 << 8;
    pub const X: u16 = 1 << 9;
    pub const L: u16 = 1 << 10;
    pub const R: u16 = 1 << 11;
}

/// libretro memory block ids for `Core::memory_block`.
pub mod memory {
    pub const SAVE_RAM: u32 = 0;
    pub const SYSTEM_RAM: u32 = 2;
}
