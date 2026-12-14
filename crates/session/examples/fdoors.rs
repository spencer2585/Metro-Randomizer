//! Dev check: every FireRed door destination in doors.json, in the real game.
//!   fdoors <core> <rom> <bedroom state> <doors.json>
//! Takes the bedroom stairs, and at the moment the game picks the warp's
//! destination, points it at each door's inside and outside in turn; the player
//! must end up on that map, in the overworld state, standing on a warp tile.
use retro_host::{joypad, Core};
use session::Memory;
use std::path::Path;

const DEST: usize = 0x0203_2060;
const SB1_PTR: usize = 0x0300_4F58;
const IN_OVERWORLD: usize = 0x0300_3040 + 0x38;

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
    let tmp = std::env::temp_dir().join("fdoors");
    let mut c = Core::load(Path::new(&a[0]), Path::new(&a[1]), &tmp, &tmp, 0).unwrap();
    c.load_state(&std::fs::read(&a[2]).unwrap()).unwrap();
    let before = c.read(DEST, 3).unwrap();
    let mut f = 0;
    loop {
        let input = if f < 120 { joypad::RIGHT } else if f < 240 { joypad::UP } else { joypad::LEFT };
        run(&mut c, 1, input);
        f += 1;
        if c.read(DEST, 3).unwrap() != before {
            break;
        }
        assert!(f < 600, "never took the stairs");
    }
    let freeze = c.save_state().unwrap();
    let doors: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&a[3]).unwrap()).unwrap();
    let (mut ok, mut bad) = (0, 0);
    for d in doors["doors"].as_array().unwrap() {
        for side in ["outside", "inside"] {
            let dest: Vec<u8> = d[side]["dest"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap() as u8).collect();
            c.load_state(&freeze).unwrap();
            c.write(DEST, &[dest[0], dest[1], dest[2], 0, 0xFF, 0xFF, 0xFF, 0xFF]);
            run(&mut c, 200, 0);
            for _ in 0..20 { if c.read(IN_OVERWORLD, 1).unwrap()[0] == 1 { break; } run(&mut c, 30, 0); }
            let sb1 = c.read_u32(SB1_PTR).unwrap() as usize;
            let loc = c.read(sb1 + 4, 3).unwrap();
            let ow = c.read(IN_OVERWORLD, 1).unwrap()[0];
            let good = loc == dest && ow == 1;
            if good { ok += 1 } else { bad += 1; println!("BAD {} {side}: wanted {dest:?}, got {loc:?}, overworld {ow}", d["name"]) }
        }
    }
    println!("{ok} ok, {bad} bad");
}
