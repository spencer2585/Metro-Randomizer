//! Real maps for the run map's rooms, from PopTracker packs.
//!
//! tools/export_tracker.py turns a pack into the preset's tracker.json: which
//! maps to show for each room (with a crop box when the map covers more than
//! the room) and a pin for every item location. The images stay in the pack,
//! in the project's trackers/ folder, and are read from there.

use crate::tracking::{LocStatus, Status};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};

#[derive(Deserialize)]
struct MapInfo {
    img: String,
    size: [u32; 2],
}

#[derive(Deserialize)]
struct PinInfo {
    map: String,
    x: f32,
    y: f32,
    label: String,
    locations: Vec<String>,
}

#[derive(Deserialize)]
struct RoomMap {
    map: String,
    crop: Option<[u32; 4]>,
}

#[derive(Deserialize)]
struct TrackerFile {
    pack: String,
    maps: HashMap<String, MapInfo>,
    pins: Vec<PinInfo>,
    rooms: HashMap<String, Vec<RoomMap>>,
}

#[derive(Deserialize, Default)]
struct DoorPlaces {
    #[serde(default)]
    places: Places,
}

#[derive(Deserialize, Default)]
struct Places {
    #[serde(default)]
    locations: HashMap<String, String>,
}

/// A PopTracker pack's folder. Installed: the trackers/ folder beside the program (the
/// bundled packs, and any the player adds). From the source tree: app/trackers/ (the bundled
/// ones), else the project's trackers/ folder next to app/.
pub fn pack_dir(pack: &str) -> PathBuf {
    let dirs = match crate::runs::installed_dir() {
        Some(dir) => vec![dir.join("trackers")],
        None => {
            let app = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
            vec![app.join("trackers"), app.join("..").join("trackers")]
        }
    };
    let candidates: Vec<PathBuf> = dirs.iter().map(|d| d.join(pack)).collect();
    candidates.iter().find(|d| d.is_dir()).unwrap_or(&candidates[0]).clone()
}

fn load(preset_dir: &Path) -> Option<TrackerFile> {
    let path = preset_dir.join("tracker.json");
    if !path.exists() {
        return None;
    }
    match modules::read_data(&path, modules::formats::TRACKER) {
        Ok(text) => serde_json::from_str(&text).map_err(|e| eprintln!("{}: {e}", path.display())).ok(),
        Err(e) => {
            eprintln!("{e}");
            None
        }
    }
}

/// Rooms ("game|place") with a map to show, if the pack is there.
pub fn rooms_with_maps(games: &[(String, PathBuf)]) -> HashSet<String> {
    let mut out = HashSet::new();
    for (id, dir) in games {
        if let Some(t) = load(dir) {
            if pack_dir(&t.pack).is_dir() {
                out.extend(t.rooms.keys().map(|r| format!("{id}|{r}")));
            }
        }
    }
    out
}

#[derive(Serialize)]
pub struct ViewMap {
    pub map: String,
    pub img: String,
    pub size: [u32; 2],
    /// [x0, y0, x1, y1] of the image to show, or the whole image.
    pub crop: Option<[u32; 4]>,
}

#[derive(Serialize)]
pub struct ViewLocation {
    pub name: String,
    pub status: LocStatus,
}

#[derive(Serialize)]
pub struct ViewPin {
    pub map: String,
    pub x: f32,
    pub y: f32,
    pub label: String,
    pub locations: Vec<ViewLocation>,
}

#[derive(Serialize)]
pub struct RoomView {
    pub game: String,
    pub name: String,
    pub maps: Vec<ViewMap>,
    pub pins: Vec<ViewPin>,
    /// The room's item locations that aren't on any pin (still listed).
    pub unpinned: Vec<ViewLocation>,
}

