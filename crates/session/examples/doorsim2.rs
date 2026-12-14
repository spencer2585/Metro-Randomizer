//! Dev check of a door run that starts in ALttP, no UI.
//!   doorsim2 <mgba core> <snes9x core> <run dir> <frlg preset> <alttp preset> <alttp door>
//! Plays ALttP's opening, walks out of Link's house and, as that exit starts,
//! pretends it was the way out of <alttp door> (whose outside must be reached
//! from a FireRed door). FireRed then boots fresh; after its opening, its first
//! warp must put the player outside that FireRed door.
use retro_host::{joypad, Core};
use session::{GameSetup, Memory, Session};
use std::path::{Path, PathBuf};

fn frame(c: &mut Core, input: u16) {
    let mut audio = Vec::new();
    c.set_input(input);
    c.run_frame();
    c.take_audio(&mut audio);
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let run_dir = PathBuf::from(&a[2]);
    let setups = vec![
        GameSetup { id: "frlg".into(), adapter: "frlg".into(), name: "FireRed".into(), preset_dir: a[3].clone().into(), rom_path: run_dir.join("games/frlg/rom.gba"), player_name: "Player".into(), options: serde_json::Value::Null },
        GameSetup { id: "alttp".into(), adapter: "alttp".into(), name: "ALttP".into(), preset_dir: a[4].clone().into(), rom_path: run_dir.join("games/alttp/rom.sfc"), player_name: "Player".into(), options: serde_json::Value::Null },
    ];
    let tmp = std::env::temp_dir().join(format!("doorsim2_{}", std::process::id()));
    let mut fr = Core::load(Path::new(&a[0]), &setups[0].rom_path, &tmp, &tmp, 0).unwrap();
    let mut zl = Core::load(Path::new(&a[1]), &setups[1].rom_path, &tmp, &tmp, 0x7E0000).unwrap();
    let mut s = Session::open(&run_dir, &setups).unwrap();
    assert_eq!(s.current_game().as_deref(), Some("alttp"));
    let zdoors: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(Path::new(&a[4]).join("doors.json")).unwrap()).unwrap();
    let fdoors: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(Path::new(&a[3]).join("doors.json")).unwrap()).unwrap();
    let spoiler: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(run_dir.join("spoiler.json")).unwrap()).unwrap();
    let zdoor = zdoors["doors"].as_array().unwrap().iter().find(|d| d["name"] == a[5].as_str()).unwrap();
    let link = spoiler["doors"].as_array().unwrap().iter().find(|l| l["to_game"] == "alttp" && l["to"] == a[5].as_str()).unwrap();
    assert_eq!(link["from_game"], "frlg");
    let fdoor = fdoors["doors"].as_array().unwrap().iter().find(|d| d["name"] == link["from"]).unwrap();
    println!("leaving {} (ALttP) should come out at {} (FireRed)", a[5], link["from"]);

    // ALttP opening, then walk out of the house
    let mut f = 0u32;
    let mut in_game_at = None;
    let switched;
    loop {
        let module = zl.read(0x7E0010, 1).unwrap()[0];
        if [7u8, 9, 0xB].contains(&module) && in_game_at.is_none() && f > 300 {
            in_game_at = Some(f);
        }
        let input = match in_game_at {
            None => if f % 97 < 3 { joypad::START } else if f % 10 < 2 { joypad::A } else { 0 },
            Some(t) if f < t + 120 => 0,
            Some(_) => joypad::DOWN,
        };
        frame(&mut zl, input);
        f += 1;
        // the house exit is starting: pretend it's <alttp door>'s way out
        if zl.read(0x7E0010, 1).unwrap()[0] == 0x08 {
            zl.write(0x7E00A0, &(zdoor["exit_room"].as_u64().unwrap() as u16).to_le_bytes());
        }
        let (to, notes) = s.watch("alttp", &mut zl);
        for n in &notes { println!("   notice: {}", serde_json::to_string(n).unwrap()); }
        if to.is_some() { switched = to; break; }
        assert!(f < 20000, "no door happened");
    }
    assert_eq!(switched.as_deref(), Some("frlg"));
    s.arrive("frlg", &mut fr);

    // FireRed: fresh boot, opening, first warp (bedroom stairs) -> outside the door
    let mut f = 0u32;
    let mut ow_at = None;
    let want: Vec<u8> = fdoor["inside"]["dest"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap() as u8).collect();
    loop {
        let ov = fr.read(0x0300_3040 + 0x38, 1).map(|b| b[0]) == Some(1) && fr.read_u32(0x0300_4F58).unwrap_or(0) >= 0x0200_0000;
        if ov && ow_at.is_none() && f > 600 { ow_at = Some(f); }
        let input = match ow_at {
            None => if f % 97 < 3 { joypad::START } else if f % 10 < 2 { joypad::A } else { 0 },
            Some(t) if f < t + 120 => 0,
            Some(t) if f < t + 240 => joypad::RIGHT,
            Some(t) if f < t + 360 => joypad::UP,
            Some(t) if f < t + 420 => joypad::LEFT,
            Some(_) => 0,
        };
        frame(&mut fr, input);
        let (to, _) = s.watch("frlg", &mut fr);
        assert!(to.is_none());
        f += 1;
        if let Some(t) = ow_at {
            if f > t + 800 { break; }
        }
        assert!(f < 25000, "FireRed never got going");
    }
    let sb1 = fr.read_u32(0x0300_4F58).unwrap() as usize;
    let loc = fr.read(sb1 + 4, 3).unwrap();
    println!("FireRed now at {loc:?}, want {want:?}");
    assert_eq!(loc, want);
    println!("OK; events:");
    print!("{}", std::fs::read_to_string(run_dir.join("events.jsonl")).unwrap_or_default());
}
