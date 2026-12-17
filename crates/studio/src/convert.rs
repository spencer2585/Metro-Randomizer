//! A Studio game, for given setting values, as Metro's logic format (format 2), so
//! Metro's own generator can check and fill it. Studio's settings are applied here:
//! overrides, quantities from settings, setting conditions in rules, the fill pool.
//!
//! Regions are zones (`"area/room/zone"`) plus a "Start" region leading to the start
//! spawn's zone. Connections and entrances (their vanilla connections) are exits (an
//! entrance's exit is named `"door:area/room/entrance"`);
//! locations keep their numbers as ids; events are event locations whose item is
//! `"@area/room/event"`; helpers are written out in place.
//!
//! For door runs there's also Metro's doors.json: one door per pair of normal
//! entrances (both existing with these values), with no set way in (`free`), so it
//! can pair with any other door either way round. Fixed and one-way entrances stay
//! where they go in the game.
//!
//! The editor's preview (`src/logic/settings.ts`, `src/logic/overrides.ts`) applies
//! settings the same way; keep them in step.

use crate::project::{Amount, Category, Game, Item, Setting, SettingKind};
use rand::seq::SliceRandom;
use rand::{Rng, SeedableRng};
use rand_chacha::ChaCha8Rng;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};

/// A value for each setting id (toggles bool, choices string, numbers i64), plus
/// "trap_percentage".
pub type Values = BTreeMap<String, Value>;

pub fn defaults(game: &Game) -> Values {
    let mut v: Values = game
        .settings
        .settings
        .iter()
        .map(|s| {
            let d = match &s.kind {
                SettingKind::Toggle { default } => json!(default),
                SettingKind::Choice { default, .. } => json!(default),
                SettingKind::Number { default, .. } => json!(default),
            };
            (s.id.clone(), d)
        })
        .collect();
    v.insert("trap_percentage".into(), json!(game.items.trap_percentage));
    v
}

/// Random values for every setting (and the trap percentage), for fuzzing.
pub fn random_values(game: &Game, rng: &mut impl Rng) -> Values {
    let mut v: Values = game
        .settings
        .settings
        .iter()
        .map(|s| {
            let x = match &s.kind {
                SettingKind::Toggle { .. } => json!(rng.gen_bool(0.5)),
                SettingKind::Choice { choices, default } => {
                    json!(choices.choose(rng).map(|c| c.id.clone()).unwrap_or_else(|| default.clone()))
                }
                SettingKind::Number { min, max, .. } => json!(rng.gen_range(*min..=*max)),
            };
            (s.id.clone(), x)
        })
        .collect();
    v.insert("trap_percentage".into(), json!(rng.gen_range(0..=100)));
    v
}

fn setting<'a>(game: &'a Game, id: &str) -> Option<&'a Setting> {
    game.settings.settings.iter().find(|s| s.id == id)
}

fn value_of(game: &Game, values: &Values, id: &str) -> Option<Value> {
    values.get(id).cloned().or_else(|| defaults(game).get(id).cloned())
}

/// One condition: `{ "setting", "op", "value" }`. On a missing setting: false.
fn test(game: &Game, values: &Values, c: &Value) -> bool {
    let Some(id) = c.get("setting").and_then(Value::as_str) else { return false };
    if setting(game, id).is_none() {
        return false;
    }
    let Some(v) = value_of(game, values, id) else { return false };
    let want = c.get("value").cloned().unwrap_or(Value::Null);
    let (a, b) = (v.as_f64(), want.as_f64());
    match c.get("op").and_then(Value::as_str).unwrap_or("") {
        "is" => v == want,
        "is_not" => v != want,
        "eq" => a == b,
        "ne" => a != b,
        "lt" => a.zip(b).is_some_and(|(a, b)| a < b),
        "le" => a.zip(b).is_some_and(|(a, b)| a <= b),
        "gt" => a.zip(b).is_some_and(|(a, b)| a > b),
        "ge" => a.zip(b).is_some_and(|(a, b)| a >= b),
        _ => false,
    }
}

fn all_hold(game: &Game, values: &Values, when: &[Value]) -> bool {
    when.iter().all(|c| test(game, values, c))
}

fn amount(game: &Game, values: &Values, a: &Amount) -> u32 {
    match a {
        Amount::Fixed(n) => *n,
        Amount::Setting { setting: id, add, minus } => {
            let Some(v) = value_of(game, values, id).and_then(|v| v.as_i64()) else { return 0 };
            (if *minus { add - v } else { v + add }).max(0) as u32
        }
    }
}

