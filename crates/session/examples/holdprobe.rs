//! Dev check: the Gen 3 door hold in a real core (ROM with the hold installed).
//!   holdprobe <core> <rom> <preset dir> <state> <group> <num> <warp id> <dirs> <to group> <to num> <to warp id>
//! Warps to (group, num, warp id) from the state, arms the hold, walks <dirs> into a
//! warp; checks the game waits on the faded screen; points the warp at
//! (to ...) and releases; checks where the player lands. Then an unarmed warp.
use retro_host::{joypad, Core};
use session::{Adapter, Memory};
use std::path::Path;

const GATE: usize = 0x0203_FFF8;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let tmp = std::env::temp_dir().join("holdprobe");
    let rom = std::fs::read(&a[1]).unwrap();
    let patch = std::fs::read_to_string(Path::new(&a[2]).join("patch.json")).unwrap();
    let mut g = session::gen3::Gen3::new(&patch, &rom, None, "Spencer", &serde_json::json!({})).unwrap();
    let mut c = Core::load(Path::new(&a[0]), Path::new(&a[1]), &tmp, &tmp, 0).unwrap();
    c.load_state(&std::fs::read(&a[3]).unwrap()).unwrap();
    let p: serde_json::Value = serde_json::from_str(&patch).unwrap();
    let sb1p = p["client"]["ram"]["rev0"]["gSaveBlock1Ptr"].as_u64().unwrap() as usize;
    let wd = p["client"]["warp_destination"].as_u64().unwrap() as usize;
    let n = |i: usize| a[i].parse::<u8>().unwrap();
    let spawn = serde_json::json!({"warp": [n(4), n(5), n(6)]});
    let to = [n(8), n(9), n(10)];
    let mut audio = Vec::new();
    let mut step = |c: &mut Core, b: u16| { c.set_input(b); c.run_frame(); c.take_audio(&mut audio); };
    let mut f = 0;
    while !(g.teleport_ready(&mut c) && g.teleport(&mut c, &spawn, false)) { step(&mut c, if f % 8 == 0 { joypad::B } else { 0 }); f += 1; }
    for _ in 0..200 { step(&mut c, 0); }
    let loc = |c: &Core| { let sb1 = c.read_u32(sb1p).unwrap() as usize; c.read(sb1 + 4, 3).unwrap() };
    let start = loc(&c);
    c.write(GATE, &[1, 0, 0, 0]);
    let mut inputs = Vec::new();
    for t in a[7].split(',') {
        let b = match &t[..1] { "U" => joypad::UP, "D" => joypad::DOWN, "L" => joypad::LEFT, "R" => joypad::RIGHT, _ => 0 };
        for _ in 0..t[1..].parse::<u32>().unwrap() { inputs.push(b); }
    }
    let mut waited = None;
    for (i, b) in inputs.iter().enumerate() {
        step(&mut c, *b);
        if c.read(GATE + 1, 1).unwrap()[0] == 1 { waited = Some(i); break; }
    }
    let Some(i) = waited else { println!("never held (at {:?})", loc(&c)); std::process::exit(1) };
    for _ in 0..120 { step(&mut c, 0); }
    let held_at = loc(&c);
    println!("held at frame {i}; still holding after 2 s: {}; location {held_at:?} (vanilla), dest {:?}",
        c.read(GATE + 1, 1).unwrap()[0] == 1, c.read(wd, 3).unwrap());
    c.write(wd, &[to[0], to[1], to[2], 0, 0xFF, 0xFF, 0xFF, 0xFF]);
    c.write(GATE + 2, &[1]);
    for _ in 0..240 { step(&mut c, 0); }
    let landed = loc(&c);
    println!("released -> {landed:?} (want {to:?}), gate {:?}", c.read(GATE, 3).unwrap());
    let shot = |c: &Core, p: &str| {
        let (rgba, w, h, _) = c.frame();
        let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
        for px in rgba.chunks(4) { out.extend_from_slice(&px[..3]); }
        std::fs::write(p, out).unwrap();
    };
    shot(&c, "/tmp/hold_1.ppm");
    // Unarmed: back out the way we came (walk down off the mat), a normal warp.
    let before = loc(&c);
    for _ in 0..90 { step(&mut c, joypad::DOWN); }
    for _ in 0..200 { step(&mut c, 0); }
    shot(&c, "/tmp/hold_2.ppm");
    println!("unarmed warp: {before:?} -> {:?}, gate {:?}", loc(&c), c.read(GATE, 3).unwrap());
    let ok = landed[..] == to[..] && start != landed;
    println!("{}", if ok { "ok" } else { "WRONG" });
}
