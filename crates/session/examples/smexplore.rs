//! Dev helper: Super Metroid from power-on with mashing; prints the game state ($0998)
//! as it changes and writes screenshots.
//!   smexplore <core> <rom> <frames> <outdir> [state out]
use retro_host::Core;
use std::path::Path;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let tmp = std::env::temp_dir().join("smx");
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let mut core = Core::load(Path::new(&a[0]), Path::new(&a[1]), &tmp, &tmp, 0x7E0000).unwrap();
    for r in core.memory_regions() {
        println!("region {:#08x} {:#x} {}", r.start, r.len, r.name);
    }
    let frames: u32 = a[2].parse().unwrap();
    let out = Path::new(&a[3]);
    std::fs::create_dir_all(out).unwrap();
    let mut audio = Vec::new();
    let mut last = 0xFFFF;
    for f in 0..frames {
        core.set_input(session::mash(f));
        core.run_frame();
        core.take_audio(&mut audio);
        let gs = core.read_memory(0x7E0998, 2).map(|b| u16::from_le_bytes([b[0], b[1]])).unwrap_or(0xFFFF);
        if gs != last {
            let room = core.read_memory(0x7E079B, 2).map(|b| u16::from_le_bytes([b[0], b[1]])).unwrap_or(0);
            println!("frame {f}: state {gs:#04x} room {room:#06x}");
            last = gs;
        }
        if f % 600 == 0 || f + 1 == frames {
            let (rgba, w, h, _) = core.frame();
            let mut ppm = format!("P6\n{w} {h}\n255\n").into_bytes();
            for px in rgba.chunks(4) {
                ppm.extend_from_slice(&px[..3]);
            }
            std::fs::write(out.join(format!("f{f:06}.ppm")), ppm).unwrap();
        }
    }
    if let Some(p) = a.get(4) {
        std::fs::write(p, core.save_state().unwrap()).unwrap();
    }
    let sram = core.read_memory(0x702000, 16);
    println!("sram@702000 {sram:?}");
}
