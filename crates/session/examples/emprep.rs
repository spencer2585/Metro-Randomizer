//! Dev check: play a Gen 3 opening with the real core, no session.
//!   emprep <core> <rom> <preset dir> <gender> <starter> [to_door]
//! Prints the map as it changes, the result, and saves /tmp/emprep.ppm (+ .state).
use retro_host::Core;
use session::{Adapter, Memory, PrepInput};
use std::path::Path;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let tmp = std::env::temp_dir().join(format!("emprep{}", std::process::id()));
    let rom = std::fs::read(&a[1]).unwrap();
    let patch = std::fs::read_to_string(Path::new(&a[2]).join("patch.json")).unwrap();
    let opts = serde_json::json!({"gender": a[3], "starter": a[4]});
    let mut g = session::gen3::Gen3::new(&patch, &rom, None, "Spencer", &opts).unwrap();
    let mut c = Core::load(Path::new(&a[0]), Path::new(&a[1]), &tmp, &tmp, 0).unwrap();
    let to_door = a.get(5).is_some();
    let p: serde_json::Value = serde_json::from_str(&patch).unwrap();
    let sb1p = p["client"]["ram"]["rev0"]["gSaveBlock1Ptr"].as_u64().unwrap() as usize;
    let (mut f, mut attempt) = (0u32, 0u32);
    let mut audio = Vec::new();
    let mut last = vec![];
    let t = std::time::Instant::now();
    let mut result = "gave up";
    while f < 40_000 {
        let input = match g.prep_input(&mut c, f, attempt, to_door) {
            PrepInput::InControl => { result = "in control"; break; }
            PrepInput::Restart => { println!("restart at {f}"); if attempt >= 3 { break; } c.reset(); attempt += 1; f = 0; continue; }
            PrepInput::Press(b) => b,
        };
        if let Ok(r) = std::env::var("DBG") {
            let (a, b) = r.split_once('-').unwrap();
            if f >= a.parse().unwrap() && f <= b.parse().unwrap() {
                println!("f{f} in {input:#06x} px {:?} {:?} {:?}", c.pixel(20, 48), c.pixel(18, 36), c.pixel(60, 36));
            }
        }
        c.set_input(input);
        c.run_frame();
        c.take_audio(&mut audio);
        f += 1;
        let sb1 = c.read_u32(sb1p).unwrap_or(0) as usize;
        let m = if (0x0200_0000..0x0204_0000).contains(&sb1) { c.read(sb1 + 4, 2).unwrap_or_default() } else { vec![] };
        if m != last {
            let pos = c.read(sb1, 4).unwrap_or_default();
            println!("f{f}: map {m:?} pos {:?}", pos);
            last = m;
        }
        let party_ = p["client"]["ram"]["rev0"]["gPlayerParty"].as_u64().unwrap() as usize;
        if to_door && last == vec![0, 9] && c.read(party_ + 8, 1).is_some_and(|b| b[0] != 0) { result = "out of the lab door"; break; }
    }
    println!("{result} after {f} frames, {} tries, {:.1} s", attempt + 1, t.elapsed().as_secs_f64());
    let sb2 = c.read_u32(p["client"]["ram"]["rev0"]["gSaveBlock2Ptr"].as_u64().unwrap() as usize).unwrap() as usize;
    let party = p["client"]["ram"]["rev0"]["gPlayerParty"].as_u64().unwrap() as usize;
    println!("name {:02X?} gender {:?} mon nickname {:02X?} OT {:02X?}", c.read(sb2, 8), c.read(sb2 + 8, 1), c.read(party + 8, 10), c.read(party + 0x14, 7));
    if !to_door {
        println!("checked {:?} received {:?} goal {:?}", g.checked(&mut c).map(|v| v.len()), g.received(&mut c), g.goal(&mut c));
        // Deliver one item (AP id of an Emerald item) and let the game take it.
        let item = session::Incoming { item: "Potion".into(), item_id: 3860000 + 13, from_slot: 2, from_game: "frlg".into(), location: "x".into(), progression: true };
        println!("deliver: {}", g.deliver(&mut c, 0, &item));
        for _ in 0..300 { c.set_input(0); c.run_frame(); c.take_audio(&mut audio); }
        println!("received now {:?}", g.received(&mut c));
    }
    let (rgba, w, h, _) = c.frame();
    let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
    for px in rgba.chunks(4) { out.extend_from_slice(&px[..3]); }
    std::fs::write("/tmp/emprep.ppm", out).unwrap();
    std::fs::write("/tmp/emprep.state", c.save_state().unwrap()).unwrap();
}
