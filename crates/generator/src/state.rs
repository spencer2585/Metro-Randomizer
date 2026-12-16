//! Collection state (what the player has) and the reachability sweep.

use crate::logic::{ItemId, Logic, Rule};

/// An item sitting in a location: which item, and whether this copy is progression
/// (AP classification is per copy; e.g. ALttP marks one heart container progression).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placed {
    pub item: ItemId,
    pub progression: bool,
}

#[derive(Clone)]
pub struct State {
    /// What rules see: counts after collect effects.
    pub counts: Vec<u16>,
    /// How many progression copies of each item were collected (indexes collect_effects).
    pub copies: Vec<u16>,
    pub flags: Vec<bool>,
    pub regions: Vec<bool>,
}

impl State {
    pub fn new(logic: &Logic) -> State {
        State {
            counts: vec![0; logic.items.len()],
            copies: vec![0; logic.items.len()],
            flags: vec![false; logic.flags.len()],
            regions: vec![false; logic.regions.len()],
        }
    }

    /// Add one copy of an item. Like AP, non-progression copies change nothing.
    pub fn collect(&mut self, logic: &Logic, item: ItemId, progression: bool) {
        if !progression {
            return;
        }
        let k = self.copies[item as usize] as usize;
        self.copies[item as usize] += 1;
        match logic.collect_effects.get(&item) {
            None => self.counts[item as usize] += 1,
            Some(effects) => {
                if let Some(add) = effects.get(k) {
                    for &e in add {
                        self.counts[e as usize] += 1;
                    }
                }
            }
        }
    }

    pub fn collect_placed(&mut self, logic: &Logic, p: Placed) {
        self.collect(logic, p.item, p.progression)
    }

    /// Set a flag in every game that has it (flags are stored as "<game>:<name>").
    pub fn set_flag(&mut self, logic: &Logic, name: &str, on: bool) {
        for (i, f) in logic.flags.iter().enumerate() {
            if f.split_once(':').map(|(_, n)| n) == Some(name) {
                self.flags[i] = on;
            }
        }
    }

    #[inline]
    fn has(&self, item: ItemId, n: u16) -> bool {
        self.counts[item as usize] >= n
    }

    pub fn eval(&self, rule: &Rule) -> bool {
        match rule {
            Rule::True => true,
            Rule::False => false,
            Rule::Has(i, n) => self.has(*i, *n),
            Rule::All(c) => c.iter().all(|r| self.eval(r)),
            Rule::Any(c) => c.iter().any(|r| self.eval(r)),
            Rule::AtLeast(n, c) => c.iter().filter(|r| self.eval(r)).count() >= *n as usize,
            Rule::CountDistinct(n, items) => items.iter().filter(|&&i| self.has(i, 1)).count() >= *n as usize,
            Rule::CountTotal(n, items) => items.iter().map(|&i| self.counts[i as usize] as usize).sum::<usize>() >= *n as usize,
            Rule::CountGroups(n, groups) => {
                groups.iter().filter(|g| g.iter().any(|&i| self.has(i, 1))).count() >= *n as usize
            }
            Rule::Not(r) => !self.eval(r),
            Rule::Flag(f) => self.flags[*f as usize],
            Rule::Region(r) => self.regions[*r as usize],
        }
    }

    pub fn can_reach_location(&self, logic: &Logic, loc: usize) -> bool {
        let l = &logic.locations[loc];
        self.regions[l.region as usize] && self.eval(&l.rule)
    }
}

/// Expand reachable regions and collect items from reachable locations until
/// nothing changes. `contents[loc]` is the item at each location (events carry
/// their own); `collected` marks locations already taken so each is collected once.
pub fn sweep(logic: &Logic, state: &mut State, contents: &[Option<Placed>], collected: &mut [bool]) {
    if logic.games.iter().any(|g| g.round_trip) {
        return sweep_round_trip(logic, state, contents, collected);
    }
    sweep_forward(logic, state, contents, collected)
}

