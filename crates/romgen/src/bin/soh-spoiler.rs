//! Write a Ship of Harkinian spoiler file from a (multi-game) spoiler, for testing
//! outside the app.
//!
//!   soh-spoiler <preset dir> <spoiler.json> <out.json> [game id]
//!
//! Put the output in SoH's Randomizer folder, pick it under Randomizer > "Spoiler file"
//! (or set gGeneral.SpoilerLog), then start a new randomizer save.

use std::path::Path;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.len() < 3 {
        eprintln!("usage: soh-spoiler <preset dir> <spoiler.json> <out.json> [game id]");
        std::process::exit(2);
    }
    let preset = romgen::soh::Preset::load(Path::new(&a[0])).unwrap_or_else(|e| panic!("{e}"));
    let spoiler: generator::Spoiler = serde_json::from_str(&std::fs::read_to_string(&a[1]).expect("read spoiler")).unwrap();
    let game = a.get(3).cloned().unwrap_or_else(|| "soh".into());
    let (items, slots, _) = romgen::from_spoiler(&spoiler, &game, &spoiler.games);
    let bytes = preset.build(&items, &slots, spoiler.seed, None).unwrap_or_else(|e| panic!("{e}"));
    std::fs::write(&a[2], &bytes).expect("write");
    let foreign = items.iter().filter(|i| i.owner != slots.me).count();
    println!("wrote {} ({} locations of ours, {} other games' items)", a[2], items.len(), foreign);
}
