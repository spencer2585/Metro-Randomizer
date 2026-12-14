//! FireRed level scaling and trainer level %, reproducing AP's
//! level_scaling.py (assigning levels) and rom.py (_set_trainer_parties,
//! _set_wild_encounters, _set_legendaries, _set_misc_pokemon) for the bytes
//! they change. Data: the preset's scaling.json (tools/export_frlg_scaling.py).
//!
//! Scaling: the generator lists the scaling locations sphere by sphere (in the
//! order they can be reached in the run). AP sorts every scaling location's
//! vanilla base level low to high, then walks the spheres handing the next
//! levels out: trainers and encounters each have their own list, and within a
//! sphere they go in vanilla order. Each Pokemon's level moves with its base
//! level (keeping the spread), rematches follow their first battle, and the
//! E4/Champion rematch never goes below the first fight's scaled level.
//!
//! Trainer level %: every trainer Pokemon's level times the percentage, after
//! scaling. Python rounds halves to even; so do we, to match AP byte for byte.

use serde::Deserialize;
use std::collections::{HashMap, VecDeque};
use std::path::Path;

#[derive(Deserialize)]
struct ScalingLoc {
    kind: String,
    ids: Vec<String>,
    base: i64,
    #[serde(default)]
    table: Option<String>,
}

#[derive(Deserialize)]
struct Trainer {
    address: HashMap<String, usize>,
    size: usize,
    base: i64,
    levels: Vec<i64>,
}

#[derive(Deserialize)]
struct Wild {
    address: HashMap<String, usize>,
    min: i64,
    max: i64,
}

#[derive(Deserialize)]
struct Static {
    address: HashMap<String, usize>,
    level: i64,
}

#[derive(Deserialize)]
struct ScalingData {
    format: u32,
    trainer_order: Vec<String>,
    trainer_levels: Vec<i64>,
    encounter_order: Vec<String>,
    encounter_levels: Vec<i64>,
    e4_base_level: i64,
    e4_rematch_adjustment: f64,
    locations: HashMap<String, ScalingLoc>,
    trainers: HashMap<String, Trainer>,
    rematches: HashMap<String, Vec<String>>,
    wild: HashMap<String, Wild>,
    #[serde(rename = "static")]
    statics: HashMap<String, Static>,
}

/// What to do with levels for one ROM.
#[derive(Clone, Debug, Default)]
pub struct Levels {
    /// Scaling locations sphere by sphere (spoiler.level_order[game]); None = no scaling.
    pub order: Option<Vec<Vec<String>>>,
    /// Trainer level %, 100 = unchanged.
    pub trainer_percent: u32,
    /// Exp multiplier % (AP's "Experience Multiplier" game option: 0-1000 in
    /// steps of 10), 100 = unchanged. Written by `Preset::build`.
    pub exp_percent: u16,
}

impl Levels {
    pub fn vanilla() -> Levels {
        Levels { order: None, trainer_percent: 100, exp_percent: 100 }
    }
    fn changes_anything(&self) -> bool {
        self.order.is_some() || self.trainer_percent != 100
    }
}

/// Python's round(): halves go to the even neighbour.
fn py_round(x: f64) -> i64 {
    let r = x.round();
    if (x - x.trunc()).abs() == 0.5 {
        (2.0 * (x / 2.0).round()) as i64
    } else {
        r as i64
    }
}

fn bound(v: i64) -> i64 {
    v.clamp(1, 100)
}

