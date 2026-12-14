//! Build a FRLG ROM from a (multi-game) spoiler, for testing outside the app.
//!
//!   gen3-rom <preset dir> <base rom> <spoiler.json> <out.gba> [game id] [trainer level %] [exp %]
//!
//! Slots are the spoiler's games in order; slot names are the game ids. Level
//! scaling is on when the spoiler has a level order for the game.

use std::path::Path;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.len() < 4 {
        eprintln!("usage: gen3-rom <preset dir> <base rom> <spoiler.json> <out.gba> [game id]");
        std::process::exit(2);
    }
    let preset = romgen::gen3::Preset::load(Path::new(&a[0])).unwrap_or_else(|e| panic!("{e}"));
    let base = std::fs::read(&a[1]).expect("read base rom");
    let spoiler: generator::Spoiler = serde_json::from_str(&std::fs::read_to_string(&a[2]).expect("read spoiler")).unwrap();
    let game = a.get(4).cloned().unwrap_or_else(|| "frlg".into());
    let (items, slots, _) = romgen::from_spoiler(&spoiler, &game, &spoiler.games);
    let t = std::time::Instant::now();
    let levels = romgen::gen3_levels::Levels {
        order: spoiler.level_order.get(&game).cloned(),
        trainer_percent: a.get(5).map(|p| p.parse().expect("trainer level %")).unwrap_or(100),
        exp_percent: a.get(6).map(|p| p.parse().expect("exp %")).unwrap_or(100),
    };
    let rom = preset.build(&base, &items, &slots, &levels).unwrap_or_else(|e| panic!("{e}"));
    std::fs::write(&a[3], &rom).expect("write rom");
    println!("built {} ({} bytes) in {:.1} ms", a[3], rom.len(), t.elapsed().as_secs_f64() * 1e3);
}
