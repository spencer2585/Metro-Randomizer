//! Dev helper: Super Metroid receive-queue experiment. Boots with mashing until
//! gameplay, writes one item into the AP receive queue and shows what changes.
//!   smrecv <core> <rom> <item id>
use retro_host::Core;
use std::path::Path;

fn snap(core: &Core) -> (Vec<u8>, Vec<u8>) {
    (core.read_memory(0x7E0000, 0x20000).unwrap(), core.read_memory(0x700000, 0x2800).unwrap_or_default())
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let tmp = std::env::temp_dir().join("smr");
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let mut core = Core::load(Path::new(&a[0]), Path::new(&a[1]), &tmp, &tmp, 0x7E0000).unwrap();
    for r in core.memory_regions() {
        println!("region {:#08x} {:#x} {}", r.start, r.len, r.name);
    }
    let mut audio = Vec::new();
    let mut f = 0;
    loop {
        let gs = core.read_memory(0x7E0998, 1).unwrap()[0];
        if gs == 0x08 && f > 600 {
            break;
        }
        core.set_input(if gs == 0x08 { 0 } else { session::mash(f) });
        core.run_frame();
        core.take_audio(&mut audio);
        f += 1;
    }
    for _ in 0..120 {
        core.set_input(0);
        core.run_frame();
    }
    println!("in game at frame {f}, room {:x?}", core.read_memory(0x7E079B, 2));
    let (w0, s0) = snap(&core);
    let item: u8 = a[2].parse().unwrap();
    core.write_memory(0x702000, &[0, 0, item, 0xFF, 2, 0, 1, 0xFF]);
    core.write_memory(0x702602, &[2, 0]);
    let (w1, s1) = snap(&core);
    for i in 0..400 {
        core.set_input(if i > 200 && i % 20 < 2 { retro_host::joypad::A } else { 0 });
        core.run_frame();
        core.take_audio(&mut audio);
    }
    let (w2, s2) = snap(&core);
    let diff = |x: &[u8], y: &[u8], base: usize, skip: &dyn Fn(usize) -> bool| {
        let d: Vec<String> = (0..x.len().min(y.len())).filter(|&i| x[i] != y[i] && !skip(base + i)).map(|i| format!("{:06x}:{:02x}->{:02x}", base + i, x[i], y[i])).collect();
        d
    };
    let noisy = |a: usize| a < 0x7E2000 && !(0x7E0900..0x7E0A00).contains(&a) && !(0x7E09A0..0x7E09E0).contains(&a);
    println!("SRAM changes: {:?}", diff(&s1, &s2, 0x700000, &|_| false));
    let wd = diff(&w1, &w2, 0x7E0000, &|a| noisy(a) || a >= 0x7E2000 && a < 0x7EC000);
    println!("WRAM changes ({}): {:?}", wd.len(), &wd[..wd.len().min(80)]);
    println!("equipment 09A2..09D0 before {:02x?}\n after {:02x?}", &w0[0x9A2..0x9D0], &w2[0x9A2..0x9D0]);
    let _ = s0;
}