/// The level bytes to write: (address, level).
fn level_writes(d: &ScalingData, rev: &str, levels: &Levels) -> Result<Vec<(usize, u8)>, String> {
    // Current levels (AP edits its copies in place, and later steps read them back).
    let mut party: HashMap<&str, Vec<i64>> = d.trainers.iter().map(|(k, t)| (k.as_str(), t.levels.clone())).collect();
    let mut wild: HashMap<&str, (i64, i64)> = HashMap::new();
    let mut statics: HashMap<&str, i64> = HashMap::new();

    if let Some(order) = &levels.order {
        let mut trainer_levels: VecDeque<i64> = d.trainer_levels.iter().copied().collect();
        let mut encounter_levels: VecDeque<i64> = d.encounter_levels.iter().copied().collect();
        let t_index: HashMap<&str, usize> = d.trainer_order.iter().enumerate().map(|(i, n)| (n.as_str(), i)).collect();
        let e_index: HashMap<&str, usize> = d.encounter_order.iter().enumerate().map(|(i, n)| (n.as_str(), i)).collect();
        let mut e4_base = d.e4_base_level;
        for sphere in order {
            let mut ts: Vec<&str> = Vec::new();
            let mut es: Vec<&str> = Vec::new();
            for name in sphere {
                let loc = d.locations.get(name).ok_or_else(|| format!("level scaling: unknown location {name}"))?;
                if loc.kind == "trainer" { ts.push(name) } else { es.push(name) }
            }
            ts.sort_by_key(|n| t_index.get(n).copied().unwrap_or(usize::MAX));
            es.sort_by_key(|n| e_index.get(n).copied().unwrap_or(usize::MAX));

            for name in ts {
                let loc = &d.locations[name];
                let mut new_base = trainer_levels.pop_front().ok_or("level scaling: ran out of trainer levels")?;
                let old_base = loc.base;
                if name == "Elite Four Scaling" || name == "Champion Scaling" {
                    e4_base = new_base;
                } else if name == "Elite Four Rematch Scaling" || name == "Champion Rematch Scaling" {
                    new_base = new_base.max(py_round(e4_base as f64 * d.e4_rematch_adjustment));
                }
                for id in &loc.ids {
                    let lv = party.get_mut(id.as_str()).ok_or_else(|| format!("level scaling: unknown trainer {id}"))?;
                    for l in lv.iter_mut() {
                        let a = (new_base * *l) as f64 / old_base as f64;
                        let b = (new_base + *l - old_base) as f64;
                        *l = bound(py_round(a.min(b)));
                    }
                    if let Some(rematches) = d.rematches.get(id) {
                        let tb = d.trainers[id].base;
                        for r in rematches {
                            let rb = d.trainers.get(r).ok_or_else(|| format!("level scaling: unknown trainer {r}"))?.base;
                            let nrb = (new_base as f64 * (rb as f64 / tb as f64)).min((new_base + (rb - tb)) as f64);
                            for l in party.get_mut(r.as_str()).unwrap().iter_mut() {
                                let a = nrb * *l as f64 / rb as f64;
                                let b = nrb + *l as f64 - rb as f64;
                                *l = bound(py_round(a.min(b)));
                            }
                        }
                    }
                }
            }

            for name in es {
                let loc = &d.locations[name];
                let new_base = encounter_levels.pop_front().ok_or("level scaling: ran out of encounter levels")?;
                let old_base = loc.base;
                for id in &loc.ids {
                    if loc.kind == "static" {
                        statics.insert(id.as_str(), new_base);
                    } else {
                        let key = format!("{} {id}", loc.table.as_deref().unwrap_or("LAND"));
                        let (k, w) = d.wild.get_key_value(key.as_str()).ok_or_else(|| format!("level scaling: unknown wild slot {key}"))?;
                        let (min, max) = wild.get(k.as_str()).copied().unwrap_or((w.min, w.max));
                        let scale = |v: i64| {
                            let a = (new_base * v) as f64 / old_base as f64;
                            bound(py_round(a.max((new_base + v - old_base) as f64)))
                        };
                        wild.insert(k.as_str(), (scale(min), scale(max)));
                    }
                }
            }
        }
    }

    let mut out = Vec::new();
    for (id, t) in &d.trainers {
        let base = *t.address.get(rev).ok_or("scaling.json: no address for this ROM")?;
        for (i, &l) in party[id.as_str()].iter().enumerate() {
            let level = bound(py_round(l as f64 * (levels.trainer_percent as f64 / 100.0)));
            out.push((base + i * t.size + 2, level as u8));
        }
    }
    for (key, &(min, max)) in &wild {
        let a = d.wild[*key].address[rev];
        out.push((a, min as u8));
        out.push((a + 1, max as u8));
    }
    for (id, &level) in &statics {
        let s = &d.statics[*id];
        if level != 0 {
            out.push((s.address[rev], level as u8));
        }
        let _ = s.level;
    }
    Ok(out)
}

/// Apply level scaling / trainer level % to a built ROM (nothing if neither is on).
pub fn apply(rom: &mut [u8], preset_dir: &Path, rev: &str, levels: &Levels) -> Result<(), String> {
    if !levels.changes_anything() {
        return Ok(());
    }
    let text = std::fs::read_to_string(preset_dir.join("scaling.json"))
        .map_err(|e| format!("scaling.json: {e} (this preset has no level data)"))?;
    let d: ScalingData = serde_json::from_str(&text).map_err(|e| format!("scaling.json: {e}"))?;
    if d.format != 1 {
        return Err(format!("unsupported scaling.json format {}", d.format));
    }
    for (addr, v) in level_writes(&d, rev, levels)? {
        *rom.get_mut(addr).ok_or("scaling.json: address outside the ROM")? = v;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::py_round;
    #[test]
    fn rounds_like_python() {
        assert_eq!(py_round(2.5), 2);
        assert_eq!(py_round(3.5), 4);
        assert_eq!(py_round(2.4999), 2);
        assert_eq!(py_round(7.6), 8);
        assert_eq!(py_round(0.5), 0);
    }
}
