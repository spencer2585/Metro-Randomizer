//! Cross-game door shuffle (entrance randomization across games).
//!
//! A door is a pair of exits from a game's logic (made by tools/export_doors.py):
//! `outside` goes from the overworld side into a building/dungeon, `inside` comes
//! back out. Shuffling is coupled and type-matched: door A's outside is linked to
//! door B's inside, so
//!   * taking A's outside door puts you where B's outside door would (inside B),
//!   * taking B's way out puts you where A's way out would (outside A).
//! Every door of the pool is shuffled; A and B can be in different games.
//!
//! Kinds: "building" and "dungeon" pair within their kind; OoT's two-way overworld
//! transitions ("overworld", a run option) pair with buildings and each other (one
//! mixed pool), so leaving an area can lead into a house in any game. Super Metroid's
//! doors ("sm_horizontal", "sm_vertical", "sm_elevator": every transition, outside =
//! the side that exits right/down) pair within their kind inside Super Metroid, and
//! with any door of another game.
//!
//! "Free" doors (games made in Metro Studio) have no set way in: each layout picks a
//! random direction for each one (`flipped`), so any of their sides can pair with any
//! other side, and both directions always match. The spoiler lists which were flipped.
//!
//! One-way entrances (OoT's warp songs and owl drops, run options) are `oneways`: each
//! is pointed at a door end of the building/overworld pool, in its own game or any game,
//! no two at the same place. They don't change the door pairing.
//!
//! "Doors only" (decided Dec 2026): the run starts in one game and you can only
//! reach another game through doors. A game you haven't visited plays its opening
//! when you first arrive, and its first door (the session handles that) takes you
//! to where you were going. In logic that means: the starting game's start region
//! is reachable from the root as usual; any other game's start region is only
//! reachable from places inside that game (once you're there, its global stuff -
//! ALttP's save & quit, FRLG's menus - works), and exits listed in
//! `drop_start_exits` (FRLG's "Start Game" into Pallet Town) don't exist for it.

use crate::logic::{Exit, GameIdx, Logic, Region, RegionId, Rule};
use rand::seq::SliceRandom;
use rand::Rng;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Deserialize, Clone, Debug)]
pub struct DoorSide {
    pub exit: String,
    pub region: String,
    pub to: String,
}

#[derive(Deserialize, Clone, Debug)]
struct RawDoor {
    name: String,
    #[serde(rename = "type")]
    kind: String,
    outside: DoorSide,
    inside: DoorSide,
    #[serde(default)]
    outside_place: String,
    #[serde(default)]
    inside_place: String,
    /// The game's logic is split by Link's age (OoT): region and exit names get " [child]"
    /// or " [adult]", and `ages` says which ages can take each side.
    #[serde(default)]
    aged: bool,
    #[serde(default)]
    ages: Option<SideAges>,
    /// No set way in (Studio games): either side can act as the outside.
    #[serde(default)]
    free: bool,
}

#[derive(Deserialize, Clone, Debug, Default)]
struct SideAges {
    outside: Vec<String>,
    inside: Vec<String>,
}

/// The two ages (OoT): index 0 = child, 1 = adult. In a run with an aged game, every
/// other game's region has an adult copy too (see `split_by_age`).
pub const AGES: [&str; 2] = ["child", "adult"];
/// Name suffix of a region's adult copy.
pub const ADULT_COPY: &str = " @adult";

#[derive(Deserialize)]
struct RawFile {
    format: u32,
    doors: Vec<RawDoor>,
    #[serde(default)]
    oneways: Vec<RawOneWay>,
    #[serde(default)]
    drop_start_exits: Vec<String>,
}

#[derive(Deserialize, Clone, Debug)]
struct RawOneWay {
    name: String,
    #[serde(rename = "type")]
    kind: String,
    exit: String,
    region: String,
    to: String,
    #[serde(default)]
    aged: bool,
    #[serde(default)]
    ages: Vec<String>,
}

/// Where a one-way entrance may lead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// Its own game.
    Game,
    /// Any game of the run.
    All,
}

/// Which of a game's doors.json entries a run shuffles.
#[derive(Clone, Debug)]
pub struct DoorOptions {
    /// Two-way overworld transitions ("overworld" doors).
    pub overworld: bool,
    /// Warp songs (None: they go where they always do).
    pub warp_songs: Option<Scope>,
    /// Owl drops.
    pub owls: Option<Scope>,
}

impl Default for DoorOptions {
    fn default() -> Self {
        DoorOptions { overworld: true, warp_songs: None, owls: None }
    }
}

#[derive(Clone, Debug)]
pub struct OneWay {
    pub game: GameIdx,
    pub name: String,
    pub kind: String,
    pub side: DoorSide,
    pub aged: bool,
    pub ages: [bool; 2],
    pub scope: Scope,
}