/// An item for these values: (category, fixed copies, in the fill pool).
pub fn resolve_item(game: &Game, values: &Values, it: &Item) -> (Category, u32, bool) {
    let (mut cat, mut qty, mut pool) = (it.category, it.quantity.clone(), it.pool);
    for o in &it.overrides {
        let when: Vec<Value> = o.when.iter().map(|c| json!({ "setting": c.setting, "op": c.op, "value": c.value })).collect();
        if !all_hold(game, values, &when) {
            continue;
        }
        if let Some(c) = o.category {
            cat = c;
        }
        if let Some(q) = &o.quantity {
            qty = q.clone();
        }
        if let Some(p) = o.pool {
            pool = p;
        }
    }
    let pool = pool && matches!(cat, Category::Filler | Category::Trap);
    (cat, if pool { 0 } else { amount(game, values, &qty) }, pool)
}

/// A location, event or entrance for these values: (exists, rule, type).
fn resolve_object(game: &Game, values: &Values, rule: &Value, kind: Option<&str>, overrides: &[Value]) -> (bool, Value, Option<String>) {
    let (mut exists, mut rule, mut kind) = (true, rule.clone(), kind.map(str::to_string));
    for o in overrides {
        let when = o.get("when").and_then(Value::as_array).cloned().unwrap_or_default();
        if !all_hold(game, values, &when) {
            continue;
        }
        if let Some(e) = o.get("exists").and_then(Value::as_bool) {
            exists = e;
        }
        if let Some(t) = o.get("type").and_then(Value::as_str) {
            kind = Some(t.to_string());
        }
        if let Some(r) = o.get("rule") {
            rule = if o.get("rule_mode").and_then(Value::as_str) == Some("add") { json!({ "all": [rule, r] }) } else { r.clone() };
        }
    }
    (exists, rule, kind)
}

/// A Studio rule as a Metro rule, settings tests decided now, helpers written out.
fn rule(game: &Game, values: &Values, r: &Value, helpers_in_use: &mut Vec<String>) -> Value {
    let list = |key: &str, h: &mut Vec<String>| -> Vec<Value> {
        r.get(key).and_then(Value::as_array).map(|a| a.iter().map(|x| rule(game, values, x, h)).collect()).unwrap_or_default()
    };
    if r.get("all").is_some() {
        let c = list("all", helpers_in_use);
        return if c.is_empty() { json!({ "rule": "True_" }) } else { json!({ "rule": "And", "children": c }) };
    }
    if r.get("any").is_some() {
        let c = list("any", helpers_in_use);
        return if c.is_empty() { json!({ "rule": "False_" }) } else { json!({ "rule": "Or", "children": c }) };
    }
    if let Some(item) = r.get("item").and_then(Value::as_str) {
        let count = r.get("count").and_then(Value::as_u64).unwrap_or(1);
        return json!({ "rule": "Has", "item_name": item, "count": count });
    }
    if let Some(ev) = r.get("event").and_then(Value::as_str) {
        return json!({ "rule": "Has", "item_name": format!("@{ev}"), "count": 1 });
    }
    if let Some(h) = r.get("helper").and_then(Value::as_str) {
        // A helper that (through others) uses itself can never be true.
        let Some(def) = game.helpers.helpers.iter().find(|x| x.id == h) else { return json!({ "rule": "False_" }) };
        if helpers_in_use.iter().any(|x| x == h) {
            return json!({ "rule": "False_" });
        }
        helpers_in_use.push(h.to_string());
        let out = rule(game, values, &def.rule, helpers_in_use);
        helpers_in_use.pop();
        return out;
    }
    if r.get("setting").is_some() {
        return json!({ "rule": if test(game, values, r) { "True_" } else { "False_" } });
    }
    json!({ "rule": "False_" })
}

/// The partner ("area/room/entrance") of an entrance, by its ref.
fn partner_of(game: &Game, r: &str) -> Option<String> {
    let p: Vec<&str> = r.split('/').collect();
    if p.len() != 3 {
        return None;
    }
    game.areas
        .iter()
        .find(|a| a.id == p[0])?
        .rooms
        .iter()
        .find(|x| x.id == p[1])?
        .entrances
        .iter()
        .find(|e| e.id == p[2])?
        .partner
        .clone()
}

