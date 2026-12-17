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
    /// Free doors (Studio games) whose sides this layout swapped: their "inside" side
    /// acted as the outside (door runs only).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub flipped_doors: Vec<crate::doors::DoorRef>,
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
    // A layout whose fill keeps failing is usually a bad layout: move on sooner.
    if logic.games.iter().any(|g| g.round_trip) {
        settings.max_attempts = settings.max_attempts.min(10);
    }
    let mut last_err = String::new();
    let everything = everything_state(logic, &settings);
    // Each round-trip game's early items, and nothing else.
    let early = logic.games.iter().any(|g| g.round_trip && !g.early_items.is_empty()).then(|| {
        let mut st = base_state(logic, &settings);
        for g in logic.games.iter().filter(|g| g.round_trip) {
            for &item in &g.early_items {
                st.collect_placed(logic, Placed { item, progression: true });
            }
        }
        st
    });
    let dbg = std::env::var("ER_DOOR_DEBUG").is_ok();
    let t0 = std::time::Instant::now();
    for layout in 1..=100 {
        if dbg {
            eprintln!("[{:.1}s] layout {layout}: {last_err}", t0.elapsed().as_secs_f64());
        }
        // Free doors (Studio games) get a direction for this layout.
        let flips = doors.random_flips(&mut rng);
        let doors = &doors.flipped(&flips);
        let (shuffled, pairing, oneways) = match doors.connect(logic, start, &everything, early.as_ref(), &mut rng) {
            Ok(x) => x,
            Err(e) => {
                last_err = format!("door layout {layout}: {e}");
                continue;
            }
        };
        if dbg {
            eprintln!("[{:.1}s] connected", t0.elapsed().as_secs_f64());
        }
        if let Err(e) = beatable_with_everything(&shuffled, &settings) {
            last_err = format!("door layout {layout}: {e}");
            continue;
        }
        if dbg {
            eprintln!("[{:.1}s] beatable", t0.elapsed().as_secs_f64());
        }
        settings.seed = rng.gen::<u64>() & ((1 << 53) - 1);
        match generate(&shuffled, &settings) {
            Ok(mut out) => {
                out.spoiler.doors = doors.links(logic, &pairing);
                out.spoiler.oneways = doors.oneway_links(logic, &oneways);
                out.spoiler.flipped_doors = doors
                    .doors
                    .iter()
                    .zip(&flips)
                    .filter(|(_, &f)| f)
                    .map(|(d, _)| crate::doors::DoorRef { game: logic.games[d.game as usize].id.clone(), door: d.name.clone() })
                    .collect();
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
            Err(e) => {
                if std::env::var("ER_FILL_DEBUG").is_ok() {
                    eprintln!("  attempt {attempt}: {e}");
                }
                last_err = e
            }
        }
    }
    Err(format!("couldn't generate after {} attempts: {last_err}", settings.max_attempts))
}

/// Where `p` may go now: empty locations you can reach (and, for round-trip games, get
/// back from, counting `p` and what's around there) with the items still to place.
fn spots_for(
    logic: &Logic,
    settings: &Settings,
    contents: &[Option<Placed>],
    empty: &[usize],
    items: &[Placed],
    assumed: &[Placed],
    p: Placed,
) -> Vec<usize> {
    let mut state = base_state(logic, settings);
    for &other in items.iter().chain(assumed) {
        state.collect_placed(logic, other);
    }
    let mut collected = vec![false; logic.locations.len()];
    sweep(logic, &mut state, contents, &mut collected);
    let mut candidates: Vec<usize> =
        empty.iter().copied().filter(|&l| contents[l].is_none() && logic.can_place(p.item, l) && state.can_reach_location(logic, l)).collect();
    // Round-trip games: a spot you can get to but not back from is still fine for
    // `p` if `p` (and whatever else is around there) gets you back.
    if logic.games.iter().any(|g| g.round_trip) {
        let fwd = crate::state::forward(logic, &state);
        let homes = crate::state::homes(logic);
        let mut with_p = state.clone();
        with_p.collect_placed(logic, p);
        let mut memo: std::collections::HashMap<usize, bool> = std::collections::HashMap::new();
        for &l in empty {
            let loc = &logic.locations[l];
            let r = loc.region as usize;
            if contents[l].is_some() || state.regions[r] || !fwd[r] || !logic.can_place(p.item, l) || !state.eval(&loc.rule) {
                continue;
            }
            if !logic.games[logic.regions[r].game as usize].round_trip {
                continue;
            }
            let ok = *memo.entry(r).or_insert_with(|| {
                // A location's own region: from where you get to it.
                crate::state::stay_sources(logic, &state, &fwd, r)
                    .into_iter().any(|s| state.regions[s] || crate::state::pocket(logic, &with_p, contents, &collected, s, &homes).0)
            });
            if ok {
                candidates.push(l);
            }
        }
    }
    candidates
}

