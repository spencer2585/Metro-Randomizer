//! Dev check of door runs against both real games, no UI.
//!   doorsim <mgba core> <snes9x core> <run dir> <frlg preset> <alttp preset> <frlg door>
//! The run must start in FireRed. Plays FireRed's opening, then fakes stepping
//! into <frlg door> (its link must lead into ALttP); ALttP boots fresh, plays
//! its opening, and its first door must land inside the linked ALttP door. Then
//! Link walks out, which must bring the player back to FireRed, outside <frlg door>.
use retro_host::{joypad, Core};
use session::{GameSetup, Memory, Session};
use std::path::{Path, PathBuf};

fn frame(c: &mut Core, input: u16) {
    let mut audio = Vec::new();
    c.set_input(input);
    c.run_frame();
    c.take_audio(&mut audio);
}

fn shot(c: &Core, path: &str) {
    let (rgba, w, h, _) = c.frame();
    let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
    for px in rgba.chunks(4) {
        out.extend_from_slice(&px[..3]);
    }
    std::fs::write(path, out).unwrap();
}

const DEST: usize = 0x0203_2060;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let run_dir = PathBuf::from(&a[2]);
    let setups = vec![
        GameSetup { id: "frlg".into(), adapter: "frlg".into(), name: "FireRed".into(), preset_dir: a[3].clone().into(), rom_path: run_dir.join("games/frlg/rom.gba"), player_name: "Player".into(), options: serde_json::Value::Null },
        GameSetup { id: "alttp".into(), adapter: "alttp".into(), name: "ALttP".into(), preset_dir: a[4].clone().into(), rom_path: run_dir.join("games/alttp/rom.sfc"), player_name: "Player".into(), options: serde_json::Value::Null },
    ];
    let tmp = std::env::temp_dir().join(format!("doorsim{}", std::process::id()));
    let mut fr = Core::load(Path::new(&a[0]), &setups[0].rom_path, &tmp, &tmp, 0).unwrap();
    let mut zl = Core::load(Path::new(&a[1]), &setups[1].rom_path, &tmp, &tmp, 0x7E0000).unwrap();
    let mut s = Session::open(&run_dir, &setups).unwrap();
    assert_eq!(s.current_game().as_deref(), Some("frlg"), "run must start in FireRed");

    let fdoors: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(Path::new(&a[3]).join("doors.json")).unwrap()).unwrap();
    let zdoors: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(Path::new(&a[4]).join("doors.json")).unwrap()).unwrap();
    let fdoor = fdoors["doors"].as_array().unwrap().iter().find(|d| d["name"] == a[5].as_str()).expect("frlg door");
    let spoiler: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(run_dir.join("spoiler.json")).unwrap()).unwrap();
    let link = spoiler["doors"].as_array().unwrap().iter().find(|l| l["from_game"] == "frlg" && l["from"] == a[5].as_str()).unwrap();
    assert_eq!(link["to_game"], "alttp", "pick a FireRed door that leads into ALttP");
    let zdoor = zdoors["doors"].as_array().unwrap().iter().find(|d| d["name"] == link["to"]).unwrap();
    println!("{} (FireRed) leads into {} (ALttP)", a[5], link["to"]);

    // ---- FireRed: opening, then into the overworld ----
    let mut f = 0u32;
    loop {
        let input = if f % 97 < 3 { joypad::START } else if f % 10 < 2 { joypad::A } else { 0 };
        frame(&mut fr, input);
        let _ = s.watch("frlg", &mut fr);
        f += 1;
        let ov = fr.read(0x0300_3040 + 0x38, 1).unwrap()[0];
        if ov == 1 && f > 600 && fr.read_u32(0x0300_4F58).unwrap() >= 0x0200_0000 {
            break;
        }
        assert!(f < 20000, "FireRed never reached the overworld");
    }
    for _ in 0..120 {
        frame(&mut fr, 0);
        let _ = s.watch("frlg", &mut fr);
    }
    println!("FireRed in the overworld after {f} frames");

    // ---- walk to the bedroom stairs; when the warp starts, pretend it was the door ----
    let before = fr.read(DEST, 3).unwrap();
    let mut switched = None;
    for k in 0..900 {
        let input = if k < 120 { joypad::RIGHT } else if k < 240 { joypad::UP } else { joypad::LEFT };
        frame(&mut fr, input);
        if fr.read(DEST, 3).unwrap() != before {
            let d: Vec<u8> = fdoor["outside"]["dest"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap() as u8).collect();
            fr.write(DEST, &d);
        }
        let (to, notes) = s.watch("frlg", &mut fr);
        for n in &notes {
            println!("   notice: {}", serde_json::to_string(n).unwrap());
        }
        if to.is_some() {
            switched = to;
            break;
        }
    }
    assert_eq!(switched.as_deref(), Some("alttp"), "going through the door should switch to ALttP");
    s.arrive("alttp", &mut zl);

    // ---- ALttP: fresh boot, opening, then its first door goes inside the target ----
    let mut f = 0u32;
    let mut in_game_at = None;
    loop {
        let module = zl.read(0x7E0010, 1).unwrap()[0];
        let ingame = [7u8, 9, 0xB].contains(&module);
        if ingame && in_game_at.is_none() && f > 300 {
            in_game_at = Some(f);
        }
        let input = match in_game_at {
            None => if f % 97 < 3 { joypad::START } else if f % 10 < 2 { joypad::A } else { 0 },
            Some(t) if f < t + 120 => 0,
            Some(_) => joypad::DOWN, // walk out of Link's house
        };
        frame(&mut zl, input);
        let (to, _) = s.watch("alttp", &mut zl);
        assert!(to.is_none());
        f += 1;
        if in_game_at.is_some() && zl.read(0x7E0010, 1).unwrap()[0] == 0x07 && zl.read_u16(0x7E00A0).unwrap() == zdoor["exit_room"].as_u64().unwrap() as u16 {
            for _ in 0..90 { frame(&mut zl, 0); let _ = s.watch("alttp", &mut zl); }
            break;
        }
        assert!(f < 20000, "ALttP never arrived (module {:02X}, room {:X})", zl.read(0x7E0010, 1).unwrap()[0], zl.read_u16(0x7E00A0).unwrap());
    }
    println!("ALttP: inside {} (room {:X})", link["to"], zl.read_u16(0x7E00A0).unwrap());
    shot(&zl, "/tmp/msp/ds_zl.ppm");

    // ---- walk back out: should land in FireRed outside the door ----
    let mut back = None;
    for _ in 0..600 {
        frame(&mut zl, joypad::DOWN);
        let (to, notes) = s.watch("alttp", &mut zl);
        for n in &notes {
            println!("   notice: {}", serde_json::to_string(n).unwrap());
        }
        if to.is_some() {
            back = to;
            break;
        }
    }
    assert_eq!(back.as_deref(), Some("frlg"), "walking out should go back to FireRed");
    s.arrive("frlg", &mut fr);
    for _ in 0..300 {
        frame(&mut fr, 0);
        let _ = s.watch("frlg", &mut fr);
    }
    let sb1 = fr.read_u32(0x0300_4F58).unwrap() as usize;
    let loc = fr.read(sb1 + 4, 3).unwrap();
    let want: Vec<u8> = fdoor["inside"]["dest"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap() as u8).collect();
    println!("FireRed: now at {loc:?}, outside {} should be {want:?}", a[5]);
    assert_eq!(loc, want);
    shot(&fr, "/tmp/msp/ds_fr.ppm");
    println!("door round trip OK; events:");
    print!("{}", std::fs::read_to_string(run_dir.join("events.jsonl")).unwrap_or_default());
}