/// A Studio game made into Metro's logic for these values.
pub struct Converted {
    pub logic: String,
    /// Metro's doors.json for door runs.
    pub doors: String,
    /// Location name in the logic ("area/room/location") -> "Area › Room › Location".
    pub names: HashMap<String, String>,
    pub locations: usize,
    pub items: u32,
}

/// Convert, or say why the game can't be (no start, more items than locations, …).
/// `seed` picks the fill pool items.
pub fn convert(game: &Game, values: &Values, seed: u64) -> Result<Converted, String> {
    let mut h = Vec::new();
    let mut regions: Vec<Value> = Vec::new();
    let mut locations: Vec<Value> = Vec::new();
    let mut names = HashMap::new();

    // Start: the start spawn's zone.
    let start = game
        .project
        .start
        .as_ref()
        .and_then(|s| game.project.spawns.iter().find(|x| &x.id == s))
        .or(game.project.spawns.first())
        .ok_or("the game has no spawn to start from (Start & goal tab)")?;
    regions.push(json!({ "name": "Start", "exits": [{ "name": format!("Start at {}", start.name), "to": start.zone, "rule": { "rule": "True_" } }] }));

    // Where each entrance (that exists with these values) is, and its type.
    let mut entrances: HashMap<String, (String, String)> = HashMap::new();
    for a in &game.areas {
        for r in &a.rooms {
            for e in &r.entrances {
                let kind = serde_json::to_value(e.kind).unwrap().as_str().unwrap().to_string();
                let (exists, _, kind) = resolve_object(game, values, &e.rule, Some(&kind), &e.overrides);
                if exists {
                    entrances.insert(format!("{}/{}/{}", a.id, r.id, e.id), (format!("{}/{}/{}", a.id, r.id, e.zone), kind.unwrap()));
                }
            }
        }
    }
    let zone_exists = |z: &str| {
        let p: Vec<&str> = z.split('/').collect();
        p.len() == 3
            && game.areas.iter().any(|a| a.id == p[0] && a.rooms.iter().any(|r| r.id == p[1] && r.zones.iter().any(|x| x.id == p[2])))
    };
    if !zone_exists(&start.zone) {
        return Err(format!("the start spawn {} is in a zone that doesn't exist ({})", start.name, start.zone));
    }

    for a in &game.areas {
        for r in &a.rooms {
            let zref = |z: &str| format!("{}/{}/{z}", a.id, r.id);
            let mut exits: HashMap<String, Vec<Value>> = HashMap::new();
            for c in &r.connections {
                let ru = rule(game, values, &c.rule, &mut h);
                exits.entry(c.from.clone()).or_default().push(json!({ "name": format!("{} › {} to {}", r.name, c.from, c.to), "to": zref(&c.to), "rule": ru }));
                if !c.one_way {
                    exits.entry(c.to.clone()).or_default().push(json!({ "name": format!("{} › {} to {}", r.name, c.to, c.from), "to": zref(&c.from), "rule": ru }));
                }
            }
            for e in &r.entrances {
                let kind = serde_json::to_value(e.kind).unwrap().as_str().unwrap().to_string();
                let (exists, ru, kind) = resolve_object(game, values, &e.rule, Some(&kind), &e.overrides);
                if !exists {
                    continue;
                }
                let kind = kind.unwrap();
                // Its vanilla connection: the other side's zone, or where it drops you.
                let to = if kind == "one_way" || (kind == "fixed" && e.lands.is_some()) {
                    e.lands.clone().filter(|z| zone_exists(z))
                } else {
                    e.partner.as_ref().and_then(|p| entrances.get(p)).map(|(z, _)| z.clone())
                };
                if let Some(to) = to {
                    exits.entry(e.zone.clone()).or_default().push(json!({
                        "name": format!("door:{}/{}/{}", a.id, r.id, e.id),
                        "to": to,
                        "rule": rule(game, values, &ru, &mut h),
                    }));
                }
            }
            for z in &r.zones {
                regions.push(json!({ "name": zref(&z.id), "exits": exits.remove(&z.id).unwrap_or_default() }));
            }
            for l in &r.locations {
                let (exists, ru, _) = resolve_object(game, values, &l.rule, None, &l.overrides);
                if !exists {
                    continue;
                }
                let name = format!("{}/{}/{}", a.id, r.id, l.id);
                names.insert(name.clone(), format!("{} › {} › {}", a.name, r.name, l.name));
                locations.push(json!({ "name": name, "id": l.code, "region": zref(&l.zone), "rule": rule(game, values, &ru, &mut h) }));
            }
            for e in &r.events {
                let (exists, ru, _) = resolve_object(game, values, &e.rule, None, &e.overrides);
                if !exists {
                    continue;
                }
                let name = format!("{}/{}/{}", a.id, r.id, e.id);
                names.insert(format!("@{name}"), format!("{} › {} › {} (event)", a.name, r.name, e.name));
                locations.push(json!({ "name": format!("@{name}"), "id": null, "region": zref(&e.zone), "rule": rule(game, values, &ru, &mut h), "event_item": format!("@{name}") }));
            }
        }
    }

    // Items: every item's copies, then the leftover locations from the fill pool.
    let real_locations = locations.iter().filter(|l| !l["id"].is_null()).count();
    let mut items_json = Vec::new();
    let mut pool: BTreeMap<String, (String, u32)> = BTreeMap::new();
    let (mut filler, mut traps) = (Vec::new(), Vec::new());
    let mut fixed = 0u32;
    for it in &game.items.items {
        let (cat, qty, in_pool) = resolve_item(game, values, it);
        let class = match cat {
            Category::Progression => "progression",
            Category::Useful => "useful",
            Category::Filler => "filler",
            Category::Trap => "trap",
        };
        items_json.push(json!({ "name": it.id, "id": it.code, "classification": class }));
        fixed += qty;
        if qty > 0 {
            pool.insert(it.id.clone(), (class.to_string(), qty));
        }
        if in_pool {
            if cat == Category::Trap { traps.push(it.id.clone()) } else { filler.push(it.id.clone()) }
        }
    }
    if fixed as usize > real_locations {
        return Err(format!("{fixed} items but only {real_locations} locations"));
    }
    let leftover = real_locations as u32 - fixed;
    if leftover > 0 {
        if filler.is_empty() && traps.is_empty() {
            return Err(format!("{leftover} locations left over and the fill pool is empty"));
        }
        let pct = values.get("trap_percentage").and_then(Value::as_u64).unwrap_or(0).min(100) as u32;
        let n_traps = if traps.is_empty() { 0 } else if filler.is_empty() { leftover } else { (leftover * pct + 50) / 100 };
        let mut rng = ChaCha8Rng::seed_from_u64(seed ^ 0x5eed_f111);
        for i in 0..leftover {
            let (list, class) = if i < n_traps { (&traps, "trap") } else { (&filler, "filler") };
            let pick = list.choose(&mut rng).unwrap().clone();
            pool.entry(pick).or_insert_with(|| (class.to_string(), 0)).1 += 1;
        }
    }
    let pool: Vec<Value> = pool.into_iter().map(|(name, (class, count))| json!({ "name": name, "classification": class, "count": count })).collect();

    // Door runs: every normal pair (both sides there, each the other's partner).
    let mut doors = Vec::new();
    for (aref, (azone, akind)) in &entrances {
        if akind != "normal" {
            continue;
        }
        let Some(bref) = partner_of(game, aref) else { continue };
        let Some((bzone, bkind)) = entrances.get(&bref) else { continue };
        if bkind != "normal" || partner_of(game, &bref).as_deref() != Some(aref.as_str()) || aref.as_str() >= bref.as_str() {
            continue;
        }
        let room = |r: &str| r.rsplit_once('/').map(|x| x.0.to_string()).unwrap_or_default();
        doors.push(json!({
            "name": format!("{aref} | {bref}"),
            "type": "building",
            "free": true,
            "outside": { "exit": format!("door:{aref}"), "region": azone, "to": bzone },
            "inside": { "exit": format!("door:{bref}"), "region": bzone, "to": azone },
            "outside_place": room(aref),
            "inside_place": room(&bref),
        }));
    }
    doors.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    let doors = json!({ "format": 1, "game": game.project.name, "doors": doors });

    let completion = rule(game, values, &game.project.goal, &mut h);
    let logic = json!({
        "format": 2,
        "game": game.project.name,
        "options": { "accessibility": 0 },
        "start_region": "Start",
        "completion": completion,
        "regions": regions,
        "locations": locations,
        "items": items_json,
        "pool": pool,
    });
    Ok(Converted { logic: logic.to_string(), doors: doors.to_string(), names, locations: real_locations, items: fixed })
}