/// In the spoiler: the one-way entrance `from` (in `from_game`) leads where `to`'s
/// `side` leads ("outside": inside that door; "inside": in front of it).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct OneWayLink {
    pub from_game: String,
    pub from: String,
    pub to_game: String,
    pub to: String,
    pub side: String,
}

/// A one-way's destination: (door, true = where its outside door leads / false = where
/// its way out leads).
pub type OneWayTarget = (usize, bool);

#[derive(Clone, Debug)]
pub struct Door {
    pub game: GameIdx,
    pub name: String,
    pub kind: String,
    pub outside: DoorSide,
    pub inside: DoorSide,
    pub outside_place: String,
    pub inside_place: String,
    pub aged: bool,
    /// Aged doors: which ages can take the outside / inside exit.
    pub out_ages: [bool; 2],
    pub in_ages: [bool; 2],
    /// No set way in: a layout may swap its sides (see `flipped`).
    pub free: bool,
}

/// With round trips: how many places a door layout must let you get to and back
/// from with only the early items.
const EARLY_SPOTS: usize = 4;

/// Every game's doors, in game order.
#[derive(Clone, Debug, Default)]
pub struct Doors {
    pub doors: Vec<Door>,
    pub oneways: Vec<OneWay>,
    drop_start_exits: HashMap<GameIdx, Vec<String>>,
}

/// A door by game id and name (the spoiler's list of flipped free doors).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct DoorRef {
    pub game: String,
    pub door: String,
}

/// In the spoiler: taking `from`'s outside door (in `from_game`) leads inside `to`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct DoorLink {
    pub from_game: String,
    pub from: String,
    pub to_game: String,
    pub to: String,
}

impl Doors {
    /// Add one game's doors.json (game index as in the Logic), with the default options.
    pub fn add(&mut self, game: GameIdx, text: &str) -> Result<(), String> {
        self.add_with(game, text, &DoorOptions::default())
    }

    /// Add one game's doors.json, shuffling what `opts` says.
    pub fn add_with(&mut self, game: GameIdx, text: &str, opts: &DoorOptions) -> Result<(), String> {
        let raw: RawFile = serde_json::from_str(text).map_err(|e| format!("doors.json: {e}"))?;
        if raw.format != 1 {
            return Err(format!("doors.json: unsupported format {}", raw.format));
        }
        for d in raw.doors {
            if d.kind == "overworld" && !opts.overworld {
                continue;
            }
            let ages = d.ages.unwrap_or_default();
            let has = |list: &[String]| [list.iter().any(|a| a == "child"), list.iter().any(|a| a == "adult")];
            let (out_ages, in_ages) = if d.aged { (has(&ages.outside), has(&ages.inside)) } else { ([true, false], [true, false]) };
            self.doors.push(Door {
                game,
                name: d.name,
                kind: d.kind,
                outside: d.outside,
                inside: d.inside,
                outside_place: d.outside_place,
                inside_place: d.inside_place,
                aged: d.aged,
                out_ages,
                in_ages,
                free: d.free,
            });
        }
        for o in raw.oneways {
            let scope = match o.kind.as_str() {
                "warp_song" => opts.warp_songs,
                "owl" => opts.owls,
                _ => None,
            };
            let Some(scope) = scope else { continue };
            let ages = if o.aged { [o.ages.iter().any(|a| a == "child"), o.ages.iter().any(|a| a == "adult")] } else { [true, false] };
            self.oneways.push(OneWay {
                game,
                name: o.name,
                kind: o.kind,
                side: DoorSide { exit: o.exit, region: o.region, to: o.to },
                aged: o.aged,
                ages,
                scope,
            });
        }
        self.drop_start_exits.insert(game, raw.drop_start_exits);
        Ok(())
    }

    /// A copy with the sides of each door in `flip` swapped (outside <-> inside).
    pub fn flipped(&self, flip: &[bool]) -> Doors {
        let mut d = self.clone();
        for (door, &f) in d.doors.iter_mut().zip(flip) {
            if f {
                std::mem::swap(&mut door.outside, &mut door.inside);
                std::mem::swap(&mut door.outside_place, &mut door.inside_place);
                std::mem::swap(&mut door.out_ages, &mut door.in_ages);
            }
        }
        d
    }

    /// Random directions for a layout: each free door flipped or not.
    pub fn random_flips(&self, rng: &mut impl Rng) -> Vec<bool> {
        self.doors.iter().map(|d| d.free && rng.gen_bool(0.5)).collect()
    }

    /// The flips a spoiler recorded (doors by game id and name).
    pub fn flips_from(&self, logic: &Logic, flipped: &[DoorRef]) -> Vec<bool> {
        self.doors
            .iter()
            .map(|d| flipped.iter().any(|f| f.door == d.name && f.game == logic.games[d.game as usize].id))
            .collect()
    }

