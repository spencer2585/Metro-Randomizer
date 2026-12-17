//! The module check: every game module, every preset, checked the same way.
//! A new game is checked just by having its folder in modules/ (`cargo test`).
//!
//! What it checks (nothing here needs the player's ROMs):
//! - game.json loads and names code this app has (adapter, builder, runner)
//! - each preset's logic loads and generates beatable seeds on its own
//! - doors.json: the vanilla layout is beatable, shuffled door seeds generate,
//!   every location has a room (or is listed as unplaced)
//! - tracker.json: its rooms exist, its pins' locations and maps are real
//! - all games together, items and doors mixed
//! - a game made in Metro Studio (crates/studio/tests/tiny) with the others
//!
//! A Studio game's logic and doors are made from its Studio folder with its default
//! options (`Manifest::logic_files`); it has no room data of its own yet.

use std::collections::HashSet;
use std::path::PathBuf;

fn manifests() -> Vec<modules::Manifest> {
    modules::discover(&crate::runs::modules_dir()).expect("modules load")
}

fn read(path: &PathBuf) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

const SEEDS: u64 = 3;

/// A preset's logic and doors texts, with the module's default options.
fn files(m: &modules::Manifest, dir: &std::path::Path) -> (String, Option<String>) {
    let opts = m.resolve_options(&serde_json::Value::Null, 1).0;
    m.logic_files(dir, &opts, 1).unwrap_or_else(|e| panic!("{}: {e}", m.id))
}

#[test]
fn every_module_names_code_this_app_has() {
    for m in manifests() {
        assert!(session::ADAPTERS.contains(&m.code.adapter.as_str()), "{}: no adapter {:?}", m.id, m.code.adapter);
        assert!(crate::runs::BUILDERS.contains(&m.code.builder.as_str()), "{}: no builder {:?}", m.id, m.code.builder);
        if let modules::Runs::External { runner, .. } = &m.runs {
            assert!(crate::runs::RUNNERS.contains(&runner.as_str()), "{}: no runner {runner:?}", m.id);
        }
        for p in &m.presets {
            if m.studio.is_none() {
                assert!(m.dir.join(&p.id).join("logic.json").is_file(), "{}: preset {} has no logic.json", m.id, p.id);
            }
        }
    }
}

#[test]
fn every_preset_generates_on_its_own() {
    for m in manifests() {
        for p in &m.presets {
            let dir = m.dir.join(&p.id);
            let what = format!("{} / {}", m.id, p.id);
            let text = files(&m, &dir).0;
            let logic = generator::Logic::from_games(&[(m.id.as_str(), text.as_str())]).unwrap_or_else(|e| panic!("{what}: {e}"));
            for seed in 1..=SEEDS {
                let settings = generator::Settings { seed, ..Default::default() };
                generator::generate(&logic, &settings).unwrap_or_else(|e| panic!("{what}, seed {seed}: {e}"));
            }
        }
    }
}

#[test]
fn every_presets_doors_and_rooms_fit_its_logic() {
    for m in manifests() {
        for p in &m.presets {
            let dir = m.dir.join(&p.id);
            let what = format!("{} / {}", m.id, p.id);
            let (logic_text, doors_text) = files(&m, &dir);
            let Some(doors_text) = doors_text else { continue };
            let logic = generator::Logic::from_games(&[(m.id.as_str(), logic_text.as_str())]).unwrap();
            let mut doors = generator::Doors::default();
            doors.add(0, &doors_text).unwrap_or_else(|e| panic!("{what}: {e}"));

            // Vanilla layout: beatable.
            let identity: Vec<usize> = (0..doors.doors.len()).collect();
            let vanilla = doors.apply(&logic, &identity, 0).unwrap_or_else(|e| panic!("{what}: vanilla doors: {e}"));
            let settings = generator::Settings { seed: 1, ..Default::default() };
            generator::fill::beatable_with_everything(&vanilla, &settings).unwrap_or_else(|e| panic!("{what}: vanilla doors: {e}"));

            // Shuffled doors: seeds generate.
            for seed in 1..=SEEDS {
                let settings = generator::Settings { seed, ..Default::default() };
                generator::generate_with_doors(&logic, &doors, 0, &settings).unwrap_or_else(|e| panic!("{what}, door seed {seed}: {e}"));
            }
            if m.studio.is_some() {
                continue; // no room data yet (Studio's maps will be the rooms)
            }

            // Rooms: every location has one.
            let file: serde_json::Value = serde_json::from_str(&doors_text).unwrap();
            let places = &file["places"];
            let room_of = places["locations"].as_object().cloned().unwrap_or_default();
            let unplaced: HashSet<&str> = places["unplaced"].as_array().into_iter().flatten().filter_map(|v| v.as_str()).collect();
            let names: HashSet<&str> = logic.locations.iter().map(|l| l.name.as_str()).collect();
            for l in logic.locations.iter().filter(|l| l.ap_id.is_some()) {
                assert!(
                    room_of.contains_key(&l.name) || unplaced.contains(l.name.as_str()),
                    "{what}: {} has no room (doors.json places.locations, or places.unplaced)",
                    l.name
                );
            }
            for n in room_of.keys() {
                assert!(names.contains(n.as_str()), "{what}: places.locations has {n}, which isn't in the logic");
            }

            // The rooms there are: door sides, location rooms, areas (ALttP).
            let mut rooms: HashSet<String> = room_of.values().filter_map(|v| v.as_str().map(String::from)).collect();
            for d in file["doors"].as_array().unwrap() {
                for k in ["outside_place", "inside_place"] {
                    if let Some(r) = d[k].as_str() {
                        rooms.insert(r.into());
                    }
                }
            }
            if let Some(a) = places["areas"].as_object() {
                rooms.extend(a.values().filter_map(|v| v.as_str().map(String::from)));
            }

            // Spawn rooms (teleports): rooms the game reports being in.
            let mut reported = rooms.clone();
            for k in ["maps", "rooms", "entrances", "scenes"] {
                if let Some(a) = places[k].as_object() {
                    reported.extend(a.values().filter_map(|v| v.as_str().map(String::from)));
                }
            }
            for sp in &m.spawns {
                assert!(reported.contains(&sp.place), "{what}: spawn {} is in {:?}, which isn't a room", sp.id, sp.place);
            }

            // Tracker maps.
            let Some(tracker_text) = read(&dir.join("tracker.json")) else { continue };
            let t: serde_json::Value = serde_json::from_str(&tracker_text).unwrap();
            let maps = t["maps"].as_object().unwrap();
            for r in t["rooms"].as_object().unwrap().keys() {
                assert!(rooms.contains(r), "{what}: tracker.json has a room {r:?} that no door or location is in");
            }
            for pin in t["pins"].as_array().unwrap() {
                let map = pin["map"].as_str().unwrap();
                assert!(maps.contains_key(map), "{what}: pin on map {map:?}, which tracker.json doesn't list");
                for l in pin["locations"].as_array().unwrap() {
                    let l = l.as_str().unwrap();
                    assert!(names.contains(l), "{what}: pin for {l:?}, which isn't in the logic");
                }
            }
        }
    }
}

