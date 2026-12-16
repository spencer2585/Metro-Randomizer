//! Loading exported logic files (see app/tools/README.md) and compiling them into
//! one compact world: every name becomes a small integer id, every rule a tree of
//! `Rule` nodes over those ids.
//!
//! Several games can be loaded into one world. Names are kept per game (two games
//! can both have a "Bow"), every item and location remembers which game it belongs
//! to, and a synthetic root region leads to each game's start.

use serde::Deserialize;
use serde_json::Value;
use std::collections::HashMap;

pub type ItemId = u16;
pub type RegionId = u16;
pub type FlagId = u16;
pub type GameIdx = u16;

/// A compiled access rule. Semantics match tools/check_logic.py exactly.
#[derive(Debug, Clone)]
pub enum Rule {
    True,
    False,
    /// Have at least `n` of the item.
    Has(ItemId, u16),
    All(Vec<Rule>),
    Any(Vec<Rule>),
    /// At least `n` of the child rules are true.
    AtLeast(u16, Vec<Rule>),
    /// At least `n` distinct items from the list (HasFromListUnique, HasGroupUnique).
    CountDistinct(u16, Vec<ItemId>),
    /// At least `n` total copies across the list (HasFromList, HasGroup).
    CountTotal(u16, Vec<ItemId>),
    /// At least `n` groups where any member is owned (FRLG "has N species").
    CountGroups(u16, Vec<Vec<ItemId>>),
    Not(Box<Rule>),
    Flag(FlagId),
    Region(RegionId),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    Progression,
    Useful,
    Filler,
    Trap,
}

#[derive(Debug, Clone)]
pub struct Exit {
    pub name: String,
    pub to: Option<RegionId>,
    pub rule: Rule,
}

#[derive(Debug, Clone)]
pub struct Region {
    pub name: String,
    pub game: GameIdx,
    pub exits: Vec<Exit>,
    /// Indices into `Logic::locations`.
    pub locations: Vec<usize>,
    /// Standing here is standing where you came from (a location's own little region,
    /// e.g. Super Metroid's "(item)"): for round trips, you can get back from here if
    /// you can from where you got here (logic.json region "stay": true).
    pub stay: bool,
}

#[derive(Debug, Clone)]
pub struct Location {
    pub name: String,
    pub game: GameIdx,
    /// AP location id (first one, for ALttP prizes); None for events.
    pub ap_id: Option<i64>,
    pub region: RegionId,
    pub rule: Rule,
    /// Events always have one; real locations only if the world locked an item there.
    pub fixed_item: Option<ItemId>,
    /// Fill restriction: only these items may go here (None = any).
    pub allowed: Option<Vec<ItemId>>,
    /// Fill restriction: these items may not go here.
    pub forbidden: Vec<ItemId>,
}

impl Location {
    pub fn is_event(&self) -> bool {
        self.ap_id.is_none()
    }
}

#[derive(Debug, Clone)]
pub struct ItemInfo {
    /// Name within its game.
    pub name: String,
    pub game: GameIdx,
    pub ap_id: Option<i64>,
    pub class: Class,
}

#[derive(Debug, Clone)]
pub struct GameInfo {
    /// Our id for the game, e.g. "frlg".
    pub id: String,
    /// AP's name, e.g. "Pokemon FireRed and LeafGreen".
    pub ap_name: String,
    pub start: RegionId,
    pub completion: Rule,
    /// AP accessibility: true = every location must be reachable.
    pub full_accessibility: bool,
    /// A place of this game only counts as reached if you can also get back from it
    /// (to where the run starts) with what you have then (logic.json option
    /// "round_trip"; Super Metroid). See `state::sweep`.
    pub round_trip: bool,
    /// Items the fill places last (so they end up early), in this order: logic.json
    /// option "early_items" (Super Metroid: Morph Ball, a Missile pack).
    pub early_items: Vec<ItemId>,
    pub options: serde_json::Map<String, Value>,
}

/// The compiled world (one or more games).
#[derive(Debug, Clone)]
pub struct Logic {
    pub games: Vec<GameInfo>,
    pub items: Vec<ItemInfo>,
    pub regions: Vec<Region>,
    pub locations: Vec<Location>,
    pub flags: Vec<String>,
    /// Synthetic root region; exits lead to each game's start.
    pub start: RegionId,
    /// All games' goals.
    pub completion: Rule,
    /// What the fill places: (item, classification of these copies, count).
    pub pool: Vec<(ItemId, Class, u16)>,
    pub precollected: Vec<ItemId>,
    /// Placed first, before the pool (e.g. ALttP dungeon items and prizes).
    pub prefill: Vec<ItemId>,
    /// Copy i of the key adds effects[i] instead of itself (progressive items,
    /// FRLG's implied HM items). Copies past the end add nothing.
    pub collect_effects: HashMap<ItemId, Vec<Vec<ItemId>>>,
    /// Items that may only be placed in these locations (indices into `locations`).
    pub item_locations: HashMap<ItemId, Vec<usize>>,
    item_ids: HashMap<(GameIdx, String), ItemId>,
    location_ids: HashMap<(GameIdx, String), usize>,
}

