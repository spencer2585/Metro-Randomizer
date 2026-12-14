//! Dev spike: drive Link with inputs and log ALttP's module/submodule, entrance index,
//! room and overworld area whenever they change. Optional: when the entrance index
//! changes, overwrite it.
//!   zwatch <core> <rom> <state> <steps D60,U60,...> [redirect entrance hex] [out.ppm] [save state at end]
use retro_host::{joypad, Core};
use session::Memory;
use std::path::Path;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let tmp = std::env::temp_dir().join("reach");
    let mut core = Core::load(Path::new(&a[0]), Path::new(&a[1]), &tmp, &tmp, 0x7E0000).unwrap();
    core.load_state(&std::fs::read(&a[2]).unwrap()).unwrap();
    let redirect: Option<u16> = a.get(4).filter(|s| !s.is_empty() && *s != "-").map(|s| u16::from_str_radix(s, 16).unwrap());
    let mut audio = Vec::new();
    let snap = |c: &Core| -> Vec<u16> {
        vec![c.read(0x7E0010, 1).unwrap()[0] as u16, c.read(0x7E0011, 1).unwrap()[0] as u16,
             c.read_u16(0x7E010E).unwrap(), c.read_u16(0x7E00A0).unwrap(), c.read_u16(0x7E008A).unwrap(),
             c.read(0x7E001B, 1).unwrap()[0] as u16]
    };
    println!("fields: module, submodule, entrance($10E), room($A0), ow area($8A), indoors($1B)");
    let mut last = snap(&core);
    println!("f0 {:02X?}", last);
    let mut f = 0;
    let mut done = false;
    for step in a[3].split(',') {
        let (d, n) = step.split_at(1);
        let input = match d { "R" => joypad::RIGHT, "L" => joypad::LEFT, "U" => joypad::UP, "D" => joypad::DOWN, "A" => joypad::A, _ => 0 };
        for _ in 0..n.parse::<u32>().unwrap() {
            core.set_input(input);
            core.run_frame();
            core.take_audio(&mut audio);
            f += 1;
            let s = snap(&core);
            if s != last {
                println!("f{f} {:02X?}", s);
                if let (Some(r), false) = (redirect, done) {
                    if s[2] != last[2] || (s[0] == 6 && last[0] != 6) {
                        core.write(0x7E010E, &r.to_le_bytes());
                        println!("   -> entrance set to {r:02X}");
                        done = true;
                    }
                }
                last = s;
            }
        }
    }
    if let Some(p) = a.get(5) {
        let (rgba, w, h, _) = core.frame();
        let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
        for px in rgba.chunks(4) { out.extend_from_slice(&px[..3]); }
        std::fs::write(p, out).unwrap();
    }
    if let Some(p) = a.get(6) {
        std::fs::write(p, core.save_state().unwrap()).unwrap();
    }
}
