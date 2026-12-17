//! What's in logic right now, for the run map: with every item the player has
//! found so far (in any game), which locations can be reached, and which doors
//! can be gone through. Same logic as the generator used for the run, with the
//! run's door layout.
//!
//! "Has" = every item at a location the player has checked (that's every item
//! they've got: each goes to its game as soon as it's found) plus start items.
//!
//! Building the logic takes a moment (parsing every game's logic.json), so it's
//! kept per run; the reachability is redone when the run's event log grows.

use generator::state::{fixed_contents, locations_in_logic, sweep, State};
use generator::{Doors, Logic, Spoiler};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

pub struct Game {
    pub id: String,
    pub dir: PathBuf,
    /// The run's "round trip" option (door runs; item runs always have it).
    pub round_trip: bool,
    /// The run's options and seed: a Studio game's logic is made from them.
    pub options: serde_json::Value,
    pub seed: u64,
}

/// A game's logic.json and doors.json texts for the run (see `Manifest::logic_files`).
fn files(g: &Game) -> Result<(String, Option<String>), String> {
    let m = g.dir.parent().map(modules::Manifest::load).ok_or("preset folder has no module")??;
    m.logic_files(&g.dir, &g.options, g.seed)
}

/// Where each item location stands.
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LocStatus {
    Checked,
    /// Not checked, reachable with what you have.
    Logic,
    /// Not checked, not reachable yet.
    Locked,
}

pub struct Status {
    /// (game, location) -> status, for every item location of the run.
    pub locations: HashMap<(String, String), LocStatus>,
    /// (game, exit name) -> can it be used now (region reached and rule met).
    pub exits: HashMap<(String, String), bool>,
}

struct Built {
    logic: Logic,
    spoiler: Spoiler,
    flags: Vec<(String, bool)>,
}

struct Cached {
    run_dir: PathBuf,
    built: Arc<Built>,
    events_len: u64,
    status: Arc<Status>,
}

static CACHE: Mutex<Option<Cached>> = Mutex::new(None);

fn build(run_dir: &Path, games: &[Game]) -> Result<Built, String> {
    let spoiler: Spoiler = serde_json::from_str(
        &std::fs::read_to_string(run_dir.join("spoiler.json")).map_err(|e| format!("spoiler.json: {e}"))?,
    )
    .map_err(|e| format!("spoiler.json: {e}"))?;
    let files: Vec<(String, Option<String>)> = games.iter().map(files).collect::<Result<_, String>>()?;
    let texts: Vec<(String, String)> = games.iter().zip(&files).map(|(g, f)| (g.id.clone(), f.0.clone())).collect();
    let pairs: Vec<(&str, &str)> = texts.iter().map(|(g, t)| (g.as_str(), t.as_str())).collect();
    let mut logic = Logic::from_games(&pairs)?;
    let doors_on = !spoiler.doors.is_empty();
    if doors_on {
        for (gi, g) in games.iter().enumerate() {
            if !g.round_trip {
                logic.games[gi].round_trip = false;
            }
        }
        // The run's door layout, as the generator made it.
        let mut doors = Doors::default();
        let all = generator::DoorOptions {
            overworld: true,
            warp_songs: Some(generator::Scope::All),
            owls: Some(generator::Scope::All),
        };
        for (gi, g) in games.iter().enumerate() {
            let text = files[gi].1.as_ref().ok_or_else(|| format!("{} has no door data", g.id))?;
            doors.add_with(gi as u16, text, &all)?;
        }
        // Only what this run shuffled (its options; runs from before a kind existed).
        let id = |g: u16| games[g as usize].id.as_str();
        let pooled: std::collections::HashSet<(&str, &str)> = spoiler.doors.iter().map(|l| (l.from_game.as_str(), l.from.as_str())).collect();
        let oneway: std::collections::HashSet<(&str, &str)> = spoiler.oneways.iter().map(|l| (l.from_game.as_str(), l.from.as_str())).collect();
        doors.retain(|d| pooled.contains(&(id(d.game), d.name.as_str())), |o| oneway.contains(&(id(o.game), o.name.as_str())));
        // Free doors (Studio games) the layout used the other way round.
        let doors = doors.flipped(&doors.flips_from(&logic, &spoiler.flipped_doors));
        let index: HashMap<(&str, &str), usize> = doors
            .doors
            .iter()
            .enumerate()
            .map(|(i, d)| ((games[d.game as usize].id.as_str(), d.name.as_str()), i))
            .collect();
        let mut pairing = vec![usize::MAX; doors.doors.len()];
        for l in &spoiler.doors {
            let (Some(&a), Some(&b)) = (index.get(&(l.from_game.as_str(), l.from.as_str())), index.get(&(l.to_game.as_str(), l.to.as_str())))
            else {
                return Err(format!("door {} isn't in this preset's doors.json", l.from));
            };
            pairing[a] = b;
        }
        if pairing.contains(&usize::MAX) {
            return Err("the run's door layout doesn't match the presets' doors".into());
        }
        let start = spoiler
            .start_game
            .as_deref()
            .and_then(|s| games.iter().position(|g| g.id == s))
            .unwrap_or(0) as u16;
        logic = doors.apply(&logic, &pairing, start)?;
        let targets = doors
            .oneways
            .iter()
            .map(|o| {
                let l = spoiler.oneways.iter().find(|l| l.from_game == id(o.game) && l.from == o.name).ok_or("one-way missing")?;
                let &d = index.get(&(l.to_game.as_str(), l.to.as_str())).ok_or_else(|| format!("one-way target {} isn't in the doors", l.to))?;
                Ok((d, l.side == "outside"))
            })
            .collect::<Result<Vec<_>, String>>()?;
        doors.apply_oneways(&mut logic, &targets)?;
    }
    Ok(Built { logic, spoiler, flags: vec![("entrances_randomized".into(), doors_on)] })
}

