//! Item placement.
//!
//! Progression items go first, using an "assumed fill" (the same idea as AP's
//! fill_restrictive): to place an item, assume the player already owns every
//! progression item not placed yet, and only put it somewhere reachable under that
//! assumption. Placing items in that order guarantees each one is obtainable once
//! everything before it is.
//!
//! Order:
//!   1. prefill items (ALttP prizes and dungeon items), most restricted first,
//!   2. the pool's progression items,
//!   3. everything else, restricted items first.
//!
//! Every placement respects the location's allowed/forbidden lists and the item's
//! own location restriction (`Logic::can_place`).

use crate::logic::{Class, ItemId, Logic};
use crate::state::{fixed_contents, sweep, Placed, State};
use rand::seq::SliceRandom;
use rand::{Rng, SeedableRng};
use rand_chacha::ChaCha8Rng;
use serde::Serialize;

#[derive(Clone)]
pub struct Settings {
    pub seed: u64,
    /// Values for `Flag` rules, e.g. ("entrances_randomized", false).
    pub flags: Vec<(String, bool)>,
    pub max_attempts: u32,
    /// Games whose levels are scaled by when things can be reached (see `level_order`).
    pub scaling: Vec<ScalingRequest>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { seed: 0, flags: vec![("entrances_randomized".into(), false)], max_attempts: 30, scaling: Vec::new() }
    }
}

/// Level scaling for one game (AP's FRLG level_scaling): its scaling locations
/// (hidden events where you meet trainers / wild Pokemon), and the events that
/// only count as done once their sphere is over (battles).
#[derive(Clone, Debug, Default)]
pub struct ScalingRequest {
    pub game: String,
    pub locations: Vec<String>,
    pub battle_events: Vec<String>,
}

impl ScalingRequest {
    /// From a preset's scaling.json (tools/export_frlg_scaling.py): its "locations"
    /// (names -> details) and "battle_events".
    pub fn from_json(game: &str, text: &str) -> Result<ScalingRequest, String> {
        let v: serde_json::Value = serde_json::from_str(text).map_err(|e| format!("scaling.json: {e}"))?;
        let locations = v["locations"].as_object().ok_or("scaling.json: no locations")?.keys().cloned().collect();
        let battle_events = v["battle_events"]
            .as_array()
            .ok_or("scaling.json: no battle_events")?
            .iter()
            .filter_map(|x| x.as_str().map(String::from))
            .collect();
        Ok(ScalingRequest { game: game.into(), locations, battle_events })
    }
}

/// One filled location: which game's location holds which game's item.
#[derive(Serialize, serde::Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Placement {
    pub game: String,
    pub location: String,
    pub item_game: String,
    pub item: String,
    /// Whether this copy is progression (classification is per copy in AP).
    pub progression: bool,
    /// The item's AP id in its own game (what the ROM/RAM protocols use).
    pub item_id: Option<i64>,
    #[serde(skip_serializing_if = "std::ops::Not::not", default)]
    pub trap: bool,
}

#[derive(Serialize, serde::Deserialize, Debug)]
pub struct Spoiler {
    /// Our game ids, in order.
    pub games: Vec<String>,
    pub seed: u64,
    pub attempts: u32,
    /// Every real (non-event) location.
    pub placements: Vec<Placement>,
    /// Progression items in the order a player can find them: sphere by sphere.
    pub playthrough: Vec<Vec<Placement>>,
    /// Door shuffle: where each door leads (empty when doors aren't shuffled).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub doors: Vec<crate::doors::DoorLink>,
    /// One-way entrances (warp songs, owls) pointed somewhere else (door runs only).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub oneways: Vec<crate::doors::OneWayLink>,
    /// The game the run starts in (door runs only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_game: Option<String>,
    /// Level scaling: per game, its scaling locations in the order they can be
    /// reached, sphere by sphere (the game's ROM builder hands out levels in this order).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub level_order: std::collections::BTreeMap<String, Vec<Vec<String>>>,
}

impl Spoiler {
    /// (location, item) pairs for one game's locations, for single-game ROM builders.
    pub fn locations_of(&self, game: &str) -> Vec<&Placement> {
        self.placements.iter().filter(|p| p.game == game).collect()
    }
}

pub struct Output {
    /// Item at each location index (events included).
    pub contents: Vec<Option<Placed>>,
    pub spoiler: Spoiler,
}

fn base_state(logic: &Logic, settings: &Settings) -> State {
    let mut s = State::new(logic);
    for &i in &logic.precollected {
        s.collect(logic, i, logic.is_progression(i));
    }
    for (name, on) in &settings.flags {
        s.set_flag(logic, name, *on);
    }
    s
}