    /// Keep only the doors and one-ways `keep` says (a run's pool, from its spoiler).
    pub fn retain(&mut self, keep_door: impl Fn(&Door) -> bool, keep_oneway: impl Fn(&OneWay) -> bool) {
        self.doors.retain(|d| keep_door(d));
        self.oneways.retain(|o| keep_oneway(o));
    }

    /// A random coupled, type-matched pairing: result[a] = b means a's outside leads into b.
    pub fn shuffle(&self, rng: &mut impl Rng) -> Vec<usize> {
        let mut result = vec![0; self.doors.len()];
        let mut kinds: Vec<&str> = self.doors.iter().map(|d| pool(&d.kind)).collect();
        kinds.sort();
        kinds.dedup();
        for kind in kinds {
            let idx: Vec<usize> = (0..self.doors.len()).filter(|&i| pool(&self.doors[i].kind) == kind).collect();
            let mut targets = idx.clone();
            targets.shuffle(rng);
            for (a, b) in idx.into_iter().zip(targets) {
                result[a] = b;
            }
        }
        result
    }

    /// Can doors `a` and `b` be linked? Same type, and two doors of the same aged game
    /// (OoT) only if the same ages can use their outside: then an OoT-to-OoT link
    /// behaves like vanilla for Link's age (child-only Deku Tree entrance leads into a
    /// place meant for a child, ...). Doors of other games fit any OoT door; the age you
    /// pass through them with carries over (see `split_by_age`).
    pub fn fits(&self, a: usize, b: usize) -> bool {
        let (da, db) = (&self.doors[a], &self.doors[b]);
        if da.game != db.game && (is_sm(&da.kind) || is_sm(&db.kind)) {
            // A Super Metroid door can lead into any other game's door: only Samus's own
            // transitions need to keep their direction (left/right, up/down, elevator).
            return true;
        }
        pool(&da.kind) == pool(&db.kind) && !(da.aged && db.aged && da.game == db.game && da.out_ages != db.out_ages)
    }

    pub fn oneway_links(&self, logic: &Logic, targets: &[OneWayTarget]) -> Vec<OneWayLink> {
        self.oneways
            .iter()
            .zip(targets)
            .map(|(o, &(d, outside))| OneWayLink {
                from_game: logic.games[o.game as usize].id.clone(),
                from: o.name.clone(),
                to_game: logic.games[self.doors[d].game as usize].id.clone(),
                to: self.doors[d].name.clone(),
                side: if outside { "outside" } else { "inside" }.into(),
            })
            .collect()
    }

    /// Pick where each one-way leads: a door end of the building/overworld pool, in its
    /// own game or any (its scope), that it can land at for every age it's taken at.
    /// No two lead to the same place.
    fn pick_oneways(&self, ids: &[Resolved], ow: &[End], rng: &mut impl Rng) -> Result<Vec<OneWayTarget>, String> {
        let mut used: std::collections::HashSet<(GameIdx, String)> = std::collections::HashSet::new();
        let mut out = Vec::new();
        for (o, end) in self.oneways.iter().zip(ow) {
            let mut cands: Vec<OneWayTarget> = (0..self.doors.len())
                .filter(|&j| pool(&self.doors[j].kind) == "building" && (o.scope == Scope::All || self.doors[j].game == o.game))
                .flat_map(|j| [(j, true), (j, false)])
                .filter(|&(j, outside)| {
                    let to = if outside { &ids[j].out.to } else { &ids[j].inside.to };
                    (0..2).all(|t| end.from[t].is_none() || to[t].is_some())
                })
                .collect();
            cands.shuffle(rng);
            let place = |&(j, outside): &OneWayTarget| {
                let d = &self.doors[j];
                (d.game, if outside { d.inside_place.clone() } else { d.outside_place.clone() })
            };
            let pick = cands.into_iter().find(|c| !used.contains(&place(c))).ok_or_else(|| format!("nowhere for {} to lead", o.name))?;
            used.insert(place(&pick));
            out.push(pick);
        }
        Ok(out)
    }

    /// Point the one-ways at their targets in `l` (rewired by `apply` or `connect`).
    pub fn apply_oneways(&self, l: &mut Logic, targets: &[OneWayTarget]) -> Result<(), String> {
        let ids = self.resolve(l)?;
        let ow = self.resolve_oneways(l)?;
        for (end, &(d, outside)) in ow.iter().zip(targets) {
            end.point(l, if outside { &ids[d].out } else { &ids[d].inside });
        }
        Ok(())
    }