fn evaluate(b: &Built, run_dir: &Path) -> Status {
    let logic = &b.logic;
    let mut state = State::new(logic);
    for &i in &logic.precollected {
        state.collect(logic, i, logic.is_progression(i));
    }
    for (name, on) in &b.flags {
        state.set_flag(logic, name, *on);
    }

    // What's been checked, and the items found there.
    let placed: HashMap<(&str, &str), &generator::Placement> =
        b.spoiler.placements.iter().map(|p| ((p.game.as_str(), p.location.as_str()), p)).collect();
    let mut checked: HashSet<(String, String)> = HashSet::new();
    let text = std::fs::read_to_string(run_dir.join("events.jsonl")).unwrap_or_default();
    for line in text.lines() {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else { continue };
        if v["event"] != "check" {
            continue;
        }
        let (g, l) = (v["game"].as_str().unwrap_or_default(), v["location"].as_str().unwrap_or_default());
        if !checked.insert((g.to_string(), l.to_string())) {
            continue;
        }
        if let Some(p) = placed.get(&(g, l)) {
            if let Some(item) = logic.game_index(&p.item_game).and_then(|gi| logic.item_in(gi, &p.item)) {
                state.collect(logic, item, p.progression);
            }
        }
    }
    // Events only: a location's own item (a vanilla one the preset keeps, like Saria's
    // ocarina) counts once it's checked (above), not because it could be reached.
    let mut contents = fixed_contents(logic);
    for (c, l) in contents.iter_mut().zip(&logic.locations) {
        if l.ap_id.is_some() {
            *c = None;
        }
    }
    let mut collected = vec![false; logic.locations.len()];
    sweep(logic, &mut state, &contents, &mut collected);

    // Round trips: somewhere you can't get back from yet still counts if what's there
    // (an event) gets you back, as the generator counts it.
    let in_logic = locations_in_logic(logic, &state, &contents, &collected);
    let mut locations = HashMap::new();
    for p in &b.spoiler.placements {
        let key = (p.game.clone(), p.location.clone());
        let st = if checked.contains(&key) {
            LocStatus::Checked
        } else {
            match logic.game_index(&p.game).and_then(|gi| logic.location_in(gi, &p.location)) {
                Some(i) if in_logic[i] => LocStatus::Logic,
                _ => LocStatus::Locked,
            }
        };
        locations.insert(key, st);
    }
    let mut exits = HashMap::new();
    for (ri, r) in logic.regions.iter().enumerate() {
        let game = &logic.games[r.game as usize].id;
        let reached = state.regions[ri];
        for e in &r.exits {
            let open = reached && state.eval(&e.rule);
            // A door run keeps a copy of every other game's regions per age you can arrive
            // at (OoT's), with the same exit names: open if any copy can go through.
            *exits.entry((game.clone(), e.name.clone())).or_insert(false) |= open;
            // Games split by age (OoT) have each exit twice, "... [child]" and "... [adult]";
            // the map asks by the plain name: open if either age can go through.
            if let Some(plain) = e.name.strip_suffix(" [child]").or_else(|| e.name.strip_suffix(" [adult]")) {
                let k = (game.clone(), plain.to_string());
                let was = exits.get(&k).copied().unwrap_or(false);
                exits.insert(k, was || open);
            }
        }
    }
    Status { locations, exits }
}