/// `sweep` without round trips: everywhere you can get to counts (door layouts are
/// built with this; the finished layout is then checked with `sweep`).
pub fn sweep_forward(logic: &Logic, state: &mut State, contents: &[Option<Placed>], collected: &mut [bool]) {
    // Worklist version of "repeat until nothing changes": regions are expanded once,
    // and exits/locations whose rule failed are re-checked whenever something new
    // was collected. Same fixed point as the plain loop (rules only get easier).
    state.regions[logic.start as usize] = true;
    let mut queue: Vec<u16> = (0..logic.regions.len() as u16).filter(|&r| state.regions[r as usize]).collect();
    let mut blocked_exits: Vec<(u16, u16)> = Vec::new(); // (region, exit index)
    let mut blocked_locs: Vec<usize> = Vec::new();
    loop {
        let mut got_item = false;
        while let Some(ri) = queue.pop() {
            let region = &logic.regions[ri as usize];
            for (ei, exit) in region.exits.iter().enumerate() {
                if let Some(to) = exit.to {
                    if state.regions[to as usize] {
                        continue;
                    }
                    if state.eval(&exit.rule) {
                        state.regions[to as usize] = true;
                        queue.push(to);
                    } else {
                        blocked_exits.push((ri, ei as u16));
                    }
                }
            }
            for &li in &region.locations {
                if collected[li] || contents[li].is_none() {
                    continue;
                }
                if state.eval(&logic.locations[li].rule) {
                    collected[li] = true;
                    state.collect_placed(logic, contents[li].unwrap());
                    got_item = true;
                } else {
                    blocked_locs.push(li);
                }
            }
        }
        // Region rules ("can reach") can also open up as regions are reached.
        let mut changed = got_item;
        let exits = std::mem::take(&mut blocked_exits);
        for (ri, ei) in exits {
            let exit = &logic.regions[ri as usize].exits[ei as usize];
            let to = exit.to.unwrap();
            if state.regions[to as usize] {
                continue;
            }
            if state.eval(&exit.rule) {
                state.regions[to as usize] = true;
                queue.push(to);
                changed = true;
            } else {
                blocked_exits.push((ri, ei));
            }
        }
        let locs = std::mem::take(&mut blocked_locs);
        for li in locs {
            if collected[li] {
                continue;
            }
            if state.eval(&logic.locations[li].rule) {
                collected[li] = true;
                state.collect_placed(logic, contents[li].unwrap());
                changed = true;
            } else {
                blocked_locs.push(li);
            }
        }
        if !changed && queue.is_empty() {
            break;
        }
    }
}

