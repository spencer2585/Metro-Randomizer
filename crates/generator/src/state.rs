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
    state.regions[logic.start as usize] = true;
    loop {
        let mut changed = false;
        for (ri, region) in logic.regions.iter().enumerate() {
            if !state.regions[ri] {
                continue;
            }
            for exit in &region.exits {
                if let Some(to) = exit.to {
                    if !state.regions[to as usize] && state.eval(&exit.rule) {
                        state.regions[to as usize] = true;
                        changed = true;
                    }
                }
            }
            for &li in &region.locations {
                if collected[li] {
                    continue;
                }
                if let Some(p) = contents[li] {
                    if state.eval(&logic.locations[li].rule) {
                        collected[li] = true;
                        state.collect_placed(logic, p);
                        changed = true;
                    }
                }
            }
        }
        if !changed {
            break;
        }
    }
}

/// Initial contents: events and locked items, nothing else.
pub fn fixed_contents(logic: &Logic) -> Vec<Option<Placed>> {
    logic
        .locations
        .iter()
        .map(|l| {
            l.fixed_item.map(|item| Placed { item, progression: l.is_event() || logic.is_progression(item) })
        })
        .collect()
}