/// Place each item of `items` (taken from the back) with assumed fill. `assumed`
/// are progression items still to be placed after these. When an item has nowhere
/// to go, an item placed earlier in this call is taken back out of a spot that would
/// do (AP's swap), and placed again later.
fn assumed_fill(
    logic: &Logic,
    settings: &Settings,
    rng: &mut ChaCha8Rng,
    contents: &mut [Option<Placed>],
    empty: &[usize],
    items: &mut Vec<Placed>,
    assumed: &[Placed],
) -> Result<(), String> {
    let mut placed_here: Vec<usize> = Vec::new();
    let mut swaps = 0;
    while let Some(p) = items.pop() {
        let candidates = spots_for(logic, settings, contents, empty, items, assumed, p);
        if !candidates.is_empty() {
            let l = candidates[rng.gen_range(0..candidates.len())];
            contents[l] = Some(p);
            placed_here.push(l);
            continue;
        }
        // Swap: free a spot taken earlier in this call if `p` could go there.
        let mut done = false;
        let mut tries: Vec<usize> = (0..placed_here.len()).collect();
        tries.shuffle(rng);
        for &k in tries.iter().take(12) {
            if swaps >= 40 {
                break;
            }
            let l2 = placed_here[k];
            let q = contents[l2].take().unwrap();
            items.push(q);
            let c = spots_for(logic, settings, contents, empty, items, assumed, p);
            if c.contains(&l2) {
                contents[l2] = Some(p);
                swaps += 1;
                done = true;
                break; // q stays at the end of `items`: placed next
            }
            items.pop();
            contents[l2] = Some(q);
        }
        if !done {
            if std::env::var("ER_FILL_DEBUG").is_ok() {
                let mut st = base_state(logic, settings);
                for &o in items.iter().chain(assumed) {
                    st.collect_placed(logic, o);
                }
                let mut col = vec![false; logic.locations.len()];
                crate::state::sweep_forward(logic, &mut st, contents, &mut col);
                let fl = empty.iter().filter(|&&l| st.can_reach_location(logic, l)).count();
                let fe = empty.iter().filter(|&&l| contents[l].is_none() && st.can_reach_location(logic, l)).count();
                let mut st2 = base_state(logic, settings);
                for &o in items.iter().chain(assumed) {
                    st2.collect_placed(logic, o);
                }
                let mut col2 = vec![false; logic.locations.len()];
                crate::state::sweep(logic, &mut st2, contents, &mut col2);
                let rl = empty.iter().filter(|&&l| st2.can_reach_location(logic, l)).count();
                eprintln!(
                    "    {}: placed {} left {} assumed {}; fwd-reach {fl} (empty {fe}), rt-reach {rl}",
                    logic.items[p.item as usize].name,
                    placed_here.len(),
                    items.len(),
                    assumed.len()
                );
            }
            return Err(format!("no reachable spot for {}", logic.items[p.item as usize].name));
        }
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
    // 1. prefill progression (dungeon keys: few spots each, so before the early items
    // can take them), assuming the pool's progression is owned
    assumed_fill(logic, settings, rng, &mut contents, &empty, &mut prefill_prog, &pool_prog)?;

    // Then each game's early items, each where it can be reached with only the early
    // items placed after it (and the prefill), like AP's early items: Super Metroid's start needs
    // Morph and Missiles before anything else can be counted on (with round trips).
    let mut early: Vec<Placed> = Vec::new();
    for g in logic.games.iter().filter(|g| g.round_trip) {
        for &item in &g.early_items {
            if let Some(i) = pool_prog.iter().position(|p| p.item == item) {
                early.push(pool_prog.remove(i));
            }
        }
    }
    // Best effort: with doors shuffled there may be nothing you can get to and back
    // from with no items at all; then they go in with the rest (placed first).
    let before = contents.clone();
    let all_early = early.clone();
    if assumed_fill(logic, settings, rng, &mut contents, &empty, &mut early, &[]).is_err() {
        contents = before;
        pool_prog.extend(all_early);
    }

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
        let in_logic = crate::state::locations_in_logic(logic, &state, contents, &collected);
        let sphere: Vec<usize> = (0..logic.locations.len())
            .filter(|&i| !logic.locations[i].is_event() && !collected[i] && contents[i].is_some())
            .filter(|&i| in_logic[i])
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
    Ok(Spoiler { games, seed: settings.seed, attempts, placements, playthrough, doors: Vec::new(), oneways: Vec::new(), flipped_doors: Vec::new(), start_game: None, level_order })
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
                let in_logic = crate::state::locations_in_logic(logic, &state, contents, &collected);
                for &i in &remaining {
                    if in_logic[i] {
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
