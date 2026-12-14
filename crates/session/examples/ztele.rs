//! Dev check: ALttP teleports, real core.
//!   ztele <snes9x core> <rom> <doors.json>
//! From the file select into Link's house; then teleports from ordinary play:
//! house -> Sanctuary, out into the overworld -> Link's house, into a dungeon
//! (as if through its door) -> Sanctuary, and arriving at a door's outside from
//! inside the Sanctuary. Each must end in ordinary play in the right room.
use retro_host::Core;
use session::{Adapter, Memory};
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
fn shot(c: &Core, path: &str) {
    let (rgba, w, h, _) = c.frame();
    let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
    for px in rgba.chunks(4) { out.extend_from_slice(&px[..3]); }
    std::fs::write(path, out).unwrap();
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let tmp = std::env::temp_dir().join("ztele");
    let patch = std::fs::read_to_string(Path::new(&a[2]).parent().unwrap().join("patch.json")).unwrap();
    let doors = std::fs::read_to_string(&a[2]).unwrap();
    let dj: serde_json::Value = serde_json::from_str(&doors).unwrap();
    let mut z = session::alttp::Alttp::new(&patch, Some(&doors)).unwrap();
    let mut c = Core::load(Path::new(&a[0]), Path::new(&a[1]), &tmp, &tmp, 0x7E0000).unwrap();
    let mut f = 0;
    while !(f > 300 && z.teleport_ready(&mut c)) {
        run(&mut c, 1, session::mash(f));
        f += 1;
        assert!(f < 3000, "never in game");
    }
    run(&mut c, 60, 0);
    let mut fails = 0;
    let mut step = |c: &mut Core, z: &mut session::alttp::Alttp, label: &str, spawn: serde_json::Value, want: &str| {
        let mut n = 0;
        while !z.teleport(c, &spawn, false) {
            run(c, 1, 0);
            n += 1;
            assert!(n < 600, "{label}: never ready");
        }
        let mut place = None;
        for i in 0..600 {
            run(c, 1, 0);
            let w = z.locate(c).unwrap();
            if i > 30 && w.normal && z.teleport_ready(c) {
                place = w.place;
                break;
            }
        }
        run(c, 30, 0);
        shot(c, &format!("/tmp/ztele_{label}.ppm"));
        let ok = place.as_deref() == Some(want);
        println!("{label}: {:?} module {:02x} {}", place, module(c), if ok { "ok" } else { "WRONG" });
        if !ok { fails += 1; }
    };
    step(&mut c, &mut z, "house_to_sanc", serde_json::json!({"entrance": 2}), "Sanctuary");
    step(&mut c, &mut z, "sanc_to_house", serde_json::json!({"entrance": 1}), "Link's House");
    // a dungeon door, as if gone through, then home from deep inside
    let ep = dj["doors"].as_array().unwrap().iter().position(|d| d["name"].as_str().unwrap().starts_with("Eastern Palace")).unwrap();
    step(&mut c, &mut z, "into_eastern", serde_json::json!({"door": ep, "side": "outside"}), "Eastern Palace");
    run(&mut c, 90, retro_host::joypad::UP);
    step(&mut c, &mut z, "eastern_to_sanc", serde_json::json!({"entrance": 2}), "Sanctuary");
    // out of a door from the Sanctuary: in front of Eastern Palace (overworld)
    let want = dj["doors"][ep]["outside_place"].as_str().unwrap_or("").to_string();
    step(&mut c, &mut z, "out_eastern", serde_json::json!({"door": ep, "side": "inside"}), &want);
    step(&mut c, &mut z, "ow_to_house", serde_json::json!({"entrance": 1}), "Link's House");
    println!("{}", if fails == 0 { "all ok" } else { "FAILED" });
}