/// One room's maps and pins, with each location's status now.
pub fn room_view(game: &str, preset_dir: &Path, room: &str, status: Option<&Status>) -> Result<RoomView, String> {
    let t = load(preset_dir).ok_or("no tracker map for this game (tracker.json)")?;
    let room_of: DoorPlaces =
        serde_json::from_str(&modules::read_data(&preset_dir.join("doors.json"), modules::formats::DOORS)?).unwrap_or_default();
    let mine = |loc: &str| room_of.places.locations.get(loc).map(String::as_str) == Some(room);
    let st = |loc: &str| {
        status
            .and_then(|s| s.locations.get(&(game.to_string(), loc.to_string())).copied())
            .unwrap_or(LocStatus::Locked)
    };
    let maps: Vec<ViewMap> = t
        .rooms
        .get(room)
        .into_iter()
        .flatten()
        .filter_map(|rm| {
            let m = t.maps.get(&rm.map)?;
            Some(ViewMap { map: rm.map.clone(), img: m.img.clone(), size: m.size, crop: rm.crop })
        })
        .collect();
    let shown: HashSet<&str> = maps.iter().map(|m| m.map.as_str()).collect();
    let mut pinned = HashSet::new();
    let pins = t
        .pins
        .iter()
        .filter(|p| shown.contains(p.map.as_str()))
        .filter_map(|p| {
            let locations: Vec<ViewLocation> =
                p.locations.iter().filter(|l| mine(l)).map(|l| ViewLocation { name: l.clone(), status: st(l) }).collect();
            if locations.is_empty() {
                return None;
            }
            pinned.extend(p.locations.iter().cloned());
            Some(ViewPin { map: p.map.clone(), x: p.x, y: p.y, label: p.label.clone(), locations })
        })
        .collect();
    let mut unpinned: Vec<ViewLocation> = room_of
        .places
        .locations
        .iter()
        .filter(|(l, r)| r.as_str() == room && !pinned.contains(*l) && status.map_or(true, |s| s.locations.contains_key(&(game.to_string(), l.to_string()))))
        .map(|(l, _)| ViewLocation { name: l.clone(), status: st(l) })
        .collect();
    unpinned.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(RoomView { game: game.into(), name: room.into(), maps, pins, unpinned })
}

/// An image file from the game's tracker pack.
pub fn image(preset_dir: &Path, img: &str) -> Result<Vec<u8>, String> {
    let t = load(preset_dir).ok_or("no tracker map for this game")?;
    let rel = Path::new(img);
    if rel.components().any(|c| !matches!(c, Component::Normal(_))) {
        return Err("bad image path".into());
    }
    let path = pack_dir(&t.pack).join(rel);
    std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    /// Dumps the run map + a few room views of ERRANDO_TEST_RUN (frlg + alttp)
    /// to ERRANDO_TEST_OUT, for looking at the UI with real data; skipped otherwise.
    #[test]
    fn dump_map_and_rooms() {
        let (Some(run), Some(out)) = (std::env::var_os("ERRANDO_TEST_RUN"), std::env::var_os("ERRANDO_TEST_OUT")) else { return };
        let run = std::path::PathBuf::from(run);
        let out = std::path::PathBuf::from(out);
        let m = crate::runs::modules_dir();
        let dirs = [("frlg", "FireRed", m.join("pokemon_frlg/firered")), ("alttp", "ALttP", m.join("alttp/open"))];
        let games: Vec<crate::tracking::Game> =
            dirs.iter().map(|(id, _, d)| crate::tracking::Game { id: id.to_string(), dir: d.clone(), round_trip: true, options: serde_json::Value::Null, seed: 0 }).collect();
        let status = crate::tracking::status(&run, &games).unwrap();
        let with = super::rooms_with_maps(&dirs.iter().map(|(i, _, d)| (i.to_string(), d.clone())).collect::<Vec<_>>());
        let gs: Vec<(String, String, std::path::PathBuf)> = dirs.iter().map(|(i, n, d)| (i.to_string(), n.to_string(), d.clone())).collect();
        let map = crate::map::build(&run, &gs, Some(&status), &with).unwrap();
        std::fs::write(out.join("map.json"), serde_json::to_string(&map).unwrap()).unwrap();
        for r in &map.rooms {
            let (g, place) = r.id.split_once('|').unwrap();
            let dir = &dirs.iter().find(|d| d.0 == g).unwrap().2;
            if let Ok(v) = super::room_view(g, dir, place, Some(&status)) {
                std::fs::write(out.join(format!("room_{}.json", r.id.replace(['|', '/', ' ', '\''], "_"))), serde_json::to_string(&v).unwrap()).unwrap();
            }
        }
        println!("{} rooms, {} with maps", map.rooms.len(), map.rooms.iter().filter(|r| r.has_map).count());
    }
}
