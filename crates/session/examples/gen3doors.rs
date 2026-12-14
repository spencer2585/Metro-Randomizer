//! Dev check: every door destination in a Gen 3 preset's doors.json, in the real game.
//!   gen3doors <core> <rom> <preset dir> <state> <direction to a warp: up|down|left|right>
//! From the state, walks until the game picks a warp destination, and at that
//! moment points it at each door's inside and outside in turn; the player must
//! end up on that map, in the overworld, on that warp.
//! HOLD=1 (ROM with the door hold): arms the hold instead, waits until the game is
//! held at the door (its destination already read), then points and releases.
use retro_host::{joypad, Core};
use session::Memory;
use std::path::Path;

fn run(c: &mut Core, frames: u32, input: u16) {
    let mut audio = Vec::new();
    for _ in 0..frames {
        c.set_input(input);
        c.run_frame();
        c.take_audio(&mut audio);
    }
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let tmp = std::env::temp_dir().join("gen3doors");
    let mut c = Core::load(Path::new(&a[0]), Path::new(&a[1]), &tmp, &tmp, 0).unwrap();
    c.load_state(&std::fs::read(&a[3]).unwrap()).unwrap();
    let preset = Path::new(&a[2]);
    let patch: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(preset.join("patch.json")).unwrap()).unwrap();
    let doors: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(preset.join("doors.json")).unwrap()).unwrap();
    let ram = &patch["client"]["ram"]["rev0"];
    let sb1p = ram["gSaveBlock1Ptr"].as_u64().unwrap() as usize;
    let gmain = ram["gMain"].as_u64().unwrap() as usize + patch["client"]["in_overworld_offset"].as_u64().unwrap() as usize;
    let ow_value = patch["client"]["in_overworld_value"].as_u64().map(|v| v as u32);
    let in_ow = |c: &Core| match ow_value { Some(v) => c.read_u32(gmain) == Some(v), None => c.read(gmain, 1).unwrap()[0] == 1 };
    let dest_addr = doors["runtime"]["warp_destination"].as_u64().unwrap() as usize;
    let dir = match a[4].as_str() { "up" => joypad::UP, "down" => joypad::DOWN, "left" => joypad::LEFT, _ => joypad::RIGHT };
    let before = c.read(dest_addr, 3).unwrap();
    let mut f = 0;
    while c.read(dest_addr, 3).unwrap() == before {
        run(&mut c, 1, if f % 8 == 0 { joypad::B } else { dir });
        f += 1;
        assert!(f < 600, "never took a warp");
    }
    let hold = std::env::var("HOLD").is_ok();
    const GATE: usize = 0x0203_FFF8;
    if hold {
        c.write(GATE, &[1, 0, 0]);
        let mut n = 0;
        while c.read(GATE + 1, 1).unwrap()[0] != 1 {
            run(&mut c, 1, 0);
            n += 1;
            assert!(n < 600, "never held");
        }
        println!("held {n} frames after the warp started");
    }
    let freeze = c.save_state().unwrap();
    let (mut ok, mut bad) = (0, 0);
    for d in doors["doors"].as_array().unwrap() {
        for side in ["outside", "inside"] {
            let dest: Vec<u8> = d[side]["dest"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap() as u8).collect();
            c.load_state(&freeze).unwrap();
            c.write(dest_addr, &[dest[0], dest[1], dest[2], 0, 0xFF, 0xFF, 0xFF, 0xFF]);
            if hold {
                run(&mut c, 30, 0);
                c.write(GATE + 2, &[1]);
            }
            run(&mut c, 200, 0);
            for _ in 0..20 { if in_ow(&c) { break; } run(&mut c, 30, 0); }
            let sb1 = c.read_u32(sb1p).unwrap() as usize;
            let loc = c.read(sb1 + 4, 3).unwrap();
            let good = loc == dest && in_ow(&c);
            if good { ok += 1 } else { bad += 1; println!("BAD {} {side}: wanted {dest:?}, got {loc:?}, overworld {}", d["name"], in_ow(&c)) }
        }
    }
    println!("{ok} ok, {bad} bad");
}
