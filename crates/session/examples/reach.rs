//! Dev helper: mash buttons until a game is in a playable state, then save a state.
//!   reach <core> <rom> <out.state> frlg|alttp [max frames]
use retro_host::{joypad, Core};
use session::Memory;
use std::path::Path;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let tmp = std::env::temp_dir().join("reach");
    let mut core = Core::load(Path::new(&a[0]), Path::new(&a[1]), &tmp, &tmp, if a[3] == "alttp" { 0x7E0000 } else { 0 }).unwrap();
    let max: u64 = a.get(4).map(|s| s.parse().unwrap()).unwrap_or(60000);
    let mut audio = Vec::new();
    for f in 0..max {
        let input = if f % 97 < 3 { joypad::START } else if f % 10 < 2 { joypad::A } else { 0 };
        core.set_input(input);
        core.run_frame();
        core.take_audio(&mut audio);
        if f % 60 == 0 {
            let ready = match a[2 + 1].as_str() {
                "frlg" => {
                    let ov = core.read(0x0300_3040 + 0x38, 1).map(|b| b[0]);
                    let sb1 = core.read_u32(0x0300_4F58).unwrap_or(0);
                    if f % 1200 == 0 { println!("f{f} overworld={ov:?} sb1={sb1:08X}"); }
                    ov == Some(1) && sb1 >= 0x0200_0000
                }
                _ => {
                    let mode = core.read(0x7E0010, 1).unwrap()[0];
                    if f % 1200 == 0 { println!("f{f} mode={mode:02X}"); }
                    [7u8, 9, 0xb].contains(&mode)
                }
            };
            if ready && f > 600 {
                // let it settle, then save
                for _ in 0..120 { core.set_input(0); core.run_frame(); core.take_audio(&mut audio); }
                std::fs::write(&a[2], core.save_state().unwrap()).unwrap();
                println!("ready at frame {f}, saved {}", a[2]);
                return;
            }
        }
    }
    println!("not ready after {max} frames");
}
