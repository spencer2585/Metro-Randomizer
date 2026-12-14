//! Dev check: crossing between worlds through redirected doors (bunny state).
//!   bunny <core> <rom> <exit-freeze state> <entrance id hex> <exit room hex>
use retro_host::{joypad, Core};
use session::Memory;
use std::path::Path;

fn run(c: &mut Core, n: u32, i: u16) { let mut a = Vec::new(); for _ in 0..n { c.set_input(i); c.run_frame(); c.take_audio(&mut a); } }
fn show(c: &Core, what: &str) {
    println!("{what}: module {:02X} room {:X} area {:X} | world($7EF3CA) {:02X} state($5D) {:02X} bunnygfx($02E0) {:02X} bunny($56) {:02X} pearl {:02X}",
        c.read(0x7E0010, 1).unwrap()[0], c.read_u16(0x7E00A0).unwrap(), c.read_u16(0x7E008A).unwrap(),
        c.read(0x7EF3CA, 1).unwrap()[0], c.read(0x7E005D, 1).unwrap()[0], c.read(0x7E02E0, 1).unwrap()[0], c.read(0x7E0056, 1).unwrap()[0], c.read(0x7EF357, 1).unwrap()[0]);
}
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let tmp = std::env::temp_dir().join(format!("bunny{}", std::process::id()));
    let mut c = Core::load(Path::new(&a[0]), Path::new(&a[1]), &tmp, &tmp, 0x7E0000).unwrap();
    c.load_state(&std::fs::read(&a[2]).unwrap()).unwrap();
    let (eid, room) = (u16::from_str_radix(&a[3], 16).unwrap(), u16::from_str_radix(&a[4], 16).unwrap());
    show(&c, "frozen at house exit");
    if let Some(first) = a.get(5).and_then(|s| u16::from_str_radix(s, 16).ok()) {
        // first leave into the overworld as <first> (e.g. a Dark World exit), then walk up into the door there
        c.write(0x7E00A0, &first.to_le_bytes()); c.write(0x7E0010, &[8]); c.write(0x7E0011, &[0]);
        run(&mut c, 200, 0);
        show(&c, "came out at first");
        let mut last = 0u8;
        for _ in 0..400 {
            run(&mut c, 1, joypad::UP);
            let m = c.read(0x7E0010, 1).unwrap()[0];
            if last == 0x0F && m == 0x06 { show(&c, "entering (frozen)"); break; }
            last = m;
        }
    }
    if let Ok(preset) = std::env::var("PRESET") {
        // the real adapter's redirect (door found by entrance id)
        use session::{Adapter, DoorEnd, Side};
        let patch = std::fs::read_to_string(format!("{preset}/patch.json")).unwrap();
        let doors_txt = std::fs::read_to_string(format!("{preset}/doors.json")).unwrap();
        let doors: serde_json::Value = serde_json::from_str(&doors_txt).unwrap();
        let idx = doors["doors"].as_array().unwrap().iter().position(|d| d["entrance_id"].as_u64() == Some(eid as u64)).expect("door");
        let mut z = session::alttp::Alttp::new(&patch, Some(&doors_txt)).unwrap();
        assert!(z.redirect(&mut c, &DoorEnd { door: idx, side: Side::Outside }));
        println!("redirected by the adapter into {}", doors["doors"][idx]["name"]);
    } else {
        c.write(0x7E010E, &eid.to_le_bytes()); c.write(0x7E0010, &[6]); c.write(0x7E0011, &[0]);
    }
    run(&mut c, 200, 0);
    let (rgba, w, h, _) = c.frame();
    let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
    for px in rgba.chunks(4) { out.extend_from_slice(&px[..3]); }
    std::fs::write("/tmp/msp/bunny_in.ppm", out).unwrap();
    show(&c, "entered");
    // walk out; at the overworld load, leave as <room> instead
    let mut last = 0u8;
    for _ in 0..600 {
        run(&mut c, 1, joypad::DOWN);
        let m = c.read(0x7E0010, 1).unwrap()[0];
        if last == 0x0F && m == 0x08 {
            show(&c, "leaving (frozen)");
            c.write(0x7E00A0, &room.to_le_bytes());
            break;
        }
        last = m;
    }
    run(&mut c, 200, 0);
    show(&c, "outside");
    let (rgba, w, h, _) = c.frame();
    let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
    for px in rgba.chunks(4) { out.extend_from_slice(&px[..3]); }
    std::fs::write("/tmp/msp/bunny.ppm", out).unwrap();
}
