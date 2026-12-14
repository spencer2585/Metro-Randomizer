//! Headless test of the core host, no UI needed.
//!
//!   cargo run -p retro-host --example headless -- <coreA> <romA> [<coreB> <romB>]
//!
//! For each game: boots it, runs 600 frames (pressing Start now and then),
//! writes a screenshot (<name>.ppm), lists memory regions, checks that a save
//! state round-trip is deterministic. With two games it also loads both at
//! once and alternates between them to prove they can coexist.

use retro_host::{default_dirs, joypad, memory, Core};
use std::path::{Path, PathBuf};

fn hash(bytes: &[u8]) -> u64 {
    // FNV-1a, good enough to compare frames.
    bytes.iter().fold(0xcbf29ce484222325u64, |h, b| (h ^ *b as u64).wrapping_mul(0x100000001b3))
}

fn run(core: &mut Core, frames: u32, mash_start: bool) -> usize {
    let mut samples = 0;
    let mut audio = Vec::new();
    for i in 0..frames {
        let pressing = mash_start && (i / 20) % 2 == 1;
        core.set_input(if pressing { joypad::START | joypad::A } else { 0 });
        core.run_frame();
        core.take_audio(&mut audio);
        samples += audio.len() / 2;
    }
    samples
}

fn write_ppm(path: &Path, core: &Core) {
    let (rgba, w, h, _) = core.frame();
    let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
    for px in rgba.chunks_exact(4) {
        out.extend_from_slice(&px[..3]);
    }
    std::fs::write(path, out).unwrap();
}

fn test_one(core_path: &Path, rom: &Path, base: &Path, id: &str) -> Core {
    // GBA EWRAM / SNES WRAM, used only if the core has no memory map.
    let ram_base = if rom.extension().is_some_and(|e| e == "gba") { 0x0200_0000 } else { 0x7E_0000 };
    let (sys, save) = default_dirs(base, id);
    let mut core = Core::load(core_path, rom, &sys, &save, ram_base).unwrap_or_else(|e| panic!("{id}: {e}"));
    println!("== {id}: {} | {:.4} fps | {} Hz", core.library_name(), core.fps(), core.sample_rate());

    let samples = run(&mut core, 600, true);
    let (_, w, h, n) = core.frame();
    println!("   ran 600 frames: {w}x{h}, {n} video frames, {samples} audio frames ({:.0} Hz effective)",
        samples as f64 / (600.0 / core.fps()));
    write_ppm(&base.join(format!("{id}.ppm")), &core);

    let regions = core.memory_regions();
    println!("   memory map regions: {}", regions.len());
    for r in &regions {
        println!("     0x{:08X} len 0x{:X} {}", r.start, r.len, r.name);
    }
    match core.memory_block(memory::SYSTEM_RAM) {
        Some(b) => println!("   SYSTEM_RAM block: {} bytes", b.len()),
        None => println!("   SYSTEM_RAM block: none"),
    }
    if let Some(r) = regions.first() {
        let before = core.read_memory(r.start, 16);
        println!("   read 16 bytes @0x{:X}: {:02X?}", r.start, before);
    }

    // Save state determinism: save, run 120 frames, hash; load, run 120 frames, hash.
    let state = core.save_state().expect("save state");
    run(&mut core, 120, false);
    let a = hash(core.frame().0);
    core.load_state(&state).expect("load state");
    run(&mut core, 120, false);
    let b = hash(core.frame().0);
    println!("   save state: {} bytes, round-trip deterministic: {}", state.len(), a == b);

    // RAM write test: write a byte to the first mapped region and read it back.
    if let Some(r) = regions.first() {
        let orig = core.read_memory(r.start + 0x10, 1).unwrap()[0];
        let ok = core.write_memory(r.start + 0x10, &[orig ^ 0xFF]);
        let back = core.read_memory(r.start + 0x10, 1).unwrap()[0];
        core.write_memory(r.start + 0x10, &[orig]);
        println!("   RAM write/readback: {}", ok && back == orig ^ 0xFF);
    }
    // Battery save persistence: change save RAM, flush, reload the core, check it stuck.
    let marker = [0xE4, 0x52, 0x41, 0x4E];
    let saved = match core.memory_block(memory::SAVE_RAM) {
        Some(sram) => {
            sram[..4].copy_from_slice(&marker);
            core.flush_save_ram().is_ok_and(|w| w)
        }
        None => false,
    };
    drop(core);
    let mut core = Core::load(core_path, rom, &sys, &save, ram_base).unwrap();
    let back = core.memory_block(memory::SAVE_RAM).map(|s| s[..4] == marker).unwrap_or(false);
    println!("   SRAM saved to disk: {saved}, restored after reload: {back}");
    core
}

fn main() {
    let args: Vec<PathBuf> = std::env::args().skip(1).map(PathBuf::from).collect();
    if args.len() != 2 && args.len() != 4 {
        eprintln!("usage: headless <core> <rom> [<core2> <rom2>]");
        std::process::exit(2);
    }
    let base = std::env::temp_dir().join("retro-host-test");
    std::fs::create_dir_all(&base).unwrap();
    println!("output dir: {}", base.display());

    let mut a = test_one(&args[0], &args[1], &base, "game_a");
    if args.len() == 4 {
        let mut b = test_one(&args[2], &args[3], &base, "game_b");
        // Both loaded at once: alternate and confirm each keeps its own state.
        let (ha, hb) = (hash(a.frame().0), hash(b.frame().0));
        for _ in 0..5 {
            run(&mut a, 30, false);
            run(&mut b, 30, false);
        }
        println!("== both loaded, alternated 5x30 frames each: A advanced {}, B advanced {}",
            hash(a.frame().0) != ha, hash(b.frame().0) != hb);
        println!("   A frames: {}, B frames: {}", a.frame().3, b.frame().3);
    }
    println!("done");
}
