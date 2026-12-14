//! Dev check: teleports in a FireRed + Emerald door run, both real cores.
//!   telesim <mgba core> <run dir (copied, not changed)> <modules dir> <FireRed door into Emerald>
//! FireRed starts (its house is unlocked by the start, Emerald's isn't). Then:
//!   1. within FireRed: teleport home from outside <door>
//!   2. through <door> into Emerald, then teleport from Emerald to FireRed's house
//!      (FireRed was left frozen on the door: the warp under way is pointed home)
//!   3. through <door> again, into Emerald left standing in ordinary play: it warps
//!      to where the door leads
use retro_host::{joypad, Core};
use session::{GameSetup, Memory, Notice, Prep, Session};
use std::path::{Path, PathBuf};

fn frame(c: &mut Core, input: u16) {
    let mut audio = Vec::new();
    c.set_input(input);
    c.run_frame();
    c.take_audio(&mut audio);
}

fn loc(c: &Core, sb1p: usize) -> Vec<u8> {
    let sb1 = c.read_u32(sb1p).unwrap_or(0) as usize;
    c.read(sb1 + 4, 3).unwrap_or_default()
}

fn shot(c: &Core, p: &str) {
    let (rgba, w, h, _) = c.frame();
    let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
    for px in rgba.chunks(4) { out.extend_from_slice(&px[..3]); }
    std::fs::write(p, out).unwrap();
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let tmp = std::env::temp_dir().join(format!("telesim{}", std::process::id()));
    let run_dir = tmp.join("run");
    std::fs::create_dir_all(run_dir.join("games/frlg")).unwrap();
    std::fs::create_dir_all(run_dir.join("games/emerald")).unwrap();
    let src = PathBuf::from(&a[1]);
    for f in ["run.json", "spoiler.json", "games/frlg/rom.gba", "games/emerald/rom.gba"] {
        std::fs::copy(src.join(f), run_dir.join(f)).unwrap();
    }
    let m = PathBuf::from(&a[2]);
    let run: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(run_dir.join("run.json")).unwrap()).unwrap();
    let opts = |i: usize| run["games"][i]["options"].clone();
    let setups = vec![
        GameSetup { id: "frlg".into(), adapter: "gen3".into(), name: "FireRed".into(), preset_dir: m.join("pokemon_frlg/firered"), rom_path: run_dir.join("games/frlg/rom.gba"), player_name: "Spencer".into(), options: opts(0) },
        GameSetup { id: "emerald".into(), adapter: "gen3".into(), name: "Emerald".into(), preset_dir: m.join("pokemon_emerald/emerald"), rom_path: run_dir.join("games/emerald/rom.gba"), player_name: "Spencer".into(), options: opts(1) },
    ];
    let mut fr = Core::load(Path::new(&a[0]), &run_dir.join("games/frlg/rom.gba"), &tmp, &tmp.join("fr"), 0).unwrap();
    let mut em = Core::load(Path::new(&a[0]), &run_dir.join("games/emerald/rom.gba"), &tmp, &tmp.join("em"), 0).unwrap();
    let mut s = Session::open(&run_dir, &setups).unwrap();
    let doors: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(m.join("pokemon_frlg/firered/doors.json")).unwrap()).unwrap();
    let edoors: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(m.join("pokemon_emerald/emerald/doors.json")).unwrap()).unwrap();
    let spoiler: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(run_dir.join("spoiler.json")).unwrap()).unwrap();
    let link = spoiler["doors"].as_array().unwrap().iter().find(|l| l["from_game"] == "frlg" && l["from"] == a[3].as_str()).unwrap().clone();
    let find = |d: &serde_json::Value, n: &str| d["doors"].as_array().unwrap().iter().find(|x| x["name"] == n).unwrap().clone();
    let dest = |d: &serde_json::Value, side: &str| -> Vec<u8> { d[side]["dest"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap() as u8).collect() };
    let door_out = dest(&find(&doors, &a[3]), "outside");
    let em_in = dest(&find(&edoors, link["to"].as_str().unwrap()), "outside");
    let fr_dest_addr = doors["runtime"]["warp_destination"].as_u64().unwrap() as usize;
    let (fr_sb1, em_sb1) = (0x0300_4F58usize, 0x0300_5D8Cusize);
    let mut fails = 0;
    let mut check = |what: &str, ok: bool| {
        println!("{what}: {}", if ok { "ok" } else { "WRONG" });
        if !ok { fails += 1; }
    };

    check("Emerald house locked", s.request_teleport("emerald", "home").is_err());
    check("FireRed house unlocked by the start", s.request_teleport("frlg", "home").is_ok());
    s.cancel_teleport();

    for game in ["frlg", "emerald"] {
        let core = if game == "frlg" { &mut fr } else { &mut em };
        let (mut f, mut attempt) = (0u32, 0u32);
        loop {
            match s.prep_step(game, core, f, attempt) {
                Prep::Ready => break,
                Prep::Restart => { core.reset(); attempt += 1; f = 0; continue; }
                Prep::Input(b) => frame(core, b),
            }
            f += 1;
            assert!(f < 40_000, "{game}: opening didn't finish");
        }
    }
    println!("openings played");

    // Go through <door> from FireRed: walk until a warp starts, point it at <door>.
    let take_door = |s: &mut Session, fr: &mut Core, dir: u16| -> Option<String> {
        for f in 0..3000 {
            if fr.read(fr_dest_addr, 3).unwrap() != loc(fr, fr_sb1) {
                fr.write(fr_dest_addr, &door_out);
            }
            frame(fr, if f % 10 == 0 { joypad::B } else { dir });
            let (to, _) = s.watch("frlg", fr);
            if to.is_some() { return to; }
        }
        None
    };
    let settle = |s: &mut Session, id: &str, c: &mut Core, frames: u32| -> Vec<Notice> {
        let mut notes = Vec::new();
        for _ in 0..frames {
            frame(c, 0);
            let (to, n) = s.watch(id, c);
            notes.extend(n);
            assert!(to.is_none(), "{id}: unexpected switch");
        }
        notes
    };

    // 1. within FireRed: walk out of the bedroom area a bit, then home.
    for _ in 0..60 { frame(&mut fr, joypad::DOWN); let _ = s.watch("frlg", &mut fr); }
    s.request_teleport("frlg", "home").unwrap();
    let notes = settle(&mut s, "frlg", &mut fr, 400);
    shot(&fr, "/tmp/telesim_1.ppm");
    check("1. FireRed -> FireRed house", loc(&fr, fr_sb1) == [4, 0, 0]);
    check("1. teleport notice", notes.iter().any(|n| matches!(n, Notice::Teleport { .. })));

    // 2. into Emerald by the door, then teleport to FireRed's house.
    let to = take_door(&mut s, &mut fr, joypad::DOWN);
    shot(&fr, "/tmp/telesim_2a.ppm");
    println!("  FireRed at {:?}, dest {:?}, hold gate {:?}", loc(&fr, fr_sb1), fr.read(fr_dest_addr, 3), fr.read(0x0203_FFF8, 3));
    check("2. door into Emerald", to.as_deref() == Some("emerald"));
    s.arrive("emerald", &mut em);
    settle(&mut s, "emerald", &mut em, 300);
    check("2. arrived in Emerald", loc(&em, em_sb1) == em_in);
    s.request_teleport("frlg", "home").unwrap();
    let mut to = None;
    for _ in 0..600 {
        frame(&mut em, 0);
        let (t, _) = s.watch("emerald", &mut em);
        if t.is_some() { to = t; break; }
    }
    check("2. teleport switches to FireRed", to.as_deref() == Some("frlg"));
    let notes = s.arrive("frlg", &mut fr);
    let mut notes2 = settle(&mut s, "frlg", &mut fr, 400);
    notes2.extend(notes);
    shot(&fr, "/tmp/telesim_2.ppm");
    check("2. FireRed house (door warp re-pointed)", loc(&fr, fr_sb1) == [4, 0, 0]);
    check("2. teleport notice", notes2.iter().any(|n| matches!(n, Notice::Teleport { .. })));
    check("2. current game", s.current_game().as_deref() == Some("frlg"));

    // 3. the door again: Emerald was left in ordinary play, so it warps itself.
    let to = take_door(&mut s, &mut fr, joypad::DOWN);
    check("3. door into Emerald", to.as_deref() == Some("emerald"));
    s.arrive("emerald", &mut em);
    settle(&mut s, "emerald", &mut em, 400);
    shot(&em, "/tmp/telesim_3.ppm");
    check("3. Emerald arrives at the door's inside", loc(&em, em_sb1) == em_in);

    // Suspend info round trip keeps working.
    let info = s.suspend_info();
    check("suspend info", info["modes"]["emerald"]["mode"] == "playing");
    let ev = std::fs::read_to_string(run_dir.join("events.jsonl")).unwrap();
    check("events: start spawn + 2 teleports", ev.matches("\"spawn\"").count() >= 1 && ev.matches("\"event\":\"teleport\"").count() == 2);
    let _ = std::fs::remove_dir_all(&tmp);
    println!("{}", if fails == 0 { "all ok" } else { "FAILED" });
}