/// Door shuffle + item fill. Tries door layouts until one can be beaten with
/// every item in hand (and, for full accessibility, reaches every location),
/// then fills items into it.
pub fn generate_with_doors(logic: &Logic, doors: &crate::doors::Doors, start: crate::logic::GameIdx, settings: &Settings) -> Result<Output, String> {
    let mut rng = ChaCha8Rng::seed_from_u64(settings.seed ^ 0xD00D_5EED);
    let mut settings = settings.clone();
    settings.flags.retain(|(n, _)| n != "entrances_randomized");
    settings.flags.push(("entrances_randomized".into(), true));
    let mut last_err = String::new();
    let everything = everything_state(logic, &settings);
    for layout in 1..=100 {
        let (shuffled, pairing, oneways) = match doors.connect(logic, start, &everything, &mut rng) {
            Ok(x) => x,
            Err(e) => {
                last_err = format!("door layout {layout}: {e}");
                continue;
            }
        };
        if let Err(e) = beatable_with_everything(&shuffled, &settings) {
            last_err = format!("door layout {layout}: {e}");
            continue;
        }
        settings.seed = rng.gen::<u64>() & ((1 << 53) - 1);
        match generate(&shuffled, &settings) {
            Ok(mut out) => {
                out.spoiler.doors = doors.links(logic, &pairing);
                out.spoiler.oneways = doors.oneway_links(logic, &oneways);
                out.spoiler.start_game = Some(logic.games[start as usize].id.clone());
                out.spoiler.seed = settings.seed;
                return Ok(out);
            }
            Err(e) => last_err = format!("door layout {layout}: {e}"),
        }
    }
    Err(format!("couldn't find a working door layout: {last_err}"))
}

/// With every item collected: is every game's goal reachable, and every location
/// of a full-accessibility game?
pub fn beatable_with_everything(logic: &Logic, settings: &Settings) -> Result<(), String> {
    let mut state = everything_state(logic, settings);
    let contents = fixed_contents(logic);
    let mut collected = vec![false; logic.locations.len()];
    sweep(logic, &mut state, &contents, &mut collected);
    for (gi, g) in logic.games.iter().enumerate() {
        if !state.eval(&g.completion) {
            return Err(format!("{} can't be finished", g.id));
        }
        if g.full_accessibility {
            if let Some(l) = (0..logic.locations.len())
                .find(|&l| logic.locations[l].game as usize == gi && !state.can_reach_location(logic, l))
            {
                return Err(format!("{} unreachable", logic.locations[l].name));
            }
        }
    }
    Ok(())
}

/// Every pool item (and prefill item) collected.
pub fn everything_state(logic: &Logic, settings: &Settings) -> State {
    let mut state = base_state(logic, settings);
    for &(item, class, count) in &logic.pool {
        for _ in 0..count {
            state.collect(logic, item, class == crate::logic::Class::Progression);
        }
    }
    for &item in &logic.prefill {
        state.collect(logic, item, logic.is_progression(item));
    }
    state
}

pub fn generate(logic: &Logic, settings: &Settings) -> Result<Output, String> {
    let mut rng = ChaCha8Rng::seed_from_u64(settings.seed);
    let mut last_err = String::new();
    for attempt in 1..=settings.max_attempts {
        match try_fill(logic, settings, &mut rng) {
            Ok(contents) => {
                let spoiler = make_spoiler(logic, settings, &contents, attempt)?;
                return Ok(Output { contents, spoiler });
            }
            Err(e) => last_err = e,
        }
    }
    Err(format!("couldn't generate after {} attempts: {last_err}", settings.max_attempts))
}

/// Place each item of `items` (taken from the back) with assumed fill. `assumed`
/// are progression items still to be placed after these.
fn assumed_fill(
    logic: &Logic,
    settings: &Settings,
    rng: &mut ChaCha8Rng,
    contents: &mut [Option<Placed>],
    empty: &[usize],
    items: &mut Vec<Placed>,
    assumed: &[Placed],
) -> Result<(), String> {
    while let Some(p) = items.pop() {
        let mut state = base_state(logic, settings);
        for &other in items.iter().chain(assumed) {
            state.collect_placed(logic, other);
        }
        let mut collected = vec![false; logic.locations.len()];
        sweep(logic, &mut state, contents, &mut collected);
        let candidates: Vec<usize> = empty
            .iter()
            .copied()
            .filter(|&l| contents[l].is_none() && logic.can_place(p.item, l) && state.can_reach_location(logic, l))
            .collect();
        if candidates.is_empty() {
            return Err(format!("no reachable spot for {}", logic.items[p.item as usize].name));
        }
        contents[candidates[rng.gen_range(0..candidates.len())]] = Some(p);
    }
    Ok(())
}

/// How many locations an item may go in (restricted items get placed first).
fn freedom(logic: &Logic, item: ItemId, n_locations: usize) -> usize {
    logic.item_locations.get(&item).map(|v| v.len()).unwrap_or(n_locations)
}