// ---------- raw JSON shapes ----------

#[derive(Deserialize)]
struct RawPool {
    name: String,
    classification: String,
    count: u16,
}

#[derive(Deserialize)]
struct RawFile {
    format: u32,
    game: String,
    #[serde(default)]
    options: serde_json::Map<String, Value>,
    start_region: String,
    completion: Value,
    #[serde(default)]
    precollected: Vec<String>,
    #[serde(default)]
    prefill_items: Vec<String>,
    #[serde(default)]
    collect_effects: HashMap<String, Vec<Vec<String>>>,
    #[serde(default)]
    item_locations: HashMap<String, Vec<String>>,
    regions: Vec<RawRegion>,
    locations: Vec<RawLocation>,
    items: Vec<RawItem>,
    pool: Vec<RawPool>,
}

#[derive(Deserialize)]
struct RawRegion {
    name: String,
    exits: Vec<RawExit>,
    #[serde(default)]
    stay: bool,
}

#[derive(Deserialize)]
struct RawExit {
    name: String,
    to: Option<String>,
    rule: Value,
}

#[derive(Deserialize)]
struct RawLocation {
    name: String,
    /// AP location address: a number, a list of numbers (ALttP prizes), or null for events.
    id: Value,
    region: String,
    rule: Value,
    event_item: Option<String>,
    locked_item: Option<String>,
    allowed_items: Option<Vec<String>>,
    #[serde(default)]
    forbidden_items: Vec<String>,
}

#[derive(Deserialize)]
struct RawItem {
    name: String,
    id: i64,
    classification: String,
}

/// Compiles one game's JSON into the shared tables.
struct Builder<'a> {
    game: GameIdx,
    items: &'a mut Vec<ItemInfo>,
    item_ids: &'a mut HashMap<(GameIdx, String), ItemId>,
    region_ids: HashMap<String, RegionId>,
    flags: &'a mut Vec<String>,
}

impl Builder<'_> {
    /// Look up an item id, creating an entry for names that only appear in rules
    /// or events (e.g. "Teach Cut", "Defeat Champion").
    fn item(&mut self, name: &str) -> ItemId {
        if let Some(&id) = self.item_ids.get(&(self.game, name.to_string())) {
            return id;
        }
        let id = self.items.len() as ItemId;
        self.items.push(ItemInfo { name: name.to_string(), game: self.game, ap_id: None, class: Class::Progression });
        self.item_ids.insert((self.game, name.to_string()), id);
        id
    }

    /// Flags are per game too ("entrances_randomized" in FRLG ≠ in another game).
    fn flag(&mut self, name: &str) -> FlagId {
        let key = format!("{}:{name}", self.game);
        if let Some(i) = self.flags.iter().position(|f| *f == key) {
            return i as FlagId;
        }
        self.flags.push(key);
        (self.flags.len() - 1) as FlagId
    }

    fn rule(&mut self, v: &Value) -> Result<Rule, String> {
        let kind = v.get("rule").and_then(Value::as_str).ok_or_else(|| format!("rule without kind: {v}"))?;
        let names = |b: &mut Builder, key: &str| -> Result<Vec<ItemId>, String> {
            v.get(key)
                .and_then(Value::as_array)
                .ok_or_else(|| format!("{kind}: missing {key}"))?
                .iter()
                .map(|n| n.as_str().map(|s| b.item(s)).ok_or_else(|| format!("{kind}: bad name")))
                .collect()
        };
        let count = |key: &str| v.get(key).and_then(Value::as_u64).unwrap_or(1) as u16;
        let children = |b: &mut Builder| -> Result<Vec<Rule>, String> {
            v.get("children")
                .and_then(Value::as_array)
                .ok_or_else(|| format!("{kind}: missing children"))?
                .iter()
                .map(|c| b.rule(c))
                .collect()
        };
        let counts = |b: &mut Builder| -> Result<Vec<Rule>, String> {
            let m = v.get("item_counts").and_then(Value::as_object).ok_or(format!("{kind}: missing item_counts"))?;
            Ok(m.iter().map(|(n, c)| Rule::Has(b.item(n), c.as_u64().unwrap_or(1) as u16)).collect())
        };
        Ok(match kind {
            "True_" => Rule::True,
            "False_" => Rule::False,
            "Has" => {
                let name = v.get("item_name").and_then(Value::as_str).ok_or("Has: missing item_name")?;
                Rule::Has(self.item(name), count("count"))
            }
            "HasAll" => Rule::All(names(self, "item_names")?.into_iter().map(|i| Rule::Has(i, 1)).collect()),
            "HasAny" => Rule::Any(names(self, "item_names")?.into_iter().map(|i| Rule::Has(i, 1)).collect()),
            "HasAllCounts" => Rule::All(counts(self)?),
            "HasAnyCount" => Rule::Any(counts(self)?),
            "HasFromList" | "HasGroup" => Rule::CountTotal(count("count"), names(self, "item_names")?),
            "HasFromListUnique" | "HasGroupUnique" => Rule::CountDistinct(count("count"), names(self, "item_names")?),
            "CountGroups" => {
                let groups = v
                    .get("groups")
                    .and_then(Value::as_array)
                    .ok_or("CountGroups: missing groups")?
                    .iter()
                    .map(|g| {
                        g.as_array()
                            .map(|a| a.iter().filter_map(Value::as_str).map(|s| self.item(s)).collect())
                            .ok_or_else(|| "CountGroups: bad group".to_string())
                    })
                    .collect::<Result<Vec<Vec<ItemId>>, String>>()?;
                Rule::CountGroups(count("count"), groups)
            }
            "And" => Rule::All(children(self)?),
            "Or" => Rule::Any(children(self)?),
            "AtLeast" => Rule::AtLeast(count("count"), children(self)?),
            "Not" => Rule::Not(Box::new(self.rule(v.get("child").ok_or("Not: missing child")?)?)),
            "Flag" => Rule::Flag(self.flag(v.get("name").and_then(Value::as_str).ok_or("Flag: missing name")?)),
            "CanReachRegion" => {
                let name = v.get("region_name").and_then(Value::as_str).ok_or("CanReachRegion: missing region")?;
                Rule::Region(*self.region_ids.get(name).ok_or_else(|| format!("unknown region {name}"))?)
            }
            other => return Err(format!("unsupported rule kind {other}")),
        })
    }
}

