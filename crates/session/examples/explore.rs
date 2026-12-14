//! Dev helper for scripting openings: run a GBA game with a button script,
//! printing the player's map and position (Gen 3 save block 1) whenever they change.
//!   explore <core> <rom> <sb1 ptr addr> <script> <out.ppm> [state in|-] [state out]
//! script: comma list of <cmd><frames>: A B S U D L R N(one), M (mash A), X (mash B)
use retro_host::{joypad, Core};
use session::Memory;
use std::path::Path;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let tmp = std::env::temp_dir().join(format!("explore{}", std::process::id()));
    let mut c = Core::load(Path::new(&a[0]), Path::new(&a[1]), &tmp, &tmp, 0).unwrap();
    if let Some(s) = a.get(5).filter(|s| *s != "-") {
        c.load_state(&std::fs::read(s).unwrap()).unwrap();
    }
    let sb1p = usize::from_str_radix(a[2].trim_start_matches("0x"), 16).unwrap();
    let mut audio = Vec::new();
    let mut last = Vec::new();
    let flags = |c: &Core| -> Vec<u8> {
        let sb1 = c.read_u32(sb1p).unwrap_or(0) as usize;
        if (0x0200_0000..0x0204_0000).contains(&sb1) { c.read(sb1, 0x3D00).unwrap_or_default() } else { vec![] }
    };
    let f0 = flags(&c);
    let mut f = 0u32;
    let every: u32 = std::env::var("EVERY").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
    let shot = |c: &Core, path: String| {
        let (rgba, w, h, _) = c.frame();
        let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
        for px in rgba.chunks(4) { out.extend_from_slice(&px[..3]); }
        std::fs::write(path, out).unwrap();
    };
    for step in a[3].split(',') {
        let (b, n) = step.split_at(1);
        let n: u32 = n.parse().unwrap();
        for i in 0..n {
            let bits = match b {
                "A" => joypad::A, "B" => joypad::B, "S" => joypad::START, "U" => joypad::UP, "D" => joypad::DOWN,
                "L" => joypad::LEFT, "R" => joypad::RIGHT,
                "M" => if i % 10 < 2 { joypad::A } else { 0 },
                "X" => if i % 10 < 2 { joypad::B } else { 0 },
                _ => 0,
            };
            c.set_input(bits);
            c.run_frame();
            c.take_audio(&mut audio);
            f += 1;
            if let Ok(d) = std::env::var("DUMP") {
                for item in d.split(',') {
                    let (fr, path) = item.split_once(':').unwrap();
                    if fr.parse::<u32>().unwrap() == f {
                        std::fs::write(path, c.read(0x0200_0000, 0x40000).unwrap()).unwrap();
                        std::fs::write(format!("{path}.iw"), c.read(0x0300_0000, 0x8000).unwrap()).unwrap();
                    }
                }
            }
            if every > 0 && f % every == 0 {
                shot(&c, format!("/tmp/ex/f{f:06}.ppm"));
            }
            let sb1 = c.read_u32(sb1p).unwrap_or(0) as usize;
            let now = if (0x0200_0000..0x0204_0000).contains(&sb1) { c.read(sb1, 6).unwrap_or_default() } else { vec![] };
            if now != last {
                if now.len() == 6 {
                    let x = i16::from_le_bytes([now[0], now[1]]);
                    let y = i16::from_le_bytes([now[2], now[3]]);
                    println!("f{f} ({step}) map {}.{} pos {x},{y}", now[4], now[5]);
                }
                last = now;
            }
        }
    }
    if let Ok(g) = std::env::var("GMAIN") { let a = usize::from_str_radix(&g, 16).unwrap(); println!("gMain+4 = {:X?}", c.read_u32(a + 4)); }
    let f1 = flags(&c);
    if f0.len() == f1.len() && std::env::var("RAW").is_ok() {
        for i in 0..f0.len() { if f0[i] != f1[i] { println!("sb1+0x{i:X}: {:02X} -> {:02X}", f0[i], f1[i]); } }
    }
    let (f0, f1) = (f0.get(0x1450..).map(|s| s.to_vec()).unwrap_or_default(), f1.get(0x1450..).map(|s| s.to_vec()).unwrap_or_default());
    if f0.len() == f1.len() {
        for i in 0..0x12C * 8 {
            let (a0, a1) = (f0[i / 8] >> (i % 8) & 1, f1[i / 8] >> (i % 8) & 1);
            if a0 != a1 { println!("flag {i} -> {a1}"); }
        }
        for v in 0..0x100 {
            let o = 0x12C + v * 2;
            let (a0, a1) = (u16::from_le_bytes([f0[o], f0[o + 1]]), u16::from_le_bytes([f1[o], f1[o + 1]]));
            if a0 != a1 { println!("var 0x{:X}: {a0} -> {a1}", 0x4000 + v); }
        }
    }
    let (rgba, w, h, _) = c.frame();
    let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
    for px in rgba.chunks(4) { out.extend_from_slice(&px[..3]); }
    std::fs::write(&a[4], out).unwrap();
    if let Some(p) = a.get(6) { std::fs::write(p, c.save_state().unwrap()).unwrap(); }
}
