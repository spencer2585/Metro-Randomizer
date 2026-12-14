//! Dev check: every ALttP door in doors.json, against the real game.
//!   zdoors <core> <rom> <exit-freeze state> <doors.json>
//! The state must be frozen on the first frame of an overworld load (module 08)
//! after leaving a room. For each door:
//!   enter: load its inside with the entrance id -> must end up indoors in its exit room
//!   walk out the way the game does it          -> the "real" outside spot
//!   exit:  leave as its exit room from the freeze -> must land on that same spot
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
fn module(c: &Core) -> u8 { c.read(0x7E0010, 1).unwrap()[0] }
fn spot(c: &Core) -> (u16, u16, u16) {
    (c.read_u16(0x7E008A).unwrap(), c.read_u16(0x7E0020).unwrap(), c.read_u16(0x7E0022).unwrap())
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let tmp = std::env::temp_dir().join("zdoors");
    let mut c = Core::load(Path::new(&a[0]), Path::new(&a[1]), &tmp, &tmp, 0x7E0000).unwrap();
    let freeze = std::fs::read(&a[2]).unwrap();
    let doors: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&a[3]).unwrap()).unwrap();
    let (mut ok, mut bad) = (0, 0);
    for d in doors["doors"].as_array().unwrap() {
        let name = d["name"].as_str().unwrap();
        let eid = d["entrance_id"].as_u64().unwrap() as u16;
        let room = d["exit_room"].as_u64().unwrap() as u16;
        // enter
        c.load_state(&freeze).unwrap();
        c.write(0x7E010E, &eid.to_le_bytes());
        c.write(0x7E0010, &[0x06]);
        c.write(0x7E0011, &[0x00]);
        run(&mut c, 180, 0);
        let (m, r) = (module(&c), c.read_u16(0x7E00A0).unwrap());
        let enter_ok = m == 0x07 && r == room;
        // walk out (down, the way you came in); give it time
        let mut natural = None;
        for _ in 0..600 {
            run(&mut c, 1, joypad::DOWN);
            if module(&c) == 0x09 {
                run(&mut c, 30, 0);
                natural = Some(spot(&c));
                break;
            }
        }
        // exit by room id
        c.load_state(&freeze).unwrap();
        c.write(0x7E00A0, &room.to_le_bytes());
        c.write(0x7E0010, &[0x08]);
        c.write(0x7E0011, &[0x00]);
        let mut ours = None;
        for _ in 0..400 {
            run(&mut c, 1, 0);
            if module(&c) == 0x09 {
                run(&mut c, 30, 0);
                ours = Some(spot(&c));
                break;
            }
        }
        let close = |x: (u16, u16, u16), y: (u16, u16, u16)| x.0 == y.0 && x.1.abs_diff(y.1) <= 16 && x.2.abs_diff(y.2) <= 16;
        let spot_ap = d["outside_spot"].as_array().map(|v| (v[0].as_u64().unwrap() as u16, v[1].as_u64().unwrap() as u16, v[2].as_u64().unwrap() as u16));
        // Walking out may not work (some exits face up); then AP's own data is the reference.
        let exit_ok = match (natural, ours) {
            (Some(n), Some(o)) => close(n, o),
            (None, Some(o)) => spot_ap.is_some_and(|s| s.0 == o.0 && s.1.abs_diff(o.1) <= 24 && s.2.abs_diff(o.2) <= 24),
            _ => false,
        };
        if enter_ok && exit_ok { ok += 1 } else { bad += 1 }
        println!("{} {name}: enter {} (module {m:02X} room {r:X}), walk-out {:X?}, by room {:X?}",
            if enter_ok && exit_ok { "OK " } else { "BAD" }, if enter_ok { "ok" } else { "WRONG" }, natural, ours);
    }
    println!("{ok} ok, {bad} bad");
}
