//! Dev helper: run a game with a button script and save numbered screenshots.
//!   film <core> <rom> <out dir> <script> [every N frames]
//! script: comma list of <button><frames> with buttons A B S(tart) U D L R N(one),
//! e.g. "N300,A2,N30,A2" ; the script repeats its last item until 'total' frames: T5000
use retro_host::{joypad, Core};
use std::path::Path;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let tmp = std::env::temp_dir().join(format!("film{}", std::process::id()));
    let snes = a[1].ends_with(".sfc");
    let mut c = Core::load(Path::new(&a[0]), Path::new(&a[1]), &tmp, &tmp, if snes { 0x7E0000 } else { 0 }).unwrap();
    let every: u32 = a.get(4).map(|s| s.parse().unwrap()).unwrap_or(60);
    let mut seq: Vec<u16> = Vec::new();
    let mut total = 0u32;
    for step in a[3].split(',') {
        let (b, n) = step.split_at(1);
        let n: u32 = n.parse().unwrap();
        if b == "T" { total = n; continue; }
        let bits = match b { "A" => joypad::A, "B" => joypad::B, "S" => joypad::START, "U" => joypad::UP, "D" => joypad::DOWN, "L" => joypad::LEFT, "R" => joypad::RIGHT, _ => 0 };
        for _ in 0..n { seq.push(bits); }
    }
    let total = total.max(seq.len() as u32);
    std::fs::create_dir_all(&a[2]).unwrap();
    let mut audio = Vec::new();
    for f in 0..total {
        let input = seq.get(f as usize).copied().unwrap_or(0);
        c.set_input(input);
        c.run_frame();
        c.take_audio(&mut audio);
        if f % every == 0 {
            let (rgba, w, h, _) = c.frame();
            let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
            for px in rgba.chunks(4) { out.extend_from_slice(&px[..3]); }
            std::fs::write(format!("{}/f{:06}.ppm", a[2], f), out).unwrap();
        }
    }
}