/// The run's logic status now (cached until the event log changes).
pub fn status(run_dir: &Path, games: &[Game]) -> Result<Arc<Status>, String> {
    let events_len = std::fs::metadata(run_dir.join("events.jsonl")).map(|m| m.len()).unwrap_or(0);
    let mut cache = CACHE.lock().unwrap();
    if let Some(c) = cache.as_ref() {
        if c.run_dir == run_dir && c.events_len == events_len {
            return Ok(c.status.clone());
        }
    }
    let built = match cache.as_ref() {
        Some(c) if c.run_dir == run_dir => c.built.clone(),
        _ => Arc::new(build(run_dir, games)?),
    };
    let status = Arc::new(evaluate(&built, run_dir));
    *cache = Some(Cached { run_dir: run_dir.to_path_buf(), built, events_len, status: status.clone() });
    Ok(status)
}

#[cfg(test)]
mod tests {
    /// Needs a door run folder (ERRANDO_TEST_RUN); skipped otherwise.
    #[test]
    fn status_of_a_run() {
        let Some(run) = std::env::var_os("ERRANDO_TEST_RUN") else { return };
        let info: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(std::path::Path::new(&run).join("run.json")).unwrap()).unwrap();
        let games: Vec<super::Game> = info["games"]
            .as_array()
            .unwrap()
            .iter()
            .map(|g| {
                let def = crate::games::find(g["id"].as_str().unwrap()).unwrap();
                let round_trip = g["options"]["round_trip"].as_bool() != Some(false);
                super::Game {
                    id: def.id.into(),
                    dir: def.manifest.preset_dir(g["preset"].as_str().unwrap()).unwrap(),
                    round_trip,
                    options: g["options"].clone(),
                    seed: info["seed"].as_u64().unwrap_or(0),
                }
            })
            .collect();
        let t = std::time::Instant::now();
        let s = super::status(std::path::Path::new(&run), &games).unwrap();
        let first = t.elapsed();
        let t = std::time::Instant::now();
        let _ = super::status(std::path::Path::new(&run), &games).unwrap();
        let n = |st| s.locations.values().filter(|&&x| x == st).count();
        println!(
            "logic {} locked {} checked {}; exits open {}/{}; first {:?}, cached {:?}",
            n(super::LocStatus::Logic), n(super::LocStatus::Locked), n(super::LocStatus::Checked),
            s.exits.values().filter(|&&o| o).count(), s.exits.len(), first, t.elapsed()
        );
        if let Ok(f) = std::env::var("ERRANDO_TEST_EXITS") {
            let mut v: Vec<_> = s.exits.iter().filter(|((_, e), _)| e.contains(f.as_str())).collect();
            v.sort();
            for ((g, e), o) in v {
                println!("  {g} {e}: {o}");
            }
            let mut l: Vec<_> = s.locations.iter().filter(|((_, n), _)| n.contains(f.as_str())).collect();
            l.sort_by(|a, b| a.0.cmp(b.0));
            for ((g, n), st) in l {
                println!("  {g} {n}: {st:?}");
            }
        }
        assert!(n(super::LocStatus::Logic) > 0);
    }
}