    fn resolve_oneways(&self, l: &Logic) -> Result<Vec<End>, String> {
        let index: HashMap<(GameIdx, &str), RegionId> =
            l.regions.iter().enumerate().map(|(i, r)| ((r.game, r.name.as_str()), i as RegionId)).collect();
        self.oneways
            .iter()
            .map(|o| {
                let mut e = End::default();
                for t in 0..2 {
                    let (region, exit) = if o.aged {
                        (format!("{} [{}]", o.side.region, AGES[t]), format!("{} [{}]", o.side.exit, AGES[t]))
                    } else if t == 0 {
                        (o.side.region.clone(), o.side.exit.clone())
                    } else {
                        continue;
                    };
                    if o.ages[t] {
                        e.from[t] = Some(*index.get(&(o.game, region.as_str())).ok_or_else(|| format!("one-way region {region} not in logic"))?);
                        e.exit[t] = exit;
                    }
                }
                Ok(e)
            })
            .collect()
    }

    pub fn links(&self, logic: &Logic, pairing: &[usize]) -> Vec<DoorLink> {
        pairing
            .iter()
            .enumerate()
            .map(|(a, &b)| DoorLink {
                from_game: logic.games[self.doors[a].game as usize].id.clone(),
                from: self.doors[a].name.clone(),
                to_game: logic.games[self.doors[b].game as usize].id.clone(),
                to: self.doors[b].name.clone(),
            })
            .collect()
    }

