//! The run map (door runs): rooms you've been to, with every shuffled door in
//! them; doors you've been through show where they lead, the others are "???".
//! Moves that didn't use a shuffled door are logged too ("moved"): walking
//! across to the next area and unshuffled doors/stairs/holes join rooms
//! (paths); jumps (save & quit, death, Fly, flute, ...) only move "you are here".
//!
//! Built from the run's events.jsonl (every door taken is logged with where it
//! went), so it works for runs played before the map existed and survives
//! restarts. A room is a door's place from doors.json: FireRed maps, ALttP
//! overworld areas and dungeons/caves. Room positions the player dragged are
//! kept in map.json in the run folder.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

#[derive(Deserialize)]
struct DoorSide {
    exit: String,
}

#[derive(Deserialize)]
struct Door {
    name: String,
    outside: DoorSide,
    inside: DoorSide,
    #[serde(default)]
    outside_place: String,
    #[serde(default)]
    inside_place: String,
}

#[derive(Deserialize)]
struct DoorFile {
    doors: Vec<Door>,
    #[serde(default)]
    places: Places,
}

#[derive(Deserialize, Default)]
struct Places {
    /// Item location -> its room.
    #[serde(default)]
    locations: HashMap<String, String>,
}

#[derive(Serialize)]
pub struct Port {
    /// "game|door|outside" or "game|door|inside"
    pub id: String,
    pub label: String,
    /// Been through (from either end).
    pub known: bool,
    /// Can be gone through with what you have (logic), if known.
    pub open: Option<bool>,
}

/// A room's item locations: unchecked and reachable / unchecked and not yet / checked.
#[derive(Serialize, Default, Clone, Copy)]
pub struct Counts {
    pub logic: u32,
    pub locked: u32,
    pub checked: u32,
}

#[derive(Serialize)]
pub struct Room {
    /// "game|place"
    pub id: String,
    pub game: String,
    pub name: String,
    pub ports: Vec<Port>,
    pub counts: Counts,
    /// There's a tracker map to show for it.
    pub has_map: bool,
}

/// A door pair you've found: `a` is a door's outside, `b` the inside it leads to.
#[derive(Serialize)]
pub struct Link {
    pub a: String,
    pub b: String,
}

/// A spawn room you've been to: it can be teleported to.
#[derive(Serialize)]
pub struct SpawnRoom {
    pub game: String,
    /// The spawn's id (what to ask the session for).
    pub spawn: String,
    pub name: String,
    /// Its room ("game|place").
    pub room: String,
}

/// Two rooms joined without a shuffled door: "walk" or "fixed".
#[derive(Serialize)]
pub struct PathLink {
    pub a: String,
    pub b: String,
    pub kind: String,
}

#[derive(Serialize)]
pub struct MapData {
    pub rooms: Vec<Room>,
    pub links: Vec<Link>,
    pub paths: Vec<PathLink>,
    /// Room the player last arrived in through a door.
    pub current: Option<String>,
    pub positions: HashMap<String, [f32; 2]>,
    /// Game id -> display name.
    pub games: BTreeMap<String, String>,
    pub spawns: Vec<SpawnRoom>,
}

