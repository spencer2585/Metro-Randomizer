//! Dev check: Super Metroid's opening played to its first door (not the starting game).
//!   smprep <snes9x core> <run dir> <modules dir>
use retro_host::Core;
use session::{GameSetup, Memory, Prep, Session};
use std::path::{Path, PathBuf};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let run_dir = PathBuf::from(&a[1]);
    let m = PathBuf::from(&a[2]);
    let setups = vec![
        GameSetup { id: "sm".into(), adapter: "sm".into(), name: "SM".into(), preset_dir: m.join("super_metroid/casual"), rom_path: run_dir.join("games/sm/rom.sfc"), player_name: "Spencer".into(), options: serde_json::json!({}) },
        GameSetup { id: "alttp".into(), adapter: "alttp".into(), name: "ALttP".into(), preset_dir: m.join("alttp/open"), rom_path: run_dir.join("games/alttp/rom.sfc"), player_name: "Spencer".into(), options: serde_json::json!({}) },
    ];
    let tmp = std::env::temp_dir().join(format!("smprep{}", std::process::id()));
    let mut sm = Core::load(Path::new(&a[0]), &run_dir.join("games/sm/rom.sfc"), &tmp, &tmp.join("sm"), 0x7E0000).unwrap();
    let mut s = Session::open(&run_dir, &setups).unwrap();
    let to_door = s.prep_goal("sm").unwrap();
    let (mut f, mut attempt) = (0u32, 0u32);
    let mut audio = Vec::new();
    loop {
        match s.prep_step("sm", &mut sm, f, attempt) {
            Prep::Ready => break,
            Prep::Restart => { sm.reset(); attempt += 1; f = 0; continue; }
            Prep::Input(b) => { sm.set_input(b); sm.run_frame(); sm.take_audio(&mut audio); }
        }
        f += 1;
        assert!(f < 20000, "no door");
    }
    println!("to_door {to_door}: ready after {f} frames; state {:#04x} door {:#06x} step {:#06x} room {:#06x}",
        sm.read(0x7E0998, 1).unwrap()[0], sm.read_u16(0x7E078D).unwrap(), sm.read_u16(0x7E099C).unwrap(), sm.read_u16(0x7E079B).unwrap());
}