fn try_fill(logic: &Logic, settings: &Settings, rng: &mut ChaCha8Rng) -> Result<Vec<Option<Placed>>, String> {
    let mut contents = fixed_contents(logic);
    let empty: Vec<usize> = (0..logic.locations.len())
        .filter(|&i| !logic.locations[i].is_event() && contents[i].is_none())
        .collect();
    let n = empty.len();

    // Split everything into the three phases.
    let mut prefill_prog: Vec<Placed> = Vec::new();
    let mut later: Vec<Placed> = Vec::new(); // non-progression, placed last
    for &item in &logic.prefill {
        let p = Placed { item, progression: logic.is_progression(item) };
        if p.progression {
            prefill_prog.push(p);
        } else {
            later.push(p);
        }
    }
    let mut pool_prog: Vec<Placed> = Vec::new();
    for &(item, class, count) in &logic.pool {
        for _ in 0..count {
            let p = Placed { item, progression: class == Class::Progression };
            if p.progression {
                pool_prog.push(p);
            } else {
                later.push(p);
            }
        }
    }
    let total = prefill_prog.len() + pool_prog.len() + later.len();
    if total > n {
        return Err(format!("{total} items but only {n} locations"));
    }

    // Shuffle, then order so the most restricted are popped (placed) first.
    prefill_prog.shuffle(rng);
    prefill_prog.sort_by_key(|p| std::cmp::Reverse(freedom(logic, p.item, n)));
    pool_prog.shuffle(rng);

    // 1. prefill progression, assuming the pool's progression is owned
    assumed_fill(logic, settings, rng, &mut contents, &empty, &mut prefill_prog, &pool_prog)?;
    // 2. pool progression
    assumed_fill(logic, settings, rng, &mut contents, &empty, &mut pool_prog, &[])?;

    // 3. everything else: restricted first, then anywhere it's allowed.
    later.shuffle(rng);
    later.sort_by_key(|p| freedom(logic, p.item, n));
    for p in later {
        let free: Vec<usize> =
            empty.iter().copied().filter(|&l| contents[l].is_none() && logic.can_place(p.item, l)).collect();
        if free.is_empty() {
            return Err(format!("no free spot for {}", logic.items[p.item as usize].name));
        }
        contents[free[rng.gen_range(0..free.len())]] = Some(p);
    }

    // Verify: beatable, and (with full accessibility) every location reachable.
    let mut state = base_state(logic, settings);
    let mut collected = vec![false; logic.locations.len()];
    sweep(logic, &mut state, &contents, &mut collected);
    if !state.eval(&logic.completion) {
        return Err("result isn't beatable".into());
    }
    // Each game keeps its own AP accessibility setting.
    for &l in &empty {
        if collected[l] {
            continue;
        }
        let full = logic.games[logic.locations[l].game as usize].full_accessibility;
        if full || contents[l].is_some_and(|p| p.progression) {
            return Err(format!("{} is unreachable", logic.locations[l].name));
        }
    }
    Ok(contents)
}

/// Walk the finished seed sphere by sphere: each sphere is everything reachable
/// with the items from earlier spheres.
fn placement(logic: &Logic, loc: usize, p: Placed) -> Placement {
    let l = &logic.locations[loc];
    let it = &logic.items[p.item as usize];
    Placement {
        game: logic.games[l.game as usize].id.clone(),
        location: l.name.clone(),
        item_game: logic.games[it.game as usize].id.clone(),
        item: it.name.clone(),
        progression: p.progression,
        item_id: it.ap_id,
        trap: it.class == crate::logic::Class::Trap,
    }
}

fn make_spoiler(logic: &Logic, settings: &Settings, contents: &[Option<Placed>], attempts: u32) -> Result<Spoiler, String> {
    let placements = (0..logic.locations.len())
        .filter(|&i| !logic.locations[i].is_event())
        .filter_map(|i| contents[i].map(|p| placement(logic, i, p)))
        .collect();

    let mut state = base_state(logic, settings);
    let mut collected = vec![false; logic.locations.len()];
    let events_only: Vec<Option<Placed>> =
        (0..logic.locations.len()).map(|i| if logic.locations[i].is_event() { contents[i] } else { None }).collect();
    let mut playthrough = Vec::new();
    loop {
        sweep(logic, &mut state, &events_only, &mut collected);
        if state.eval(&logic.completion) {
            break;
        }
        let sphere: Vec<usize> = (0..logic.locations.len())
            .filter(|&i| !logic.locations[i].is_event() && !collected[i] && contents[i].is_some())
            .filter(|&i| state.can_reach_location(logic, i))
            .collect();
        if sphere.is_empty() {
            return Err("playthrough got stuck".into());
        }
        let mut shown = Vec::new();
        for &i in &sphere {
            collected[i] = true;
            let p = contents[i].unwrap();
            state.collect_placed(logic, p);
            if p.progression {
                shown.push(placement(logic, i, p));
            }
        }
        if !shown.is_empty() {
            playthrough.push(shown);
        }
    }
    let games = logic.games.iter().map(|g| g.id.clone()).collect();
    let mut level_order = std::collections::BTreeMap::new();
    for req in &settings.scaling {
        level_order.insert(req.game.clone(), level_spheres(logic, settings, contents, req)?);
    }
    Ok(Spoiler { games, seed: settings.seed, attempts, placements, playthrough, doors: Vec::new(), oneways: Vec::new(), start_game: None, level_order })
}

