//! Dev check: preparing games + suspend/resume in a door run, both real cores.
//!   prepsim <mgba core> <snes9x core> <run dir> <frlg preset> <alttp preset> <door in start game>
//! The other game is prepared (opening played to its first door, frozen). Then
//! the start game "takes" <door> (its link must lead into the other game): the
//! player must arrive straight away, no opening. Everything is then suspended and
//! rebuilt from disk, and walking back out must land outside <door>.
use retro_host::{joypad, Core};
use session::{GameSetup, Memory, Prep, Session};
use std::path::{Path, PathBuf};

fn frame(c: &mut Core, input: u16) {
    let mut audio = Vec::new();
    c.set_input(input);
    c.run_frame();
    c.take_audio(&mut audio);
}
const DEST: usize = 0x0203_2060;
fn frlg_loc(c: &Core) -> Vec<u8> {
    let sb1 = c.read_u32(0x0300_4F58).unwrap_or(0) as usize;
    c.read(sb1 + 4, 3).unwrap_or_default()
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let run_dir = PathBuf::from(&a[2]);
    let setups = || vec![
        GameSetup { id: "frlg".into(), adapter: "frlg".into(), name: "FireRed".into(), preset_dir: a[3].clone().into(), rom_path: run_dir.join("games/frlg/rom.gba"), player_name: "Spencer".into(), options: serde_json::json!({"gender": "girl", "starter": "charmander"}) },
        GameSetup { id: "alttp".into(), adapter: "alttp".into(), name: "ALttP".into(), preset_dir: a[4].clone().into(), rom_path: run_dir.join("games/alttp/rom.sfc"), player_name: "Spencer".into(), options: serde_json::json!({"gender": "girl", "starter": "charmander"}) },
    ];
    let tmp = std::env::temp_dir().join(format!("prepsim{}", std::process::id()));
    let load = || (
        Core::load(Path::new(&a[0]), &run_dir.join("games/frlg/rom.gba"), &tmp, &tmp, 0).unwrap(),
        Core::load(Path::new(&a[1]), &run_dir.join("games/alttp/rom.sfc"), &tmp, &tmp, 0x7E0000).unwrap(),
    );
    let (mut fr, mut zl) = load();
    let mut s = Session::open(&run_dir, &setups()).unwrap();
    let start = s.current_game().unwrap();
    let other = if start == "frlg" { "alttp" } else { "frlg" };
    let spoiler: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(run_dir.join("spoiler.json")).unwrap()).unwrap();
    let link = spoiler["doors"].as_array().unwrap().iter().find(|l| l["from_game"] == start.as_str() && l["from"] == a[5].as_str()).unwrap().clone();
    assert_eq!(link["to_game"], other);
    let read_doors = |p: &str| -> serde_json::Value { serde_json::from_str(&std::fs::read_to_string(Path::new(p).join("doors.json")).unwrap()).unwrap() };
    let (fd, zd) = (read_doors(&a[3]), read_doors(&a[4]));
    let find = |d: &serde_json::Value, n: &str| d["doors"].as_array().unwrap().iter().find(|x| x["name"] == n).unwrap().clone();
    println!("start {start}; {} leads into {} ({other})", a[5], link["to"]);

    // ---- play both openings (the start game's until control, the other's to its first door) ----
    for game in [start.as_str(), other] {
        let to_door = s.prep_goal(game).expect("needs its opening played");
        assert_eq!(to_door, game == other);
        let t = std::time::Instant::now();
        let core = if game == "frlg" { &mut fr } else { &mut zl };
        let (mut f, mut attempt, mut ready) = (0u32, 0u32, false);
        while f < 30_000 {
            match s.prep_step(game, core, f, attempt) {
                Prep::Ready => { ready = true; break; }
                Prep::Restart => { core.reset(); attempt += 1; f = 0; continue; }
                Prep::Input(b) => frame(core, b),
            }
            f += 1;
        }
        assert!(ready, "{game}: opening didn't finish");
        println!("{game}: opening played ({}) in {f} frames, {} tries, {:.1} s", if to_door { "frozen at first door" } else { "player in control" }, attempt + 1, t.elapsed().as_secs_f64());
    }
    {
        let sb2 = fr.read_u32(0x0300_4F5C).unwrap() as usize;
        println!("FireRed: name {:02X?} gender {:?} starter nickname {:02X?} OT {:02X?}", fr.read(sb2, 8), fr.read(sb2 + 8, 1), fr.read(33702552 + 8, 10), fr.read(33702552 + 0x14, 7));
    }

    // ---- start game: get going, then take the door ----
    let mut f = 0u32;
    let mut ready_at = None;
    let switched;
    loop {
        // the start game's opening is done: the player is in control
        if ready_at.is_none() { ready_at = Some(0); }
        let (core, input) = if start == "frlg" { (&mut fr, joypad::UP) } else { (&mut zl, joypad::DOWN) };
        frame(core, input);
        f += 1;
        // the first transition starting = pretend it's <door>'s outside door
        if start == "frlg" {
            if let Some(t) = ready_at { if f > t && fr.read(DEST, 3).unwrap() != frlg_loc(&fr) {
                let d: Vec<u8> = find(&fd, &a[5])["outside"]["dest"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap() as u8).collect();
                fr.write(DEST, &d);
            } }
        } else if zl.read(0x7E0010, 1).unwrap()[0] == 0x08 && ready_at.is_some() {
            // leaving the house: make it an entrance into <door> instead (as if Link walked into it)
            let id = find(&zd, &a[5])["entrance_id"].as_u64().unwrap() as u16;
            zl.write(0x7E010E, &id.to_le_bytes());
            zl.write(0x7E0010, &[0x06]);
        }
        let core = if start == "frlg" { &mut fr } else { &mut zl };
        let (to, _) = s.watch(&start, core);
        if to.is_some() { switched = to; break; }
        assert!(f < 25_000, "start game never took a door");
    }
    assert_eq!(switched.as_deref(), Some(other));
    let core = if other == "frlg" { &mut fr } else { &mut zl };
    s.arrive(other, core);
    for _ in 0..400 { frame(core, 0); let _ = s.watch(other, core); }
    let target = link["to"].as_str().unwrap();
    if other == "alttp" {
        let room = zl.read_u16(0x7E00A0).unwrap();
        println!("arrived in ALttP right away: module {:02X} room {room:X} (want room {:X})", zl.read(0x7E0010, 1).unwrap()[0], find(&zd, target)["exit_room"].as_u64().unwrap());
        assert_eq!(room as u64, find(&zd, target)["exit_room"].as_u64().unwrap());
    } else {
        let want: Vec<u8> = find(&fd, target)["outside"]["dest"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap() as u8).collect();
        println!("arrived in FireRed right away at {:?} (want {want:?})", frlg_loc(&fr));
        assert_eq!(frlg_loc(&fr), want);
    }

    // ---- suspend, rebuild everything from disk, resume ----
    let states = (fr.save_state().unwrap(), zl.save_state().unwrap());
    let info = s.suspend_info();
    drop(s);
    drop(fr); // one instance of a core at a time (libretro cores keep global state)
    drop(zl);
    let (mut fr, mut zl) = load();
    fr.load_state(&states.0).unwrap();
    zl.load_state(&states.1).unwrap();
    let mut s = Session::open(&run_dir, &setups()).unwrap();
    s.resume(&info);
    assert_eq!(s.current_game().as_deref(), Some(other));
    println!("resumed in {other}");

    // ---- walk back out of the door: back to the start game, outside <door> ----
    let mut back = None;
    for _ in 0..900 {
        let core = if other == "frlg" { &mut fr } else { &mut zl };
        frame(core, joypad::DOWN);
        let (to, _) = s.watch(other, core);
        if to.is_some() { back = to; break; }
    }
    assert_eq!(back.as_deref(), Some(start.as_str()), "walking out should go back");
    let core = if start == "frlg" { &mut fr } else { &mut zl };
    s.arrive(&start, core);
    for _ in 0..300 { frame(core, 0); let _ = s.watch(&start, core); }
    if start == "frlg" {
        let want: Vec<u8> = find(&fd, &a[5])["inside"]["dest"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap() as u8).collect();
        println!("back in FireRed at {:?} (want {want:?})", frlg_loc(&fr));
        let (rgba, w, h, _) = fr.frame();
        let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
        for px in rgba.chunks(4) { out.extend_from_slice(&px[..3]); }
        std::fs::write("/tmp/msp/prep_fr.ppm", out).unwrap();
        assert_eq!(frlg_loc(&fr), want);
    } else {
        let spot: Vec<u64> = find(&zd, &a[5])["outside_spot"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap()).collect();
        let (area, y, x) = (zl.read_u16(0x7E008A).unwrap() as u64, zl.read_u16(0x7E0020).unwrap() as u64, zl.read_u16(0x7E0022).unwrap() as u64);
        println!("back in ALttP: area {area:X} at {y:X},{x:X} (door spot {:X?})", spot);
        assert!(area == spot[0] && y.abs_diff(spot[1]) <= 24 && x.abs_diff(spot[2]) <= 24);
    }
    println!("OK");
}