    /// Build a door layout step by step, keeping the world connected (assuming
    /// every item): always extend from a door end you can already reach, prefer
    /// links that open up somewhere new, and never close the last open end while
    /// unreached doors remain. Returns the rewired logic and the pairing.
    pub fn connect(
        &self,
        logic: &Logic,
        start: GameIdx,
        everything: &crate::state::State,
        early: Option<&crate::state::State>,
        rng: &mut impl Rng,
    ) -> Result<(Logic, Vec<usize>, Vec<OneWayTarget>), String> {
        let n = self.doors.len();
        // Start from the doors-only logic with every door exit disconnected.
        let identity: Vec<usize> = (0..n).collect();
        let mut l = self.apply(logic, &identity, start)?;
        let ids = self.resolve(&l)?;
        for r in &ids {
            r.out.clear(&mut l);
            r.inside.clear(&mut l);
        }
        // One-ways first: where they land doesn't depend on the pairing, and the
        // layout below can then count on them.
        let ow = self.resolve_oneways(&l)?;
        let targets = self.pick_oneways(&ids, &ow, rng)?;
        for (end, &(d, outside)) in ow.iter().zip(&targets) {
            end.point(&mut l, if outside { &ids[d].out } else { &ids[d].inside });
        }
        let mut out_free = vec![true; n]; // a's outside end not linked yet
        let mut in_free = vec![true; n]; // b's inside end not linked yet
        let mut pairing = vec![usize::MAX; n];

        let reach = |l: &Logic| -> Vec<bool> {
            let mut st = everything.clone();
            st.regions = vec![false; l.regions.len()];
            let contents = crate::state::fixed_contents(l);
            let mut collected = vec![false; l.locations.len()];
            crate::state::sweep_forward(l, &mut st, &contents, &mut collected);
            st.regions
        };
        // How many other door ends you can get to from where each door end lands
        // (with every item, in the doors-disconnected logic): 0 = a dead end. While
        // there are plenty of open ends, dead ends are linked first; when few are left,
        // places that open up more.
        let fanout: Vec<[usize; 2]> = {
            let vanilla = self.apply(logic, &identity, start)?;
            let mut st = everything.clone();
            st.regions = vec![false; vanilla.regions.len()];
            let contents = crate::state::fixed_contents(&vanilla);
            let mut collected = vec![false; vanilla.locations.len()];
            crate::state::sweep_forward(&vanilla, &mut st, &contents, &mut collected);
            let local = |from: Option<RegionId>, own: usize| -> usize {
                let Some(from) = from else { return 0 };
                let mut seen = vec![false; l.regions.len()];
                let mut todo = vec![from];
                seen[from as usize] = true;
                while let Some(r) = todo.pop() {
                    for e in &l.regions[r as usize].exits {
                        if let Some(t) = e.to {
                            if !seen[t as usize] && st.eval(&e.rule) {
                                seen[t as usize] = true;
                                todo.push(t);
                            }
                        }
                    }
                }
                (0..n).filter(|&i| i != own).map(|i| ids[i].out.can_take(&seen) as usize + ids[i].inside.can_take(&seen) as usize).sum()
            };
            (0..n).map(|j| [local(ids[j].out.to[0], j), local(ids[j].inside.to[0], j)]).collect()
        };
        let link = |l: &mut Logic, a: usize, b: usize| {
            ids[a].out.point(l, &ids[b].out);
            ids[b].inside.point(l, &ids[a].inside);
        };
        let unlink = |l: &mut Logic, a: usize, b: usize| {
            ids[a].out.clear(l);
            ids[b].inside.clear(l);
        };

        for _ in 0..n {
            let r = reach(&l);
            // Ends we can stand at: (door, true = outside end / false = inside end).
            let mut ends: Vec<(usize, bool)> = Vec::new();
            for i in 0..n {
                if out_free[i] && ids[i].out.can_take(&r) {
                    ends.push((i, true));
                }
                if in_free[i] && ids[i].inside.can_take(&r) {
                    ends.push((i, false));
                }
            }
            if ends.is_empty() {
                return Err("door layout closed off before every door was linked".into());
            }
            ends.shuffle(rng);
            let free_left = out_free.iter().filter(|&&f| f).count() - 1;
            let mut done = false;
            let mut tried = 0;
            for &(e, outside) in &ends {
                // Candidate partners: free opposite ends that fit, ones that open somewhere new first.
                let mut cands: Vec<usize> = (0..n)
                    .filter(|&j| self.fits(e, j) && if outside { in_free[j] } else { out_free[j] })
                    .collect();
                cands.shuffle(rng);
                let reached = |j: usize| if outside { ids[j].out.landed(&r) } else { ids[j].inside.landed(&r) };
                let plenty = ends.len() >= 8;
                let fan = |j: usize| fanout[j][if outside { 0 } else { 1 }] as i64;
                // New places first; then dead ends first while there are plenty of open ends.
                cands.sort_by_key(|&j| (reached(j), if plenty { fan(j) } else { -fan(j) }));
                for j in cands {
                    let (a, b) = if outside { (e, j) } else { (j, e) };
                    link(&mut l, a, b);
                    let r2 = reach(&l);
                    out_free[a] = false;
                    in_free[b] = false;
                    let open = (0..n).any(|i| (out_free[i] && ids[i].out.can_take(&r2)) || (in_free[i] && ids[i].inside.can_take(&r2)));
                    if free_left == 0 || open {
                        pairing[a] = b;
                        done = true;
                        break;
                    }
                    out_free[a] = true;
                    in_free[b] = true;
                    unlink(&mut l, a, b);
                }
                if done {
                    break;
                }
                tried += 1;
                if tried >= 16 {
                    break;
                }
            }
            if !done {
                // Greedy got stuck (Super Metroid's rooms have one-way parts): link the
                // rest at random and repair the layout by swapping links.
                if let Some(p) = self.repair(&mut l, &ids, everything, early, &mut pairing, &mut out_free, &mut in_free, rng) {
                    return Ok((l, p, targets));
                }
                let (e, _) = ends[0];
                if std::env::var("ER_DOOR_DEBUG").is_ok() {
                    let mut free: HashMap<&str, usize> = HashMap::new();
                    for i in 0..n {
                        if out_free[i] {
                            *free.entry(self.doors[i].kind.as_str()).or_default() += 1;
                        }
                    }
                    let fr: Vec<String> = ends.iter().map(|&(i, o)| format!("{} {} ({})", self.doors[i].name, if o { "out" } else { "in" }, self.doors[i].kind)).collect();
                    eprintln!("stuck: free {free:?}; ends {fr:?}");
                }
                return Err(format!("no safe link for {}", self.doors[e].name));
            }
        }
        // The greedy build only keeps door ends reachable: some places (an event behind
        // a one-way, or, with round trips, somewhere you can't get back from) may still
        // be out of reach. Fix that by swapping links.
        match self.swap_until_ok(&mut l, &ids, everything, early, &mut pairing, rng) {
            Some(p) => Ok((l, p, targets)),
            None => Err("couldn't make every place reachable (and returnable)".into()),
        }
    }

