//! Dev check: a Super Metroid + ALttP door run with both real cores (snes9x twice).
//! SM starts (opening played until control); ALttP's opening is played to its first
//! door and frozen. Samus walks left through the Landing Site's bottom-left door:
//! whatever the spoiler says it leads to must load. If that's ALttP, Link then walks
//! back up into the door he came out of, which must put Samus back at the Landing
//! Site's door.
//!   smsim <snes9x core> <run dir> <modules dir>
use retro_host::{joypad, Core};
use session::{GameSetup, Memory, Prep, Session};
use std::path::{Path, PathBuf};

fn frame(c: &mut Core, input: u16) {
    let mut audio = Vec::new();
    c.set_input(input);
    c.run_frame();
    c.take_audio(&mut audio);
}

fn shot(c: &Core, p: &str) {
    let (rgba, w, h, _) = c.frame();
    let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
    for px in rgba.chunks(4) {
        out.extend_from_slice(&px[..3]);
    }
    std::fs::write(p, out).unwrap();
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let run_dir = PathBuf::from(&a[1]);
    let m = PathBuf::from(&a[2]);
    let setups = vec![
        GameSetup { id: "sm".into(), adapter: "sm".into(), name: "SM".into(), preset_dir: m.join("super_metroid/casual"), rom_path: run_dir.join("games/sm/rom.sfc"), player_name: "Spencer".into(), options: serde_json::json!({}) },
        GameSetup { id: "alttp".into(), adapter: "alttp".into(), name: "ALttP".into(), preset_dir: m.join("alttp/open"), rom_path: run_dir.join("games/alttp/rom.sfc"), player_name: "Spencer".into(), options: serde_json::json!({}) },
    ];
    let tmp = std::env::temp_dir().join(format!("smsim{}", std::process::id()));
    let mut sm = Core::load(Path::new(&a[0]), &run_dir.join("games/sm/rom.sfc"), &tmp, &tmp.join("sm"), 0x7E0000).unwrap();
    let mut z = Core::load(Path::new(&a[0]), &run_dir.join("games/alttp/rom.sfc"), &tmp, &tmp.join("z"), 0x7E0000).unwrap();
    let mut s = Session::open(&run_dir, &setups).unwrap();
    assert_eq!(s.current_game().as_deref(), Some("sm"));
    let spoiler: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(run_dir.join("spoiler.json")).unwrap()).unwrap();
    let door = "Parlor and Alcatraz: Top Right Door / Landing Site: Bottom Left Door";
    let link = spoiler["doors"].as_array().unwrap().iter().find(|l| l["to_game"] == "sm" && l["to"] == door).unwrap().clone();
    println!("Landing Site's bottom-left door leads out of {} {}", link["from_game"], link["from"]);

    for game in ["sm", "alttp"] {
        let to_door = s.prep_goal(game).expect("needs its opening");
        let core = if game == "sm" { &mut sm } else { &mut z };
        let (mut f, mut attempt, mut ready) = (0u32, 0u32, false);
        while f < 40_000 {
            match s.prep_step(game, core, f, attempt) {
                Prep::Ready => { ready = true; break; }
                Prep::Restart => { core.reset(); attempt += 1; f = 0; continue; }
                Prep::Input(b) => frame(core, b),
            }
            f += 1;
        }
        assert!(ready, "{game}: opening didn't finish");
        println!("{game}: opening played ({}) in {f} frames", if to_door { "frozen at first door" } else { "in control" });
    }

    // Samus: left (shooting) into the door.
    let mut f = 0;
    let switched = loop {
        frame(&mut sm, if f % 16 < 2 { joypad::LEFT | joypad::X } else { joypad::LEFT });
        f += 1;
        let (to, _) = s.watch("sm", &mut sm);
        if to.is_some() { break to; }
        if f > 3000 { break None; }
    };
    shot(&sm, "/tmp/smsim_sm_freeze.ppm");
    println!("SM switched to {switched:?} after {f} frames (door step {:x?})", sm.read_u16(0x7E099C));
    let Some(to) = switched else {
        for _ in 0..200 { frame(&mut sm, 0); let _ = s.watch("sm", &mut sm); }
        println!("stayed in SM: room {:#06x} x {} y {}", sm.read_u16(0x7E079B).unwrap(), sm.read_u16(0x7E0AF6).unwrap(), sm.read_u16(0x7E0AFA).unwrap());
        shot(&sm, "/tmp/smsim_sm_stay.ppm");
        return;
    };
    assert_eq!(to, "alttp");
    s.arrive("alttp", &mut z);
    for _ in 0..300 { frame(&mut z, 0); let _ = s.watch("alttp", &mut z); }
    shot(&z, "/tmp/smsim_z.ppm");
    println!("ALttP: mode {:#04x} area {:#04x} room {:#06x}", z.read(0x7E0010, 1).unwrap()[0], z.read(0x7E008A, 1).unwrap()[0], z.read_u16(0x7E00A0).unwrap());

    // Link: back up into the door.
    let mut back = None;
    for _ in 0..600 {
        frame(&mut z, joypad::UP);
        let (to, _) = s.watch("alttp", &mut z);
        if to.is_some() { back = to; break; }
    }
    println!("back: {back:?}");
    if back.as_deref() == Some("sm") {
        s.arrive("sm", &mut sm);
        for _ in 0..200 { frame(&mut sm, 0); let _ = s.watch("sm", &mut sm); }
        shot(&sm, "/tmp/smsim_sm_back.ppm");
        let room = sm.read_u16(0x7E079B).unwrap();
        println!("SM: state {:#04x} room {room:#06x} x {} y {}", sm.read(0x7E0998, 1).unwrap()[0], sm.read_u16(0x7E0AF6).unwrap(), sm.read_u16(0x7E0AFA).unwrap());
        assert_eq!(room, 0x91F8, "should be back in the Landing Site");
        // Straight back out through the same door (turn around, shoot it open).
        let mut again = None;
        for f in 0..1500 {
            frame(&mut sm, if f % 16 < 2 { joypad::LEFT | joypad::X } else { joypad::LEFT });
            let (to, _) = s.watch("sm", &mut sm);
            if to.is_some() { again = to; break; }
        }
        println!("out again: {again:?}; SM {}", sm.read_u16(0x7E0AF6).unwrap());
    }
    println!("OK");
}
