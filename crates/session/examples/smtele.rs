//! Dev check: teleports with Super Metroid (SM + ALttP door run, SM starts).
//! 1. In SM, teleport to ALttP's Link's House (SM is left mid-room, not on a door).
//! 2. From ALttP, teleport back to SM's Landing Site: SM has to start a transition
//!    from ordinary play.
//! 3. Within SM: walk into Parlor, teleport to the Landing Site.
//!   smtele <snes9x core> <run dir> <modules dir>
use retro_host::{joypad, Core};
use session::{GameSetup, Memory, Prep, Session};
use std::path::{Path, PathBuf};

fn frame(c: &mut Core, input: u16) {
    let mut audio = Vec::new();
    c.set_input(input);
    c.run_frame();
    c.take_audio(&mut audio);
}

fn sm_where(c: &Core) -> String {
    format!("state {:#04x} room {:#06x} x {} y {}", c.read(0x7E0998, 1).unwrap()[0], c.read_u16(0x7E079B).unwrap(), c.read_u16(0x7E0AF6).unwrap(), c.read_u16(0x7E0AFA).unwrap())
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let run_dir = PathBuf::from(&a[1]);
    let m = PathBuf::from(&a[2]);
    // Pretend Link's House was visited already (spawns unlock on a visit).
    std::fs::write(run_dir.join("events.jsonl"), "{\"event\":\"spawn\",\"game\":\"alttp\",\"spawn\":\"links_house\"}\n").unwrap();
    let setups = vec![
        GameSetup { id: "sm".into(), adapter: "sm".into(), name: "SM".into(), preset_dir: m.join("super_metroid/casual"), rom_path: run_dir.join("games/sm/rom.sfc"), player_name: "Spencer".into(), options: serde_json::json!({}) },
        GameSetup { id: "alttp".into(), adapter: "alttp".into(), name: "ALttP".into(), preset_dir: m.join("alttp/open"), rom_path: run_dir.join("games/alttp/rom.sfc"), player_name: "Spencer".into(), options: serde_json::json!({}) },
    ];
    let tmp = std::env::temp_dir().join(format!("smtele{}", std::process::id()));
    let mut sm = Core::load(Path::new(&a[0]), &run_dir.join("games/sm/rom.sfc"), &tmp, &tmp.join("sm"), 0x7E0000).unwrap();
    let mut z = Core::load(Path::new(&a[0]), &run_dir.join("games/alttp/rom.sfc"), &tmp, &tmp.join("z"), 0x7E0000).unwrap();
    let mut s = Session::open(&run_dir, &setups).unwrap();
    for game in ["sm", "alttp"] {
        let core = if game == "sm" { &mut sm } else { &mut z };
        let (mut f, mut attempt) = (0u32, 0u32);
        loop {
            match s.prep_step(game, core, f, attempt) {
                Prep::Ready => break,
                Prep::Restart => { core.reset(); attempt += 1; f = 0; continue; }
                Prep::Input(b) => frame(core, b),
            }
            f += 1;
        }
    }
    // 1. Walk left a little (stay in the Landing Site), then teleport to Link's House.
    for _ in 0..300 { frame(&mut sm, joypad::LEFT); let _ = s.watch("sm", &mut sm); }
    println!("SM before: {}", sm_where(&sm));
    s.request_teleport("alttp", "links_house").unwrap();
    let mut to = None;
    for _ in 0..120 { frame(&mut sm, 0); let (t, _) = s.watch("sm", &mut sm); if t.is_some() { to = t; break; } }
    assert_eq!(to.as_deref(), Some("alttp"), "teleport out of SM");
    s.arrive("alttp", &mut z);
    for _ in 0..300 { frame(&mut z, 0); let _ = s.watch("alttp", &mut z); }
    println!("ALttP after: mode {:#04x} room {:#06x}", z.read(0x7E0010, 1).unwrap()[0], z.read_u16(0x7E00A0).unwrap());

    // 2. Back to SM's Landing Site (SM is idle in the middle of the room).
    s.request_teleport("sm", "ship").unwrap();
    let mut to = None;
    for _ in 0..120 { frame(&mut z, 0); let (t, _) = s.watch("alttp", &mut z); if t.is_some() { to = t; break; } }
    assert_eq!(to.as_deref(), Some("sm"), "teleport out of ALttP");
    s.arrive("sm", &mut sm);
    for _ in 0..400 { frame(&mut sm, 0); let _ = s.watch("sm", &mut sm); }
    println!("SM after teleport in: {}", sm_where(&sm));
    assert_eq!(sm.read_u16(0x7E079B).unwrap(), 0x91F8);
    assert_eq!(sm.read(0x7E0998, 1).unwrap()[0], 0x08);

    for _ in 0..120 { frame(&mut sm, joypad::RIGHT); let _ = s.watch("sm", &mut sm); }
    println!("after RIGHT: {} 0A1C={:x?} 0A1F={:x?} 0A42={:x?} 0A44={:x?} 0A58={:x?} 0E18={:x?}", sm_where(&sm), sm.read_u16(0x7E0A1C), sm.read_u16(0x7E0A1F), sm.read_u16(0x7E0A42), sm.read_u16(0x7E0A44), sm.read_u16(0x7E0A58), sm.read_u16(0x7E0E18));
    // 3. Within SM: go through the left door (leads wherever the seed says), teleport back.
    let mut f = 0;
    loop {
        frame(&mut sm, if f % 16 < 2 { joypad::LEFT | joypad::X } else { joypad::LEFT });
        f += 1;
        let (t, _) = s.watch("sm", &mut sm);
        if let Some(t) = t { s.arrive(&t, if t == "sm" { &mut sm } else { &mut z }); println!("door led to {t}"); return; }
        if f > 200 && sm.read_u16(0x7E079B).unwrap() != 0x91F8 && sm.read(0x7E0998, 1).unwrap()[0] == 0x08 { break; }
        if f % 300 == 0 { println!("  {f}: {}", sm_where(&sm)); }
        assert!(f < 3000);
    }
    for _ in 0..60 { frame(&mut sm, 0); let _ = s.watch("sm", &mut sm); }
    println!("SM elsewhere: {}", sm_where(&sm));
    s.request_teleport("sm", "ship").unwrap();
    for _ in 0..400 { frame(&mut sm, 0); let _ = s.watch("sm", &mut sm); }
    println!("SM after teleport within: {}", sm_where(&sm));
    assert_eq!(sm.read_u16(0x7E079B).unwrap(), 0x91F8);
    println!("OK");
}