    /// Finish a partial layout at random, then swap pairs of links (same kinds) until
    /// every location of a full-accessibility game and every goal can be reached with
    /// every item. None if that doesn't happen within a few thousand swaps.
    #[allow(clippy::too_many_arguments)]
    fn repair(
        &self,
        l: &mut Logic,
        ids: &[Resolved],
        everything: &crate::state::State,
        early: Option<&crate::state::State>,
        pairing: &mut [usize],
        out_free: &mut [bool],
        in_free: &mut [bool],
        rng: &mut impl Rng,
    ) -> Option<Vec<usize>> {
        let n = self.doors.len();
        let link = |l: &mut Logic, a: usize, b: usize| {
            ids[a].out.point(l, &ids[b].out);
            ids[b].inside.point(l, &ids[a].inside);
        };
        // Complete the pairing with a bipartite matching (outsides to insides that fit),
        // starting from the links made so far; augmenting paths may move some of them.
        let mut owner: Vec<Option<usize>> = vec![None; n]; // inside b -> outside a
        for a in 0..n {
            if !out_free[a] {
                owner[pairing[a]] = Some(a);
            }
        }
        let mut cand: Vec<Vec<usize>> = (0..n)
            .map(|a| {
                let mut c: Vec<usize> = (0..n).filter(|&b| self.fits(a, b)).collect();
                c.shuffle(rng);
                c
            })
            .collect();
        fn augment(a: usize, cand: &[Vec<usize>], owner: &mut [Option<usize>], seen: &mut [bool]) -> bool {
            for &b in &cand[a] {
                if seen[b] {
                    continue;
                }
                seen[b] = true;
                if owner[b].is_none_or(|o| augment(o, cand, owner, seen)) {
                    owner[b] = Some(a);
                    return true;
                }
            }
            false
        }
        let mut outs: Vec<usize> = (0..n).filter(|&i| out_free[i]).collect();
        outs.shuffle(rng);
        for a in outs {
            let mut seen = vec![false; n];
            if !augment(a, &cand, &mut owner, &mut seen) {
                if std::env::var("ER_DOOR_DEBUG").is_ok() {
                    eprintln!("repair: nothing fits {} ({})", self.doors[a].name, self.doors[a].kind);
                }
                return None;
            }
        }
        cand.clear();
        for (b, o) in owner.iter().enumerate() {
            let a = o.expect("perfect matching");
            pairing[a] = b;
        }
        for a in 0..n {
            link(l, a, pairing[a]);
            out_free[a] = false;
            in_free[pairing[a]] = false;
        }
        self.swap_until_ok(l, ids, everything, early, pairing, rng)
    }

    /// Swap pairs of links (same kinds) until every goal, and every location of a
    /// full-accessibility game, can be reached with every item, by the real rules
    /// (round trips included). None if that doesn't happen within a few thousand swaps.
    fn swap_until_ok(
        &self,
        l: &mut Logic,
        ids: &[Resolved],
        everything: &crate::state::State,
        early: Option<&crate::state::State>,
        pairing: &mut [usize],
        rng: &mut impl Rng,
    ) -> Option<Vec<usize>> {
        let n = self.doors.len();
        let link = |l: &mut Logic, a: usize, b: usize| {
            ids[a].out.point(l, &ids[b].out);
            ids[b].inside.point(l, &ids[a].inside);
        };
        let score = |l: &Logic| -> usize {
            let mut st = everything.clone();
            st.regions = vec![false; l.regions.len()];
            let contents = crate::state::fixed_contents(l);
            let mut collected = vec![false; l.locations.len()];
            crate::state::sweep_forward(l, &mut st, &contents, &mut collected);
            // Round trips: only count places you can also get back from (no pockets:
            // with every item there's nothing left to pick up but events).
            let rt = l.games.iter().any(|g| g.round_trip);
            if rt {
                st.regions = crate::state::returnable(l, &st);
            }
            let mut bad = 0;
            for (gi, g) in l.games.iter().enumerate() {
                if !st.eval(&g.completion) {
                    bad += 1000;
                }
                if g.full_accessibility {
                    let miss: Vec<usize> =
                        (0..l.locations.len()).filter(|&li| l.locations[li].game as usize == gi && !st.can_reach_location(l, li)).collect();
                    if std::env::var("ER_SCORE_DEBUG").is_ok() && !miss.is_empty() {
                        eprintln!(
                            "score: {} misses {} e.g. {:?}",
                            g.id,
                            miss.len(),
                            miss.iter().take(4).map(|&li| &l.locations[li].name).collect::<Vec<_>>()
                        );
                    }
                    bad += miss.len();
                }
            }
            // Round trips: with only the early items (Super Metroid's Morph Ball and
            // Missiles), enough places to get to and back from to put them in.
            if let (true, Some(e)) = (rt, early) {
                let mut st = e.clone();
                st.regions = vec![false; l.regions.len()];
                let mut collected = vec![false; l.locations.len()];
                crate::state::sweep_forward(l, &mut st, &contents, &mut collected);
                st.regions = crate::state::returnable(l, &st);
                let open = (0..l.locations.len()).filter(|&li| !l.locations[li].is_event() && st.can_reach_location(l, li)).count();
                bad += 100 * EARLY_SPOTS.saturating_sub(open);
            }
            bad
        };
        let mut cur = score(l);
        for _ in 0..4000 {
            if cur == 0 {
                return Some(pairing.to_vec());
            }
            let a = rng.gen_range(0..n);
            let c = rng.gen_range(0..n);
            let (b, d) = (pairing[a], pairing[c]);
            if a == c || !self.fits(a, d) || !self.fits(c, b) {
                continue;
            }
            link(l, a, d);
            link(l, c, b);
            let s = score(l);
            if s <= cur {
                pairing[a] = d;
                pairing[c] = b;
                cur = s;
            } else {
                link(l, a, b);
                link(l, c, d);
            }
        }
        if std::env::var("ER_DOOR_DEBUG").is_ok() {
            eprintln!("repair: still {cur} after the swaps");
        }
        None
    }