/// `sweep` when a game needs round trips: a region of such a game only counts as
/// reached if, with what you have, you can also get from it back to where the run
/// starts (the regions the root leads to). Regions of other games count as soon as
/// you get there. Repeated until nothing new is collected; it only ever grows with
/// more items, like the plain sweep.
fn sweep_round_trip(logic: &Logic, state: &mut State, contents: &[Option<Placed>], collected: &mut [bool]) {
    let n = logic.regions.len();
    // Reverse edges: target -> (source, exit index).
    let mut rev: Vec<Vec<(u16, u16)>> = vec![Vec::new(); n];
    for (ri, r) in logic.regions.iter().enumerate() {
        for (ei, e) in r.exits.iter().enumerate() {
            if let Some(t) = e.to {
                rev[t as usize].push((ri as u16, ei as u16));
            }
        }
    }
    let root = logic.start as usize;
    let homes = homes(logic);
    let strict: Vec<bool> = logic.regions.iter().map(|r| logic.games.get(r.game as usize).is_some_and(|g| g.round_trip)).collect();
    loop {
        // Forward: everywhere you can get to.
        let mut fwd = vec![false; n];
        fwd[root] = true;
        let mut stack = vec![root];
        while let Some(ri) = stack.pop() {
            for e in &logic.regions[ri].exits {
                if let Some(t) = e.to {
                    if !fwd[t as usize] && state.eval(&e.rule) {
                        fwd[t as usize] = true;
                        stack.push(t as usize);
                    }
                }
            }
        }
        // Backward, within those: where you can get back to the start from.
        let mut back = vec![false; n];
        let mut stack: Vec<usize> = (0..n).filter(|&h| homes[h] && fwd[h]).collect();
        for &h in &stack {
            back[h] = true;
        }
        while let Some(t) = stack.pop() {
            for &(src, ei) in &rev[t] {
                let s = src as usize;
                if fwd[s] && !back[s] && state.eval(&logic.regions[s].exits[ei as usize].rule) {
                    back[s] = true;
                    stack.push(s);
                }
            }
        }
        // Places you can't get back from with what you have may still be fine if what
        // you'd pick up from there (in a "pocket") gets you out: Super Metroid's Blue
        // Brinstar needs the Morph Ball and Missiles found down there.
        // A pocket is out once it gets anywhere you can already get back from.
        let way_back: Vec<bool> = (0..n).map(|r| back[r] || homes[r]).collect();
        let mut pocket_ok = vec![false; n];
        let mut checked_pocket = vec![false; n];
        for ri in 0..n {
            if !fwd[ri] || back[ri] || !strict[ri] || checked_pocket[ri] || logic.regions[ri].stay {
                continue;
            }
            let (ok, reach) = pocket(logic, state, contents, collected, ri, &way_back);
            checked_pocket[ri] = true;
            if ok {
                pocket_ok[ri] = true;
            } else {
                // Everywhere this pocket reaches (with all it gives) is stuck as well:
                // it reaches no more than the pocket does.
                for (rj, &r) in reach.iter().enumerate() {
                    if r && fwd[rj] && !back[rj] && strict[rj] {
                        checked_pocket[rj] = true;
                    }
                }
            }
        }
        // A location's own region: fine if where you reached it from is (which can be
        // another such region: OoT's age split puts an "@any age" one after it).
        let mut more = true;
        while more {
            more = false;
            for ri in 0..n {
                if logic.regions[ri].stay && fwd[ri] && !back[ri] && !pocket_ok[ri] {
                    pocket_ok[ri] = rev[ri].iter().any(|&(src, ei)| {
                        let s = src as usize;
                        fwd[s] && (back[s] || pocket_ok[s] || !strict[s]) && state.eval(&logic.regions[s].exits[ei as usize].rule)
                    });
                    more |= pocket_ok[ri];
                }
            }
        }
        let mut changed = false;
        for ri in 0..n {
            let ok = fwd[ri] && (back[ri] || pocket_ok[ri] || !strict[ri]);
            if ok != state.regions[ri] {
                state.regions[ri] = ok;
                changed = true;
            }
        }
        for ri in 0..n {
            if !state.regions[ri] {
                continue;
            }
            for &li in &logic.regions[ri].locations {
                if collected[li] || contents[li].is_none() {
                    continue;
                }
                if state.eval(&logic.locations[li].rule) {
                    collected[li] = true;
                    state.collect_placed(logic, contents[li].unwrap());
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
}

/// With what `state` has and no pockets: which of the places `state` reaches you can
/// also get back to the start from (a game without round trips: all of them; an item's
/// own spot: if where you reach it from is). Cheap: two walks of the region graph.
pub fn returnable(logic: &Logic, state: &State) -> Vec<bool> {
    let n = logic.regions.len();
    let fwd = &state.regions;
    let mut rev: Vec<Vec<(u32, u16)>> = vec![Vec::new(); n];
    for (ri, r) in logic.regions.iter().enumerate() {
        for (ei, e) in r.exits.iter().enumerate() {
            if let Some(t) = e.to {
                rev[t as usize].push((ri as u32, ei as u16));
            }
        }
    }
    let mut back = vec![false; n];
    let home = homes(logic);
    let mut stack: Vec<usize> = (0..n).filter(|&h| home[h] && fwd[h]).collect();
    for &h in &stack {
        back[h] = true;
    }
    while let Some(t) = stack.pop() {
        for &(src, ei) in &rev[t] {
            let s = src as usize;
            if fwd[s] && !back[s] && state.eval(&logic.regions[s].exits[ei as usize].rule) {
                back[s] = true;
                stack.push(s);
            }
        }
    }
    let strict = |ri: usize| logic.games.get(logic.regions[ri].game as usize).is_some_and(|g| g.round_trip);
    let mut ok: Vec<bool> = (0..n).map(|ri| fwd[ri] && (back[ri] || !strict(ri))).collect();
    // A location's own region (or a chain of them): fine if where you reached it from is.
    let mut more = true;
    while more {
        more = false;
        for ri in 0..n {
            if logic.regions[ri].stay && fwd[ri] && !ok[ri] {
                ok[ri] = rev[ri].iter().any(|&(src, ei)| {
                    let s = src as usize;
                    ok[s] && state.eval(&logic.regions[s].exits[ei as usize].rule)
                });
                more |= ok[ri];
            }
        }
    }
    ok
}

/// Where you can get to a location's own region `r` from (`"stay"`: standing there is
/// standing where you came from): the nearest regions before it that aren't such
/// regions themselves (OoT's age split can put two in a row). Just `r` otherwise.
pub(crate) fn stay_sources(logic: &Logic, state: &State, fwd: &[bool], r: usize) -> Vec<usize> {
    if !logic.regions[r].stay {
        return vec![r];
    }
    let mut seen = vec![r];
    let mut todo = vec![r];
    let mut out = Vec::new();
    while let Some(x) = todo.pop() {
        for (s, reg) in logic.regions.iter().enumerate() {
            if fwd[s] && !seen.contains(&s) && reg.exits.iter().any(|e| e.to == Some(x as crate::logic::RegionId) && state.eval(&e.rule)) {
                seen.push(s);
                if reg.stay {
                    todo.push(s);
                } else {
                    out.push(s);
                }
            }
        }
    }
    out
}

/// From `start` with what `state` has, plus everything picked up along the way
/// (items not collected yet that sit where you can get to): can you get to
/// a `home` region? Also returns everywhere you got to (all of it when not).
pub(crate) fn pocket(
    logic: &Logic,
    state: &State,
    contents: &[Option<Placed>],
    collected: &[bool],
    start: usize,
    home: &[bool],
) -> (bool, Vec<bool>) {
    let n = logic.regions.len();
    let mut st = state.clone();
    let mut taken = collected.to_vec();
    let mut seen = vec![false; n];
    seen[start] = true;
    if home[start] {
        return (true, seen);
    }
    loop {
        let mut stack: Vec<usize> = (0..n).filter(|&r| seen[r]).collect();
        let mut got = false;
        while let Some(ri) = stack.pop() {
            for e in &logic.regions[ri].exits {
                if let Some(t) = e.to {
                    if !seen[t as usize] && st.eval(&e.rule) {
                        seen[t as usize] = true;
                        if home[t as usize] {
                            return (true, seen);
                        }
                        stack.push(t as usize);
                    }
                }
            }
            for &li in &logic.regions[ri].locations {
                if taken[li] || contents[li].is_none() || !st.eval(&logic.locations[li].rule) {
                    continue;
                }
                taken[li] = true;
                st.collect_placed(logic, contents[li].unwrap());
                got = true;
            }
        }
        if !got {
            return (false, seen);
        }
    }
}

/// Which locations are in logic after a `sweep` (`state.regions` = where you can get
/// to and back from). For round-trip games that also counts places you can't get back
/// from with what you have, if what's around there (`contents`, not yet `collected`)
/// gets you back: the same rule the sweep uses, for locations whose items aren't
/// taken yet (spheres, the run tracker).
pub fn locations_in_logic(logic: &Logic, state: &State, contents: &[Option<Placed>], collected: &[bool]) -> Vec<bool> {
    let mut out: Vec<bool> = (0..logic.locations.len()).map(|l| state.can_reach_location(logic, l)).collect();
    if !logic.games.iter().any(|g| g.round_trip) {
        return out;
    }
    let fwd = forward(logic, state);
    let homes = homes(logic);
    let mut memo: std::collections::HashMap<usize, bool> = std::collections::HashMap::new();
    for (li, loc) in logic.locations.iter().enumerate() {
        let r = loc.region as usize;
        if out[li] || !fwd[r] || !logic.games[logic.regions[r].game as usize].round_trip || !state.eval(&loc.rule) {
            continue;
        }
        out[li] = *memo.entry(r).or_insert_with(|| {
            stay_sources(logic, state, &fwd, r)
                .into_iter().any(|s| state.regions[s] || pocket(logic, state, contents, collected, s, &homes).0)
        });
    }
    out
}

/// Everywhere you can get to with what `state` has (no round trips).
pub(crate) fn forward(logic: &Logic, state: &State) -> Vec<bool> {
    let n = logic.regions.len();
    let mut fwd = vec![false; n];
    let root = logic.start as usize;
    fwd[root] = true;
    let mut stack = vec![root];
    while let Some(ri) = stack.pop() {
        for e in &logic.regions[ri].exits {
            if let Some(t) = e.to {
                if !fwd[t as usize] && state.eval(&e.rule) {
                    fwd[t as usize] = true;
                    stack.push(t as usize);
                }
            }
        }
    }
    fwd
}

/// Where a round trip can end: the start (the root and where it leads), or anywhere
/// in a game without round trips (in a run that starts in another game, getting back
/// out of Super Metroid is enough).
pub(crate) fn homes(logic: &Logic) -> Vec<bool> {
    let root = logic.start as usize;
    let mut h: Vec<bool> =
        logic.regions.iter().enumerate().map(|(r, reg)| r != root && logic.games.get(reg.game as usize).is_some_and(|g| !g.round_trip)).collect();
    h[root] = true;
    for t in logic.regions[root].exits.iter().filter_map(|e| e.to) {
        h[t as usize] = true;
    }
    h
}

/// Initial contents: events and locked items, nothing else.
pub fn fixed_contents(logic: &Logic) -> Vec<Option<Placed>> {
    logic.locations.iter().map(|l| l.fixed_item.map(|item| Placed { item, progression: l.is_event() || logic.is_progression(item) })).collect()
}
