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

use std::collections::HashSet;
use std::path::PathBuf;

fn manifests() -> Vec<modules::Manifest> {
    modules::discover(&crate::runs::modules_dir()).expect("modules load")
}

fn read(path: &PathBuf) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

const SEEDS: u64 = 3;

#[test]
fn every_module_names_code_this_app_has() {
    for m in manifests() {
        assert!(session::ADAPTERS.contains(&m.code.adapter.as_str()), "{}: no adapter {:?}", m.id, m.code.adapter);
        assert!(crate::runs::BUILDERS.contains(&m.code.builder.as_str()), "{}: no builder {:?}", m.id, m.code.builder);
        if let modules::Runs::External { runner, .. } = &m.runs {
            assert!(crate::runs::RUNNERS.contains(&runner.as_str()), "{}: no runner {runner:?}", m.id);
        }
        for p in &m.presets {
            assert!(m.dir.join(&p.id).join("logic.json").is_file(), "{}: preset {} has no logic.json", m.id, p.id);
        }
    }
}

#[test]
fn every_preset_generates_on_its_own() {
    for m in manifests() {
        for p in &m.presets {
            let dir = m.dir.join(&p.id);
            let what = format!("{} / {}", m.id, p.id);
            let text = read(&dir.join("logic.json")).unwrap();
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
            let Some(doors_text) = read(&dir.join("doors.json")) else { continue };
            let logic_text = read(&dir.join("logic.json")).unwrap();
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
            let dir = m.dir.join(&m.presets[0].id);
            (m.id.clone(), read(&dir.join("logic.json")).unwrap(), read(&dir.join("doors.json")))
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