    /// Where each door's ends are in `l`, per age. A game without ages uses the
    /// region itself for "child" and its adult copy (if the logic has them) for "adult".
    fn resolve(&self, l: &Logic) -> Result<Vec<Resolved>, String> {
        let mut index: HashMap<(GameIdx, &str), RegionId> = HashMap::new();
        for (i, r) in l.regions.iter().enumerate() {
            index.insert((r.game, r.name.as_str()), i as RegionId);
        }
        let find = |game: GameIdx, name: &str| index.get(&(game, name)).copied();
        let need = |game: GameIdx, name: &str| find(game, name).ok_or_else(|| format!("door region {name} not in logic"));
        let end = |d: &Door, side: &DoorSide, ages: [bool; 2]| -> Result<End, String> {
            let mut e = End::default();
            for t in 0..2 {
                if d.aged {
                    let sfx = format!(" [{}]", AGES[t]);
                    e.to[t] = Some(need(d.game, &format!("{}{sfx}", side.to))?);
                    e.exit[t] = format!("{}{sfx}", side.exit);
                    if ages[t] {
                        e.from[t] = Some(need(d.game, &format!("{}{sfx}", side.region))?);
                    }
                } else if t == 0 {
                    e.from[0] = Some(need(d.game, &side.region)?);
                    e.to[0] = Some(need(d.game, &side.to)?);
                    e.exit[0] = side.exit.clone();
                } else {
                    e.from[1] = find(d.game, &format!("{}{ADULT_COPY}", side.region));
                    e.to[1] = find(d.game, &format!("{}{ADULT_COPY}", side.to));
                    e.exit[1] = side.exit.clone();
                }
            }
            Ok(e)
        };
        self.doors
            .iter()
            .map(|d| Ok(Resolved { out: end(d, &d.outside, d.out_ages)?, inside: end(d, &d.inside, d.in_ages)? }))
            .collect()
    }

    /// The logic with doors rewired by `pairing` and the doors-only start rules
    /// (`start` = index of the game the run begins in).
    pub fn apply(&self, logic: &Logic, pairing: &[usize], start: GameIdx) -> Result<Logic, String> {
        let mut l = logic.clone();
        let aged: Vec<GameIdx> = {
            let mut g: Vec<GameIdx> = self.doors.iter().filter(|d| d.aged).map(|d| d.game).collect();
            g.sort();
            g.dedup();
            g
        };
        if !aged.is_empty() {
            split_by_age(&mut l, &aged);
        }
        let res = self.resolve(&l)?;
        for (a, &b) in pairing.iter().enumerate() {
            // a's outside door now lands where b's outside door did (at the age you're at)...
            res[a].out.point(&mut l, &res[b].out);
            // ...and b's way out lands where a's way out did.
            res[b].inside.point(&mut l, &res[a].inside);
        }

        // Doors only: the root leads into the starting game alone.
        let start_region = l.games[start as usize].start;
        l.regions[0].exits.retain(|e| e.to == Some(start_region));
        for gi in 0..l.games.len() as GameIdx {
            if gi == start {
                continue;
            }
            let g_start = l.games[gi as usize].start;
            // An aged game's start (OoT's "Start") leads to both ages itself; other games
            // are visited in the copy for the age you arrive with.
            let starts = if aged.contains(&gi) {
                [Some(g_start), Some(g_start)]
            } else {
                let copy = format!("{}{ADULT_COPY}", l.regions[g_start as usize].name);
                [Some(g_start), l.regions.iter().position(|r| r.game == gi && r.name == copy).map(|i| i as RegionId)]
            };
            if let Some(drop) = self.drop_start_exits.get(&gi) {
                for s in starts.iter().flatten() {
                    l.regions[*s as usize].exits.retain(|e| !drop.contains(&e.name));
                }
            }
            // Being anywhere a door lands you in this game counts as having visited it.
            let mut landings: Vec<(RegionId, RegionId)> = Vec::new();
            for (d, r) in self.doors.iter().zip(&res) {
                if d.game == gi {
                    for t in 0..2 {
                        for to in [r.out.to[t], r.inside.to[t]].into_iter().flatten() {
                            if let Some(s) = starts[t] {
                                landings.push((to, s));
                            }
                        }
                    }
                }
            }
            landings.sort();
            landings.dedup();
            for (r, s) in landings {
                l.regions[r as usize].exits.push(Exit { name: format!("Visit {}", l.games[gi as usize].id), to: Some(s), rule: Rule::True });
            }
        }
        Ok(l)
    }
}

