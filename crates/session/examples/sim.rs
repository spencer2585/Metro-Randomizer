//! Dev check of the session against real games, no UI:
//!   sim <mgba core> <snes9x core> <run dir> <frlg preset> <alttp preset> <frlg.state> <alttp.state> <alttp loc> <frlg loc>
//! The run dir needs spoiler.json and games/frlg/rom.gba, games/alttp/rom.sfc.
//! Fakes one check in each game by setting its flag in RAM, then lets the
//! session hand the items over and runs the games so they take them.
use retro_host::Core;
use session::{GameSetup, Memory, Session};
use std::path::{Path, PathBuf};

fn run(core: &mut Core, frames: u32) {
    let mut audio = Vec::new();
    for _ in 0..frames {
        core.set_input(0);
        core.run_frame();
        core.take_audio(&mut audio);
    }
}

fn shot(core: &Core, path: &str) {
    let (rgba, w, h, _) = core.frame();
    let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
    for px in rgba.chunks(4) {
        out.extend_from_slice(&px[..3]);
    }
    std::fs::write(path, out).unwrap();
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let run_dir = PathBuf::from(&a[2]);
    let setups = vec![
        GameSetup { id: "frlg".into(), adapter: "frlg".into(), name: "FireRed".into(), preset_dir: a[3].clone().into(), rom_path: run_dir.join("games/frlg/rom.gba"), player_name: "Player".into(), options: serde_json::Value::Null },
        GameSetup { id: "alttp".into(), adapter: "alttp".into(), name: "ALttP".into(), preset_dir: a[4].clone().into(), rom_path: run_dir.join("games/alttp/rom.sfc"), player_name: "Player".into(), options: serde_json::Value::Null },
    ];
    let tmp = std::env::temp_dir().join("sim");
    let mut fr = Core::load(Path::new(&a[0]), &setups[0].rom_path, &tmp, &tmp, 0).unwrap();
    let mut zl = Core::load(Path::new(&a[1]), &setups[1].rom_path, &tmp, &tmp, 0x7E0000).unwrap();
    let fr_state = std::fs::read(&a[5]).unwrap();
    fr.load_state(&fr_state).unwrap();
    zl.load_state(&std::fs::read(&a[6]).unwrap()).unwrap();
    let mut s = Session::open(&run_dir, &setups).unwrap();

    let tick = |s: &mut Session, fr: &mut Core, zl: &mut Core| {
        let mut n = s.tick("frlg", fr);
        n.extend(s.tick("alttp", zl));
        for x in &n {
            println!("   notice: {}", serde_json::to_string(x).unwrap());
        }
        n
    };
    println!("== fresh games");
    tick(&mut s, &mut fr, &mut zl);
    println!("   progress: {}", serde_json::to_string(&s.progress()).unwrap());

    // ---- a check in ALttP that holds a FireRed item ----
    let zp: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(Path::new(&a[4]).join("patch.json")).unwrap()).unwrap();
    let uw = &zp["client"]["uw"][&a[7]];
    let (room, mask) = (uw[0].as_u64().unwrap() as usize, uw[1].as_u64().unwrap() as u16);
    let addr = 0x7EF000 + room * 2;
    let v = zl.read_u16(addr).unwrap() | mask;
    zl.write(addr, &v.to_le_bytes());
    println!("== set ALttP flag for {:?}", a[7]);
    let n = tick(&mut s, &mut fr, &mut zl);
    assert!(n.iter().any(|x| matches!(x, session::Notice::Sent { .. })), "expected a Sent notice");
    let fp: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(Path::new(&a[3]).join("patch.json")).unwrap()).unwrap();
    let recv = fp["client"]["ram"]["rev0"]["gArchipelagoReceivedItem"].as_u64().unwrap() as usize;
    let sb1 = fr.read_u32(fp["client"]["ram"]["rev0"]["gSaveBlock1Ptr"].as_u64().unwrap() as usize).unwrap() as usize;
    let count_addr = sb1 + 0x3DE8;
    println!("   FireRed slot after deliver: {:?}, count {:?}", fr.read(recv, 6), fr.read_u16(count_addr));
    run(&mut fr, 240);
    let sb1 = fr.read_u32(fp["client"]["ram"]["rev0"]["gSaveBlock1Ptr"].as_u64().unwrap() as usize).unwrap() as usize;
    println!("   FireRed after 240 frames: slot {:?}, count {:?}", fr.read(recv, 6), fr.read_u16(sb1 + 0x3DE8));
    shot(&fr, "/tmp/msp/sim_fr.ppm");
    tick(&mut s, &mut fr, &mut zl);

    // ---- a check in FireRed that holds an ALttP item ----
    let flag = fp["locations"][&a[8]]["flag"].as_u64().unwrap() as usize;
    let fa = sb1 + 0x1130 + flag / 8;
    let b = fr.read(fa, 1).unwrap()[0] | (1 << (flag % 8));
    fr.write(fa, &[b]);
    println!("== set FireRed flag {flag} for {:?}", a[8]);
    tick(&mut s, &mut fr, &mut zl);
    println!("   ALttP queue after deliver: {:?}", zl.read(0x7EF4D0, 4));
    run(&mut zl, 300);
    println!("   ALttP after 300 frames: {:?}, sword level {:?}", zl.read(0x7EF4D0, 4), zl.read(0x7EF359, 1));
    shot(&zl, "/tmp/msp/sim_zl.ppm");
    tick(&mut s, &mut fr, &mut zl);

    // ---- reload FireRed's old state: the item must come again, without a second notice ----
    fr.load_state(&fr_state).unwrap();
    println!("== reloaded FireRed's starting state");
    let n = tick(&mut s, &mut fr, &mut zl);
    assert!(!n.iter().any(|x| matches!(x, session::Notice::Received { .. })), "no repeat notice");
    run(&mut fr, 60);
    shot(&fr, "/tmp/msp/sim_fr2.ppm");
    run(&mut fr, 180);
    let sb1 = fr.read_u32(fp["client"]["ram"]["rev0"]["gSaveBlock1Ptr"].as_u64().unwrap() as usize).unwrap() as usize;
    println!("   FireRed count after re-send: {:?}", fr.read_u16(sb1 + 0x3DE8));
    println!("   progress: {}", serde_json::to_string(&s.progress()).unwrap());

    // ---- reopen from the log ----
    let mut s2 = Session::open(&run_dir, &setups).unwrap();
    println!("== reopened from events.jsonl: {}", serde_json::to_string(&s2.progress()).unwrap());

    // ---- goals ----
    let goal = fp["client"]["goal_flag"].as_u64().unwrap() as usize;
    let sb1 = fr.read_u32(fp["client"]["ram"]["rev0"]["gSaveBlock1Ptr"].as_u64().unwrap() as usize).unwrap() as usize;
    let ga = sb1 + 0x1130 + goal / 8;
    let b = fr.read(ga, 1).unwrap()[0] | (1 << (goal % 8));
    fr.write(ga, &[b]);
    zl.write(0x7EF443, &[1]);
    println!("== set both goals");
    tick(&mut s2, &mut fr, &mut zl);
    println!("done");
}
