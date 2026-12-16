//! Dev helper: Super Metroid door transitions. Boots to the Landing Site, then holds
//! a direction and logs game state ($0998), door pointer ($078D), room ($079B) and
//! Samus' position each frame they change.
//!   smdoor <core> <rom> <frames> <buttons> [save state at start of gameplay]
use retro_host::Core;
use std::path::Path;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let tmp = std::env::temp_dir().join("smd");
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let mut core = Core::load(Path::new(&a[0]), Path::new(&a[1]), &tmp, &tmp, 0x7E0000).unwrap();
    let mut f = 0;
    loop {
        let gs = core.read_memory(0x7E0998, 1).unwrap()[0];
        if gs == 0x08 && f > 600 {
            break;
        }
        let m = session::mash(f);
        core.set_input(if gs == 0x08 { 0 } else { m & (retro_host::joypad::START | retro_host::joypad::A) });
        core.run_frame();
        f += 1;
    }
    for _ in 0..60 {
        core.set_input(0);
        core.run_frame();
    }
    if let Some(p) = a.get(4) {
        std::fs::write(p, core.save_state().unwrap()).unwrap();
    }
    let frames: u32 = a[2].parse().unwrap();
    let buttons0: u16 = a[3].parse().unwrap();
    let rd = |c: &Core, addr: usize| c.read_memory(addr, 2).map(|b| u16::from_le_bytes([b[0], b[1]])).unwrap_or(0);
    let mut last = (0, 0, 0);
    let mut hit: Option<u32> = None;
    let shots = std::env::var("SMX").is_ok();
    for i in 0..frames {
        if i % 300 == 299 {
            let (rgba, w, h, _) = core.frame();
            let mut ppm = format!("P6\n{w} {h}\n255\n").into_bytes();
            for px in rgba.chunks(4) {
                ppm.extend_from_slice(&px[..3]);
            }
            if shots {
                std::fs::write(format!("/tmp/smd_{i}.ppm"), ppm).unwrap();
            }
        }
        let mut buttons = buttons0;
        if let Ok(seq) = std::env::var("SMSEQ") {
            // "64:780,128:200,32:300": buttons:frames, in order
            let mut t = 0;
            for part in seq.split(',') {
                let (b, n) = part.split_once(':').unwrap();
                let n: u32 = n.parse().unwrap();
                if i >= t && i < t + n {
                    buttons = b.parse().unwrap();
                }
                t += n;
            }
        }
        core.set_input(if i % 16 < 2 && buttons != 0 && buttons != 32 { buttons | retro_host::joypad::X } else { buttons });
        core.run_frame();
        if i == 10 {
            if let Some(t) = a.get(6) {
                let t = u16::from_str_radix(t.trim_start_matches("0x"), 16).unwrap();
                core.write_memory(0x7E078D, &t.to_le_bytes());
                if let Ok(step) = std::env::var("SMSTEP") {
                    let st = u16::from_str_radix(step.trim_start_matches("0x"), 16).unwrap();
                    core.write_memory(0x7E099C, &st.to_le_bytes());
                }
                for (var, addr) in [("SMSETX", 0x7E0AF6usize), ("SMSETY", 0x7E0AFAusize)] {
                    if let Ok(v) = std::env::var(var) {
                        let cur = rd(&core, addr);
                        core.write_memory(addr, &((cur & 0xFF00) | v.parse::<u16>().unwrap()).to_le_bytes());
                    }
                }
                core.write_memory(0x7E0998, &[0x09, 0]);
                println!("forced door {t:#06x}");
            }
        }
        let mut gs = rd(&core, 0x7E0998);
        let delay: u32 = std::env::var("SMDELAY").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
        if gs == 0x09 && last.0 != 0x09 {
            hit = Some(i);
            println!("HIT {i}: door {:#06x} x={} y={} (x%256={} y%256={})", rd(&core, 0x7E078D), rd(&core, 0x7E0AF6), rd(&core, 0x7E0AFA), rd(&core, 0x7E0AF6) & 0xFF, rd(&core, 0x7E0AFA) & 0xFF);
        }
        if hit.is_some_and(|h| i == h + delay) {
            if let Some(t) = a.get(5).filter(|t| *t != "-") {
                let t = u16::from_str_radix(t.trim_start_matches("0x"), 16).unwrap();
                core.write_memory(0x7E078D, &t.to_le_bytes());
                println!("redirect -> {t:#06x}; 0791 was {:x?}", core.read_memory(0x7E0791, 2));
                for (var, addr) in [("SMSETX", 0x7E0AF6usize), ("SMSETY", 0x7E0AFAusize)] {
                    if let Ok(v) = std::env::var(var) {
                        let cur = rd(&core, addr);
                        let nv = (cur & 0xFF00) | v.parse::<u16>().unwrap();
                        core.write_memory(addr, &nv.to_le_bytes());
                    }
                }
                if let Ok(d) = std::env::var("SMDIR") {
                    core.write_memory(0x7E0791, &[d.parse::<u8>().unwrap(), 0]);
                }
            }
            gs = rd(&core, 0x7E0998);
        }
        let door = rd(&core, 0x7E078D);
        let room = rd(&core, 0x7E079B);
        if hit.is_some() && i < hit.unwrap() + 100 && (i < hit.unwrap() + 3 || i % 4 == 0) {
            println!("  {i}: gs {gs:#04x} 99c={:#06x} room {room:#06x} 0791={:#06x} x={} y={} 0911={} 0915={}", rd(&core, 0x7E099C), rd(&core, 0x7E0791), rd(&core, 0x7E0AF6), rd(&core, 0x7E0AFA), rd(&core, 0x7E0911), rd(&core, 0x7E0915));
        }
        if (gs, door, room) != last || i % 120 == 0 {
            println!("{i}: state {gs:#04x} door {door:#06x} room {room:#06x} x {} y {}", rd(&core, 0x7E0AF6), rd(&core, 0x7E0AFA));
            last = (gs, door, room);
        }
    }
}
