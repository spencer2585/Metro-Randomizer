//! Dev check: a FireRed + Emerald door run with both real cores (two mGBA
//! instances side by side). FireRed starts; Emerald's opening is played to its
//! first door and frozen. FireRed then takes <door> (which leads into Emerald):
//! the player must arrive in Emerald straight away, and walking back out must
//! land outside <door> in FireRed.
//!   gen3sim <mgba core> <run dir> <modules dir> <FireRed door>
use retro_host::{joypad, Core};
use session::{GameSetup, Memory, Prep, Session};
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

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let run_dir = PathBuf::from(&a[1]);
    let m = PathBuf::from(&a[2]);
    let run: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(run_dir.join("run.json")).unwrap()).unwrap();
    let opts = |i: usize| run["games"][i]["options"].clone();
    let setups = vec![
        GameSetup { id: "frlg".into(), adapter: "gen3".into(), name: "FireRed".into(), preset_dir: m.join("pokemon_frlg/firered"), rom_path: run_dir.join("games/frlg/rom.gba"), player_name: "Spencer".into(), options: opts(0) },
        GameSetup { id: "emerald".into(), adapter: "gen3".into(), name: "Emerald".into(), preset_dir: m.join("pokemon_emerald/emerald"), rom_path: run_dir.join("games/emerald/rom.gba"), player_name: "Spencer".into(), options: opts(1) },
    ];
    let tmp = std::env::temp_dir().join(format!("gen3sim{}", std::process::id()));
    let mut fr = Core::load(Path::new(&a[0]), &run_dir.join("games/frlg/rom.gba"), &tmp, &tmp.join("fr"), 0).unwrap();
    let mut em = Core::load(Path::new(&a[0]), &run_dir.join("games/emerald/rom.gba"), &tmp, &tmp.join("em"), 0).unwrap();
    let mut s = Session::open(&run_dir, &setups).unwrap();
    assert_eq!(s.current_game().as_deref(), Some("frlg"));
    let spoiler: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(run_dir.join("spoiler.json")).unwrap()).unwrap();
    let link = spoiler["doors"].as_array().unwrap().iter().find(|l| l["from_game"] == "frlg" && l["from"] == a[3].as_str()).unwrap().clone();
    assert_eq!(link["to_game"], "emerald");
    let read_doors = |p: PathBuf| -> serde_json::Value { serde_json::from_str(&std::fs::read_to_string(p.join("doors.json")).unwrap()).unwrap() };
    let (fd, ed) = (read_doors(m.join("pokemon_frlg/firered")), read_doors(m.join("pokemon_emerald/emerald")));
    let find = |d: &serde_json::Value, n: &str| d["doors"].as_array().unwrap().iter().find(|x| x["name"] == n).unwrap().clone();
    let dest = |d: &serde_json::Value, side: &str| -> Vec<u8> { d[side]["dest"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap() as u8).collect() };
    let fr_dest_addr = fd["runtime"]["warp_destination"].as_u64().unwrap() as usize;
    let (fr_sb1, em_sb1) = (0x0300_4F58usize, 0x0300_5D8Cusize);
    println!("{} leads into Emerald's {}", a[3], link["to"]);

    // Both openings: FireRed until control, Emerald to its first door.
    for game in ["frlg", "emerald"] {
        let to_door = s.prep_goal(game).expect("needs its opening");
        let core = if game == "frlg" { &mut fr } else { &mut em };
        let t = std::time::Instant::now();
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
        println!("{game}: opening played ({}) in {f} frames, {} tries, {:.1} s", if to_door { "frozen at first door" } else { "in control" }, attempt + 1, t.elapsed().as_secs_f64());
    }

    let shot0 = |c: &Core, p: &str| {
        let (rgba, w, h, _) = c.frame();
        let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
        for px in rgba.chunks(4) { out.extend_from_slice(&px[..3]); }
        std::fs::write(p, out).unwrap();
    };
    // FireRed: walk up into the house; the first warp = pretend it's <door>.
    let mut f = 0;
    let switched = loop {
        if f > 30 && fr.read(fr_dest_addr, 3).unwrap() != loc(&fr, fr_sb1) {
            let d = dest(&find(&fd, &a[3]), "outside");
            fr.write(fr_dest_addr, &d);
        }
        frame(&mut fr, joypad::UP);
        f += 1;
        let (to, _) = s.watch("frlg", &mut fr);
        if to.is_some() { break to; }
        assert!(f < 3000, "FireRed never took a door");
    };
    assert_eq!(switched.as_deref(), Some("emerald"));
    println!("FireRed froze {f} frames after starting to walk");
    shot0(&fr, "/tmp/gen3sim_fr_freeze.ppm");
    s.arrive("emerald", &mut em);
    for _ in 0..4 { frame(&mut em, 0); }
    shot0(&em, "/tmp/gen3sim_em_arrive.ppm");
    for _ in 0..400 { frame(&mut em, 0); let _ = s.watch("emerald", &mut em); }
    let target = find(&ed, link["to"].as_str().unwrap());
    let want = dest(&target, "outside");
    println!("arrived in Emerald at {:?} (want {want:?})", loc(&em, em_sb1));
    let shot = |c: &Core, p: &str| {
        let (rgba, w, h, _) = c.frame();
        let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
        for px in rgba.chunks(4) { out.extend_from_slice(&px[..3]); }
        std::fs::write(p, out).unwrap();
    };
    shot(&em, "/tmp/gen3sim_em.ppm");
    assert_eq!(loc(&em, em_sb1), want);

    // Walk back out (down): back to FireRed, outside <door>.
    let mut back = None;
    for i in 0..900 {
        frame(&mut em, if i % 8 == 0 { joypad::B } else { joypad::DOWN });
        let (to, _) = s.watch("emerald", &mut em);
        if to.is_some() { back = to; break; }
    }
    assert_eq!(back.as_deref(), Some("frlg"), "walking out should go back");
    s.arrive("frlg", &mut fr);
    for _ in 0..300 { frame(&mut fr, 0); let _ = s.watch("frlg", &mut fr); }
    let want = dest(&find(&fd, &a[3]), "inside");
    println!("back in FireRed at {:?} (want {want:?})", loc(&fr, fr_sb1));
    shot(&fr, "/tmp/gen3sim_fr.ppm");
    assert_eq!(loc(&fr, fr_sb1), want);
    let sb2 = em.read_u32(0x0300_5D90).unwrap() as usize;
    println!("Emerald name {:02X?} gender {:?}", em.read(sb2, 8), em.read(sb2 + 8, 1));
    println!("OK");
}
