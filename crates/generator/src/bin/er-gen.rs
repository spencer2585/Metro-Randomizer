//! Command-line generator, for testing outside the app.
//!
//!   er-gen <seed> <spoiler.json|-> [--doors <start game id>] <game id>=<logic.json> [...]
//!
//! --doors shuffles every game's doors (doors.json next to each logic.json) and
//! starts the run in the given game. Env ER_OVERWORLD=0 keeps OoT's overworld vanilla;
//! ER_WARP_SONGS / ER_OWLS = game|all shuffle those one-ways.
//!
//! e.g. er-gen 42 out.json frlg=modules/pokemon_frlg/firered/logic.json alttp=modules/alttp/open/logic.json

use std::time::Instant;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() < 3 {
        eprintln!("usage: er-gen <seed> <spoiler.json|-> [--scale] [--no-round-trip] [--doors <start game>] <game>=<logic.json> ...");
        eprintln!("  --scale: level scaling for every game whose preset has a scaling.json");
        std::process::exit(2);
    }
    let seed: u64 = args[0].parse().expect("seed");
    let mut rest = &args[2..];
    let mut door_start: Option<String> = None;
    let mut scale = false;
    if rest.first().map(String::as_str) == Some("--scale") {
        scale = true;
        rest = &rest[1..];
    }
    let mut round_trip = true;
    if rest.first().map(String::as_str) == Some("--no-round-trip") {
        round_trip = false;
        rest = &rest[1..];
    }
    if rest.first().map(String::as_str) == Some("--doors") {
        door_start = Some(rest[1].clone());
        rest = &rest[2..];
    }
    let texts: Vec<(String, String)> = rest
        .iter()
        .map(|a| {
            let (g, p) = a.split_once('=').expect("<game>=<logic.json>");
            (g.to_string(), std::fs::read_to_string(p).expect("read logic file"))
        })
        .collect();
    let refs: Vec<(&str, &str)> = texts.iter().map(|(g, t)| (g.as_str(), t.as_str())).collect();

    let t0 = Instant::now();
    let mut logic = generator::Logic::from_games(&refs).unwrap_or_else(|e| panic!("{e}"));
    if !round_trip {
        for g in &mut logic.games {
            g.round_trip = false;
        }
    }
    let t_load = t0.elapsed();
    let t1 = Instant::now();
    let mut settings = generator::Settings { seed, ..Default::default() };
    if scale {
        for a in rest {
            let (g, p) = a.split_once('=').unwrap();
            if let Ok(text) = std::fs::read_to_string(std::path::Path::new(p).with_file_name("scaling.json")) {
                settings.scaling.push(generator::ScalingRequest::from_json(g, &text).unwrap_or_else(|e| panic!("{e}")));
            }
        }
    }
    let out = match &door_start {
        None => generator::generate(&logic, &settings),
        Some(start) => {
            let mut doors = generator::Doors::default();
            for (gi, a) in rest.iter().enumerate() {
                let p = std::path::Path::new(a.split_once('=').unwrap().1);
                let text = std::fs::read_to_string(p.with_file_name("doors.json")).expect("read doors.json");
                let scope = |v: &str| match std::env::var(v).as_deref() {
                    Ok("game") => Some(generator::Scope::Game),
                    Ok("all") => Some(generator::Scope::All),
                    _ => None,
                };
                let opts = generator::DoorOptions {
                    overworld: std::env::var("ER_OVERWORLD").as_deref() != Ok("0"),
                    warp_songs: scope("ER_WARP_SONGS"),
                    owls: scope("ER_OWLS"),
                };
                doors.add_with(gi as u16, &text, &opts).unwrap_or_else(|e| panic!("{e}"));
            }
            let start = logic.game_index(start).expect("unknown start game");
            generator::generate_with_doors(&logic, &doors, start, &settings)
        }
    }
    .unwrap_or_else(|e| panic!("{e}"));
    let t_gen = t1.elapsed();

    let s = &out.spoiler;
    println!("{} | seed {} | {} attempt(s)", s.games.join(" + "), s.seed, s.attempts);
    println!("load {:.1} ms, generate {:.1} ms", t_load.as_secs_f64() * 1e3, t_gen.as_secs_f64() * 1e3);
    let cross = s.placements.iter().filter(|p| p.game != p.item_game).count();
    if !s.doors.is_empty() {
        let cross_doors = s.doors.iter().filter(|d| d.from_game != d.to_game).count();
        println!("{} doors shuffled ({} lead into another game), start in {}", s.doors.len(), cross_doors, s.start_game.as_deref().unwrap_or("?"));
        for o in &s.oneways {
            println!("  one-way {}:{} -> {}:{} ({})", o.from_game, o.from, o.to_game, o.to, o.side);
        }
    }
    println!("{} locations filled ({} hold another game's item), {} spheres", s.placements.len(), cross, s.playthrough.len());
    for (i, sphere) in s.playthrough.iter().enumerate().take(3) {
        let items: Vec<String> = sphere.iter().take(8).map(|p| format!("{}:{} @ {}:{}", p.item_game, p.item, p.game, p.location)).collect();
        println!("  sphere {}: {}", i + 1, items.join(", "));
    }
    if args[1] != "-" {
        std::fs::write(&args[1], serde_json::to_string_pretty(s).unwrap()).expect("write spoiler");
        println!("spoiler -> {}", args[1]);
    }
}
