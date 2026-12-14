//! Dev check: Gen 3 teleport from ordinary play, real core.
//!   tele3 <core> <rom> <preset dir> <state> <group> <number> <warp id>
use retro_host::Core;
use session::{Adapter, Memory};
use std::path::Path;

const HOLD: u16 = retro_host::joypad::LEFT;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let tmp = std::env::temp_dir().join("tele3");
    let rom = std::fs::read(&a[1]).unwrap();
    let patch = std::fs::read_to_string(Path::new(&a[2]).join("patch.json")).unwrap();
    let mut g = session::gen3::Gen3::new(&patch, &rom, None, "Spencer", &serde_json::json!({})).unwrap();
    let mut c = Core::load(Path::new(&a[0]), Path::new(&a[1]), &tmp, &tmp, 0).unwrap();
    c.load_state(&std::fs::read(&a[3]).unwrap()).unwrap();
    let p: serde_json::Value = serde_json::from_str(&patch).unwrap();
    let sb1p = p["client"]["ram"]["rev0"]["gSaveBlock1Ptr"].as_u64().unwrap() as usize;
    let spawn = serde_json::json!({"warp": [a[4].parse::<u8>().unwrap(), a[5].parse::<u8>().unwrap(), a[6].parse::<u8>().unwrap()]});
    let mut audio = Vec::new();
    let mut f = 0;
    // clear text first
    loop {
        let ready = f > 75 && g.teleport_ready(&mut c);
        if ready && g.teleport(&mut c, &spawn, false) { println!("teleport started at frame {f}"); break; }
        c.set_input(if f < 60 { if f % 8 == 0 { retro_host::joypad::B } else { 0 } } else { HOLD });
        c.run_frame(); c.take_audio(&mut audio); f += 1;
        assert!(f < 2000, "never ready");
    }
    for _ in 0..240 { c.set_input(HOLD); c.run_frame(); c.take_audio(&mut audio); }
    for _ in 0..60 { c.set_input(0); c.run_frame(); c.take_audio(&mut audio); }
    let sb1 = c.read_u32(sb1p).unwrap() as usize;
    println!("now at {:?} pos {:?}", c.read(sb1 + 4, 3), c.read(sb1, 4));
    let (rgba, w, h, _) = c.frame();
    let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
    for px in rgba.chunks(4) { out.extend_from_slice(&px[..3]); }
    std::fs::write("/tmp/tele3.ppm", out).unwrap();
}