/// One end of a door, per age (index as in `AGES`).
#[derive(Default, Clone)]
struct End {
    /// Where you take it from (None: can't be taken at that age, or no such copy).
    from: [Option<RegionId>; 2],
    /// Where it originally leads (where a door linked to it lands you).
    to: [Option<RegionId>; 2],
    exit: [String; 2],
}

impl End {
    /// Make this exit lead where `other` originally led, age for age.
    fn point(&self, l: &mut Logic, other: &End) {
        for t in 0..2 {
            if let Some(f) = self.from[t] {
                set_exit(l, f, &self.exit[t], other.to[t]);
            }
        }
    }
    fn clear(&self, l: &mut Logic) {
        for t in 0..2 {
            if let Some(f) = self.from[t] {
                set_exit(l, f, &self.exit[t], None);
            }
        }
    }
    fn can_take(&self, reached: &[bool]) -> bool {
        self.from.iter().flatten().any(|&r| reached[r as usize])
    }
    fn landed(&self, reached: &[bool]) -> bool {
        self.to.iter().flatten().any(|&r| reached[r as usize])
    }
}

struct Resolved {
    out: End,
    inside: End,
}

/// For a run with an aged game (OoT) in its doors: give every region of the other
/// games an adult copy. Link's age doesn't change outside OoT, so the original means
/// "here, having left OoT as a child" and the copy "...as an adult"; exits stay
/// within their copy, so the age carries through any chain of doors. Locations move to
/// a region of their own that both copies reach, and "can reach region" rules accept
/// either copy.
fn split_by_age(l: &mut Logic, aged: &[GameIdx]) {
    let n = l.regions.len();
    let mut copy: Vec<Option<RegionId>> = vec![None; n];
    for ri in 0..n {
        if ri == l.start as usize || aged.contains(&l.regions[ri].game) {
            continue;
        }
        let r = &l.regions[ri];
        let c = Region { name: format!("{}{ADULT_COPY}", r.name), game: r.game, exits: r.exits.clone(), locations: Vec::new(), stay: r.stay };
        copy[ri] = Some(l.regions.len() as RegionId);
        l.regions.push(c);
    }
    for ri in 0..n {
        let Some(c) = copy[ri] else { continue };
        for e in l.regions[c as usize].exits.iter_mut() {
            if let Some(to) = e.to {
                if let Some(tc) = copy.get(to as usize).copied().flatten() {
                    e.to = Some(tc);
                }
            }
        }
        if !l.regions[ri].locations.is_empty() {
            let here = l.regions.len() as RegionId;
            let locs = std::mem::take(&mut l.regions[ri].locations);
            for &li in &locs {
                l.locations[li].region = here;
            }
            let name = l.regions[ri].name.clone();
            let game = l.regions[ri].game;
            l.regions.push(Region { name: format!("{name} @any age"), game, exits: Vec::new(), locations: locs, stay: true });
            for from in [ri as RegionId, c] {
                l.regions[from as usize].exits.push(Exit { name: format!("{name} locations"), to: Some(here), rule: Rule::True });
            }
        }
    }
    fn widen(rule: &mut Rule, copy: &[Option<RegionId>]) {
        match rule {
            Rule::Region(r) => {
                if let Some(c) = copy.get(*r as usize).copied().flatten() {
                    *rule = Rule::Any(vec![Rule::Region(*r), Rule::Region(c)]);
                }
            }
            Rule::All(v) | Rule::Any(v) | Rule::AtLeast(_, v) => v.iter_mut().for_each(|r| widen(r, copy)),
            Rule::Not(r) => widen(r, copy),
            _ => {}
        }
    }
    for r in l.regions.iter_mut() {
        for e in r.exits.iter_mut() {
            widen(&mut e.rule, &copy);
        }
    }
    for loc in l.locations.iter_mut() {
        widen(&mut loc.rule, &copy);
    }
    for g in l.games.iter_mut() {
        widen(&mut g.completion, &copy);
    }
    widen(&mut l.completion, &copy);
}

/// Super Metroid's door kinds ("sm_horizontal", "sm_vertical", "sm_elevator").
fn is_sm(kind: &str) -> bool {
    kind.starts_with("sm_")
}

/// The pool a door kind is shuffled in: overworld transitions mix with buildings.
fn pool(kind: &str) -> &str {
    if kind == "overworld" {
        "building"
    } else {
        kind
    }
}

fn set_exit(l: &mut Logic, from: RegionId, name: &str, to: Option<RegionId>) {
    let region = &mut l.regions[from as usize];
    match region.exits.iter_mut().find(|e| e.name == name) {
        Some(e) => e.to = to,
        // A door whose inside isn't an exit in AP's logic (none right now) gets one.
        None => region.exits.push(Exit { name: name.to_string(), to, rule: Rule::True }),
    }
}