fn class_of(s: &str) -> Class {
    if s.contains("progression") {
        Class::Progression
    } else if s.contains("useful") {
        Class::Useful
    } else if s.contains("trap") {
        Class::Trap
    } else {
        Class::Filler
    }
}

impl Logic {
    /// One game.
    pub fn from_json(text: &str) -> Result<Logic, String> {
        Self::from_games(&[("game", text)])
    }

    /// Several games in one world: (our game id, logic JSON) each.
    pub fn from_games(games: &[(&str, &str)]) -> Result<Logic, String> {
        let mut items: Vec<ItemInfo> = Vec::new();
        let mut item_ids = HashMap::new();
        let mut flags = Vec::new();
        let mut regions: Vec<Region> = Vec::new();
        let mut locations: Vec<Location> = Vec::new();
        let mut location_ids = HashMap::new();
        let mut infos = Vec::new();
        let mut pool = Vec::new();
        let mut precollected = Vec::new();
        let mut prefill = Vec::new();
        let mut collect_effects = HashMap::new();
        let mut item_locations = HashMap::new();

        // Root region first.
        regions.push(Region { name: "Root".into(), game: 0, exits: Vec::new(), locations: Vec::new(), stay: false });

        for (gi, (game_id, text)) in games.iter().enumerate() {
            let gi = gi as GameIdx;
            let raw: RawFile = serde_json::from_str(text).map_err(|e| format!("{game_id}: bad logic file: {e}"))?;
            if raw.format != 2 {
                return Err(format!("{game_id}: unsupported logic format {}", raw.format));
            }
            let region_base = regions.len();
            let loc_base = locations.len();
            let mut b = Builder { game: gi, items: &mut items, item_ids: &mut item_ids, region_ids: HashMap::new(), flags: &mut flags };
            for it in &raw.items {
                let id = b.items.len() as ItemId;
                b.items.push(ItemInfo { name: it.name.clone(), game: gi, ap_id: Some(it.id), class: class_of(&it.classification) });
                b.item_ids.insert((gi, it.name.clone()), id);
            }
            for (i, r) in raw.regions.iter().enumerate() {
                b.region_ids.insert(r.name.clone(), (region_base + i) as RegionId);
            }

            let mut loc_by_region: Vec<Vec<usize>> = vec![Vec::new(); raw.regions.len()];
            for (li, l) in raw.locations.iter().enumerate() {
                let region = *b.region_ids.get(&l.region).ok_or_else(|| format!("location {} in unknown region", l.name))?;
                let rule = b.rule(&l.rule).map_err(|e| format!("location {}: {e}", l.name))?;
                let fixed = l.event_item.as_deref().or(l.locked_item.as_deref()).map(|n| b.item(n));
                let allowed = l.allowed_items.as_ref().map(|v| v.iter().map(|n| b.item(n)).collect());
                let forbidden = l.forbidden_items.iter().map(|n| b.item(n)).collect();
                let ap_id = match &l.id {
                    Value::Null => None,
                    Value::Number(n) => n.as_i64(),
                    Value::Array(a) => a.first().and_then(Value::as_i64),
                    other => return Err(format!("location {}: bad id {other}", l.name)),
                };
                loc_by_region[region as usize - region_base].push(loc_base + li);
                location_ids.insert((gi, l.name.clone()), loc_base + li);
                locations.push(Location { name: l.name.clone(), game: gi, ap_id, region, rule, fixed_item: fixed, allowed, forbidden });
            }

            for (i, r) in raw.regions.iter().enumerate() {
                let mut exits = Vec::with_capacity(r.exits.len());
                for e in &r.exits {
                    let to = match &e.to {
                        Some(n) => Some(*b.region_ids.get(n).ok_or_else(|| format!("exit {} to unknown region {n}", e.name))?),
                        None => None,
                    };
                    exits.push(Exit { name: e.name.clone(), to, rule: b.rule(&e.rule).map_err(|x| format!("exit {}: {x}", e.name))? });
                }
                regions.push(Region { name: r.name.clone(), game: gi, exits, locations: std::mem::take(&mut loc_by_region[i]), stay: r.stay });
            }

            let completion = b.rule(&raw.completion)?;
            let start = *b.region_ids.get(&raw.start_region).ok_or("unknown start region")?;
            for p in &raw.pool {
                pool.push((b.item(&p.name), class_of(&p.classification), p.count));
            }
            precollected.extend(raw.precollected.iter().map(|n| b.item(n)).collect::<Vec<_>>());
            prefill.extend(raw.prefill_items.iter().map(|n| b.item(n)).collect::<Vec<_>>());
            for (k, copies) in &raw.collect_effects {
                let key = b.item(k);
                let v = copies.iter().map(|c| c.iter().map(|n| b.item(n)).collect()).collect();
                collect_effects.insert(key, v);
            }
            for (k, locs) in &raw.item_locations {
                let key = b.item(k);
                let v = locs
                    .iter()
                    .map(|n| {
                        location_ids
                            .get(&(gi, n.clone()))
                            .copied()
                            .ok_or_else(|| format!("item_locations: unknown location {n}"))
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                item_locations.insert(key, v);
            }
            regions[0].exits.push(Exit { name: format!("Start {game_id}"), to: Some(start), rule: Rule::True });
            infos.push(GameInfo {
                id: game_id.to_string(),
                ap_name: raw.game.clone(),
                start,
                completion,
                full_accessibility: raw.options.get("accessibility").and_then(Value::as_i64).unwrap_or(0) == 0,
                round_trip: raw.options.get("round_trip").and_then(Value::as_bool).unwrap_or(false),
                early_items: raw
                    .options
                    .get("early_items")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(Value::as_str).filter_map(|n| item_ids.get(&(gi, n.to_string())).copied()).collect())
                    .unwrap_or_default(),
                options: raw.options,
            });
        }

        let completion = Rule::All(infos.iter().map(|g| g.completion.clone()).collect());
        Ok(Logic {
            games: infos,
            items,
            regions,
            locations,
            flags,
            start: 0,
            completion,
            pool,
            precollected,
            prefill,
            collect_effects,
            item_locations,
            item_ids,
            location_ids,
        })
    }

    /// Item id by name in the first game (single-game convenience).
    pub fn item(&self, name: &str) -> Option<ItemId> {
        self.item_in(0, name)
    }

    pub fn item_in(&self, game: GameIdx, name: &str) -> Option<ItemId> {
        self.item_ids.get(&(game, name.to_string())).copied()
    }

    pub fn location_in(&self, game: GameIdx, name: &str) -> Option<usize> {
        self.location_ids.get(&(game, name.to_string())).copied()
    }

    pub fn game_index(&self, id: &str) -> Option<GameIdx> {
        self.games.iter().position(|g| g.id == id).map(|i| i as GameIdx)
    }

    pub fn is_progression(&self, item: ItemId) -> bool {
        self.items[item as usize].class == Class::Progression
    }

    /// May `item` be placed at location `loc`?
    pub fn can_place(&self, item: ItemId, loc: usize) -> bool {
        let l = &self.locations[loc];
        if let Some(allowed) = &l.allowed {
            if !allowed.contains(&item) {
                return false;
            }
        }
        if l.forbidden.contains(&item) {
            return false;
        }
        match self.item_locations.get(&item) {
            Some(locs) => locs.contains(&loc),
            None => true,
        }
    }
}
