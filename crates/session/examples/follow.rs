//! Dev check: following the player for the run map (moves without shuffled doors).
//!   follow <core> <run dir> <frlg preset> <alttp preset> <game>
//! <game> must be the run's start game (and have no in-game save yet). Plays its
//! opening, then walks through an unshuffled door and out again, and across to
//! the next area; prints the "moved" events logged.
use retro_host::{joypad, Core};
use session::{GameSetup, Memory, Prep, Session};
use std::path::{Path, PathBuf};

fn frame(c: &mut Core, input: u16) {
    let mut audio = Vec::new();
    c.set_input(input);
    c.run_frame();
    c.take_audio(&mut audio);
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let run_dir = PathBuf::from(&a[1]);
    let game = a[4].as_str();
    let _ = std::fs::remove_file(run_dir.join("events.jsonl"));
    let setups = vec![
        GameSetup { id: "frlg".into(), adapter: "frlg".into(), name: "FireRed".into(), preset_dir: a[2].clone().into(), rom_path: run_dir.join("games/frlg/rom.gba"), player_name: "Spencer".into(), options: serde_json::json!({}) },
        GameSetup { id: "alttp".into(), adapter: "alttp".into(), name: "ALttP".into(), preset_dir: a[3].clone().into(), rom_path: run_dir.join("games/alttp/rom.sfc"), player_name: "Spencer".into(), options: serde_json::json!({}) },
    ];
    let tmp = std::env::temp_dir().join(format!("follow{}", std::process::id()));
    let rom = run_dir.join(if game == "frlg" { "games/frlg/rom.gba" } else { "games/alttp/rom.sfc" });
    let mut c = Core::load(Path::new(&a[0]), &rom, &tmp, &tmp, if game == "frlg" { 0 } else { 0x7E0000 }).unwrap();
    let mut s = Session::open(&run_dir, &setups).unwrap();
    assert_eq!(s.current_game().as_deref(), Some(game));
    let (mut f, mut attempt) = (0u32, 0u32);
    loop {
        match s.prep_step(game, &mut c, f, attempt) {
            Prep::Ready => break,
            Prep::Restart => { c.reset(); attempt += 1; f = 0; continue; }
            Prep::Input(b) => frame(&mut c, b),
        }
        f += 1;
        assert!(f < 30_000);
    }
    println!("{game}: in control after {f} frames");
    let events = || std::fs::read_to_string(run_dir.join("events.jsonl")).unwrap_or_default();
    let moves = || events().lines().filter(|l| l.contains("\"moved\"")).count();
    let go = |c: &mut Core, s: &mut Session, input: u16, frames: u32, until_move: bool| {
        let before = moves();
        for _ in 0..frames {
            frame(c, input);
            let _ = s.watch(game, c);
            if until_move && moves() > before { for _ in 0..60 { frame(c, 0); let _ = s.watch(game, c); } return true; }
        }
        !until_move
    };
    go(&mut c, &mut s, 0, 200, false);
    if game == "frlg" {
        assert!(go(&mut c, &mut s, joypad::UP, 600, true), "into the house");
        assert!(go(&mut c, &mut s, joypad::DOWN, 600, true), "out of the house");
        let pos = |c: &Core| { let sb1 = c.read_u32(0x0300_4F58).unwrap() as usize; c.read(sb1, 7).unwrap() };
        println!("outside at {:?}", pos(&c));
        // Pallet Town's way north is at x 12/13 of the town.
        let mut ok = false;
        for _ in 0..30 {
            let p = pos(&c);
            let x = i16::from_le_bytes([p[0], p[1]]);
            let dir = if x < 12 { joypad::RIGHT } else if x > 12 { joypad::LEFT } else { joypad::UP };
            if go(&mut c, &mut s, dir, 34, true) { ok = true; break; }
        }
        println!("now at {:?}", pos(&c));
        assert!(ok, "up to Route 1");
    } else {
        assert!(go(&mut c, &mut s, joypad::DOWN, 900, true), "out of Link's house");
        let mut ok = false;
        for i in 0..40 {
            let dir = [joypad::DOWN, joypad::DOWN, joypad::DOWN | joypad::LEFT, joypad::DOWN | joypad::RIGHT][i % 4];
            if go(&mut c, &mut s, dir, 120, true) { ok = true; break; }
        }
        assert!(ok, "walk to the next named area");
        // Die (health 0) and continue: respawn in Link's House = a jump.
        c.write(0x7EF36D, &[0]);
        let mut back = false;
        for i in 0..200 {
            if i % 20 == 0 { println!("module {:02X} health {:?}", c.read(0x7E0010, 1).unwrap()[0], c.read(0x7EF36D, 1)); }
            if go(&mut c, &mut s, if i % 2 == 0 { joypad::A } else { 0 }, 30, true) { back = true; break; }
        }
        assert!(back, "respawn");
    }
    for l in events().lines().filter(|l| l.contains("\"moved\"")) {
        println!("{l}");
    }
}
