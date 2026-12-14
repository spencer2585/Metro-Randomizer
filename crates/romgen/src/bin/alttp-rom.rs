//! Build an ALttP ROM from a (multi-game) spoiler, for testing outside the app.
//!
//!   alttp-rom <preset dir> <JP v1.0 rom> <spoiler.json> <out.sfc> [game id]
//!
//! Slots are the spoiler's games in order; slot names are the game ids.

use std::path::Path;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.len() < 4 {
        eprintln!("usage: alttp-rom <preset dir> <JP v1.0 rom> <spoiler.json> <out.sfc> [game id]");
        std::process::exit(2);
    }
    let preset = romgen::alttp::Preset::load(Path::new(&a[0])).unwrap_or_else(|e| panic!("{e}"));
    let base = std::fs::read(&a[1]).expect("read base rom");
    let spoiler: generator::Spoiler = serde_json::from_str(&std::fs::read_to_string(&a[2]).expect("read spoiler")).unwrap();
    let game = a.get(4).cloned().unwrap_or_else(|| "alttp".into());
    let (items, slots, elsewhere) = romgen::from_spoiler(&spoiler, &game, &spoiler.games);
    let t = std::time::Instant::now();
    let rom = preset.build(&base, &items, &slots, &elsewhere).unwrap_or_else(|e| panic!("{e}"));
    std::fs::write(&a[3], &rom).expect("write rom");
    println!("built {} ({} bytes) in {:.1} ms", a[3], rom.len(), t.elapsed().as_secs_f64() * 1e3);
}
