//! Tests against the exported FRLG logic (app/modules/pokemon_frlg/firered/logic.json).
//! The deeper check, AP itself verifying our seeds, is tools/verify_with_ap.py.

use generator::logic::Class;
use generator::state::{fixed_contents, sweep, State};
use generator::{generate, Logic, Settings};

fn load_path(rel: &str) -> Logic {
    let path = format!("{}/../../modules/{rel}", env!("CARGO_MANIFEST_DIR"));
    Logic::from_json(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn load() -> Logic {
    load_path("pokemon_frlg/firered/logic.json")
}

fn full_state(logic: &Logic) -> State {
    let mut state = State::new(logic);
    for &(item, class, n) in &logic.pool {
        for _ in 0..n {
            state.collect(logic, item, class == Class::Progression);
        }
    }
    for &i in logic.precollected.iter().chain(&logic.prefill) {
        state.collect(logic, i, logic.is_progression(i));
    }
    state
}

#[test]
fn alttp_everything_reachable_and_generates() {
    let logic = load_path("alttp/open/logic.json");
    let mut state = full_state(&logic);
    let contents = fixed_contents(&logic);
    let mut collected = vec![false; logic.locations.len()];
    sweep(&logic, &mut state, &contents, &mut collected);
    assert!(state.eval(&logic.completion));
    for seed in 1..=5 {
        let out = generate(&logic, &Settings { seed, ..Default::default() }).unwrap();
        assert_eq!(out.spoiler.placements.len(), 259);
        // Prizes only on prize spots, dungeon items in their dungeon.
        for p in &out.spoiler.placements {
            let i = logic.item(&p.item).unwrap();
            let l = logic.location_in(0, &p.location).unwrap();
            assert!(logic.can_place(i, l), "seed {seed}: {} at {}", p.item, p.location);
        }
    }
}

#[test]
fn everything_reachable_with_full_pool() {
    let logic = load();
    let mut state = full_state(&logic);
    let contents = fixed_contents(&logic);
    let mut collected = vec![false; logic.locations.len()];
    sweep(&logic, &mut state, &contents, &mut collected);
    assert!(state.regions.iter().all(|&r| r), "some regions unreachable");
    let _ = &logic.games;
    assert!(state.eval(&logic.completion));
    let unreachable: Vec<_> = (0..logic.locations.len())
        .filter(|&i| !logic.locations[i].is_event() && !state.can_reach_location(&logic, i))
        .map(|i| logic.locations[i].name.clone())
        .collect();
    assert!(unreachable.is_empty(), "{unreachable:?}");
}

#[test]
fn nothing_much_reachable_with_no_items() {
    // Matches tools/check_logic.py: 4 item locations and 27 regions at the start
    // (26 + one level-scaling region; logic.json is exported with level scaling on).
    let logic = load();
    let mut state = State::new(&logic);
    for &i in &logic.precollected {
        state.collect(&logic, i, logic.is_progression(i));
    }
    state.set_flag(&logic, "entrances_randomized", false);
    let contents = fixed_contents(&logic);
    let mut collected = vec![false; logic.locations.len()];
    sweep(&logic, &mut state, &contents, &mut collected);
    let regions = state.regions.iter().filter(|&&r| r).count() - 1; // minus the root region
    let locs = (0..logic.locations.len())
        .filter(|&i| !logic.locations[i].is_event() && state.can_reach_location(&logic, i))
        .count();
    assert_eq!((locs, regions), (4, 27));
}

#[test]
fn level_order_covers_every_scaling_location() {
    let logic = load();
    let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../modules/pokemon_frlg/firered/scaling.json")).unwrap();
    let game = logic.games[0].id.clone();
    let req = generator::ScalingRequest::from_json(&game, &text).unwrap();
    let n = req.locations.len();
    let out = generate(&logic, &Settings { seed: 3, scaling: vec![req], ..Default::default() }).unwrap();
    let order = &out.spoiler.level_order[&game];
    assert_eq!(order.iter().map(Vec::len).sum::<usize>(), n);
    assert!(order.len() > 3, "should take several spheres");
}

#[test]
fn seeds_generate_and_are_deterministic() {
    let logic = load();
    for seed in 1..=10 {
        let a = generate(&logic, &Settings { seed, ..Default::default() }).unwrap();
        let b = generate(&logic, &Settings { seed, ..Default::default() }).unwrap();
        assert_eq!(a.spoiler.placements, b.spoiler.placements, "seed {seed} not deterministic");
        assert_eq!(a.spoiler.placements.len(), 239);
    }
    let x = generate(&logic, &Settings { seed: 1, ..Default::default() }).unwrap();
    let y = generate(&logic, &Settings { seed: 2, ..Default::default() }).unwrap();
    assert_ne!(x.spoiler.placements, y.spoiler.placements);
}


#[test]
fn two_games_mix_items() {
    let frlg = std::fs::read_to_string(format!("{}/../../modules/pokemon_frlg/firered/logic.json", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let alttp = std::fs::read_to_string(format!("{}/../../modules/alttp/open/logic.json", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let logic = Logic::from_games(&[("frlg", &frlg), ("alttp", &alttp)]).unwrap();
    for seed in 1..=5 {
        let out = generate(&logic, &Settings { seed, ..Default::default() }).unwrap();
        assert_eq!(out.spoiler.placements.len(), 239 + 259);
        let cross = out.spoiler.placements.iter().filter(|p| p.game != p.item_game).count();
        assert!(cross > 50, "seed {seed}: only {cross} cross-game placements");
        for p in &out.spoiler.placements {
            let g = logic.game_index(&p.item_game).unwrap();
            let i = logic.item_in(g, &p.item).unwrap();
            let l = logic.location_in(logic.game_index(&p.game).unwrap(), &p.location).unwrap();
            assert!(logic.can_place(i, l), "{}:{} at {}:{}", p.item_game, p.item, p.game, p.location);
        }
    }
}

#[test]
fn doors_shuffle_across_games() {
    let dir = env!("CARGO_MANIFEST_DIR");
    let read = |p: &str| std::fs::read_to_string(format!("{dir}/../../modules/{p}")).unwrap();
    let (frlg, alttp) = (read("pokemon_frlg/firered/logic.json"), read("alttp/open/logic.json"));
    let logic = Logic::from_games(&[("frlg", &frlg), ("alttp", &alttp)]).unwrap();
    let mut doors = generator::Doors::default();
    doors.add(0, &read("pokemon_frlg/firered/doors.json")).unwrap();
    doors.add(1, &read("alttp/open/doors.json")).unwrap();
    let n = doors.doors.len();
    for (seed, start) in [(1u64, 0u16), (2, 1), (3, 0), (4, 1)] {
        let out = generator::generate_with_doors(&logic, &doors, start, &Settings { seed, ..Default::default() }).unwrap();
        let s = &out.spoiler;
        assert_eq!(s.doors.len(), n);
        assert_eq!(s.start_game.as_deref(), Some(["frlg", "alttp"][start as usize]));
        // A coupled shuffle: every door is entered from exactly one other door, same type.
        let mut targets: Vec<(String, String)> = s.doors.iter().map(|d| (d.to_game.clone(), d.to.clone())).collect();
        targets.sort();
        targets.dedup();
        assert_eq!(targets.len(), n);
        let kind = |g: &str, name: &str| doors.doors.iter().find(|d| logic.games[d.game as usize].id == g && d.name == name).unwrap().kind.clone();
        for d in &s.doors {
            assert_eq!(kind(&d.from_game, &d.from), kind(&d.to_game, &d.to));
        }
        let cross = s.doors.iter().filter(|d| d.from_game != d.to_game).count();
        assert!(cross > 20, "seed {seed}: only {cross} cross-game doors");
    }
}