#[test]
fn all_games_together() {
    // Each game's first preset, mixed, with and without doors.
    let ms = manifests();
    let texts: Vec<(String, String, Option<String>)> = ms
        .iter()
        .map(|m| {
            let (logic, doors) = files(m, &m.dir.join(&m.presets[0].id));
            (m.id.clone(), logic, doors)
        })
        .collect();
    let pairs: Vec<(&str, &str)> = texts.iter().map(|(id, l, _)| (id.as_str(), l.as_str())).collect();
    let logic = generator::Logic::from_games(&pairs).unwrap();
    let settings = generator::Settings { seed: 7, ..Default::default() };
    generator::generate(&logic, &settings).unwrap_or_else(|e| panic!("all games: {e}"));
    if texts.iter().all(|t| t.2.is_some()) {
        let mut doors = generator::Doors::default();
        for (i, t) in texts.iter().enumerate() {
            doors.add(i as u16, t.2.as_ref().unwrap()).unwrap();
        }
        generator::generate_with_doors(&logic, &doors, 0, &settings).unwrap_or_else(|e| panic!("all games, doors: {e}"));
    }
}

/// A Studio game as a module (crates/studio/tests/tiny), on its own and mixed with
/// ALttP: options from its settings, logic and doors made from its folder, item and
/// door runs (its doors are free: either way round).
#[test]
fn a_studio_game_plays_with_others() {
    let tiny = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../crates/studio/tests/tiny").canonicalize().unwrap();
    let dir = std::env::temp_dir().join(format!("metro-studio-module-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("default")).unwrap();
    let game = serde_json::json!({
        "format": 1, "id": "tiny", "name": "Tiny", "data_version": 1, "colors": ["#000000", "#ffffff"],
        "runs": { "kind": "core", "platform": "test", "core": "none" }, "rom": { "exts": ["bin"] },
        "code": { "adapter": "", "builder": "" },
        "presets": [{ "id": "default", "name": "Default", "slot_name": "Tiny" }],
        "studio": tiny.to_string_lossy(),
    });
    std::fs::write(dir.join("game.json"), game.to_string()).unwrap();
    let m = modules::Manifest::load(&dir).unwrap();
    assert!(m.options.iter().any(|o| o.id == "hard"), "the Studio setting is an option");

    let preset = dir.join("default");
    for hard in [false, true] {
        let opts = m.resolve_options(&serde_json::json!({ "hard": hard }), 3).0;
        let (logic_text, doors_text) = m.logic_files(&preset, &opts, 3).unwrap();
        let alttp = manifests().into_iter().find(|x| x.id == "alttp").unwrap();
        let (alttp_logic, alttp_doors) = files(&alttp, &alttp.dir.join(&alttp.presets[0].id));
        let logic = generator::Logic::from_games(&[("tiny", logic_text.as_str()), ("alttp", alttp_logic.as_str())]).unwrap();
        assert_eq!(logic.items.iter().any(|i| i.name == "lamp" && logic.pool.iter().any(|p| p.0 as usize == logic.items.iter().position(|x| x.name == "lamp").unwrap() && p.2 > 0)), hard);
        let settings = generator::Settings { seed: 5, ..Default::default() };
        generator::generate(&logic, &settings).unwrap_or_else(|e| panic!("tiny + alttp: {e}"));
        let mut doors = generator::Doors::default();
        doors.add(0, doors_text.as_ref().unwrap()).unwrap();
        doors.add(1, alttp_doors.as_ref().unwrap()).unwrap();
        assert_eq!(doors.doors.iter().filter(|d| d.free).count(), 2);
        let mut flipped = 0;
        for seed in 1..=4 {
            for start in [0u16, 1] {
                let settings = generator::Settings { seed, ..Default::default() };
                let out = generator::generate_with_doors(&logic, &doors, start, &settings)
                    .unwrap_or_else(|e| panic!("tiny + alttp doors, seed {seed}, start {start}: {e}"));
                flipped += out.spoiler.flipped_doors.len();
                assert!(out.spoiler.flipped_doors.iter().all(|f| f.game == "tiny"));
            }
        }
        assert!(flipped > 0, "free doors get flipped sometimes");
    }
    let _ = std::fs::remove_dir_all(&dir);
}
