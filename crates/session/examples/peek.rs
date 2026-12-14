//! Dev helper: load a state, run some frames (optional held buttons), write a screenshot.
//!   peek <core> <rom> <state> <frames> <out.ppm> [input bits] [save state out]
use retro_host::Core;
use std::path::Path;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let tmp = std::env::temp_dir().join("reach");
    let snes = a[1].ends_with(".sfc");
    let mut core = Core::load(Path::new(&a[0]), Path::new(&a[1]), &tmp, &tmp, if snes { 0x7E0000 } else { 0 }).unwrap();
    core.load_state(&std::fs::read(&a[2]).unwrap()).unwrap();
    let frames: u32 = a[3].parse().unwrap();
    let input: u16 = a.get(5).map(|s| s.parse().unwrap()).unwrap_or(0);
    let mut audio = Vec::new();
    for _ in 0..frames {
        core.set_input(input);
        core.run_frame();
        core.take_audio(&mut audio);
    }
    let (rgba, w, h, _) = core.frame();
    let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
    for px in rgba.chunks(4) {
        out.extend_from_slice(&px[..3]);
    }
    std::fs::write(&a[4], out).unwrap();
    if let Some(p) = a.get(6) {
        std::fs::write(p, core.save_state().unwrap()).unwrap();
    }
}