/// `games`: (game id, display name, preset dir) in run order. `status`: what's
/// in logic now (None if it couldn't be worked out). `rooms_with_maps`: rooms
/// ("game|place") the tracker has a map for.
pub fn build(
    run_dir: &Path,
    games: &[(String, String, std::path::PathBuf)],
    status: Option<&crate::tracking::Status>,
    rooms_with_maps: &std::collections::HashSet<String>,
) -> Result<MapData, String> {
    let mut doors: HashMap<String, Vec<Door>> = HashMap::new();
    let mut loc_room: HashMap<String, HashMap<String, String>> = HashMap::new();
    // The doors this run shuffled (a door kind can be a run option: OoT's overworld).
    let spoiler: serde_json::Value =
        std::fs::read_to_string(run_dir.join("spoiler.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    let pooled: std::collections::HashSet<(String, String)> = spoiler["doors"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|l| (l["from_game"].as_str().unwrap_or_default().to_string(), l["from"].as_str().unwrap_or_default().to_string()))
        .collect();
    for (id, _, dir) in games {
        // A game made in Metro Studio has no doors.json rooms (its rooms will come from
        // Studio's maps): it's left off the run map for now.
        if !dir.join("doors.json").is_file() {
            continue;
        }
        let text = modules::read_data(&dir.join("doors.json"), modules::formats::DOORS).map_err(|e| format!("{id}: {e}"))?;
        let mut f: DoorFile = serde_json::from_str(&text).map_err(|e| format!("{id}: doors.json: {e}"))?;
        if !pooled.is_empty() {
            f.doors.retain(|d| pooled.contains(&(id.clone(), d.name.clone())));
        }
        doors.insert(id.clone(), f.doors);
        loc_room.insert(id.clone(), f.places.locations);
    }
    // Counts per room.
    let mut counts: HashMap<String, Counts> = HashMap::new();
    if let Some(st) = status {
        for ((g, loc), s) in &st.locations {
            let Some(place) = loc_room.get(g).and_then(|m| m.get(loc)) else { continue };
            let c = counts.entry(format!("{g}|{place}")).or_default();
            match s {
                crate::tracking::LocStatus::Checked => c.checked += 1,
                crate::tracking::LocStatus::Logic => c.logic += 1,
                crate::tracking::LocStatus::Locked => c.locked += 1,
            }
        }
    }
    let find = |g: &str, d: &str| doors.get(g).and_then(|v| v.iter().find(|x| x.name == d));
    let room = |g: &str, place: &str| format!("{g}|{place}");

    // Door pairs found: (outside game, door) -> (inside game, door).
    let mut found: BTreeSet<((String, String), (String, String))> = BTreeSet::new();
    let mut visited: BTreeSet<String> = BTreeSet::new();
    let mut current = None;
    // (room, room) sorted -> "fixed" beats "walk".
    let mut paths: BTreeMap<(String, String), String> = BTreeMap::new();
    let mut spawns: Vec<SpawnRoom> = Vec::new();
    let text = std::fs::read_to_string(run_dir.join("events.jsonl")).unwrap_or_default();
    for line in text.lines() {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else { continue };
        let s = |k: &str| v[k].as_str().unwrap_or_default().to_string();
        if v["event"] == "moved" {
            let (g, from, to, how) = (s("game"), s("from"), s("to"), s("how"));
            if from.is_empty() || to.is_empty() || !doors.contains_key(&g) {
                continue;
            }
            let (a, b) = (room(&g, &from), room(&g, &to));
            visited.insert(a.clone());
            visited.insert(b.clone());
            current = Some(b.clone());
            if how != "jump" && a != b {
                let key = if a < b { (a, b) } else { (b, a) };
                let e = paths.entry(key).or_insert_with(|| how.clone());
                if how == "fixed" {
                    *e = how;
                }
            }
            continue;
        }
        if v["event"] == "spawn" || v["event"] == "teleport" {
            let (g, place) = (s("game"), s("place"));
            if place.is_empty() || !doors.contains_key(&g) {
                continue;
            }
            let r = room(&g, &place);
            visited.insert(r.clone());
            if v["event"] == "teleport" {
                current = Some(r);
            } else if !spawns.iter().any(|x| x.game == g && x.spawn == s("spawn")) {
                spawns.push(SpawnRoom { game: g, spawn: s("spawn"), name: s("name"), room: r });
            }
            continue;
        }
        if v["event"] != "door" {
            continue;
        }
        let (g, d, tg, td) = (s("game"), s("door"), s("to_game"), s("to_door"));
        if v["oneway"] == true {
            // A warp song or owl: you're now at the door end it lands at (a jump, no link).
            let Some(t) = find(&tg, &td) else { continue };
            let r = room(&tg, if v["to_side"] == "outside" { &t.inside_place } else { &t.outside_place });
            visited.insert(r.clone());
            current = Some(r);
            continue;
        }
        // Outside door of (g, d) leads inside (tg, td); or the way out of (g, d)
        // leads in front of (tg, td), whose outside door leads inside (g, d).
        let (outer, inner) = if v["side"] == "outside" { ((g, d), (tg, td)) } else { ((tg, td), (g, d)) };
        let (Some(o), Some(i)) = (find(&outer.0, &outer.1), find(&inner.0, &inner.1)) else { continue };
        let (outer_room, inner_room) = (room(&outer.0, &o.outside_place), room(&inner.0, &i.inside_place));
        visited.insert(outer_room.clone());
        visited.insert(inner_room.clone());
        current = Some(if v["side"] == "outside" { inner_room } else { outer_room });
        found.insert((outer, inner));
    }
    let known_out: BTreeSet<(String, String)> = found.iter().map(|(o, _)| o.clone()).collect();
    let known_in: BTreeSet<(String, String)> = found.iter().map(|(_, i)| i.clone()).collect();

    // Every visited room with all its doors.
    let mut rooms: BTreeMap<String, Room> = BTreeMap::new();
    for (gid, gname, _) in games {
        for d in doors.get(gid).into_iter().flatten() {
            for (place, side, label) in [(&d.outside_place, "outside", &d.outside.exit), (&d.inside_place, "inside", &d.inside.exit)] {
                let rid = room(gid, place);
                if !visited.contains(&rid) {
                    continue;
                }
                let key = (gid.clone(), d.name.clone());
                let known = if side == "outside" { known_out.contains(&key) } else { known_in.contains(&key) };
                let open = status.and_then(|st| st.exits.get(&(gid.clone(), label.clone())).copied());
                rooms
                    .entry(rid.clone())
                    .or_insert_with(|| Room {
                        counts: counts.get(&rid).copied().unwrap_or_default(),
                        has_map: rooms_with_maps.contains(&rid),
                        id: rid,
                        game: gid.clone(),
                        name: place.clone(),
                        ports: Vec::new(),
                    })
                    .ports
                    .push(Port { id: format!("{gid}|{}|{side}", d.name), label: label.clone(), known, open });
            }
        }
        let _ = gname;
    }
    // Rooms with no shuffled doors (walked through, or behind an unshuffled door).
    for rid in &visited {
        if !rooms.contains_key(rid) {
            if let Some((g, name)) = rid.split_once('|') {
                rooms.insert(
                    rid.clone(),
                    Room {
                        id: rid.clone(),
                        game: g.to_string(),
                        name: name.to_string(),
                        ports: Vec::new(),
                        counts: counts.get(rid).copied().unwrap_or_default(),
                        has_map: rooms_with_maps.contains(rid),
                    },
                );
            }
        }
    }
    let links = found
        .iter()
        .map(|((og, od), (ig, id))| Link { a: format!("{og}|{od}|outside"), b: format!("{ig}|{id}|inside") })
        .collect();
    let positions = std::fs::read_to_string(run_dir.join("map.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| serde_json::from_value(v["positions"].clone()).ok())
        .unwrap_or_default();
    Ok(MapData {
        rooms: rooms.into_values().collect(),
        links,
        paths: paths.into_iter().map(|((a, b), kind)| PathLink { a, b, kind }).collect(),
        current,
        positions,
        games: games.iter().map(|(id, name, _)| (id.clone(), name.clone())).collect(),
        spawns,
    })
}

pub fn save_positions(run_dir: &Path, positions: &HashMap<String, [f32; 2]>) -> Result<(), String> {
    let text = serde_json::to_string_pretty(&serde_json::json!({ "positions": positions })).map_err(|e| e.to_string())?;
    std::fs::write(run_dir.join("map.json"), text).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    /// Needs a door run folder with events (ERRANDO_TEST_RUN); skipped otherwise.
    #[test]
    fn map_from_events() {
        let Some(run) = std::env::var_os("ERRANDO_TEST_RUN") else { return };
        let modules = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../modules");
        let games = vec![
            ("frlg".to_string(), "FireRed".to_string(), modules.join("pokemon_frlg/firered")),
            ("alttp".to_string(), "ALttP".to_string(), modules.join("alttp/open")),
        ];
        let m = super::build(std::path::Path::new(&run), &games, None, &Default::default()).unwrap();
        println!("{}", serde_json::to_string_pretty(&m).unwrap());
        assert!(!m.rooms.is_empty() && !m.links.is_empty());
    }
}
