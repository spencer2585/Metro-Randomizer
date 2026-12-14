//! Dev probe: frame by frame through a Gen 3 warp: faded? overworld? destination, location.
//!   fadeprobe <core> <rom> <preset dir> <state> <group> <num> <warp id> <dirs: e.g. D20,U60>
use retro_host::{joypad, Core};
use session::{Adapter, Memory};
use std::path::Path;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let tmp = std::env::temp_dir().join("fadeprobe");
    let rom = std::fs::read(&a[1]).unwrap();
    let patch = std::fs::read_to_string(Path::new(&a[2]).join("patch.json")).unwrap();
    let doors = std::fs::read_to_string(Path::new(&a[2]).join("doors.json")).ok();
    let mut g = session::gen3::Gen3::new(&patch, &rom, doors.as_deref(), "Spencer", &serde_json::json!({})).unwrap();
    let mut c = Core::load(Path::new(&a[0]), Path::new(&a[1]), &tmp, &tmp, 0).unwrap();
    c.load_state(&std::fs::read(&a[3]).unwrap()).unwrap();
    let p: serde_json::Value = serde_json::from_str(&patch).unwrap();
    let ram = &p["client"]["ram"]["rev0"];
    let sb1p = ram["gSaveBlock1Ptr"].as_u64().unwrap() as usize;
    let gmain = ram["gMain"].as_u64().unwrap() as usize;
    let wd = p["client"]["warp_destination"].as_u64().unwrap() as usize;
    let spawn = serde_json::json!({"warp": [a[4].parse::<u8>().unwrap(), a[5].parse::<u8>().unwrap(), a[6].parse::<u8>().unwrap()]});
    let mut audio = Vec::new();
    let mut f = 0;
    while !(g.teleport_ready(&mut c) && g.teleport(&mut c, &spawn, false)) {
        c.set_input(if f % 8 == 0 { joypad::B } else { 0 }); c.run_frame(); c.take_audio(&mut audio); f += 1;
    }
    for _ in 0..200 { c.set_input(0); c.run_frame(); c.take_audio(&mut audio); }
    let mut inputs = Vec::new();
    for t in a[7].split(',') {
        let b = match &t[..1] { "U" => joypad::UP, "D" => joypad::DOWN, "L" => joypad::LEFT, "R" => joypad::RIGHT, _ => 0 };
        for _ in 0..t[1..].parse::<u32>().unwrap() { inputs.push(b); }
    }
    let mut last = String::new();
    // Optional: <frame> <group> <num> <warp id>: point the warp under way elsewhere
    // at that frame (as a door arrival does), then check where the player ends up.
    let late: Option<(usize, serde_json::Value)> = a.get(8).map(|f| {
        (f.parse().unwrap(), serde_json::json!({"warp": [a[9].parse::<u8>().unwrap(), a[10].parse::<u8>().unwrap(), a[11].parse::<u8>().unwrap()]}))
    });
    if late.is_some() {
        inputs.extend(std::iter::repeat(0).take(600));
    }
    for (i, b) in inputs.iter().enumerate() {
        if let Some((at, sp)) = &late {
            if i == *at {
                println!("pointing the warp at {sp} (frame {i})");
                g.teleport(&mut c, sp, true);
            }
            if i > *at {
                let _ = g.locate(&mut c);
            }
        }
        c.set_input(*b); c.run_frame(); c.take_audio(&mut audio);
        let sb1 = c.read_u32(sb1p).unwrap_or(0) as usize;
        let line = format!("cb2 {:08x} faded {} dest {:?} loc {:?}", c.read_u32(gmain + 4).unwrap_or(0), g.door_faded(&mut c),
            c.read(wd, 3).unwrap(), c.read(sb1 + 4, 3).unwrap_or_default());
        if line != last { println!("{i:4} {line} px {:?}", c.pixel(120, 80)); last = line; }
        if i + 1 == inputs.len() {
            let (rgba, w, h, _) = c.frame();
            let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
            for px in rgba.chunks(4) { out.extend_from_slice(&px[..3]); }
            std::fs::write(format!("/tmp/fp_{i}.ppm"), out).unwrap();
        }
    }
}