/// AP's FRLG level scaling sphere walk (worlds/pokemon_frlg/level_scaling.py),
/// over the whole run: the locations that matter are every location holding a
/// progression item (any game) plus the scaling locations. Each round:
///  - find everything reachable; events found are collected straight away and
///    the search goes on (same sphere), except battle events, which end the
///    sphere and are collected after it (what they open is a new sphere);
///  - then every item found this round is collected.
/// Returns the game's scaling locations, sphere by sphere.
fn level_spheres(logic: &Logic, settings: &Settings, contents: &[Option<Placed>], req: &ScalingRequest) -> Result<Vec<Vec<String>>, String> {
    use std::collections::BTreeSet;
    let gi = logic.games.iter().position(|g| g.id == req.game).ok_or(format!("level scaling: no game {}", req.game))?;
    let by_name = |names: &[String]| -> BTreeSet<usize> {
        let set: std::collections::HashSet<&str> = names.iter().map(String::as_str).collect();
        (0..logic.locations.len())
            .filter(|&i| logic.locations[i].game as usize == gi && set.contains(logic.locations[i].name.as_str()))
            .collect()
    };
    let scaling = by_name(&req.locations);
    let battle = by_name(&req.battle_events);
    if scaling.len() != req.locations.len() {
        return Err(format!("level scaling: {} of {} scaling locations aren't in {}'s logic", req.locations.len() - scaling.len(), req.locations.len(), req.game));
    }

    let mut state = base_state(logic, settings);
    let no_items = vec![None; logic.locations.len()];
    let mut scratch = vec![false; logic.locations.len()];
    let mut remaining: BTreeSet<usize> =
        (0..logic.locations.len()).filter(|&i| contents[i].is_some_and(|p| p.progression) || scaling.contains(&i)).collect();
    let mut collected = vec![false; logic.locations.len()];
    let take = |state: &mut State, collected: &mut Vec<bool>, i: usize| {
        if !collected[i] {
            if let Some(p) = contents[i] {
                collected[i] = true;
                state.collect_placed(logic, p);
            }
        }
    };
    let mut spheres: Vec<BTreeSet<usize>> = Vec::new();
    while !remaining.is_empty() {
        let mut new_spheres = Vec::new();
        let mut new_battles = BTreeSet::new();
        let mut battles_found = true;
        while battles_found {
            battles_found = false;
            let mut events_found = true;
            let mut sphere = BTreeSet::new();
            let mut old_sphere: BTreeSet<usize> = BTreeSet::new();
            while events_found {
                events_found = false;
                sweep(logic, &mut state, &no_items, &mut scratch); // regions only
                for &i in &remaining {
                    if state.can_reach_location(logic, i) {
                        sphere.insert(i);
                    }
                }
                remaining.retain(|i| !sphere.contains(i));
                old_sphere = old_sphere.symmetric_difference(&sphere).copied().collect();
                for &i in &old_sphere {
                    if logic.locations[i].is_event() && contents[i].is_some() && !collected[i] {
                        if battle.contains(&i) {
                            new_battles.insert(i);
                            battles_found = true;
                        } else {
                            take(&mut state, &mut collected, i);
                            events_found = true;
                        }
                    }
                }
                old_sphere.extend(sphere.iter().copied());
            }
            if !sphere.is_empty() {
                new_spheres.push(sphere);
            }
            for &i in &new_battles {
                take(&mut state, &mut collected, i);
            }
        }
        if new_spheres.is_empty() {
            spheres.push(std::mem::take(&mut remaining));
            break;
        }
        for sphere in new_spheres {
            for &i in &sphere {
                take(&mut state, &mut collected, i);
            }
            spheres.push(sphere);
        }
    }
    Ok(spheres
        .into_iter()
        .map(|s| s.into_iter().filter(|i| scaling.contains(i)).map(|i| logic.locations[i].name.clone()).collect::<Vec<_>>())
        .filter(|s: &Vec<String>| !s.is_empty())
        .collect())
}
